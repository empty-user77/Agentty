//! Remote access: the user's own browser, on another device in their Tailscale network, sees the
//! workspaces and their terminals, gets told when an agent finishes or asks, and types into them.
//!
//! The pieces:
//! - `server`: the web server and every check a request passes;
//! - `conn`: where it listens (a Unix socket only Tailscale reaches, or `127.0.0.1`);
//! - `auth`: the web password, sessions and lockout;
//! - `tailscale`: the machine's tailnet name and owner, and `tailscale serve` for one port;
//! - this module: starts and stops all of it with the setting, and every few hundred milliseconds
//!   copies sessions and watched screens into the server and carries the page's input into the
//!   terminals, on the UI thread, the way typing would.
//!
//! It is off until the user sets a password and turns it on, and it runs only while Tailscale
//! does: signed out, disconnected or quit, and the server and `serve` go down within seconds,
//! coming back by themselves once Tailscale is connected again. While on, the page is also asked
//! for through Tailscale every half minute and after the Mac wakes; when it stops answering,
//! everything starts over by itself (`watch_health`). A debug build started with
//! `AGENTTY_DEBUG=1 AGENTTY_REMOTE_DEV=1` serves on `http://127.0.0.1:<port>` without Tailscale, for
//! testing; a release build has no such mode (`dev_mode`).

pub mod auth;
pub mod board;
pub mod chat;
pub mod conn;
pub mod devproxy;
pub mod files;
pub mod folders;
pub mod http;
pub mod server;
pub mod snapshot;
pub mod tailscale;

use crate::settings::{settings, update_settings};
use futures::StreamExt;
use gpui::{App, AsyncApp, Global};
use server::{Alert, Config, Hub};
use std::sync::Arc;
use std::time::Duration;

const KEYCHAIN_SERVICE: &str = "run.agentty.remote";
const KEYCHAIN_ACCOUNT: &str = "password";
const TICK: Duration = Duration::from_millis(200);
const FAST_TICK: Duration = Duration::from_millis(12);
/// Between rounds while a page shows a terminal: what a program prints there follows closely. A
/// round copies only the screens that changed (`screen_marks`), so a quiet one costs next to nothing.
const WATCHED_TICK: Duration = Duration::from_millis(50);
const FAST_FOR: Duration = Duration::from_millis(1500);
/// How often the board is copied out while a page asks for it.
const BOARD_EVERY: Duration = Duration::from_secs(1);
/// How often Tailscale is asked whether it still runs (and, while off for that, whether it is
/// back).
const TAILSCALE_CHECK: Duration = Duration::from_secs(3);
/// How often the tailnet port is checked for Funnel while on.
const FUNNEL_CHECK: Duration = Duration::from_secs(15);
/// How often, while on, the page is asked for through Tailscale, the way another device reaches
/// it: Tailscale can be connected and still have lost the way in (its entry gone or broken after
/// sleep, a network change or its own restart).
const HEALTH_CHECK: Duration = Duration::from_secs(30);
/// Failed checks in a row before remote access starts over: one can be a passing hiccup.
const HEALTH_FAILURES: u32 = 2;
/// A round this much later than due means the Mac slept: the page is checked at once.
const SLEPT: Duration = Duration::from_secs(10);
/// Waits before starting again after a start that failed for no lasting reason, doubling each
/// time up to the last.
const RETRY_DELAYS: [Duration; 5] =
    [Duration::from_secs(10), Duration::from_secs(30), Duration::from_secs(60), Duration::from_secs(120), Duration::from_secs(300)];

/// Why remote access is not on.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NotInstalled,
    NotRunning,
    /// MagicDNS / HTTPS certificates are off for the tailnet.
    NoHttps,
    NoPassword,
    /// Serve is off for the tailnet: the owner turns it on at this Tailscale address.
    NeedsEnabling(String),
    Funnel,
    /// Something else is already served on this tailnet port.
    PortTaken(u16),
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Phase {
    #[default]
    Off,
    Starting,
    On {
        url: String,
    },
    Failed(Problem),
}

/// Getting this machine's HTTPS certificate from the Remote access page.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Certificate {
    #[default]
    Idle,
    Issuing,
    Failed(String),
}

#[derive(Default)]
pub struct Remote {
    hub: Option<Arc<Hub>>,
    pub certificate: Certificate,
    /// Servers stopped but still holding their ports (`Hub::pause`) until the Tailscale entry
    /// that pointed at them is surely gone: a new start replaced it, or the marker went.
    parked: Vec<Arc<Hub>>,
    pub phase: Phase,
    pub tailscale: Option<tailscale::Status>,
    /// `refresh_tailscale` is asking, and whether it was asked for again meanwhile: what it finds
    /// may be from before what the user just did.
    refreshing: bool,
    refresh_again: bool,
    /// The tailnet port `serve` was turned on for and its target, to turn off again.
    served: Option<(u16, String)>,
    keep_awake: Option<std::process::Child>,
    /// Whether a password is saved; `None` until looked up.
    pub password_set: Option<bool>,
    /// The password last saved here (hashed), and how many saves there have been: a start that
    /// read the Keychain before a save finished takes this one instead.
    saved_password: Option<String>,
    password_saves: u64,
    /// Bumped by every start and stop, so a start that finishes late does not undo a stop.
    generation: u64,
    /// The Tailscale login and machine name the running server was started for: if either
    /// changes (another account signs in on this Mac), it starts over for the new one.
    watched_tailscale: (Option<String>, Option<String>),
    /// When Tailscale was last asked, and whether an answer is still awaited.
    last_check: Option<std::time::Instant>,
    checking: bool,
    /// When Funnel was last checked for, while on.
    last_funnel_check: Option<std::time::Instant>,
    /// Signals the round loop; the server holds a copy to wake it on input.
    waker: Option<futures::channel::mpsc::UnboundedSender<()>>,
    /// When the page last sent input: rounds run fast for a moment after.
    last_input: Option<std::time::Instant>,
    /// What each watched terminal was at when its screen was last copied for the pages
    /// (`Workbench::remote_screen`). Only for the screens the server still holds.
    screen_marks: std::collections::HashMap<u64, (u64, u32, u32)>,
    /// When the dashboard was last redrawn for its live counters.
    last_dashboard: Option<std::time::Instant>,
    /// When the workspace list was last built: at most every TICK, even in fast rounds.
    last_overview: Option<std::time::Instant>,
    /// When the board was last copied out, while a page asks for it.
    last_board: Option<std::time::Instant>,
    /// When the bots were last copied out, while a page asks for them.
    last_bots: Option<std::time::Instant>,
    /// When the page was last checked through Tailscale, whether an answer is awaited, and how
    /// many checks in a row failed.
    last_health: Option<std::time::Instant>,
    health_checking: bool,
    health_failures: u32,
    /// When a start that failed for no lasting reason is tried again, and how many tries so far.
    retry_at: Option<std::time::Instant>,
    retries: usize,
    /// When the last round ran, to notice the Mac slept.
    last_tick: Option<std::time::Instant>,
    /// Local dev servers the page asked to open, by port: each behind its own proxy (`devproxy`)
    /// and, through Tailscale, at `https://<machine>:<port>`.
    dev_servers: std::collections::HashMap<u16, DevServer>,
}

