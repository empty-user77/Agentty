//! Remote mode's connection to the other Agentty, off the UI thread: which addresses it may sign in
//! to, the session kept between runs, reading an address from a QR code, and the live streams.

use agentty_bridge::remote_client::{self, Client, Closer, Error, Event};
use futures::channel::mpsc::UnboundedSender;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const KEYCHAIN_SERVICE: &str = "run.agentty.remote-client";

fn keychain_service() -> String {
    agentty_bridge::connectors::scoped_service(KEYCHAIN_SERVICE, std::env::var_os("AGENTTY_DATA_DIR").as_deref())
}

/// The sign-in kept for `base` (the session cookie, never the password).
pub fn load_session(base: &str) -> Option<String> {
    agentty_bridge::secret_store::load(&keychain_service(), base).ok().filter(|c| c.contains('='))
}

pub fn save_session(base: &str, cookie: &str) {
    let _ = agentty_bridge::secret_store::store(&keychain_service(), base, cookie);
}

pub fn forget_session(base: &str) {
    let _ = agentty_bridge::secret_store::delete(&keychain_service(), base);
}

/// A server this Mac may send the web password to.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub base: String,
    /// Its machine name.
    pub name: String,
}

/// Why an address is not one to connect to.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// Not an address.
    Invalid,
    /// Not a device of this Mac's own Tailscale account (or Tailscale isn't running here).
    NotMine,
    /// This Mac itself.
    ThisMac,
}

/// Whether `input` (typed, pasted, or read from a QR code) is an Agentty this Mac may sign in to:
/// https to a device of its own Tailscale account, only. A debug build also takes
/// `http://127.0.0.1:<port>` (the remote page's local test mode). Asks Tailscale: run it off the
/// UI thread.
pub fn check(input: &str) -> Result<Target, Refusal> {
    let base = remote_client::normalize_url(input).ok_or(Refusal::Invalid)?;
    let host = remote_client::host_of(&base).to_string();
    if cfg!(debug_assertions) && base.starts_with("http://127.0.0.1:") {
        return Ok(Target { base, name: "localhost".into() });
    }
    if !base.starts_with("https://") {
        return Err(Refusal::NotMine);
    }
    if crate::remote::tailscale::status().dns_name.is_some_and(|me| me.eq_ignore_ascii_case(&host)) {
        return Err(Refusal::ThisMac);
    }
    let peers = crate::remote::tailscale::own_peers();
    let peer = peers.iter().find(|peer| peer.dns_name.eq_ignore_ascii_case(&host)).ok_or(Refusal::NotMine)?;
    Ok(Target { base, name: peer.name.clone() })
}

/// An Agentty found on another device of this account.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub target: Target,
    pub os: String,
    /// It answered as an Agentty with remote access on.
    pub ready: bool,
}

/// The devices of this account that answer as an Agentty on the default port, asked all at once.
pub fn discover() -> Vec<Found> {
    let peers: Vec<_> = crate::remote::tailscale::own_peers().into_iter().filter(|peer| peer.online).take(32).collect();
    let handles: Vec<_> = peers
        .into_iter()
        .map(|peer| {
            std::thread::spawn(move || {
                let base = format!("https://{}:{}", peer.dns_name, remote_client::DEFAULT_PORT);
                let me = Client::new(&base, None).probe().ok()?;
                Some(Found { target: Target { base, name: peer.name }, os: peer.os, ready: me.ready })
            })
        })
        .collect();
    handles.into_iter().filter_map(|handle| handle.join().ok().flatten()).collect()
}

/// The text of the first QR code in a picture (PNG, JPEG, …).
pub fn read_qr(bytes: &[u8]) -> Option<String> {
    let image = image::load_from_memory(bytes).ok()?;
    // A phone photo is far larger than a code needs; smaller reads faster and as well.
    let image = if image.width().max(image.height()) > 1600 { image.thumbnail(1600, 1600) } else { image };
    let luma = image.to_luma8();
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(luma.width() as usize, luma.height() as usize, |x, y| {
        luma.get_pixel(x as u32, y as u32).0[0]
    });
    prepared.detect_grids().into_iter().find_map(|grid| grid.decode().ok().map(|(_, text)| text))
}

/// Everything typed and asked in a session, sent one after another on a thread of its own: sent
/// side by side, keys overtook each other and `echo` arrived as `hceo`. Text typed while a send is
/// on its way goes along with the next one.
#[derive(Clone)]
pub struct Inputs(std::sync::mpsc::Sender<remote_client::Input>);

impl Inputs {
    pub fn start(client: Arc<Client>) -> Inputs {
        let (tx, rx) = std::sync::mpsc::channel::<remote_client::Input>();
        std::thread::Builder::new()
            .name("remote-mode-input".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut batch = vec![first];
                    batch.extend(rx.try_iter());
                    for input in merge_text(batch) {
                        // A connection the server already closed fails at once: once more on a new one.
                        let mut result = client.input(&input);
                        if matches!(result, Err(remote_client::Error::Network(_))) {
                            result = client.input(&input);
                        }
                        // The server takes input only for a terminal a page watches: typed right
                        // after switching to a pane, it can come before that pane's stream is
                        // counted. Asked again for up to two seconds.
                        let mut tries = 0;
                        while matches!(&result, Err(remote_client::Error::Status(409, _))) && tries < 20 {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            result = client.input(&input);
                            tries += 1;
                        }
                        if let Err(error) = result {
                            eprintln!("remote mode: input not sent: {error}"); // audit: ok — the error, never what was typed
                        }
                    }
                }
            })
            .ok();
        Inputs(tx)
    }

    pub fn send(&self, input: remote_client::Input) {
        let _ = self.0.send(input);
    }
}

/// Text for the same pane, one piece after another, as one.
fn merge_text(batch: Vec<remote_client::Input>) -> Vec<remote_client::Input> {
    use remote_client::Input;
    let mut out: Vec<Input> = Vec::with_capacity(batch.len());
    for input in batch {
        if let (Some(Input::Text { pane: last, text: so_far }), Input::Text { pane, text }) = (out.last_mut(), &input) {
            if last == pane && so_far.chars().count() + text.chars().count() <= 4000 {
                so_far.push_str(text);
                continue;
            }
        }
        out.push(input);
    }
    out
}

/// What a stream thread tells the view.
pub enum Msg {
    Event {
        generation: u64,
        pane: Option<u64>,
        event: Event,
    },
    /// The stream is open (again): a terminal sends its size anew.
    Opened {
        generation: u64,
        pane: Option<u64>,
    },
    /// It broke and is being tried again.
    Offline {
        generation: u64,
        error: String,
    },
    SignedOut {
        generation: u64,
    },
}

/// A live stream of one pane (or of the overview alone), on a thread of its own, opened again
/// when it breaks until it is closed.
pub struct Stream {
    stop: Arc<AtomicBool>,
    closer: Arc<Mutex<Option<Closer>>>,
}

impl Stream {
    pub fn open(client: Arc<Client>, pane: Option<u64>, generation: u64, tx: UnboundedSender<Msg>) -> Stream {
        let stop = Arc::new(AtomicBool::new(false));
        let closer: Arc<Mutex<Option<Closer>>> = Arc::new(Mutex::new(None));
        let (thread_stop, thread_closer) = (stop.clone(), closer.clone());
        std::thread::Builder::new()
            .name("remote-mode-stream".into())
            .spawn(move || {
                let mut failures = 0u32;
                while !thread_stop.load(Ordering::SeqCst) {
                    let opened_tx = tx.clone();
                    let result = client.events(
                        pane,
                        |closer| {
                            *thread_closer.lock().unwrap_or_else(|e| e.into_inner()) = Some(closer);
                            // Closed while it was opening: close it now.
                            if thread_stop.load(Ordering::SeqCst) {
                                if let Some(closer) = thread_closer.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                                    closer.close();
                                }
                            }
                            let _ = opened_tx.unbounded_send(Msg::Opened { generation, pane });
                        },
                        |event| {
                            failures = 0;
                            !thread_stop.load(Ordering::SeqCst) && tx.unbounded_send(Msg::Event { generation, pane, event }).is_ok()
                        },
                    );
                    if thread_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    match result {
                        Err(Error::SignedOut) => {
                            let _ = tx.unbounded_send(Msg::SignedOut { generation });
                            break;
                        }
                        // The server ends a stream after a while: open the next one at once.
                        Ok(()) => continue,
                        Err(error) => {
                            failures += 1;
                            if tx.unbounded_send(Msg::Offline { generation, error: error.to_string() }).is_err() {
                                break;
                            }
                            // 1, 2, 4 … up to 15 seconds, looking at `stop` all along.
                            let wait = Duration::from_secs(1u64 << failures.min(4)).min(Duration::from_secs(15));
                            let until = std::time::Instant::now() + wait;
                            while std::time::Instant::now() < until && !thread_stop.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                    }
                }
            })
            .ok();
        Stream { stop, closer }
    }

    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(closer) = self.closer.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            closer.close();
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_a_row_goes_as_one_and_order_is_kept() {
        use remote_client::Input;
        let text = |pane, t: &str| Input::Text { pane, text: t.into() };
        let enter = Input::Key { pane: 1, key: "enter".into(), ctrl: false, alt: false, shift: false };
        let merged = merge_text(vec![text(1, "ec"), text(1, "ho"), enter.clone(), text(1, "x"), text(2, "y")]);
        assert_eq!(merged, vec![text(1, "echo"), enter, text(1, "x"), text(2, "y")]);
    }

    #[test]
    fn only_addresses_are_checked() {
        assert_eq!(check("not an address at all"), Err(Refusal::Invalid));
        assert_eq!(check("ftp://x"), Err(Refusal::Invalid));
        // Plain http goes nowhere but the local test mode of a debug build.
        assert_eq!(check("http://mac.tail1234.ts.net:8743"), Err(Refusal::NotMine));
    }

    #[test]
    fn a_qr_code_is_read_back() {
        let url = "https://studio.tail1234.ts.net:8743/";
        let code = qrcode::QrCode::new(url.as_bytes()).unwrap();
        let width = code.width();
        let colors = code.to_colors();
        // Drawn 8 pixels a module with a quiet zone, as a screenshot of the settings page would be.
        let scale = 8u32;
        let side = (width as u32 + 8) * scale;
        let mut image = image::GrayImage::from_pixel(side, side, image::Luma([255u8]));
        for y in 0..width {
            for x in 0..width {
                if colors[y * width + x] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            image.put_pixel((x as u32 + 4) * scale + dx, (y as u32 + 4) * scale + dy, image::Luma([0u8]));
                        }
                    }
                }
            }
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(image).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert_eq!(read_qr(&png).as_deref(), Some(url));
        assert_eq!(read_qr(b"not a picture"), None);
    }
}