/// One dev server shown on the tailnet.
struct DevServer {
    proxy: devproxy::DevProxy,
    /// Where the page opens it, once Tailscale serves it.
    url: Option<String>,
    /// Why it could not be shown: `taken`, `funnel`, `enable`, `failed`.
    error: Option<&'static str>,
    /// The Tailscale entry made for it, to take down again (none in the local test mode).
    served: bool,
}

impl Global for Remote {}

/// The local test mode: only in a debug build, and only with both variables set. A release never
/// serves without Tailscale's identity check, whatever its environment says.
fn dev_mode() -> bool {
    cfg!(debug_assertions)
        && std::env::var("AGENTTY_DEBUG").as_deref() == Ok("1")
        && std::env::var("AGENTTY_REMOTE_DEV").as_deref() == Ok("1")
}

fn keychain_service() -> String {
    agentty_bridge::connectors::scoped_service(KEYCHAIN_SERVICE, std::env::var_os("AGENTTY_DATA_DIR").as_deref())
}

fn load_password() -> Option<String> {
    agentty_bridge::secret_store::load(&keychain_service(), KEYCHAIN_ACCOUNT).ok().filter(|h| h.starts_with("pbkdf2-"))
}

pub fn init(cx: &mut App) {
    cx.set_global(Remote::default());
    // Dev-server entries a previous run left are never this run's: they all go.
    cx.background_executor().spawn(async { tailscale::clean_port_leftovers() }).detach();
    // A previous run that crashed (or was killed) never turned its serve off. Starting again takes
    // it down first (`serve_on`); otherwise it goes now.
    if !(settings(cx).remote.feature && settings(cx).remote.enabled) {
        cx.background_executor().spawn(async { tailscale::clean_leftover() }).detach();
    }
    cx.spawn(async move |cx| {
        let saved = cx.background_executor().spawn(async { load_password().is_some() }).await;
        cx.update(|cx| {
            cx.global_mut::<Remote>().password_set = Some(saved);
            if settings(cx).remote.feature && settings(cx).remote.enabled {
                start(cx);
            }
        });
        // A round every TICK, and at once when the page sends input; for a moment after input,
        // rounds come every FAST_TICK so what was typed shows on the page as soon as it echoes.
        let (waker, mut woken) = futures::channel::mpsc::unbounded::<()>();
        cx.update(|cx| cx.global_mut::<Remote>().waker = Some(waker));
        loop {
            let wait = cx.update(|cx| {
                if cx.global::<Remote>().last_input.is_some_and(|at| at.elapsed() < FAST_FOR) {
                    FAST_TICK
                } else if hub(cx).is_some_and(|hub| hub.watching()) {
                    WATCHED_TICK
                } else {
                    TICK
                }
            });
            let timer = cx.background_executor().timer(wait);
            futures::select_biased! {
                _ = woken.next() => {}
                _ = futures::FutureExt::fuse(timer) => {}
            }
            cx.update(tick);
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        let remote = cx.global_mut::<Remote>();
        let dev_entries = take_dev_servers(remote);
        let served = remote.served.take();
        if let Some(hub) = remote.hub.take() {
            hub.shutdown();
        }
        if let Some(mut child) = remote.keep_awake.take() {
            let _ = child.kill();
        }
        for old in remote.parked.drain(..) {
            old.shutdown();
        }
        // On a thread of its own: quitting waits for this future on the main thread, and the
        // Tailscale tool can take seconds. What doesn't finish before the app exits is still in
        // the marker, for the next launch to take down.
        let (done, finished) = futures::channel::oneshot::channel::<()>();
        let _ = std::thread::Builder::new().name("agentty-remote-quit".into()).spawn(move || {
            for (port, target) in dev_entries {
                tailscale::port_off(port, &target);
            }
            match served {
                Some((port, target)) => tailscale::serve_off(port, &target),
                // Quit while still starting: whatever that start recorded goes too.
                None => tailscale::clean_leftover(),
            }
            let _ = done.send(());
        });
        async move {
            let _ = finished.await;
        }
    })
    .detach();
}

/// Turns remote access on or off and remembers it.
pub fn set_enabled(on: bool, cx: &mut App) {
    update_settings(cx, move |s| s.remote.enabled = on);
    // Turned on or off by hand: automatic retries start over from the shortest wait.
    let remote = cx.global_mut::<Remote>();
    remote.retries = 0;
    remote.retry_at = None;
    if on && settings(cx).remote.feature {
        start(cx);
    } else {
        stop(cx);
    }
}

/// The feature itself on or off (Settings → General): off hides its activity-bar item and page
/// and turns remote access off; on brings the item back (remote access stays off until turned on).
pub fn set_feature(on: bool, cx: &mut App) {
    update_settings(cx, move |s| s.remote.feature = on);
    if !on {
        set_enabled(false, cx);
        // After the current update: this is called from the page's own button, while that
        // workbench is still being updated, and updating it again from inside would panic.
        cx.defer(|cx| {
            for window in crate::workbenches(cx) {
                let _ = window.update(cx, |wb, _, cx| wb.close_remote_page(cx));
            }
        });
    }
    cx.refresh_windows();
}

pub fn refresh_tailscale(cx: &mut App) {
    let remote = cx.global_mut::<Remote>();
    if std::mem::replace(&mut remote.refreshing, true) {
        remote.refresh_again = true;
        return;
    }
    cx.spawn(async move |cx| {
        let status = cx.background_executor().spawn(async { tailscale::status() }).await;
        cx.update(|cx| {
            let enabled = settings(cx).remote.enabled;
            let remote = cx.global_mut::<Remote>();
            remote.refreshing = false;
            // What was wrong when it was last turned on has been put right.
            let fixed = match &remote.phase {
                Phase::Failed(Problem::NotInstalled) => status.installed,
                Phase::Failed(Problem::NotRunning) => status.installed && status.trouble.is_none(),
                Phase::Failed(Problem::NoHttps) => status.https,
                _ => false,
            };
            if fixed && !enabled {
                remote.phase = Phase::Off;
            }
            remote.tailscale = Some(status);
            let again = std::mem::take(&mut remote.refresh_again);
            cx.refresh_windows();
            if again {
                refresh_tailscale(cx);
            }
        });
    })
    .detach();
}

/// Whether this machine's HTTPS certificate is known to be there: Tailscale gets one only on the
/// first request for it, which can take longer than a start waits, so it is issued beforehand.
pub fn certificate_ready(cx: &App) -> bool {
    if dev_mode() {
        return true;
    }
    let dns = cx.global::<Remote>().tailscale.as_ref().and_then(|s| s.dns_name.clone());
    dns.is_some_and(|dns| settings(cx).remote.certificates.contains(&dns))
}

/// Everything remote access needs before it can be turned on: Tailscale connected with HTTPS
/// certificates on for the tailnet, a web password, and this machine's certificate.
pub fn ready_to_turn_on(cx: &App) -> bool {
    let remote = cx.global::<Remote>();
    let tailscale_ready =
        dev_mode() || remote.tailscale.as_ref().is_some_and(|s| s.running && s.login.is_some() && s.dns_name.is_some() && s.https);
    tailscale_ready && remote.password_set == Some(true) && certificate_ready(cx)
}

fn remember_certificate(dns: String, cx: &mut App) {
    if settings(cx).remote.certificates.contains(&dns) {
        return;
    }
    update_settings(cx, move |s| {
        s.remote.certificates.push(dns);
        // A machine renamed now and then: only the latest few names matter.
        let extra = s.remote.certificates.len().saturating_sub(8);
        s.remote.certificates.drain(..extra);
    });
}

/// Has Tailscale issue this machine's HTTPS certificate (the Remote access page's button).
pub fn issue_certificate(cx: &mut App) {
    let Some(dns) = cx.global::<Remote>().tailscale.as_ref().and_then(|s| s.dns_name.clone()) else { return };
    if cx.global::<Remote>().certificate == Certificate::Issuing {
        return;
    }
    cx.global_mut::<Remote>().certificate = Certificate::Issuing;
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let domain = dns.clone();
        let result = cx.background_executor().spawn(async move { tailscale::issue_certificate(&domain) }).await;
        cx.update(|cx| {
            cx.global_mut::<Remote>().certificate = match result {
                Ok(()) => {
                    remember_certificate(dns, cx);
                    Certificate::Idle
                }
                Err(why) => Certificate::Failed(why),
            };
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Shows why it is not on, unless a newer start or stop came since `generation`.
fn fail(problem: Problem, generation: u64, cx: &mut App) {
    let remote = cx.global_mut::<Remote>();
    if remote.generation != generation {
        return;
    }
    // Nothing the user has to fix (Tailscale refused or couldn't reach the page this time): it is
    // tried again by itself, later each time. The others wait for the user or for Tailscale.
    remote.retry_at = matches!(problem, Problem::Other(_)).then(|| {
        let wait = RETRY_DELAYS[remote.retries.min(RETRY_DELAYS.len() - 1)];
        remote.retries += 1;
        std::time::Instant::now() + wait
    });
    remote.phase = Phase::Failed(problem);
    cx.refresh_windows();
}

/// Where the server listens: a Unix socket only this user's folder holds, which only Tailscale
/// (running as root) opens; `127.0.0.1` on Windows, in the local test mode, or with `tcp`.
fn listener(dev: bool, tcp: bool) -> std::io::Result<conn::Listener> {
    #[cfg(unix)]
    if !dev && !tcp {
        return conn::Listener::unix(&conn::socket_path(&agentty_bridge::fsutil::data_dir()));
    }
    let _ = (dev, tcp);
    conn::Listener::tcp()
}

pub fn start(cx: &mut App) {
    if !(settings(cx).remote.feature && settings(cx).remote.enabled) {
        return stop(cx);
    }
    *VOICE_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()) = settings(cx).voice.language.code();
    stop_serving(cx);
    let remote = cx.global_mut::<Remote>();
    remote.generation += 1;
    let generation = remote.generation;
    remote.phase = Phase::Starting;
    let saves = remote.password_saves;
    let https_port = settings(cx).remote.https_port;
    let keep_awake = settings(cx).remote.keep_awake;
    cx.refresh_windows();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let dev = dev_mode();
        let (status, password) = cx
            .background_executor()
            .spawn(async move { (if dev { tailscale::Status::default() } else { tailscale::status() }, load_password()) })
            .await;
        let current = |cx: &mut AsyncApp| cx.update(|cx| cx.global::<Remote>().generation == generation);
        if !current(cx) {
            return;
        }
        let checked = (|| {
            // Signed out, disconnected or quit: no page without Tailscale.
            let password = password.ok_or(Problem::NoPassword)?;
            if dev {
                return Ok((Config { owner: None, hosts: Vec::new(), https: false, secret: None, folders: folders::root() }, password));
            }
            if !status.installed {
                return Err(Problem::NotInstalled);
            }
            let (true, Some(dns), Some(login)) = (status.running, status.dns_name.clone(), status.login.clone()) else {
                return Err(Problem::NotRunning);
            };
            if !status.https {
                return Err(Problem::NoHttps);
            }
            let mut hosts = vec![format!("{dns}:{https_port}")];
            if https_port == 443 {
                hosts.push(dns);
            }
            Ok((Config { owner: Some(login), hosts, https: true, secret: None, folders: folders::root() }, password))
        })();
        cx.update(|cx| cx.global_mut::<Remote>().tailscale = Some(status.clone()));
        let (config, password) = match checked {
            Ok(found) => found,
            Err(problem) => {
                cx.update(|cx| {
                    // Saved while this start read the Keychain: start again with it.
                    if problem == Problem::NoPassword && cx.global::<Remote>().password_saves != saves {
                        return start(cx);
                    }
                    fail(problem, generation, cx)
                });
                return;
            }
        };
        // A server that may still have a serve entry pointing at it keeps its port (closed to
        // everyone) until that entry is surely gone; see `stop_serving`.
        let park = |hub: Arc<Hub>, cx: &mut AsyncApp| {
            hub.pause();
            cx.update(|cx| cx.global_mut::<Remote>().parked.push(hub));
        };
        let (hub, url, served) = if dev {
            let hub = match listener(true, false).and_then(|l| Hub::start(config.clone(), Some(password), l)) {
                Ok(hub) => hub,
                Err(err) => {
                    cx.update(|cx| fail(Problem::Other(err.to_string()), generation, cx));
                    return;
                }
            };
            hub.set_voice(voice_config());
            let Some(local_port) = hub.endpoint.tcp_port() else { return };
            hub.set_config(Config { hosts: vec![format!("127.0.0.1:{local_port}"), format!("localhost:{local_port}")], ..config });
            (hub, format!("http://127.0.0.1:{local_port}/"), None)
        } else {
            let host = status.dns_name.clone().unwrap_or_default();
            let url = if https_port == 443 { format!("https://{host}/") } else { format!("https://{host}:{https_port}/") };
            // The private socket first; where Tailscale can't open it (its sandboxed App Store
            // build), `127.0.0.1`, where every check still holds.
            let mut started = None;
            let mut last_problem = Problem::Other("tailscale serve failed".into());
            for tcp in if cfg!(unix) { vec![false, true] } else { vec![true] } {
                // On a port, Tailscale is told a secret path to put in front of everything it
                // forwards: what connects to the port directly can't know it (check 0).
                let secret = tcp.then(auth::new_token);
                let config = Config { secret: secret.clone(), ..config.clone() };
                let hub = match listener(false, tcp).and_then(|l| Hub::start(config, Some(password.clone()), l)) {
                    Ok(hub) => hub,
                    Err(err) => {
                        last_problem = Problem::Other(err.to_string());
                        continue;
                    }
                };
                hub.set_voice(voice_config());
                let target = match &secret {
                    Some(secret) => format!("{}/{secret}", hub.endpoint.serve_target()),
                    None => hub.endpoint.serve_target(),
                };
                let serve_target = target.clone();
                let serve_host = host.clone();
                match cx.background_executor().spawn(async move { tailscale::serve_on(https_port, &serve_host, &serve_target) }).await {
                    Ok(epoch) => {
                        let probe = url.clone();
                        // The socket only counts once it is seen to work; a port is taken on
                        // trust where there is nothing to ask with.
                        let reached = cx.background_executor().spawn(async move { tailscale::reachable(&probe) }).await;
                        if reached.unwrap_or(tcp) {
                            started = Some((hub, (https_port, target, epoch)));
                            break;
                        }
                        let off = target.clone();
                        cx.background_executor().spawn(async move { tailscale::serve_off_if(https_port, &off, epoch) }).await;
                        park(hub, cx);
                        last_problem = Problem::Other("Tailscale can't reach Agentty's page".into());
                    }
                    // A Tailscale that refuses the socket outright: try the port.
                    Err(tailscale::ServeError::Failed(text)) if !tcp => {
                        park(hub, cx);
                        last_problem = Problem::Other(text);
                    }
                    Err(error) => {
                        park(hub, cx);
                        let problem = match error {
                            tailscale::ServeError::NeedsEnabling(url) => Problem::NeedsEnabling(url),
                            tailscale::ServeError::Funnel => Problem::Funnel,
                            tailscale::ServeError::PortTaken => Problem::PortTaken(https_port),
                            tailscale::ServeError::Failed(text) => Problem::Other(text),
                        };
                        cx.update(|cx| fail(problem, generation, cx));
                        return;
                    }
                }
                if !current(cx) {
                    return;
                }
            }
            let Some((hub, served)) = started else {
                cx.update(|cx| fail(last_problem, generation, cx));
                return;
            };
            (hub, url, Some(served))
        };
        cx.update(|cx| {
            let remote = cx.global_mut::<Remote>();
            if remote.generation != generation {
                // Turned off while it was starting: take down this start's serve only, not one a
                // newer start set up meanwhile, and hold the port until that is done.
                hub.pause();
                remote.parked.push(hub);
                if let Some((port, target, epoch)) = served {
                    std::thread::spawn(move || tailscale::serve_off_if(port, &target, epoch));
                }
                return;
            }
            if let Some(waker) = &remote.waker {
                hub.set_waker(waker.clone());
            }
            // Saved while this start was under way: the server got the one before.
            if remote.password_saves != saves {
                if let Some(hash) = remote.saved_password.clone() {
                    hub.set_password(Some(hash));
                }
            }
            remote.hub = Some(hub);
            remote.served = served.map(|(port, target, _)| (port, target));
            // The entry now points here: the ports the old servers held are no one's to take.
            for old in remote.parked.drain(..) {
                old.shutdown();
            }
            remote.last_funnel_check = Some(std::time::Instant::now());
            remote.last_health = Some(std::time::Instant::now());
            remote.health_failures = 0;
            remote.retries = 0;
            remote.retry_at = None;
            remote.watched_tailscale = (status.login.clone(), status.dns_name.clone());
            if keep_awake && cfg!(target_os = "macos") {
                // `-i`: no idle sleep while Agentty runs (`-w`); the display may still sleep.
                remote.keep_awake =
                    std::process::Command::new("/usr/bin/caffeinate").args(["-i", "-w", &std::process::id().to_string()]).spawn().ok();
            }
            remote.phase = Phase::On { url };
            // The page answered over HTTPS through Tailscale: the certificate is there.
            if let (false, Some(dns)) = (dev, status.dns_name.clone()) {
                remember_certificate(dns, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Stops the server and `serve`, leaving the setting as it is. The server keeps its port, closed
/// to everyone, until the Tailscale entry pointing at it is gone (`watch_tailscale`): taken down
/// now if Tailscale answers, or replaced by the next start.
fn stop_serving(cx: &mut App) {
    let remote = cx.global_mut::<Remote>();
    remote.generation += 1;
    if let Some(hub) = remote.hub.take() {
        hub.pause();
        remote.parked.push(hub);
    }
    if let Some(mut child) = remote.keep_awake.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let dev_entries = take_dev_servers(remote);
    if let Some((port, target)) = remote.served.take() {
        cx.background_executor().spawn(async move { tailscale::serve_off(port, &target) }).detach();
    }
    if !dev_entries.is_empty() {
        cx.background_executor()
            .spawn(async move {
                for (port, target) in dev_entries {
                    tailscale::port_off(port, &target);
                }
            })
            .detach();
    }
    // Terminals sized for a page go back to their panes. Deferred: this often runs from a
    // button on the workbench, inside an update of it.
    cx.defer(|cx| {
        for window in crate::workbenches(cx) {
            let _ = window.update(cx, |wb, _, cx| wb.remote_release_all(cx));
        }
    });
}

pub fn stop(cx: &mut App) {
    stop_serving(cx);
    cx.global_mut::<Remote>().phase = Phase::Off;
    cx.refresh_windows();
}

/// Saves a new web password (hashed) and ends every session. `done` gets an error to show.
pub fn set_password(password: String, cx: &mut App, done: impl FnOnce(Result<(), String>, &mut App) + 'static) {
    if let Some(problem) = auth::password_problem(&password) {
        // Answered after the current update, like the success below: the caller is usually a
        // button's handler, inside an update of the workbench that `done` updates again.
        let message = crate::i18n::t(cx, problem).to_string();
        return cx.defer(move |cx| done(Err(message), cx));
    }
    if cfg!(debug_assertions) {
        eprintln!("remote: saving password {}", auth::shape(&password)); // audit: ok — length and kind only, never the value
    }
    cx.spawn(async move |cx| {
        let saved = cx
            .background_executor()
            .spawn(async move {
                let hash = auth::hash_password(&password);
                agentty_bridge::secret_store::store(&keychain_service(), KEYCHAIN_ACCOUNT, &hash).map(|_| hash)
            })
            .await;
        cx.update(|cx| match saved {
            Ok(hash) => {
                let remote = cx.global_mut::<Remote>();
                remote.password_set = Some(true);
                remote.saved_password = Some(hash.clone());
                remote.password_saves += 1;
                if let Some(hub) = &remote.hub {
                    hub.set_password(Some(hash));
                }
                if matches!(remote.phase, Phase::Failed(Problem::NoPassword)) && settings(cx).remote.enabled {
                    start(cx);
                }
                done(Ok(()), cx);
                cx.refresh_windows();
            }
            Err(err) => done(Err(format!("{err:#}")), cx),
        });
    })
    .detach();
}

/// Forgets the password: remote access turns off, since it can't be used without one.
pub fn remove_password(cx: &mut App) {
    cx.background_executor().spawn(async { agentty_bridge::secret_store::delete(&keychain_service(), KEYCHAIN_ACCOUNT) }).detach();
    cx.global_mut::<Remote>().password_set = Some(false);
    set_enabled(false, cx);
}

pub fn sign_out_everywhere(cx: &mut App) {
    if let Some(hub) = &cx.global::<Remote>().hub {
        hub.sign_out_everywhere();
    }
    cx.refresh_windows();
}

/// The server, while it runs (for the settings page's devices and log).
/// The voice language from the settings (`None`: detect it), kept for the server threads that build
/// the voice config without the app at hand. Updated by [`refresh_voice`].
static VOICE_LANGUAGE: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

/// Voice-to-text for the remote page: on when a whisper model is installed. Prefers the default
/// model, else any installed one; the language is the one chosen in the settings (or detected).
/// The setup flow installs the model, so voice turns itself on once that is done. Returns `None`
/// (voice off) when nothing is installed.
fn voice_config() -> Option<server::VoiceConfig> {
    use agentty_bridge::voice;
    // A model left over from another build does not help a build (or processor) that cannot run it.
    if !voice::supported() {
        return None;
    }
    let model = voice::installed_model()?;
    let language = VOICE_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()).map(str::to_string);
    Some(server::VoiceConfig { model, language })
}

/// Re-read which voice model is installed and tell the running server, so voice turns on (or off)
/// without a restart — called after the setup flow finishes a download.
pub fn refresh_voice(cx: &App) {
    *VOICE_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()) = settings(cx).voice.language.code();
    if let Some(hub) = hub(cx) {
        hub.set_voice(voice_config());
    }
}

pub fn hub(cx: &App) -> Option<Arc<Hub>> {
    cx.try_global::<Remote>().and_then(|r| r.hub.clone())
}

/// Every few seconds while on, and while off because Tailscale was:
/// - Tailscale stopped, disconnected or signed out: the server and `serve` go down at once;
/// - it is back: remote access starts again (it was never turned off);
/// - the Mac's Tailscale login or name changed: the server starts over for the new ones (every
///   session ends; the old login is let in no more);
/// - Funnel turned on for the port (by hand, or another tool): everything goes down.
fn watch_tailscale(cx: &mut App) {
    if dev_mode() {
        return;
    }
    let enabled = settings(cx).remote.feature && settings(cx).remote.enabled;
    let remote = cx.global_mut::<Remote>();
    let waiting = enabled && matches!(remote.phase, Phase::Failed(Problem::NotRunning | Problem::NotInstalled | Problem::NoHttps));
    let parked = !remote.parked.is_empty();
    let served_now = remote.served.is_some();
    let attempts = tailscale::serve_attempts();
    if (remote.served.is_none() && !waiting && !parked)
        || remote.checking
        || remote.last_check.is_some_and(|at| at.elapsed() < TAILSCALE_CHECK)
    {
        return;
    }
    remote.last_check = Some(std::time::Instant::now());
    remote.checking = true;
    let funnel_port =
        remote.served.as_ref().filter(|_| remote.last_funnel_check.is_none_or(|at| at.elapsed() >= FUNNEL_CHECK)).map(|(port, _)| *port);
    if funnel_port.is_some() {
        remote.last_funnel_check = Some(std::time::Instant::now());
    }
    let generation = remote.generation;
    let expected = remote.watched_tailscale.clone();
    cx.spawn(async move |cx| {
        let serving = served_now;
        let (status, funnel, entry_gone) = cx
            .background_executor()
            .spawn(async move {
                let status = tailscale::status();
                // `None` when it couldn't be read this time: a slow answer is not Funnel.
                let funnel = funnel_port.and_then(tailscale::funnel_state);
                // Stopped servers hold their ports until the entry that pointed at them is gone.
                let entry_gone = parked && !serving && {
                    if status.running {
                        tailscale::clean_leftover_unless_newer(attempts);
                    }
                    !tailscale::has_leftover()
                };
                (status, funnel, entry_gone)
            })
            .await;
        cx.update(|cx| {
            let remote = cx.global_mut::<Remote>();
            remote.checking = false;
            if entry_gone {
                for old in remote.parked.drain(..) {
                    old.shutdown();
                }
            }
            if remote.generation != generation {
                return;
            }
            let connected = status.running && status.login.is_some() && status.dns_name.is_some();
            if waiting {
                if connected && status.https {
                    start(cx);
                } else if cx.global::<Remote>().tailscale.as_ref() != Some(&status) {
                    // The page says why it is still waiting: that can change while it does.
                    cx.global_mut::<Remote>().tailscale = Some(status);
                    cx.refresh_windows();
                }
                return;
            }
            // Only a server that is up is watched past here: one turned off (and only parked)
            // must never be turned on, or shown an error, by this check.
            let enabled = settings(cx).remote.feature && settings(cx).remote.enabled;
            if !enabled || !serving {
                return;
            }
            if !connected {
                stop_serving(cx);
                cx.global_mut::<Remote>().phase = Phase::Failed(Problem::NotRunning);
                cx.global_mut::<Remote>().tailscale = Some(status);
                cx.refresh_windows();
            } else if funnel == Some(true) {
                stop_serving(cx);
                cx.global_mut::<Remote>().phase = Phase::Failed(Problem::Funnel);
                cx.refresh_windows();
            } else if (status.login.clone(), status.dns_name.clone()) != expected {
                start(cx);
            }
        });
    })
    .detach();
}

/// While on, every HEALTH_CHECK (and right after the Mac wakes): is Tailscale's entry still there,
/// and does the page answer through it? Twice in a row not, and remote access starts over, as
/// turning it off and on would (every session signs in again). A start that failed for no lasting
/// reason is tried again here too, after its wait.
fn watch_health(cx: &mut App) {
    if dev_mode() {
        return;
    }
    let enabled = settings(cx).remote.feature && settings(cx).remote.enabled;
    let remote = cx.global_mut::<Remote>();
    let now = std::time::Instant::now();
    if remote.last_tick.is_some_and(|at| now.duration_since(at) >= SLEPT) {
        remote.last_health = None;
    }
    remote.last_tick = Some(now);
    if enabled && matches!(remote.phase, Phase::Failed(Problem::Other(_))) && remote.retry_at.is_some_and(|at| now >= at) {
        remote.retry_at = None;
        return start(cx);
    }
    let (Phase::On { url }, Some((port, target))) = (&remote.phase, &remote.served) else { return };
    if !enabled || remote.health_checking || remote.last_health.is_some_and(|at| at.elapsed() < HEALTH_CHECK) {
        return;
    }
    let (url, port, target) = (url.clone(), *port, target.clone());
    remote.last_health = Some(now);
    remote.health_checking = true;
    let generation = remote.generation;
    cx.spawn(async move |cx| {
        // `None`: couldn't tell this time (the tool slow to answer, no curl); not a failure.
        let healthy = cx
            .background_executor()
            .spawn(async move {
                match tailscale::still_served(port, &target) {
                    Some(false) => Some(false),
                    _ => tailscale::reachable(&url),
                }
            })
            .await;
        cx.update(|cx| {
            let remote = cx.global_mut::<Remote>();
            remote.health_checking = false;
            if remote.generation != generation || !matches!(remote.phase, Phase::On { .. }) {
                return;
            }
            match healthy {
                Some(true) => remote.health_failures = 0,
                Some(false) => {
                    remote.health_failures += 1;
                    if remote.health_failures >= HEALTH_FAILURES {
                        remote.health_failures = 0;
                        start(cx);
                    } else {
                        // Asked again soon rather than a whole HEALTH_CHECK later.
                        let soon = HEALTH_CHECK - Duration::from_secs(5);
                        remote.last_health = std::time::Instant::now().checked_sub(soon);
                    }
                }
                None => {}
            }
        });
    })
    .detach();
}

/// What a plugin's switch in the Plugins page does, asked for by the page: every window drops the
/// plugin's panel when it goes off, and the plugins are read again, which stops it or starts it.
/// Starting still waits for the user's answer at the Mac when it asks for something not allowed.
fn set_plugin_enabled(id: &str, enabled: bool, windows: &[gpui::WindowHandle<crate::workbench::Workbench>], cx: &mut App) {
    if let Err(err) = agentty_bridge::plugins::store::set_enabled(id, enabled) {
        eprintln!("remote: couldn't turn plugin {id} {}: {err:#}", if enabled { "on" } else { "off" });
        return;
    }
    if !enabled {
        for window in windows {
            let _ = window.update(cx, |wb, _, cx| wb.remote_plugin_off(id, cx));
        }
    }
    crate::plugins::reload(cx);
}

/// Characters of a plugin's failure kept for the page.
const MAX_PLUGIN_ERROR_CHARS: usize = 300;

/// Every installed plugin and how it runs, with its automations (`automations`: plugin, id,
/// title, asleep) and what each last reported.
fn plugin_overview(automations: &[(String, String, String, bool)], cx: &App) -> Vec<snapshot::PluginInfo> {
    use crate::plugins::{InstanceState, RunState};
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let mut plugins = Vec::new();
    for plugin in &crate::plugins::host(cx).installed {
        let runtime = crate::plugins::runtime(cx, &plugin.id);
        let (state, error) = match runtime.map(|r| &r.state) {
            _ if !plugin.enabled => ("off", None),
            _ if plugin.manifest.is_none() => ("failed", plugin.error.clone()),
            Some(RunState::Running) => ("running", None),
            Some(RunState::Starting) => ("starting", None),
            Some(RunState::Failed(why)) => ("failed", Some(why.clone())),
            Some(RunState::NeedsConsent) => ("consent", None),
            Some(RunState::Stopped) | None => ("stopped", None),
        };
        // Its panel outside any workspace reports under `""`: the plugin's own line, untitled.
        let own = runtime.filter(|r| r.statuses.contains_key("")).map(|_| (plugin.id.clone(), String::new(), String::new(), false));
        let automations = own
            .iter()
            .chain(automations.iter().filter(|(owner, ..)| *owner == plugin.id))
            .map(|(_, id, title, sleeping)| {
                let status = runtime.and_then(|r| r.statuses.get(id));
                snapshot::AutomationInfo {
                    title: title.clone(),
                    state: match status.map(|s| s.state) {
                        Some(InstanceState::Working) => "working",
                        Some(InstanceState::Idle) => "idle",
                        Some(InstanceState::Error) => "error",
                        None => "",
                    },
                    text: status.and_then(|s| s.text.clone()),
                    elapsed: status.and_then(|s| s.working_since_ms).map(|since| now_ms.saturating_sub(since) / 1000),
                    sleeping: *sleeping,
                }
            })
            .collect();
        plugins.push(snapshot::PluginInfo {
            id: plugin.id.clone(),
            name: plugin.name().to_string(),
            version: plugin.manifest.as_ref().map(|m| m.version.clone()).unwrap_or_default(),
            state,
            error: error.map(|e| e.chars().take(MAX_PLUGIN_ERROR_CHARS).collect()),
            automations,
        });
    }
    plugins
}

/// One round: the page's input into the terminals, then sessions and watched screens out.
/// Stops every dev server's proxy and returns the Tailscale entries made for them, to take down.
fn take_dev_servers(remote: &mut Remote) -> Vec<(u16, String)> {
    remote
        .dev_servers
        .drain()
        .filter_map(|(port, server)| {
            server.proxy.stop();
            server.served.then(|| (port, server.proxy.serve_target()))
        })
        .collect()
}

/// Shows the dev server on `port` (one the page may see, checked by the server) on the tailnet:
/// a proxy in front of it, and Tailscale pointed at the proxy. The page learns the address from
/// the overview. In the local test mode the proxy itself is the address.
fn open_dev_server(port: u16, cx: &mut App) {
    let Some(hub) = hub(cx) else { return };
    let remote = cx.global_mut::<Remote>();
    // Shown already, or on its way; one that failed is tried again.
    if remote.dev_servers.get(&port).is_some_and(|s| s.error.is_none()) {
        return;
    }
    if let Some(old) = remote.dev_servers.remove(&port) {
        old.proxy.stop();
    }
    let dev = dev_mode();
    let dns = remote.tailscale.as_ref().and_then(|s| s.dns_name.clone());
    if !dev && dns.is_none() {
        return;
    }
    let host = dns.clone().map(|dns| format!("{dns}:{port}"));
    let secret = (!dev).then(auth::new_token);
    let Ok(proxy) = devproxy::DevProxy::start(hub, port, host.filter(|_| !dev), secret, !dev) else { return };
    if dev {
        let url = format!("http://127.0.0.1:{}/", proxy.local_port());
        remote.dev_servers.insert(port, DevServer { proxy, url: Some(url), error: None, served: false });
        return;
    }
    let target = proxy.serve_target();
    remote.dev_servers.insert(port, DevServer { proxy, url: None, error: None, served: true });
    let dns = dns.unwrap_or_default();
    cx.spawn(async move |cx| {
        let (host, serve_target) = (dns.clone(), target.clone());
        let result = cx.background_executor().spawn(async move { tailscale::port_on(port, &host, &serve_target) }).await;
        cx.update(|cx| {
            let remote = cx.global_mut::<Remote>();
            let Some(server) = remote.dev_servers.get_mut(&port) else {
                // Stopped meanwhile: what was just set up goes again.
                if result.is_ok() {
                    let target = target.clone();
                    cx.background_executor().spawn(async move { tailscale::port_off(port, &target) }).detach();
                }
                return;
            };
            match result {
                Ok(()) => server.url = Some(format!("https://{dns}:{port}/")),
                Err(error) => {
                    server.served = false;
                    server.error = Some(match error {
                        tailscale::ServeError::PortTaken => "taken",
                        tailscale::ServeError::Funnel => "funnel",
                        tailscale::ServeError::NeedsEnabling(_) => "enable",
                        tailscale::ServeError::Failed(_) => "failed",
                    });
                }
            }
        });
    })
    .detach();
}

/// The overview's ports with the addresses of those shown on the tailnet; servers no terminal
/// the page may see runs any more are taken down.
fn fill_dev_servers(workspaces: &mut [snapshot::WorkspaceInfo], cx: &mut App) {
    let running: std::collections::HashSet<u16> = workspaces.iter().flat_map(|w| w.ports.iter().map(|p| p.port)).collect();
    let remote = cx.global_mut::<Remote>();
    let gone: Vec<u16> = remote.dev_servers.keys().copied().filter(|port| !running.contains(port)).collect();
    let mut entries = Vec::new();
    for port in gone {
        if let Some(server) = remote.dev_servers.remove(&port) {
            server.proxy.stop();
            if server.served {
                entries.push((port, server.proxy.serve_target()));
            }
        }
    }
    for info in workspaces.iter_mut().flat_map(|w| w.ports.iter_mut()) {
        if let Some(server) = remote.dev_servers.get(&info.port) {
            info.url = server.url.clone();
            info.error = server.error.map(str::to_string);
        }
    }
    if !entries.is_empty() {
        cx.background_executor()
            .spawn(async move {
                for (port, target) in entries {
                    tailscale::port_off(port, &target);
                }
            })
            .detach();
    }
}

fn tick(cx: &mut App) {
    watch_tailscale(cx);
    watch_health(cx);
    let Some(hub) = hub(cx) else { return };
    let windows = crate::workbenches(cx);
    let commands = hub.take_commands();
    if !commands.is_empty() {
        cx.global_mut::<Remote>().last_input = Some(std::time::Instant::now());
    }
    let watched_now = hub.watched();
    for command in commands {
        if let server::Command::OpenPort { port } = command {
            open_dev_server(port, cx);
            continue;
        }
        if let server::Command::Plugin { id, enabled } = &command {
            set_plugin_enabled(id, *enabled, &windows, cx);
            continue;
        }
        // Its last page left and came back before this round: it is shown again, at the size
        // that page sends.
        if let server::Command::Release { pane } = command {
            if watched_now.contains(&pane) {
                continue;
            }
        }
        // Each window keeps the list of orchestrations: the one holding its terminal goes first.
        let mut order = windows.clone();
        if let Some(id) = match &command {
            server::Command::Orchestration(asked) => asked.id(),
            _ => None,
        } {
            order.sort_by_key(|window| !window.update(cx, |wb, _, cx| wb.remote_holds_orchestration(id, cx)).unwrap_or(false));
        }
        for window in &order {
            let handled = window.update(cx, |wb, window, cx| wb.remote_apply(&command, window, cx)).unwrap_or(false);
            if handled {
                break;
            }
        }
    }
    // The screens being watched every round; the whole workspace list at most every TICK (fast
    // rounds are for echoing what was typed, not for re-reading every pane's state).
    let remote = cx.global_mut::<Remote>();
    let overview = remote.last_overview.is_none_or(|at| at.elapsed() >= TICK);
    if overview {
        remote.last_overview = Some(std::time::Instant::now());
    }
    let board_due = hub.board_asked() && remote.last_board.is_none_or(|at| at.elapsed() >= BOARD_EVERY);
    if board_due {
        remote.last_board = Some(std::time::Instant::now());
    }
    let bots_due = hub.bots_asked() && remote.last_bots.is_none_or(|at| at.elapsed() >= BOARD_EVERY);
    if bots_due {
        remote.last_bots = Some(std::time::Instant::now());
    }
    let mut bots: Option<String> = None;
    let watched = hub.watched();
    // A screen the server dropped (its last page left) is copied afresh for the next page.
    let held = hub.screens_held();
    let mut marks = std::mem::take(&mut cx.global_mut::<Remote>().screen_marks);
    marks.retain(|pane, _| held.contains(pane) && watched.contains(pane));
    let chats = if overview { hub.chats_asked() } else { Vec::new() };
    let mut board = board_due.then(board::Board::default);
    let (mut workspaces, mut sessions, mut automations) = (Vec::new(), Vec::new(), Vec::new());
    let mut open_windows = Vec::new();
    for window in &windows {
        let _ = window.update(cx, |wb, _, cx| {
            if overview {
                open_windows.push(wb.remote_window());
                let (w, s) = wb.remote_overview(cx);
                workspaces.extend(w);
                sessions.extend(s);
                automations.extend(wb.remote_automations(cx));
            }
            for pane in &chats {
                if let Some(live) = wb.remote_chat_live(*pane, cx) {
                    hub.publish_chat_live(*pane, live);
                }
            }
            if let Some(board) = &mut board {
                board.merge(wb.remote_board(cx));
            }
            // The window that runs the bots answers for them.
            if bots_due && bots.is_none() {
                bots = wb.remote_bots(cx);
            }
            for pane in &watched {
                if let Some((mark, screen)) = wb.remote_screen(*pane, marks.get(pane).copied(), cx) {
                    marks.insert(*pane, mark);
                    hub.publish_screen(*pane, screen);
                }
            }
        });
    }
    cx.global_mut::<Remote>().screen_marks = marks;
    if overview {
        fill_dev_servers(&mut workspaces, cx);
        hub.publish(workspaces, sessions, plugin_overview(&automations, cx));
        hub.publish_windows(open_windows);
    }
    if let Some(board) = board {
        hub.publish_board(board);
    }
    if let Some(bots) = bots {
        hub.publish_bots(bots);
    }
    // The dashboard's counters and log follow along, about once a second, while it is open.
    let remote = cx.global_mut::<Remote>();
    if remote.last_dashboard.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
        remote.last_dashboard = Some(std::time::Instant::now());
        for window in &windows {
            let _ = window.update(cx, |wb, _, cx| wb.refresh_remote_page(cx));
        }
    }
    for alert in hub.take_alerts() {
        let (title, body) = match alert {
            Alert::SignedIn { device } => (crate::i18n::t(cx, "remote.alert_signed_in").to_string(), device),
            Alert::Locked { minutes } => (
                crate::i18n::t(cx, "remote.alert_locked_title").to_string(),
                crate::i18n::tf(cx, "remote.alert_locked", &[("minutes", &minutes.to_string())]),
            ),
        };
        crate::notifications::show(0, &title, &body);
    }
}
