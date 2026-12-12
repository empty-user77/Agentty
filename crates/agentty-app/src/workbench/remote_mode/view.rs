//! Remote mode's window content: choosing and signing in to another Agentty, then its groups,
//! workspaces, tabs and panes as this app lays out its own, live.

use super::chat::RemoteChat;
use super::link::{self, Found, Inputs, Msg, Refusal, Stream, Target};
use super::terminal::{PastedFiles, RemoteTerminal};
use agentty_bridge::remote_client::{
    Client, Error, GitAnswer, GitBranch, GitState, Layout, Overview, Session as RemoteSession, Tab, Workspace,
};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use gpui::{
    div, prelude::*, px, AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, MouseButton, MouseMoveEvent, Pixels,
    Point, SharedString, Window,
};
use serde_json::json;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::i18n::{t, tf};
use crate::remote::tailscale;
use crate::settings::{settings, update_settings, RemoteModeList, RemoteServer};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::TypeScale;

/// Panes of a split tab shown at once at most. Each takes one of the live streams the server
/// gives a sign-in (the overview needs none of its own while a pane streams), and two are left
/// free for the moment one pane takes another's place. A server from before it said how many
/// gives four.
const MAX_SHOWN_PANES: usize = 6;

fn max_shown(overview: &Overview) -> usize {
    match overview.streams {
        0 => 3,
        streams => streams.saturating_sub(2).clamp(2, MAX_SHOWN_PANES),
    }
}

/// How a git action there ended, in words: what a pull brought, or what git refused it for.
fn git_said(action: &str, answer: &GitAnswer, cx: &App) -> (bool, String) {
    if !answer.ok {
        let text = if answer.diverged {
            t(cx, "git.pull_diverged").to_string()
        } else {
            answer.error.clone().filter(|text| !text.is_empty()).unwrap_or_else(|| "git".to_string())
        };
        return (false, text);
    }
    let text = match (action, answer.pulled) {
        ("pull", Some(pulled)) if pulled.added + pulled.modified + pulled.deleted > 0 => tf(
            cx,
            "branch.pulled_changes",
            &[
                ("commits", &pulled.commits.to_string()),
                ("files", &(pulled.added + pulled.modified + pulled.deleted).to_string()),
                ("added", &pulled.added.to_string()),
                ("modified", &pulled.modified.to_string()),
                ("deleted", &pulled.deleted.to_string()),
            ],
        ),
        ("pull", _) => t(cx, "branch.pulled").to_string(),
        ("push", _) => t(cx, "branch.pushed").to_string(),
        _ => String::new(),
    };
    (true, text)
}

/// The workspace list, dragged by its edge: never narrower than its names need, never so wide
/// that the terminals lose their room.
const MIN_SIDEBAR: f32 = 180.;
const MAX_SIDEBAR: f32 = 520.;
const MIN_TERMINALS: f32 = 420.;
/// The least of a split one of its parts keeps while a divider is dragged.
const MIN_SHARE: f32 = 0.1;
/// How often Tailscale is looked at again while the connect page waits for it.
const TAILSCALE_LOOK: Duration = Duration::from_secs(4);
/// A click on a menu's button right after the click that closed the menu is that same click.
const REOPEN_GUARD: Duration = Duration::from_millis(250);
const DEFAULT_BRANCHES: [&str; 2] = ["main", "master"];
/// Servers remembered on the connect page.
const MAX_SAVED: usize = 8;

/// How the connection is, for the status bar.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// Not connected: the connect page shows.
    None,
    Connecting(String),
    Live(String),
    Offline(String),
}

pub struct RemoteView {
    focus: FocusHandle,
    tx: UnboundedSender<Msg>,
    /// Bumped with every session: messages from an older one's threads are dropped.
    generation: u64,
    /// Remote mode is in front: streams run only then.
    shown: bool,
    /// ⌘W just closed the tab in front: the keys go to the one that comes next.
    closing: bool,
    /// The way back to local mode from the connect page, where this view shares its window with it.
    back: Option<Back>,
    session: Option<Session>,
    // The connect page.
    address: Entity<TextInput>,
    password: Entity<TextInput>,
    found: Option<Vec<Found>>,
    /// The server chosen, waiting for its web password.
    asking: Option<Target>,
    /// Checking an address or signing in.
    busy: bool,
    /// Bumped by every check, resume and sign-in: only the newest one's answer is taken.
    attempt: u64,
    error: Option<String>,
    /// Tailscale on this computer, as the last search found it: the connect page says what is
    /// missing when it can't be used.
    tailscale: Option<tailscale::Status>,
    /// Bumped by every search: an older one's answer, and its looking again, are dropped.
    searching: u64,
    /// How wide the workspace list is.
    sidebar_width: f32,
    /// An edge being dragged.
    drag: Option<Drag>,
    /// The workspace list's options menu.
    options_open: bool,
    /// The menu a click outside just closed, and when.
    dismissed: Option<(&'static str, Instant)>,
    /// Where each pane in view is on screen, for files dropped on one.
    pane_bounds: Rc<std::cell::RefCell<HashMap<u64, Bounds<Pixels>>>>,
}

/// What a drag on an edge changes.
enum Drag {
    Sidebar,
    /// The divider after part `index` of the split holding the panes `key`, laid out in `bounds`.
    Split {
        key: Vec<u64>,
        index: usize,
        down: bool,
        bounds: Rc<Cell<Bounds<Pixels>>>,
    },
}

/// Where what the new-terminal menu starts goes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum LaunchTo {
    #[default]
    Tab,
    Right,
    Down,
}

struct Session {
    target: Target,
    client: Arc<Client>,
    /// Everything typed or asked, sent in order.
    inputs: Inputs,
    overview: Overview,
    /// The first overview came in.
    received: bool,
    offline: Option<String>,
    workspace: Option<u64>,
    /// The tab chosen here per workspace; the server's own until one is.
    tabs: HashMap<u64, usize>,
    focused: Option<u64>,
    streams: HashMap<Option<u64>, Stream>,
    terminals: HashMap<u64, Entity<RemoteTerminal>>,
    chats: HashMap<u64, Entity<RemoteChat>>,
    /// Chat panes switched to their terminal.
    as_terminal: HashSet<u64>,
    /// Agent panes switched to their conversation.
    as_chat: HashSet<u64>,
    new_tab_menu: bool,
    launch_to: LaunchTo,
    /// A split was asked for in the tab that had these panes: the one that comes takes the keys.
    await_split: Option<HashSet<u64>>,
    /// The shares of a split's parts as dragged here, by the panes it holds. The other computer's
    /// own layout stays as it is.
    split_sizes: HashMap<Vec<u64>, Vec<f32>>,
    /// What a workspace action answered, when it failed.
    notice: Option<String>,
    /// The branch menu, open under a pane's branch.
    git: Option<GitMenu>,
    /// Files on their way to the other computer.
    uploading: usize,
    /// A workspace's note, open to write in.
    note: Option<NoteEdit>,
}

/// A workspace's note open to write in: sent when it closes, if it was changed.
struct NoteEdit {
    workspace: u64,
    input: Entity<TextInput>,
    at: gpui::Point<gpui::Pixels>,
    _subscription: gpui::Subscription,
}

/// Files sent at once from one drop or paste.
const MAX_UPLOADS: usize = 10;

/// Why a file was not sent.
enum UploadError {
    Unsupported,
    TooLarge,
    Failed,
}

/// Sends `path` to the other computer: an image for the agent in `pane` to read, anything else
/// the server takes into the folder of `workspace`. Gives its path there.
fn upload(client: &Client, pane: u64, workspace: u64, path: &std::path::Path) -> Result<String, UploadError> {
    use agentty_bridge::remote_client::{FILE_MAX, FILE_TYPES, IMAGE_MAX};
    let meta = std::fs::metadata(path).map_err(|_| UploadError::Failed)?;
    if !meta.is_file() {
        return Err(UploadError::Unsupported);
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let image = matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") && meta.len() <= IMAGE_MAX;
    if !image && !FILE_TYPES.contains(&extension.as_str()) {
        return Err(UploadError::Unsupported);
    }
    if meta.len() > FILE_MAX {
        return Err(UploadError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|_| UploadError::Failed)?;
    if image {
        match client.attach(pane, &bytes) {
            Ok(path) => return Ok(path),
            // Not the image its name says: it goes as a file.
            Err(Error::Status(415, _)) => {}
            Err(_) => return Err(UploadError::Failed),
        }
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    client.workspace_file(workspace, name, &bytes).map_err(|error| match error {
        Error::Status(415, _) => UploadError::Unsupported,
        Error::Status(413, _) => UploadError::TooLarge,
        _ => UploadError::Failed,
    })
}

/// A pane's branch menu: pull and push, and the repository's branches to switch to.
struct GitMenu {
    pane: u64,
    /// The repository as last read there; `None` until the first answer.
    state: Option<GitState>,
    /// What is being done there now: `pull`, `push`, `checkout` or `create`.
    busy: Option<&'static str>,
    /// How the last one ended.
    result: Option<(bool, String)>,
    filter: Entity<TextInput>,
    _watch: gpui::Subscription,
}

/// Branches of `state` matching what is typed, local ones first; and whether what is typed could
/// be a new branch (no local branch has the name).
fn branches_shown<'a>(state: &'a GitState, typed: &str) -> (Vec<&'a GitBranch>, bool) {
    let typed = typed.trim();
    let needle = typed.to_lowercase();
    let mut shown: Vec<&GitBranch> =
        state.branches.iter().filter(|b| needle.is_empty() || b.name.to_lowercase().contains(&needle)).collect();
    shown.sort_by_key(|b| b.remote);
    let new = !typed.is_empty() && !state.branches.iter().any(|b| !b.remote && b.name == typed);
    (shown, new)
}

/// What the connect page's close button does.
type Back = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

impl RemoteView {
    /// Gives the connect page its close button: `back` returns to local mode.
    pub fn set_back(&mut self, back: impl Fn(&mut Window, &mut App) + 'static) {
        self.back = Some(std::rc::Rc::new(back));
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = unbounded::<Msg>();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = rx.next().await {
                // Everything that came in meanwhile goes in one update.
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                if this.update_in(cx, |view, window, cx| view.take(batch, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // A picture pasted into the address field is read for its QR code.
        let address = cx.new(|cx| TextInput::new("", "machine.tailnet.ts.net", window, cx).take_pasted_files());
        let password = cx.new(|cx| TextInput::new("", "", window, cx).masked());
        cx.subscribe_in(&address, window, |this, _, event: &TextInputEvent, window, cx| match event {
            TextInputEvent::Confirmed => {
                let text = this.address.read(cx).text().to_string();
                this.connect_to(text, window, cx);
            }
            TextInputEvent::PastedFiles(files) => {
                if let Some(path) = files.iter().find(|p| is_picture(p)).cloned() {
                    this.take_picture(path, window, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.subscribe_in(&password, window, |this, _, event: &TextInputEvent, window, cx| {
            if let TextInputEvent::Confirmed = event {
                this.sign_in(window, cx);
            }
        })
        .detach();
        let mut view = RemoteView {
            focus: cx.focus_handle(),
            tx,
            generation: 0,
            shown: false,
            closing: false,
            back: None,
            session: None,
            address,
            password,
            found: None,
            asking: None,
            busy: false,
            attempt: 0,
            error: None,
            tailscale: None,
            searching: 0,
            sidebar_width: settings(cx).remote.mode_sidebar_width,
            drag: None,
            options_open: false,
            pane_bounds: Rc::default(),
            dismissed: None,
        };
        view.search(cx);
        // The server used last, when its sign-in is still good: straight back in.
        if let Some(last) = settings(cx).remote.servers.first().cloned() {
            view.resume(Target { base: last.url, name: last.name }, window, cx);
        }
        view
    }

    pub fn link(&self) -> Link {
        match &self.session {
            None if self.busy => Link::Connecting(self.asking.as_ref().map(|t| t.name.clone()).unwrap_or_default()),
            None => Link::None,
            Some(session) if session.offline.is_some() => Link::Offline(session.target.name.clone()),
            Some(session) if !session.received => Link::Connecting(session.target.name.clone()),
            Some(session) => Link::Live(session.target.name.clone()),
        }
    }

    /// The server's address, for the status bar's tooltip.
    pub fn host(&self) -> Option<String> {
        self.session.as_ref().map(|s| agentty_bridge::remote_client::host_of(&s.target.base).to_string())
    }

    /// The focused terminal there, for the status bar: its tool and status.
    pub fn focused_session(&self) -> Option<RemoteSession> {
        let session = self.session.as_ref()?;
        let pane = session.focused?;
        session.overview.sessions.iter().find(|s| s.pane == pane).cloned()
    }

    /// Remote mode came to the front, or went behind local mode: streams run only in front, so
    /// the server's terminals keep their own size while nobody here looks.
    pub fn set_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.sync_streams(cx);
        if shown {
            self.focus_front(window, cx);
            // The connect page was waiting for Tailscale when it went out of sight.
            if self.session.is_none() && self.tailscale.as_ref().is_some_and(|status| !usable(status)) {
                self.look(cx);
            }
        }
        self.drag = None;
        cx.notify();
    }

    fn focus_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.session {
            Some(session) => {
                if let Some(terminal) = session.focused.and_then(|pane| session.terminals.get(&pane)) {
                    let handle = terminal.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                } else if let Some(chat) = session.focused.and_then(|pane| session.chats.get(&pane)) {
                    let chat = chat.clone();
                    chat.update(cx, |chat, cx| chat.focus(window, cx));
                } else {
                    window.focus(&self.focus, cx);
                }
            }
            None if self.asking.is_some() => window.focus(&self.password.read(cx).focus_handle(cx), cx),
            None => window.focus(&self.address.read(cx).focus_handle(cx), cx),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Connecting
    // -----------------------------------------------------------------------------------------

    /// Looks at Tailscale here and, when it can be used, for Agenttys on the account's other
    /// devices. While Tailscale can't be used and the connect page shows, it looks again by
    /// itself, so nothing has to be pressed once Tailscale is put right.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.found = None;
        self.look(cx);
        cx.notify();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.searching += 1;
        let searching = self.searching;
        cx.spawn(async move |this, cx| {
            let (status, found) = cx
                .background_executor()
                .spawn(async {
                    let status = tailscale::status();
                    let found = if usable(&status) { link::discover() } else { Vec::new() };
                    (status, found)
                })
                .await;
            let waiting = this
                .update(cx, |view, cx| {
                    if view.searching != searching {
                        return false;
                    }
                    let waiting = !usable(&status);
                    view.tailscale = Some(status);
                    view.found = Some(found);
                    cx.notify();
                    waiting
                })
                .unwrap_or(false);
            if !waiting {
                return;
            }
            cx.background_executor().timer(TAILSCALE_LOOK).await;
            this.update(cx, |view, cx| {
                // Only while the page that says so is on screen; coming back to it looks anew.
                if view.searching == searching && view.session.is_none() && view.shown {
                    view.look(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// An address typed, chosen or read from a QR code: checked to be one of this account's devices
    /// before anything is sent there.
    fn connect_to(&mut self, input: String, window: &mut Window, cx: &mut Context<Self>) {
        if input.trim().is_empty() {
            return;
        }
        self.attempt += 1;
        let attempt = self.attempt;
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let checked = cx.background_executor().spawn(async move { link::check(&input) }).await;
            this.update_in(cx, |view, window, cx| {
                if view.attempt != attempt {
                    return;
                }
                view.busy = false;
                match checked {
                    Ok(target) => view.resume(target, window, cx),
                    Err(refusal) => {
                        view.error = Some(view.refusal(refusal, cx));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Back in with the sign-in kept for `target`, or asks for its web password.
    fn resume(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.attempt += 1;
        let attempt = self.attempt;
        self.busy = true;
        self.error = None;
        self.asking = Some(target.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let base = target.base.clone();
            let answer = cx
                .background_executor()
                .spawn(async move {
                    // A saved address is checked again before its sign-in is sent: the device may
                    // have left this account since.
                    link::check(&base)?;
                    let cookie = link::load_session(&base);
                    let had = cookie.is_some();
                    let client = Client::new(&base, cookie);
                    Ok((client.me(), had, client))
                })
                .await;
            this.update_in(cx, |view, window, cx| {
                if view.attempt != attempt {
                    return;
                }
                view.busy = false;
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(refusal) => {
                        view.asking = None;
                        view.error = Some(view.refusal(refusal, cx));
                        cx.notify();
                        return;
                    }
                };
                match answer {
                    (Ok(me), true, client) if me.signed_in => view.start(target, client, window, cx),
                    (Ok(me), _, _) if !me.ready => {
                        view.error = Some(t(cx, "remote_mode.no_password").to_string());
                        view.focus_front(window, cx);
                    }
                    (Ok(_), _, _) => {
                        view.password.update(cx, |input, cx| input.set_text("", cx));
                        view.focus_front(window, cx);
                    }
                    (Err(error), _, _) => {
                        view.asking = None;
                        view.error = Some(view.describe(&error, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refusal(&self, refusal: Refusal, cx: &App) -> String {
        match refusal {
            Refusal::Invalid => t(cx, "remote_mode.invalid"),
            Refusal::NotMine => t(cx, "remote_mode.not_mine"),
            Refusal::ThisMac => t(cx, "remote_mode.this_mac"),
        }
        .to_string()
    }

    fn describe(&self, error: &Error, cx: &App) -> String {
        match error {
            Error::Network(_) => t(cx, "remote_mode.unreachable").to_string(),
            Error::Refused(why) => tf(cx, "remote_mode.refused", &[("why", why)]),
            Error::Locked(secs) => tf(cx, "remote_mode.locked", &[("n", &secs.to_string())]),
            Error::WrongPassword => t(cx, "remote_mode.wrong_password").to_string(),
            Error::NoPassword => t(cx, "remote_mode.no_password").to_string(),
            Error::SignedOut => t(cx, "remote_mode.signed_out").to_string(),
            Error::Status(status, what) => format!("{status} {what}"),
        }
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.asking.clone().filter(|_| !self.busy) else { return };
        let password = self.password.read(cx).text().to_string();
        if password.is_empty() {
            return;
        }
        self.attempt += 1;
        let attempt = self.attempt;
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let base = target.base.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = Client::new(&base, None);
                    // The password goes only to a device of this account, checked right before.
                    if let Err(refusal) = link::check(&base) {
                        return (Err(Err(refusal)), client);
                    }
                    let result = client.login(&password).map_err(Ok::<_, Refusal>);
                    if result.is_ok() {
                        if let Some(cookie) = client.cookie() {
                            link::save_session(&base, &cookie);
                        }
                    }
                    (result, client)
                })
                .await;
            this.update_in(cx, |view, window, cx| {
                if view.attempt != attempt {
                    return;
                }
                view.busy = false;
                view.password.update(cx, |input, cx| input.set_text("", cx));
                match result {
                    (Ok(()), client) => view.start(target, client, window, cx),
                    (Err(Ok(error)), _) => {
                        view.error = Some(view.describe(&error, cx));
                        view.focus_front(window, cx);
                    }
                    (Err(Err(refusal)), _) => {
                        view.asking = None;
                        view.error = Some(view.refusal(refusal, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start(&mut self, target: Target, client: Client, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.asking = None;
        self.error = None;
        let saved = RemoteServer { url: target.base.clone(), name: target.name.clone() };
        update_settings(cx, |s| {
            s.remote.servers.retain(|server| server.url != saved.url);
            s.remote.servers.insert(0, saved);
            s.remote.servers.truncate(MAX_SAVED);
        });
        let client = Arc::new(client);
        self.session = Some(Session {
            target,
            inputs: Inputs::start(client.clone()),
            client,
            overview: Overview::default(),
            received: false,
            offline: None,
            workspace: None,
            tabs: HashMap::new(),
            focused: None,
            streams: HashMap::new(),
            terminals: HashMap::new(),
            chats: HashMap::new(),
            as_terminal: HashSet::new(),
            as_chat: HashSet::new(),
            new_tab_menu: false,
            launch_to: LaunchTo::default(),
            await_split: None,
            split_sizes: HashMap::new(),
            notice: None,
            git: None,
            uploading: 0,
            note: None,
        });
        self.sync_streams(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Leaves the server; with `forget`, also signs out there and drops the kept sign-in.
    pub fn disconnect(&mut self, forget: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session.take() else { return };
        self.generation += 1;
        drop(session.streams);
        if forget {
            let client = session.client.clone();
            let base = session.target.base.clone();
            cx.background_executor()
                .spawn(async move {
                    client.logout();
                    link::forget_session(&base);
                })
                .detach();
        }
        self.search(cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Live
    // -----------------------------------------------------------------------------------------

    fn take(&mut self, batch: Vec<Msg>, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let mut changed = false;
        let mut resync = false;
        let mut signed_out = false;
        let Some(session) = self.session.as_mut() else { return };
        for msg in batch {
            match msg {
                Msg::Event { generation: g, pane, event } if g == generation => {
                    if session.offline.take().is_some() {
                        changed = true;
                    }
                    match event.name.as_str() {
                        "sessions" => {
                            let Ok(overview) = serde_json::from_str::<Overview>(&event.data) else { continue };
                            if overview != session.overview || !session.received {
                                session.overview = overview;
                                session.received = true;
                                resync = true;
                                changed = true;
                            }
                        }
                        "screen" => {
                            let Some(pane) = pane else { continue };
                            if let Some(terminal) = session.terminals.get(&pane) {
                                terminal.update(cx, |terminal, cx| {
                                    if terminal.apply(&event.data) {
                                        cx.notify();
                                    }
                                });
                            }
                        }
                        _ => {}
                    }
                }
                Msg::Opened { generation: g, pane: Some(pane) } if g == generation => {
                    if let Some(terminal) = session.terminals.get(&pane) {
                        terminal.update(cx, |terminal, cx| terminal.send_size(true, cx));
                    }
                }
                Msg::Offline { generation: g, error } if g == generation => {
                    if session.offline.as_ref() != Some(&error) {
                        session.offline = Some(error);
                        changed = true;
                    }
                }
                Msg::SignedOut { generation: g } if g == generation => signed_out = true,
                _ => {}
            }
        }
        if signed_out {
            let target = session.target.clone();
            self.disconnect(true, cx);
            self.asking = Some(target);
            self.error = Some(t(cx, "remote_mode.signed_out").to_string());
            cx.notify();
            return;
        }
        if resync {
            let before = session.focused;
            // Whether the keys are this view's: on one of its terminals (one whose tab just went
            // is still the focused one, though no longer drawn), inside it, or nowhere at all.
            let keys_here = window.focused(cx).is_none()
                || self.focus.contains_focused(window, cx)
                || session.terminals.values().any(|terminal| terminal.read(cx).focus_handle(cx).is_focused(window))
                || std::mem::take(&mut self.closing);
            // The half a split asked for here just came: it is the one to type in.
            if let Some(asked) = session.await_split.as_ref() {
                let new = current_tab(session).and_then(|tab| tab.panes.iter().copied().find(|pane| !asked.contains(pane)));
                if let Some(new) = new {
                    session.focused = Some(new);
                    session.await_split = None;
                }
            }
            self.settle(cx);
            self.sync_streams(cx);
            // The pane in front changed under the keyboard (a tab opened here, a workspace woken,
            // the tab in front closed): the keys go to the one in front now. A field somewhere
            // else keeps them.
            let moved = self.session.as_ref().is_some_and(|session| session.focused != before);
            if moved && self.shown && keys_here {
                self.focus_front(window, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Keeps the choices pointing at what is there: a workspace, a tab, a focused pane.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        let workspaces = &session.overview.workspaces;
        if !session.workspace.is_some_and(|id| workspaces.iter().any(|w| w.id == id)) {
            session.workspace = workspaces.iter().find(|w| !w.sleeping).or(workspaces.first()).map(|w| w.id);
        }
        session.tabs.retain(|id, _| workspaces.iter().any(|w| w.id == *id));
        let live: HashSet<u64> = session.overview.sessions.iter().map(|s| s.pane).collect();
        session.as_terminal.retain(|pane| live.contains(pane));
        session.as_chat.retain(|pane| live.contains(pane));
        session.split_sizes.retain(|panes, _| panes.iter().all(|pane| live.contains(pane)));
        let shown = shown_panes(session);
        if !session.focused.is_some_and(|pane| shown.contains(&pane)) {
            let tab = current_tab(session);
            session.focused = tab.map(|t| t.active_pane).filter(|p| shown.contains(p)).or(shown.first().copied());
        }
        let _ = cx;
    }

    /// Opens a stream for each pane in view (or one for the overview alone), closes the rest, and
    /// keeps a terminal or chat only for what is in view.
    fn sync_streams(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let shown = self.shown;
        let tx = self.tx.clone();
        let Some(session) = self.session.as_mut() else { return };
        let panes = shown_panes(session);
        let chats: HashSet<u64> = panes.iter().copied().filter(|pane| shows_chat(session, *pane)).collect();
        let mut wanted: HashSet<Option<u64>> = panes.iter().copied().filter(|p| !chats.contains(p)).map(Some).collect();
        if wanted.is_empty() {
            wanted.insert(None);
        }
        if !shown {
            wanted.clear();
        }
        session.streams.retain(|key, _| wanted.contains(key));
        for key in wanted {
            if !session.streams.contains_key(&key) {
                session.streams.insert(key, Stream::open(session.client.clone(), key, generation, tx.clone()));
            }
        }
        let client = session.client.clone();
        session.terminals.retain(|pane, _| panes.contains(pane) && !chats.contains(pane) && shown);
        for pane in panes.iter().filter(|p| !chats.contains(p)) {
            if shown && !session.terminals.contains_key(pane) {
                let inputs = session.inputs.clone();
                let pane = *pane;
                let terminal = cx.new(|cx| RemoteTerminal::new(pane, inputs, cx));
                cx.subscribe(&terminal, move |this, _, files: &PastedFiles, cx| this.attach(pane, files.0.clone(), cx)).detach();
                session.terminals.insert(pane, terminal);
            }
        }
        session.chats.retain(|pane, _| chats.contains(pane) && shown);
        for pane in chats {
            if shown && !session.chats.contains_key(&pane) {
                let client = client.clone();
                let lead =
                    session.overview.workspaces.iter().flat_map(|w| &w.tabs).any(|t| t.chat.as_ref().is_some_and(|c| c.lead == pane));
                let inputs = session.inputs.clone();
                let chat = cx.new(|cx| RemoteChat::new(pane, lead, client, inputs, cx));
                cx.subscribe(&chat, move |this, _, files: &PastedFiles, cx| this.attach(pane, files.0.clone(), cx)).detach();
                session.chats.insert(pane, chat);
            }
        }
    }

    fn select_workspace(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        session.workspace = Some(id);
        session.focused = None;
        session.await_split = None;
        session.new_tab_menu = false;
        session.notice = None;
        self.settle(cx);
        self.sync_streams(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        let Some(id) = session.workspace else { return };
        session.tabs.insert(id, index);
        session.focused = None;
        session.await_split = None;
        self.settle(cx);
        self.sync_streams(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    fn focus_pane(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        if session.focused != Some(pane) {
            session.focused = Some(pane);
            // A pane of the tab that was not in view takes the place of another.
            self.sync_streams(cx);
            cx.notify();
        }
        self.focus_front(window, cx);
    }

    fn toggle_chat(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        if shows_chat(session, pane) {
            session.as_chat.remove(&pane);
            session.as_terminal.insert(pane);
        } else {
            session.as_terminal.remove(&pane);
            session.as_chat.insert(pane);
        }
        session.focused = Some(pane);
        self.sync_streams(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Opens the note of `workspace` at `at`, the caret after what is written.
    fn open_note(&mut self, workspace: u64, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_note(window, cx);
        let Some(session) = self.session.as_mut() else { return };
        let Some(text) = session.overview.workspaces.iter().find(|w| w.id == workspace).map(|w| w.note.clone().unwrap_or_default()) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::localized(text.clone(), "note.placeholder", window, cx).multiline(4).growing(16);
            input.select_from(text.len(), cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &TextInputEvent, window, cx| {
            if matches!(event, TextInputEvent::Cancelled) {
                this.close_note(window, cx);
            }
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        session.note = Some(NoteEdit { workspace, input, at, _subscription: subscription });
        cx.notify();
    }

    /// Closes the open note and sends what it says now, if that is not what it said.
    fn close_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.session.as_mut().and_then(|session| session.note.take()) else { return };
        let typed = edit.input.read(cx).text().to_string();
        let now = crate::workbench::kept_note(&typed);
        let changed = self.session.as_mut().is_some_and(|session| {
            // Shown at once; the next overview says the same.
            session.overview.workspaces.iter_mut().find(|w| w.id == edit.workspace).is_some_and(|w| {
                let changed = w.note != now;
                w.note = now.clone();
                changed
            })
        });
        if changed {
            self.workspace_action(json!({ "workspace": edit.workspace, "action": "note", "note": now.unwrap_or_default() }), cx);
        }
        self.focus_front(window, cx);
        cx.notify();
    }

    /// The note open to write in: whose it is, and the text.
    fn render_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.session.as_ref()?;
        let edit = session.note.as_ref()?;
        let name = session.overview.workspaces.iter().find(|w| w.id == edit.workspace)?.name.clone();
        let card = crate::ui::popover()
            .w(px(340.))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_note(window, cx)))
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_1p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(crate::ui::icon("sticky-note", 12., hex(Chrome::MUTED)))
                    .child(div().min_w_0().truncate().t_small().text_color(hex(Chrome::MUTED)).child(name)),
            )
            .child(div().px_1().pb_1().child(edit.input.clone()));
        Some(
            gpui::deferred(gpui::anchored().position(edit.at).snap_to_window_with_margin(px(8.)).child(card))
                .with_priority(3)
                .into_any_element(),
        )
    }

    /// `wake`, `new` (with `tool`), `split` (with `pane`, `tool`, `down`), `close` (with `pane`)
    /// or `note` (with what it says) for a workspace there.
    fn workspace_action(&mut self, body: serde_json::Value, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        session.new_tab_menu = false;
        let client = session.client.clone();
        let split = body["action"] == "split";
        let note = body["action"] == "note";
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.workspace(&body) }).await;
            this.update(cx, |view, cx| {
                let message = result.err().map(|error| match error {
                    // An Agentty from before splits could be asked for doesn't know the word.
                    Error::Status(400, _) if split => t(cx, "remote_mode.split_needs_update").to_string(),
                    Error::Status(409, _) if split => t(cx, "remote_mode.cant_split").to_string(),
                    // An Agentty from before notes doesn't know the word either.
                    Error::Status(400, _) if note => t(cx, "remote_mode.note_needs_update").to_string(),
                    error => view.describe(&error, cx),
                });
                if let Some(session) = view.session.as_mut() {
                    if message.is_some() {
                        session.await_split = None;
                    }
                    session.notice = message;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The pane a split or the split buttons act on: the focused one of a tab of terminals.
    fn split_target(&self) -> Option<(u64, u64)> {
        let session = self.session.as_ref()?;
        let workspace = current_workspace(session).filter(|workspace| !workspace.sleeping)?;
        let tab = current_tab(session).filter(|tab| tab.chat.is_none())?;
        let pane = session.focused.filter(|pane| tab.panes.contains(pane)).unwrap_or(tab.active_pane);
        tab.panes.contains(&pane).then_some((workspace.id, pane))
    }

    /// Splits the focused pane there, as the split buttons of that computer do, with `tool` in the
    /// new half.
    fn split(&mut self, tool: &'static str, down: bool, cx: &mut Context<Self>) {
        let Some((workspace, pane)) = self.split_target() else { return };
        if let Some(session) = self.session.as_mut() {
            session.await_split = current_tab(session).map(|tab| tab.panes.iter().copied().collect());
        }
        self.workspace_action(json!({ "workspace": workspace, "action": "split", "pane": pane, "tool": tool, "down": down }), cx);
    }

    /// What the new-terminal menu starts, where its target row says.
    fn launch(&mut self, tool: &'static str, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else { return };
        let Some(workspace) = session.workspace else { return };
        match session.launch_to {
            LaunchTo::Right if self.split_target().is_some() => self.split(tool, false, cx),
            LaunchTo::Down if self.split_target().is_some() => self.split(tool, true, cx),
            _ => self.workspace_action(json!({ "workspace": workspace, "action": "new", "tool": tool }), cx),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Files sent to the other computer
    // -----------------------------------------------------------------------------------------

    /// Files dropped on the window at `at`: sent to the pane under it, or the focused one.
    /// Whether there was a session to take them.
    pub fn drop_files(&mut self, at: Point<Pixels>, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.session.as_ref() else { return false };
        let shown = shown_panes(session);
        let under =
            self.pane_bounds.borrow().iter().find(|(pane, bounds)| shown.contains(pane) && bounds.contains(&at)).map(|(pane, _)| *pane);
        let Some(pane) = under.or(session.focused.filter(|pane| shown.contains(pane))).or(shown.first().copied()) else { return true };
        self.attach(pane, paths, cx);
        true
    }

    /// Sends `paths` to the other computer and writes where they were saved there into `pane`:
    /// typed into a terminal as a dropped file's path is, or put into a chat's message.
    fn attach(&mut self, pane: u64, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        let Some(workspace) = session.overview.sessions.iter().find(|s| s.pane == pane).map(|s| s.workspace_id) else { return };
        let paths: Vec<_> = paths.into_iter().take(MAX_UPLOADS).collect();
        if paths.is_empty() {
            return;
        }
        let client = session.client.clone();
        session.uploading += paths.len();
        session.notice = None;
        cx.spawn(async move |this, cx| {
            for path in paths {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let client = client.clone();
                let result = cx.background_executor().spawn(async move { upload(&client, pane, workspace, &path) }).await;
                if this.update(cx, |view, cx| view.attached(pane, &name, result, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn attached(&mut self, pane: u64, name: &str, result: Result<String, UploadError>, cx: &mut Context<Self>) {
        let failed = result.as_ref().err().map(|error| {
            let key = match error {
                UploadError::Unsupported => "remote_mode.upload_unsupported",
                UploadError::TooLarge => "remote_mode.upload_too_large",
                UploadError::Failed => "remote_mode.upload_failed",
            };
            tf(cx, key, &[("name", name)])
        });
        let Some(session) = self.session.as_mut() else { return };
        session.uploading = session.uploading.saturating_sub(1);
        match result {
            Ok(path) => {
                let text = format!("{} ", crate::launch::shell_quote(&path));
                match session.chats.get(&pane).filter(|_| shows_chat(session, pane)).cloned() {
                    Some(chat) => chat.update(cx, |chat, cx| chat.add_text(&text, cx)),
                    None => session.inputs.send(agentty_bridge::remote_client::Input::Text { pane, text }),
                }
            }
            Err(_) => session.notice = failed,
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // The branch menu
    // -----------------------------------------------------------------------------------------

    /// Opens the branch menu under `pane`'s branch, or closes it.
    fn toggle_git(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.just_dismissed("git") {
            return;
        }
        let Some(session) = self.session.as_mut() else { return };
        if session.git.take().is_some_and(|menu| menu.pane == pane) {
            self.focus_front(window, cx);
            return cx.notify();
        }
        let filter = cx.new(|cx| TextInput::localized("", "git.search_branches", window, cx));
        let watch = cx.subscribe_in(&filter, window, |this, input, event: &TextInputEvent, window, cx| match event {
            TextInputEvent::Changed => cx.notify(),
            // Enter: the one branch left, or a new one by the name typed.
            TextInputEvent::Confirmed => {
                let typed = input.read(cx).text().trim().to_string();
                let Some(state) = this.session.as_ref().and_then(|s| s.git.as_ref()).and_then(|menu| menu.state.clone()) else { return };
                let (shown, new) = branches_shown(&state, &typed);
                match shown.as_slice() {
                    [only] => this.git_action("checkout", Some((only.name.clone(), only.remote)), window, cx),
                    _ if new => this.git_action("create", Some((typed, false)), window, cx),
                    _ => {}
                }
            }
            TextInputEvent::Cancelled => this.close_git(window, cx),
            _ => {}
        });
        window.focus(&filter.read(cx).focus_handle(cx), cx);
        session.git = Some(GitMenu { pane, state: None, busy: None, result: None, filter, _watch: watch });
        self.load_git(cx);
        cx.notify();
    }

    fn close_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.as_mut().is_some_and(|session| session.git.take().is_some()) {
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    /// Reads the open menu's repository there.
    fn load_git(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else { return };
        let Some(pane) = session.git.as_ref().map(|menu| menu.pane) else { return };
        let client = session.client.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.git(pane) }).await;
            this.update(cx, |view, cx| {
                let failed = result.as_ref().err().map(|error| view.describe(error, cx));
                let Some(menu) = view.session.as_mut().and_then(|s| s.git.as_mut()).filter(|menu| menu.pane == pane) else { return };
                match result {
                    Ok(state) => menu.state = Some(state),
                    Err(_) => menu.result = failed.map(|text| (false, text)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// `pull`, `push`, `checkout` or `create` (the last two with a branch) in the open menu's
    /// repository. One at a time.
    fn git_action(&mut self, action: &'static str, branch: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        let client = session.client.clone();
        let Some(menu) = session.git.as_mut().filter(|menu| menu.busy.is_none()) else { return };
        // The branch it is on already: nothing to switch.
        if action == "checkout"
            && branch.as_ref().is_some_and(|(name, remote)| !remote && menu.state.as_ref().and_then(|s| s.branch.as_ref()) == Some(name))
        {
            return self.close_git(window, cx);
        }
        menu.busy = Some(action);
        menu.result = None;
        let pane = menu.pane;
        let mut body = json!({ "pane": pane, "action": action });
        if let Some((name, remote)) = branch {
            body["name"] = json!(name);
            if remote {
                body["remote"] = json!(true);
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.git_action(&body) }).await;
            this.update_in(cx, |view, window, cx| {
                let said = match &result {
                    Ok(answer) => git_said(action, answer, cx),
                    Err(error) => (false, view.describe(error, cx)),
                };
                let Some(menu) = view.session.as_mut().and_then(|s| s.git.as_mut()).filter(|menu| menu.pane == pane) else {
                    // The menu was closed meanwhile: a refusal is still said.
                    if !said.0 {
                        if let Some(session) = view.session.as_mut() {
                            session.notice = Some(said.1);
                        }
                    }
                    return cx.notify();
                };
                menu.busy = None;
                if let Ok(GitAnswer { state: Some(state), .. }) = result {
                    menu.state = Some(state);
                }
                // Switched: the menu did its work. Anything else stays to be read.
                if said.0 && matches!(action, "checkout" | "create") {
                    return view.close_git(window, cx);
                }
                menu.result = Some(said);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Whether `menu`'s button was clicked by the very click that just closed the menu.
    fn just_dismissed(&mut self, menu: &'static str) -> bool {
        self.dismissed.take().is_some_and(|(which, at)| which == menu && at.elapsed() < REOPEN_GUARD)
    }

    // -----------------------------------------------------------------------------------------
    // Dragging edges
    // -----------------------------------------------------------------------------------------

    fn dragged(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Let go outside the window: the drag is over.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end_drag(cx);
        }
        let position: Point<Pixels> = event.position;
        match self.drag.as_ref() {
            None => {}
            Some(Drag::Sidebar) => {
                let width = sidebar_width(f32::from(position.x), f32::from(window.viewport_size().width));
                if width != self.sidebar_width {
                    self.sidebar_width = width;
                    cx.notify();
                }
            }
            Some(Drag::Split { key, index, down, bounds }) => {
                let bounds = bounds.get();
                let (from, extent, at) = if *down {
                    (bounds.origin.y, bounds.size.height, position.y)
                } else {
                    (bounds.origin.x, bounds.size.width, position.x)
                };
                if extent <= px(0.) {
                    return;
                }
                let at = f32::from(at - from) / f32::from(extent);
                let (key, index) = (key.clone(), *index);
                let Some(session) = self.session.as_mut() else { return };
                let Some(sizes) = session.split_sizes.get(&key).cloned() else { return };
                let sizes = dragged_sizes(&sizes, index, at);
                session.split_sizes.insert(key, sizes);
                cx.notify();
            }
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(Drag::Sidebar) = self.drag.take() {
            let width = self.sidebar_width;
            update_settings(cx, |s| s.remote.mode_sidebar_width = width);
        }
        cx.notify();
    }

    fn toggle_group(&mut self, group: String, cx: &mut Context<Self>) {
        update_settings(cx, |s| {
            let collapsed = &mut s.remote.mode_list.collapsed;
            match collapsed.iter().position(|name| *name == group) {
                Some(index) => {
                    collapsed.remove(index);
                }
                None => {
                    collapsed.insert(0, group);
                    collapsed.truncate(RemoteModeList::MAX_COLLAPSED);
                }
            }
        });
        cx.notify();
    }

    /// Closes the tab of `pane` in workspace `workspace` there.
    fn close_tab(&mut self, workspace: u64, pane: u64, cx: &mut Context<Self>) {
        self.workspace_action(json!({ "workspace": workspace, "action": "close", "pane": pane }), cx);
    }

    /// ⌘W: the tab in front closes, as in local mode.
    pub fn close_front_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.session.as_ref() else { return false };
        let (Some(workspace), Some(tab)) = (session.workspace, current_tab(session)) else { return false };
        let pane = session.focused.filter(|p| tab.panes.contains(p)).unwrap_or(tab.active_pane);
        // The shortcut is handled above this view, and the keys are left there: they come back to
        // the tab that takes this one's place.
        self.closing = true;
        self.close_tab(workspace, pane, cx);
        true
    }

    /// A picture pasted or dropped on the connect page: the address in its QR code.
    pub fn take_picture(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_some() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let text =
                cx.background_executor().spawn(async move { std::fs::read(&path).ok().and_then(|bytes| link::read_qr(&bytes)) }).await;
            this.update_in(cx, |view, window, cx| match text {
                Some(text) => {
                    view.address.update(cx, |input, cx| input.set_text(text.clone(), cx));
                    view.connect_to(text, window, cx);
                }
                None => {
                    view.error = Some(t(cx, "remote_mode.qr_unread").to_string());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn debug(&mut self, what: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            "mode-connect" => {
                self.address.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                self.connect_to(value.to_string(), window, cx);
            }
            "mode-qr" => self.take_picture(std::path::PathBuf::from(value), window, cx),
            "mode-password" => {
                self.password.update(cx, |input, cx| input.set_text(value.to_string(), cx));
                self.sign_in(window, cx);
            }
            _ => {}
        }
    }

    fn paste_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let paths = crate::platform::drops::pasted_paths(cx);
        let Some(path) = paths.into_iter().find(|p| is_picture(p)) else { return false };
        self.take_picture(path, window, cx);
        true
    }
}

/// An address as the connect page shows it: the host, with its port only when it isn't the usual.
fn shown_address(base: &str) -> String {
    let authority = base.split_once("://").map_or(base, |(_, rest)| rest);
    authority.strip_suffix(&format!(":{}", agentty_bridge::remote_client::DEFAULT_PORT)).unwrap_or(authority).to_string()
}

pub fn is_picture(path: &std::path::Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tiff" | "tif" | "webp")
}

/// Tailscale connected, with nothing in the way: other devices of the account can be reached.
fn usable(status: &tailscale::Status) -> bool {
    status.installed && status.running && status.trouble.is_none()
}

/// The workspace list's width for an edge dragged to `x` in a window `viewport` wide.
fn sidebar_width(x: f32, viewport: f32) -> f32 {
    x.min(MAX_SIDEBAR).min(viewport - MIN_TERMINALS).max(MIN_SIDEBAR).round()
}

/// The shares of a split's parts once the divider after part `index` is dragged to `at` (0 to 1
/// along the whole split): the two parts beside it trade room, the others keep theirs.
fn dragged_sizes(sizes: &[f32], index: usize, at: f32) -> Vec<f32> {
    let mut out = sizes.to_vec();
    if index + 1 >= sizes.len() {
        return out;
    }
    let total: f32 = sizes.iter().sum();
    let before: f32 = sizes[..index].iter().sum();
    let pair = sizes[index] + sizes[index + 1];
    let least = (MIN_SHARE * total).min(pair / 2.);
    let first = (at * total - before).clamp(least, pair - least);
    out[index] = first;
    out[index + 1] = pair - first;
    out
}

fn layout_panes(layout: &Layout, out: &mut Vec<u64>) {
    match layout {
        Layout::Pane(pane) => out.push(*pane),
        Layout::Split { children, .. } => children.iter().for_each(|child| layout_panes(child, out)),
    }
}

/// A part of the workspace list: a group with its heading, or the workspaces outside any group.
struct Part<'a> {
    group: Option<&'a str>,
    color: Option<&'a str>,
    members: Vec<&'a Workspace>,
}

/// The workspaces as the list shows them: by group in the order the groups come, filtered and
/// ordered as `options` say. The workspace in front is never filtered out: the list always shows
/// where you are.
fn listed<'a>(workspaces: &'a [Workspace], options: &RemoteModeList, selected: Option<u64>) -> Vec<Part<'a>> {
    let mut parts: Vec<Part<'a>> = Vec::new();
    for workspace in workspaces {
        let hidden = options.hide_sleeping && workspace.sleeping
            || options.hide_default_branch && workspace.branch.as_deref().is_some_and(|branch| DEFAULT_BRANCHES.contains(&branch));
        if hidden && selected != Some(workspace.id) {
            continue;
        }
        let group = workspace.group.as_deref();
        match parts.iter_mut().find(|part| part.group == group) {
            Some(part) => part.members.push(workspace),
            None => parts.push(Part { group, color: workspace.group_color.as_deref(), members: vec![workspace] }),
        }
    }
    for part in &mut parts {
        if options.by_name {
            part.members.sort_by_cached_key(|workspace| workspace.name.to_lowercase());
        }
        if options.awake_first {
            // Stable: each half keeps the order it had.
            part.members.sort_by_key(|workspace| workspace.sleeping);
        }
    }
    parts
}

fn current_workspace(session: &Session) -> Option<&Workspace> {
    session.workspace.and_then(|id| session.overview.workspaces.iter().find(|w| w.id == id))
}

fn current_tab_index(session: &Session) -> Option<usize> {
    let workspace = current_workspace(session)?;
    let index = session.tabs.get(&workspace.id).copied().unwrap_or(workspace.active_tab);
    (index < workspace.tabs.len()).then_some(index).or((!workspace.tabs.is_empty()).then_some(0))
}

fn current_tab(session: &Session) -> Option<&Tab> {
    let workspace = current_workspace(session)?;
    workspace.tabs.get(current_tab_index(session)?)
}

/// The panes in view: the tab's first ones, and always the one it has focused.
fn shown_panes(session: &Session) -> Vec<u64> {
    let Some(workspace) = current_workspace(session) else { return Vec::new() };
    if workspace.sleeping {
        return Vec::new();
    }
    let Some(tab) = current_tab(session) else { return Vec::new() };
    if let Some(chat) = tab.chat.as_ref() {
        return vec![chat.lead];
    }
    let mut panes: Vec<u64> = tab.panes.iter().copied().take(max_shown(&session.overview)).collect();
    let keep = session.focused.filter(|p| tab.panes.contains(p)).unwrap_or(tab.active_pane);
    if tab.panes.contains(&keep) && !panes.contains(&keep) {
        panes.pop();
        panes.push(keep);
    }
    panes
}

fn shows_chat(session: &Session, pane: u64) -> bool {
    if session.as_terminal.contains(&pane) {
        return false;
    }
    if session.as_chat.contains(&pane) {
        return true;
    }
    let lead = current_tab(session).and_then(|t| t.chat.as_ref()).is_some_and(|c| c.lead == pane);
    lead || session.overview.sessions.iter().any(|s| s.pane == pane && s.chat_view && s.chat_capable)
}

fn color_of(text: Option<&str>) -> Option<u32> {
    let text = text?.trim_start_matches('#');
    (text.len() == 6).then(|| u32::from_str_radix(text, 16).ok()).flatten()
}

impl Focusable for RemoteView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

impl Render for RemoteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.session.is_some() { self.render_session(window, cx) } else { self.render_connect(cx) };
        div()
            .id("remote-mode")
            .key_context("RemoteMode")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(hex(Chrome::EDITOR))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if this.session.is_none() && k.modifiers.platform && k.key == "v" && this.paste_picture(window, cx) {
                    cx.stop_propagation();
                }
                let plain_cmd = k.modifiers.platform && !k.modifiers.shift && !k.modifiers.alt && !k.modifiers.control;
                if plain_cmd && k.key == "w" && this.close_front_tab(cx) {
                    cx.stop_propagation();
                }
            }))
            .child(body)
    }
}

impl RemoteView {
    fn render_connect(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let heading = |text: &str| div().t_small().text_color(hex(Chrome::MUTED)).child(text.to_string());
        let server_row = |id: SharedString, name: String, detail: String, enabled: bool, base: String, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(hex(Chrome::BORDER))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(hex(Chrome::HOVER))))
                .when(!enabled, |d| d.opacity(0.55))
                .child(crate::ui::icon("monitor", 16., hex(Chrome::FOREGROUND)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(hex(Chrome::BRIGHT)).child(name))
                        .child(div().t_small().text_color(hex(Chrome::MUTED)).truncate().child(detail)),
                )
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.connect_to(base.clone(), window, cx)))
                })
        };
        let saved = settings(cx).remote.servers.clone();
        let mut found_rows: Vec<AnyElement> = Vec::new();
        match &self.found {
            None => found_rows.push(crate::ui::loading_row(t(cx, "remote_mode.searching")).into_any_element()),
            Some(found) if found.is_empty() => {
                found_rows.push(div().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.none_found")).into_any_element())
            }
            Some(found) => {
                for (index, server) in found.clone().into_iter().enumerate() {
                    let detail = if server.ready { shown_address(&server.target.base) } else { t(cx, "remote_mode.not_ready").to_string() };
                    found_rows.push(
                        server_row(
                            format!("remote-found-{index}").into(),
                            server.target.name.clone(),
                            detail,
                            server.ready,
                            server.target.base.clone(),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        let saved_rows: Vec<AnyElement> = saved
            .iter()
            .enumerate()
            .filter(|(_, s)| !self.found.as_ref().is_some_and(|found| found.iter().any(|f| f.target.base == s.url)))
            .map(|(index, server)| {
                let host = shown_address(&server.url);
                server_row(format!("remote-saved-{index}").into(), server.name.clone(), host, true, server.url.clone(), cx)
                    .into_any_element()
            })
            .collect();
        let asking = self.asking.clone().filter(|_| !self.busy);
        // Tailscale is what reaches the other computer: when it can't be used here, the page says
        // what is missing and how to put it right, instead of a search that finds nothing.
        let waiting = self.tailscale.clone().filter(|status| !usable(status));
        let tailscale_ready = waiting.is_none();
        let tailscale_card = waiting.map(|status| self.render_tailscale_card(&status, cx));
        div()
            .id("remote-connect")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().iter().find(|p| is_picture(p)) {
                    this.take_picture(path.clone(), window, cx);
                }
            }))
            .child(
                div()
                    .w(px(460.))
                    .max_w_full()
                    .px_4()
                    .py_10()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(crate::ui::icon("remote-desktop", 20., hex(Chrome::BRIGHT)))
                            .child(div().flex_1().min_w_0().t_title().text_color(hex(Chrome::BRIGHT)).child(t(cx, "remote_mode.title")))
                            // Nothing is connected yet: closing the page is going back to local mode.
                            .when(self.back.is_some(), |d| {
                                d.child(crate::ui::icon_only_sized(
                                    "remote-connect-close",
                                    "x",
                                    24.,
                                    15.,
                                    cx.listener(|this, _, window, cx| {
                                        // After this update: going back updates this view too.
                                        if let Some(back) = this.back.clone() {
                                            window.defer(cx, move |window, cx| back(window, cx));
                                        }
                                    }),
                                ))
                            }),
                    )
                    .when_some(asking, |d, target| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .p_3()
                                .rounded_md()
                                .bg(hex(Chrome::PANEL))
                                .child(div().text_color(hex(Chrome::BRIGHT)).child(tf(
                                    cx,
                                    "remote_mode.password_for",
                                    &[("name", &target.name)],
                                )))
                                .child(div().t_small().text_color(hex(Chrome::MUTED)).child(shown_address(&target.base)))
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(hex(Chrome::BORDER))
                                        .child(self.password.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(crate::ui::action_button(
                                            "remote-sign-in",
                                            t(cx, "remote_mode.sign_in"),
                                            cx.listener(|this, _, window, cx| this.sign_in(window, cx)),
                                        ))
                                        .child(crate::ui::icon_button(
                                            "remote-cancel",
                                            t(cx, "remote_mode.cancel"),
                                            cx.listener(|this, _, window, cx| {
                                                this.asking = None;
                                                this.error = None;
                                                this.attempt += 1;
                                                this.busy = false;
                                                this.focus_front(window, cx);
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                    })
                    .when_some(self.error.clone(), |d, error| {
                        d.child(
                            div()
                                .flex()
                                .gap_2()
                                .items_start()
                                .t_small()
                                .text_color(hex(Chrome::WARNING))
                                .child(crate::ui::icon("triangle-alert", 14., hex(Chrome::WARNING)))
                                .child(div().flex_1().child(error)),
                        )
                    })
                    .when(self.busy, |d| d.child(crate::ui::loading_row(t(cx, "remote_mode.connecting"))))
                    .children(tailscale_card)
                    .when(tailscale_ready, |d| {
                        d.child(div().flex().items_center().justify_between().child(heading(t(cx, "remote_mode.found"))).child(
                            crate::ui::icon_only_sized(
                                "remote-search",
                                "refresh-cw",
                                22.,
                                13.,
                                cx.listener(|this, _, _, cx| this.search(cx)),
                            ),
                        ))
                        .child(div().flex().flex_col().gap_2().children(found_rows))
                    })
                    .when(!saved_rows.is_empty(), |d| {
                        d.child(heading(t(cx, "remote_mode.recent"))).child(div().flex().flex_col().gap_2().children(saved_rows))
                    })
                    .child(heading(t(cx, "remote_mode.address")))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(hex(Chrome::BORDER))
                                    .child(self.address.clone()),
                            )
                            .child(crate::ui::action_button(
                                "remote-connect-go",
                                t(cx, "remote_mode.connect"),
                                cx.listener(|this, _, window, cx| {
                                    let text = this.address.read(cx).text().to_string();
                                    this.connect_to(text, window, cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id("remote-qr")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .py_4()
                            .rounded_md()
                            .border_1()
                            .border_dashed()
                            .border_color(hex(Chrome::BORDER))
                            .t_small()
                            .text_color(hex(Chrome::MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(hex(Chrome::HOVER)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.paste_picture(window, cx) {
                                    this.choose_picture(window, cx);
                                }
                            }))
                            .child(crate::ui::icon("image", 14., hex(Chrome::MUTED)))
                            .child(t(cx, "remote_mode.qr")),
                    ),
            )
            .into_any_element()
    }

    /// A file dialog for the QR code's picture.
    fn choose_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |view, window, cx| view.take_picture(path, window, cx)).ok();
        })
        .detach();
    }

    /// What Tailscale needs before another Agentty can be reached: what is wrong, how to put it
    /// right, and the button that does it.
    fn render_tailscale_card(&mut self, status: &tailscale::Status, cx: &mut Context<Self>) -> AnyElement {
        use super::super::remote_trouble::{guidance, Fix, MAC_USERS, TAILSCALE_DOWNLOAD, TAILSCALE_MACHINES};
        let (what, how, fix) = guidance(status, std::env::consts::OS);
        let fix = match fix {
            Fix::Download => Some(crate::ui::action_button("remote-mode-ts-fix", t(cx, "remote.install_tailscale"), |_, _, cx| {
                cx.open_url(TAILSCALE_DOWNLOAD)
            })),
            Fix::OpenApp => {
                Some(crate::ui::action_button("remote-mode-ts-fix", t(cx, "remote.ts.open_app"), |_, _, _| tailscale::open_app()))
            }
            Fix::Open(url) => {
                let label = if url == TAILSCALE_MACHINES { "remote.ts.open_machines" } else { "remote.ts.sign_in" };
                Some(crate::ui::action_button("remote-mode-ts-fix", t(cx, label), move |_, _, cx| cx.open_url(&url)))
            }
            Fix::Settings(page) => {
                let label = if page == MAC_USERS { "remote.ts.open_users" } else { "remote.ts.open_extensions" };
                Some(crate::ui::action_button("remote-mode-ts-fix", t(cx, label), move |_, _, cx| cx.open_url(page)))
            }
            Fix::Copy(command) => Some(crate::ui::action_button("remote-mode-ts-fix", t(cx, "remote.ts.copy_command"), move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(command.to_string()))
            })),
            Fix::None => None,
        };
        let guide = crate::guide_url(settings(cx).language.code(), "remote-access");
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(hex(Chrome::PANEL))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().pt_0p5().child(crate::ui::icon("triangle-alert", 14., hex(Chrome::WARNING))))
                    .child(div().flex_1().min_w_0().text_color(hex(Chrome::BRIGHT)).child(t(cx, what).to_string())),
            )
            .child(div().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.needs_tailscale").to_string()))
            .child(div().t_small().text_color(hex(Chrome::FOREGROUND)).child(t(cx, how).to_string()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(fix)
                    .child(crate::ui::icon_button(
                        "remote-mode-ts-recheck",
                        t(cx, "remote.setup.recheck"),
                        cx.listener(|this, _, _, cx| this.look(cx)),
                    ))
                    .child(crate::ui::icon_button("remote-mode-ts-guide", t(cx, "remote.ts.guide"), move |_, _, cx| cx.open_url(&guide))),
            )
            .into_any_element()
    }

    fn render_session(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dragging = self.drag.is_some();
        let sidebar_drag = matches!(self.drag, Some(Drag::Sidebar));
        div()
            .id("remote-session")
            .size_full()
            .flex()
            // An edge is being dragged: wherever the pointer goes in the window, it follows.
            .when(dragging, |d| {
                d.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| this.dragged(event, window, cx)))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            })
            .child(self.render_sidebar(window, cx))
            .child(
                div()
                    .id("remote-sidebar-resize")
                    .group("remote-sidebar-resize")
                    .w(px(5.))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .justify_center()
                    .bg(hex(Chrome::SIDE_BAR))
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .child(
                        div()
                            .w(px(1.))
                            .h_full()
                            .bg(hex(Chrome::BORDER))
                            .group_hover("remote-sidebar-resize", |s| s.w(px(5.)).bg(hex(Chrome::ACCENT)))
                            .when(sidebar_drag, |d| d.w(px(5.)).bg(hex(Chrome::ACCENT))),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag = Some(Drag::Sidebar);
                            cx.notify();
                        }),
                    ),
            )
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(self.render_tabs(cx)).child(self.render_panes(window, cx)))
            .children(self.render_note(cx))
            .into_any_element()
    }

    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return div().into_any_element() };
        let options = settings(cx).remote.mode_list.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (part_index, part) in listed(&session.overview.workspaces, &options, session.workspace).into_iter().enumerate() {
            let mut folded = false;
            if let Some(group) = part.group {
                folded = options.collapsed.iter().any(|name| name == group);
                let color = color_of(part.color).unwrap_or(Chrome::MUTED);
                let name = group.to_string();
                rows.push(
                    div()
                        .id(("remote-group", part_index))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .mx_1p5()
                        .mt_2()
                        .px_1p5()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .t_caption()
                        .text_color(hex(Chrome::MUTED))
                        .hover(|s| s.bg(hex(Chrome::HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(name.clone(), cx)))
                        .child(crate::ui::icon(if folded { "chevron-right" } else { "chevron-down" }, 11., hex(Chrome::MUTED)))
                        .child(div().flex_shrink_0().size(px(7.)).rounded_full().bg(hex(color)))
                        .child(div().flex_1().min_w_0().truncate().child(group.to_uppercase()))
                        .child(part.members.len().to_string())
                        .into_any_element(),
                );
            }
            if folded {
                continue;
            }
            for workspace in part.members {
                let sessions: Vec<&RemoteSession> = session.overview.sessions.iter().filter(|s| s.workspace_id == workspace.id).collect();
                let waiting = sessions.iter().filter(|s| s.needs_user).count();
                let working = sessions.iter().any(|s| s.working);
                let selected = session.workspace == Some(workspace.id);
                let id = workspace.id;
                let color = color_of(workspace.color.as_deref());
                let note = workspace.note.as_deref().and_then(crate::workbench::first_note_line).map(str::to_string);
                rows.push(
                    div()
                        .id(("remote-ws", id))
                        .mx_1p5()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(hex(Chrome::SELECTED)))
                        .when(!selected, |d| d.hover(|s| s.bg(hex(Chrome::HOVER))))
                        .when(workspace.sleeping, |d| d.opacity(0.6))
                        .on_click(cx.listener(move |this, _, window, cx| this.select_workspace(id, window, cx)))
                        // A right click on a card is where its note is written.
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_note(id, gpui::point(event.position.x, event.position.y + px(8.)), window, cx);
                            }),
                        )
                        .child(div().flex_shrink_0().w(px(3.)).h(px(26.)).rounded_full().bg(color.map_or(hex_alpha(0, 0.), hex)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(hex(if selected { Chrome::BRIGHT } else { Chrome::FOREGROUND }))
                                        .child(workspace.name.clone()),
                                )
                                .child(
                                    div()
                                        .t_caption()
                                        .truncate()
                                        .text_color(hex(Chrome::MUTED))
                                        .child(workspace.branch.clone().unwrap_or_else(|| workspace.folder.clone())),
                                )
                                .children(note.map(|line| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .min_w_0()
                                        .t_caption()
                                        .text_color(hex(Chrome::MUTED))
                                        .child(crate::ui::icon("sticky-note", 10., hex(Chrome::MUTED)))
                                        .child(div().min_w_0().truncate().child(line))
                                })),
                        )
                        .when(workspace.sleeping, |d| d.child(crate::ui::icon("moon", 12., hex(Chrome::MUTED))))
                        .when(working && waiting == 0, |d| d.child(div().size(px(7.)).rounded_full().bg(hex(Chrome::ORANGE))))
                        .when(waiting > 0, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .min_w(px(16.))
                                    .h(px(16.))
                                    .px_1()
                                    .rounded_full()
                                    .bg(hex(Chrome::ERROR))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .t_caption()
                                    .text_color(hex(Chrome::ON_ACCENT))
                                    .child(waiting.to_string()),
                            )
                        })
                        .into_any_element(),
                );
            }
        }
        if session.received && rows.is_empty() {
            rows.push(
                div().px_3().py_2().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.no_workspaces")).into_any_element(),
            );
        }
        let (dot, state) = match self.link() {
            Link::Live(_) => (Chrome::SUCCESS, None),
            Link::Offline(_) => (Chrome::WARNING, Some(t(cx, "remote_mode.offline"))),
            _ => (Chrome::MUTED, Some(t(cx, "remote_mode.connecting"))),
        };
        let name = session.target.name.clone();
        let options_open = self.options_open;
        // A window made narrower since the edge was dragged still leaves the terminals their room.
        let width = sidebar_width(self.sidebar_width, f32::from(window.viewport_size().width));
        div()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(hex(Chrome::SIDE_BAR))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .pr_1p5()
                    .py_2()
                    .border_b_1()
                    .border_color(hex(Chrome::BORDER))
                    .child(div().mr_1().flex_shrink_0().size(px(8.)).rounded_full().bg(hex(dot)))
                    .child(
                        div().flex_1().min_w_0().child(div().truncate().text_color(hex(Chrome::BRIGHT)).child(name)).child(
                            div()
                                .t_caption()
                                .truncate()
                                .text_color(hex(Chrome::MUTED))
                                .child(state.map(str::to_string).unwrap_or_else(|| self.host().unwrap_or_default())),
                        ),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                crate::ui::icon_only_sized(
                                    "remote-list-options",
                                    "settings",
                                    24.,
                                    13.,
                                    cx.listener(|this, _, _, cx| {
                                        if this.just_dismissed("options") {
                                            return;
                                        }
                                        this.options_open = !this.options_open;
                                        cx.notify();
                                    }),
                                )
                                .when(options_open, |d| d.bg(hex(Chrome::SELECTED)))
                                .tooltip(crate::ui::Tooltip::text(t(cx, "workspace_options.title"), None)),
                            )
                            .when(options_open, |d| {
                                d.child(div().absolute().top(px(26.)).left_0().child(crate::ui::snapped(
                                    self.render_list_options(&options, cx),
                                    gpui::Anchor::TopLeft,
                                    3,
                                )))
                            }),
                    )
                    .child(
                        crate::ui::icon_only_sized(
                            "remote-disconnect",
                            "unlink",
                            24.,
                            13.,
                            cx.listener(|this, _, _, cx| this.disconnect(false, cx)),
                        )
                        .tooltip(crate::ui::Tooltip::text(t(cx, "remote_mode.disconnect"), None)),
                    ),
            )
            .child(div().id("remote-ws-list").flex_1().min_h_0().overflow_y_scroll().py_1().children(rows))
            .into_any_element()
    }

    /// The workspace list's options: its order and what it leaves out, as the local list's menu
    /// has them. Kept here, for this list alone.
    fn render_list_options(&self, options: &RemoteModeList, cx: &mut Context<Self>) -> impl IntoElement {
        use super::super::settings_page::switch;
        let section = |text: &str| div().px_1().pt_2().pb_1().t_small().text_color(hex(Chrome::MUTED)).child(text.to_string());
        let row = |glyph: &'static str, label: &str, control: gpui::Stateful<gpui::Div>| {
            div()
                .px_1()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .t_body()
                .text_color(hex(Chrome::FOREGROUND))
                .child(crate::ui::icon(glyph, crate::ui::IconSize::INLINE, hex(Chrome::MUTED)))
                .child(div().flex_1().min_w_0().child(label.to_string()))
                .child(control)
        };
        let flip = |id: &'static str, on: bool, change: fn(&mut RemoteModeList), cx: &mut Context<Self>| {
            switch(
                id,
                on,
                cx.listener(move |_, _: &ClickEvent, _, cx| {
                    update_settings(cx, |s| change(&mut s.remote.mode_list));
                    cx.notify();
                }),
            )
        };
        let by_name = options.by_name;
        let choice = |id: &'static str, label: &'static str, value: bool, cx: &mut Context<Self>| {
            let on = by_name == value;
            div()
                .id(id)
                .flex_1()
                .py_1()
                .rounded_sm()
                .flex()
                .justify_center()
                .t_small()
                .cursor_pointer()
                .text_color(hex(if on { Chrome::BRIGHT } else { Chrome::MUTED }))
                .when(on, |d| d.bg(hex(Chrome::SELECTED)))
                .when(!on, |d| d.hover(crate::ui::hover_fill))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    update_settings(cx, |s| s.remote.mode_list.by_name = value);
                    cx.notify();
                }))
                .child(t(cx, label))
        };
        crate::ui::popover()
            .id("remote-list-options-menu")
            .w(px(300.))
            .p_2()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if std::mem::take(&mut this.options_open) {
                    this.dismissed = Some(("options", Instant::now()));
                }
                cx.notify();
            }))
            .child(section(t(cx, "workspace_options.sort_by")))
            .child(
                div()
                    .flex()
                    .p_0p5()
                    .gap_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(hex(Chrome::OVERLAY_BORDER))
                    .child(choice("remote-sort-manual", "workspace_options.sort_manual", false, cx))
                    .child(choice("remote-sort-name", "workspace_options.sort_name", true, cx)),
            )
            .child(row(
                "sun",
                t(cx, "workspace_options.awake_first"),
                flip("remote-awake-first", options.awake_first, |o| o.awake_first = !o.awake_first, cx),
            ))
            .child(div().mt_2().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER)))
            .child(section(t(cx, "workspace_options.filters")))
            .child(row(
                "moon",
                t(cx, "workspace_options.hide_sleeping"),
                flip("remote-hide-sleeping", options.hide_sleeping, |o| o.hide_sleeping = !o.hide_sleeping, cx),
            ))
            .child(row(
                "git-branch",
                t(cx, "workspace_options.hide_default_branch"),
                flip("remote-hide-default", options.hide_default_branch, |o| o.hide_default_branch = !o.hide_default_branch, cx),
            ))
    }

    fn render_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return div().into_any_element() };
        let Some(workspace) = current_workspace(session) else { return div().into_any_element() };
        let active = current_tab_index(session);
        let workspace_id = workspace.id;
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (index, tab) in workspace.tabs.iter().enumerate() {
            let sessions: Vec<&RemoteSession> = session.overview.sessions.iter().filter(|s| tab.panes.contains(&s.pane)).collect();
            let dot = if sessions.iter().any(|s| s.needs_user) {
                Some(Chrome::ERROR)
            } else if sessions.iter().any(|s| s.working) {
                Some(Chrome::ORANGE)
            } else {
                None
            };
            let selected = active == Some(index);
            let tool = sessions.iter().find(|s| s.pane == tab.active_pane).map(|s| s.tool.clone()).unwrap_or_else(|| "shell".into());
            let close_pane = tab.active_pane;
            tabs.push(
                div()
                    .id(("remote-tab", index))
                    .group("remote-tab")
                    .flex_shrink_0()
                    .max_w(px(220.))
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(hex(Chrome::BORDER))
                    .bg(hex(if selected { Chrome::EDITOR } else { Chrome::TAB_INACTIVE }))
                    .text_color(hex(if selected { Chrome::BRIGHT } else { Chrome::MUTED }))
                    .on_click(cx.listener(move |this, _, window, cx| this.select_tab(index, window, cx)))
                    .child(if tab.chat.is_some() {
                        crate::ui::icon("message-square", 12., hex(Chrome::MUTED)).into_any_element()
                    } else {
                        crate::brand::avatar_colored(&tool, 12.).into_any_element()
                    })
                    .child(div().truncate().t_small().child(tab.title.clone()))
                    .when(tab.panes.len() > 1, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .t_caption()
                                .text_color(hex(Chrome::MUTED))
                                .child(crate::ui::icon("columns-2", 11., hex(Chrome::MUTED)))
                                .child(tab.panes.len().to_string()),
                        )
                    })
                    .when_some(dot, |d, dot| d.child(div().size(px(6.)).rounded_full().bg(hex(dot))))
                    // Closed there as on that computer: it can be reopened from its closed tabs.
                    .child(div().flex_shrink_0().when(!selected, |d| d.invisible().group_hover("remote-tab", |s| s.visible())).child(
                        crate::ui::icon_only_sized(
                            ("remote-tab-close", index),
                            "x",
                            16.,
                            11.,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(workspace_id, close_pane, cx);
                            }),
                        ),
                    ))
                    .into_any_element(),
            );
        }
        let menu_open = session.new_tab_menu;
        let sleeping = workspace.sleeping;
        let can_split = self.split_target().is_some();
        // A target that can't be had here (no tab to split) falls back to a new tab.
        let launch_to = if can_split { session.launch_to } else { LaunchTo::Tab };
        let entry = |id: &'static str, label: String, tool: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(crate::ui::hover_fill)
                .child(crate::brand::avatar_brand(tool, 18.))
                .child(div().flex_1().min_w_0().truncate().t_body().child(label))
                .on_click(cx.listener(move |this, _, _, cx| this.launch(tool, cx)))
        };
        let target = |id: &'static str, glyph: &'static str, label: &'static str, value: LaunchTo, cx: &mut Context<Self>| {
            let on = launch_to == value;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .rounded_md()
                .cursor_pointer()
                .t_small()
                .text_color(hex(if on { Chrome::BRIGHT } else { Chrome::MUTED }))
                .when(on, |d| d.bg(hex(Chrome::SELECTED)))
                .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                .child(crate::ui::icon(glyph, 12., hex(if on { Chrome::BRIGHT } else { Chrome::MUTED })))
                .child(div().min_w_0().truncate().child(t(cx, label)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(session) = this.session.as_mut() {
                        session.launch_to = value;
                    }
                    cx.notify();
                }))
        };
        div()
            .h(px(34.))
            .flex_shrink_0()
            .flex()
            .bg(hex(Chrome::TAB_INACTIVE))
            .border_b_1()
            .border_color(hex(Chrome::BORDER))
            .child(div().id("remote-tab-strip").flex_1().min_w_0().h_full().flex().overflow_x_scroll().children(tabs))
            .when(!sleeping, |d| {
                d.child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .px_1()
                        .child(
                            crate::ui::icon_only_sized(
                                "remote-new-tab",
                                "plus",
                                26.,
                                14.,
                                cx.listener(|this, _, _, cx| {
                                    if this.just_dismissed("launcher") {
                                        return;
                                    }
                                    if let Some(session) = this.session.as_mut() {
                                        session.new_tab_menu = !session.new_tab_menu;
                                    }
                                    cx.notify();
                                }),
                            )
                            .when(menu_open, |d| d.bg(hex(Chrome::SELECTED)))
                            .tooltip(crate::ui::Tooltip::text(t(cx, "launcher.target_tab"), None)),
                        )
                        // The split buttons, as beside the local tabs: a shell beside or below the
                        // focused pane, in one click.
                        .when(can_split, |d| {
                            d.child(
                                crate::ui::icon_only_sized(
                                    "remote-split-right",
                                    "columns-2",
                                    26.,
                                    14.,
                                    cx.listener(|this, _, _, cx| this.split("shell", false, cx)),
                                )
                                .tooltip(crate::ui::Tooltip::text(t(cx, "split.right"), None)),
                            )
                            .child(
                                crate::ui::icon_only_sized(
                                    "remote-split-down",
                                    "rows-2",
                                    26.,
                                    14.,
                                    cx.listener(|this, _, _, cx| this.split("shell", true, cx)),
                                )
                                .tooltip(crate::ui::Tooltip::text(t(cx, "split.down"), None)),
                            )
                        })
                        .when(menu_open, |d| {
                            d.child(
                                div().absolute().top(px(32.)).right_0().child(crate::ui::snapped(
                                    crate::ui::popover()
                                        .id("remote-launcher")
                                        .w(px(280.))
                                        .occlude()
                                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                            if let Some(session) = this.session.as_mut() {
                                                if std::mem::take(&mut session.new_tab_menu) {
                                                    this.dismissed = Some(("launcher", Instant::now()));
                                                }
                                            }
                                            cx.notify();
                                        }))
                                        // Where what is picked below opens. A split starts where its pane is.
                                        .child(
                                            div()
                                                .mx_2()
                                                .mb_1()
                                                .p_0p5()
                                                .flex()
                                                .gap_0p5()
                                                .rounded_md()
                                                .bg(hex(Chrome::PANEL))
                                                .child(target("remote-launch-tab", "plus", "launcher.target_tab", LaunchTo::Tab, cx))
                                                .when(can_split, |d| {
                                                    d.child(target(
                                                        "remote-launch-right",
                                                        "columns-2",
                                                        "launcher.target_right",
                                                        LaunchTo::Right,
                                                        cx,
                                                    ))
                                                    .child(target(
                                                        "remote-launch-down",
                                                        "rows-2",
                                                        "launcher.target_down",
                                                        LaunchTo::Down,
                                                        cx,
                                                    ))
                                                }),
                                        )
                                        .child(entry("remote-new-shell", t(cx, "welcome.terminal").to_string(), "shell", cx))
                                        .child(entry("remote-new-claude", "Claude Code".into(), "claude", cx))
                                        .child(entry("remote-new-codex", "Codex".into(), "codex", cx)),
                                    gpui::Anchor::TopRight,
                                    2,
                                )),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    /// The open branch menu: the branch with pull and push, then the repository's branches.
    fn render_git_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::ui::IconSize;
        let menu = self.session.as_ref()?.git.as_ref()?;
        let state = menu.state.as_ref();
        let busy = menu.busy;
        let (ahead, behind) = state.map(|s| (s.ahead, s.behind)).unwrap_or((0, 0));
        let has_upstream = state.is_some_and(|s| s.upstream);
        let on_branch = state.and_then(|s| s.branch.clone());
        let button = |id: &'static str, glyph: &'static str, label: String, running: bool, enabled: bool| {
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .py_1()
                .rounded_md()
                .t_small()
                .bg(hex(0x2d2d30))
                .when(crate::theme::is_light(), crate::ui::outlined)
                .text_color(hex(if enabled { Chrome::BRIGHT } else { Chrome::MUTED }))
                .when(enabled, |d| d.cursor_pointer().hover(crate::ui::hover_fill))
                .child(if running {
                    crate::ui::spinner(IconSize::INLINE, hex(Chrome::BRIGHT)).into_any_element()
                } else {
                    crate::ui::icon(glyph, IconSize::INLINE, hex(if enabled { Chrome::BRIGHT } else { Chrome::MUTED })).into_any_element()
                })
                .child(label)
        };
        let pull_label = if behind > 0 { format!("{} ↓{behind}", t(cx, "branch.pull")) } else { t(cx, "branch.pull").to_string() };
        let push_label = if ahead > 0 { format!("{} ↑{ahead}", t(cx, "branch.push")) } else { t(cx, "branch.push").to_string() };
        // Pushing needs something to push, or a branch that is not on the remote yet.
        let can_push = on_branch.is_some() && (ahead > 0 || !has_upstream) && busy.is_none();
        let can_pull = has_upstream && busy.is_none();
        let typed = menu.filter.read(cx).text().to_string();
        let (shown, new) = state.map(|s| branches_shown(s, &typed)).unwrap_or_default();
        let section = |key: &'static str| div().px_2().pt_1p5().pb_0p5().t_caption().text_color(hex(Chrome::MUTED)).child(t(cx, key));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut was_remote = None;
        for (at, branch) in shown.iter().enumerate() {
            if was_remote != Some(branch.remote) {
                rows.push(section(if branch.remote { "git.remote_branches" } else { "git.local_branches" }).into_any_element());
                was_remote = Some(branch.remote);
            }
            let (name, remote, current) = (branch.name.clone(), branch.remote, branch.current);
            let switching = busy == Some("checkout");
            rows.push(
                div()
                    .id(("remote-branch", at))
                    .h(px(26.))
                    .px_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .t_body()
                    .text_color(hex(if current { Chrome::BRIGHT } else { Chrome::FOREGROUND }))
                    .when(!switching, |d| d.cursor_pointer().hover(crate::ui::hover_fill))
                    .child(
                        div()
                            .w(px(14.))
                            .flex_shrink_0()
                            .children(current.then(|| crate::ui::icon("check", IconSize::INLINE, hex(Chrome::ACCENT)))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.git_action("checkout", Some((name.clone(), remote)), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let focus = menu.filter.clone();
        let copy_name = on_branch.clone().unwrap_or_default();
        let popover =
            crate::ui::popover()
                .id("remote-git-menu")
                .w(px(320.))
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    if this.session.as_ref().is_some_and(|s| s.git.is_some()) {
                        this.dismissed = Some(("git", Instant::now()));
                        this.close_git(window, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(crate::ui::icon("git-branch", IconSize::INLINE, hex(Chrome::MUTED)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .t_small()
                                        .font_family(crate::settings::BUNDLED_FONT)
                                        .text_color(hex(Chrome::BRIGHT))
                                        .child(on_branch.clone().unwrap_or_else(|| "HEAD".to_string())),
                                )
                                .child(
                                    crate::ui::icon_only("remote-branch-copy", "copy", move |_: &ClickEvent, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_name.clone()));
                                    })
                                    .tooltip(crate::ui::Tooltip::text(t(cx, "branch.copy"), None)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    button("remote-branch-pull", "arrow-down", pull_label, busy == Some("pull"), can_pull)
                                        .when(can_pull, |d| {
                                            d.on_click(
                                                cx.listener(|this, _: &ClickEvent, window, cx| this.git_action("pull", None, window, cx)),
                                            )
                                        })
                                        .tooltip(crate::ui::Tooltip::text(t(cx, "branch.pull_hint"), None)),
                                )
                                .child(
                                    button("remote-branch-push", "arrow-up", push_label, busy == Some("push"), can_push)
                                        .when(can_push, |d| {
                                            d.on_click(
                                                cx.listener(|this, _: &ClickEvent, window, cx| this.git_action("push", None, window, cx)),
                                            )
                                        })
                                        .tooltip(crate::ui::Tooltip::text(
                                            if has_upstream { t(cx, "branch.push_hint") } else { t(cx, "branch.publish_hint") },
                                            None,
                                        )),
                                ),
                        )
                        .children(menu.result.clone().filter(|(_, text)| !text.is_empty()).map(|(ok, text)| {
                            div().t_caption().text_color(hex(if ok { Chrome::SUCCESS } else { Chrome::ERROR })).child(text)
                        }))
                        .child(div().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER))),
                )
                .child(
                    div().px_1().pb_1().child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(hex(Chrome::BORDER))
                            .bg(hex(0x1a1a1a))
                            .t_body()
                            .text_color(hex(Chrome::BRIGHT))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus.focus_handle(cx), cx))
                            .child(crate::ui::icon("search", IconSize::INLINE, hex(Chrome::MUTED)))
                            .child(menu.filter.clone()),
                    ),
                )
                .child(match state {
                    None if menu.result.is_none() => crate::ui::loading_row(t(cx, "git.loading_branches")).into_any_element(),
                    None => div().into_any_element(),
                    Some(_) if rows.is_empty() && !new => {
                        div().px_2().py_2().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "git.no_match")).into_any_element()
                    }
                    Some(_) => div().id("remote-branch-list").max_h(px(280.)).overflow_y_scroll().children(rows).into_any_element(),
                })
                .when(new, |d| {
                    let name = typed.trim().to_string();
                    d.child(
                        div()
                            .id("remote-branch-new")
                            .h(px(26.))
                            .px_2()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .t_body()
                            .text_color(hex(Chrome::FOREGROUND))
                            .when(busy.is_none(), |d| d.cursor_pointer().hover(crate::ui::hover_fill))
                            .child(if busy == Some("create") {
                                crate::ui::spinner(IconSize::INLINE, hex(Chrome::BRIGHT)).into_any_element()
                            } else {
                                crate::ui::icon("plus", IconSize::INLINE, hex(Chrome::MUTED)).into_any_element()
                            })
                            .child(div().flex_shrink_0().child(t(cx, "git.new_branch")))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(crate::settings::BUNDLED_FONT)
                                    .text_color(hex(Chrome::BRIGHT))
                                    .child(name.clone()),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.git_action("create", Some((name.clone(), false)), window, cx);
                            })),
                    )
                });
        Some(crate::ui::fade_in("remote-git-menu-fade", popover).into_any_element())
    }

    fn render_panes(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return div().into_any_element() };
        let notice = session.notice.clone();
        let uploading = session.uploading > 0;
        self.pane_bounds.borrow_mut().clear();
        let center = |content: AnyElement| {
            div().flex_1().min_h_0().flex().flex_col().items_center().justify_center().gap_3().child(content).into_any_element()
        };
        if !session.received {
            return center(crate::ui::loading_row(t(cx, "remote_mode.connecting")).into_any_element());
        }
        let Some(workspace) = current_workspace(session) else {
            return center(div().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.no_workspaces")).into_any_element());
        };
        if workspace.sleeping {
            let id = workspace.id;
            return center(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(crate::ui::icon("moon", 28., hex(Chrome::MUTED)))
                    .child(div().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.sleeping")))
                    .child(crate::ui::action_button(
                        "remote-wake",
                        t(cx, "remote_mode.wake"),
                        cx.listener(move |this, _, _, cx| {
                            this.workspace_action(json!({ "workspace": id, "action": "wake" }), cx);
                        }),
                    ))
                    .into_any_element(),
            );
        }
        let tab = current_tab(session).cloned();
        let panes = shown_panes(session);
        let hidden: Vec<(u64, String)> = tab
            .as_ref()
            .map(|t| t.panes.iter().copied().filter(|p| !panes.contains(p)).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|pane| (pane, session.overview.sessions.iter().find(|s| s.pane == pane).map(|s| s.title.clone()).unwrap_or_default()))
            .collect();
        let mut cells: HashMap<u64, AnyElement> = HashMap::new();
        for pane in panes.iter().copied() {
            let info = session.overview.sessions.iter().find(|s| s.pane == pane).cloned();
            let focused = session.focused == Some(pane);
            let chat = shows_chat(session, pane);
            let can_chat =
                tab.as_ref().and_then(|t| t.chat.as_ref()).is_some_and(|c| c.lead == pane) || info.as_ref().is_some_and(|s| s.chat_capable);
            let content: AnyElement = if chat {
                session.chats.get(&pane).map(|c| c.clone().into_any_element()).unwrap_or_else(|| div().into_any_element())
            } else {
                session.terminals.get(&pane).map(|t| t.clone().into_any_element()).unwrap_or_else(|| div().into_any_element())
            };
            let title = info.as_ref().map(|s| s.title.clone()).unwrap_or_default();
            let tool = info.as_ref().map(|s| s.tool.clone()).unwrap_or_else(|| "shell".into());
            let status = info.as_ref().map(|s| (s.status.clone(), color_of(Some(&s.color)).unwrap_or(Chrome::MUTED)));
            let asks = info.as_ref().and_then(|s| s.asks.clone()).filter(|_| info.as_ref().is_some_and(|s| s.needs_user));
            let branch = info.as_ref().and_then(|s| s.branch.clone().map(|name| (name, s.dirty, s.ahead)));
            let git_open = session.git.as_ref().is_some_and(|menu| menu.pane == pane);
            let git_menu = git_open.then(|| self.render_git_menu(cx)).flatten();
            cells.insert(
                pane,
                div()
                    .id(("remote-pane", pane))
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child({
                        let bounds = self.pane_bounds.clone();
                        gpui::canvas(
                            move |at, _, _| {
                                bounds.borrow_mut().insert(pane, at);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.focus_pane(pane, window, cx)))
                    .child(
                        div()
                            .h(px(26.))
                            .flex_shrink_0()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .t_small()
                            .bg(hex(if focused && panes.len() > 1 { Chrome::PANEL } else { Chrome::TAB_INACTIVE }))
                            .border_b_1()
                            .border_color(hex(if focused && panes.len() > 1 { Chrome::ACCENT } else { Chrome::BORDER }))
                            .child(crate::brand::avatar_colored(&tool, 12.))
                            .child(div().flex_1().min_w_0().truncate().text_color(hex(Chrome::FOREGROUND)).child(title))
                            .when_some(branch, |d, (name, dirty, ahead)| {
                                // As this app's own bar says it: changes to commit first, then commits to push.
                                let tint = if dirty {
                                    Chrome::WARNING
                                } else if ahead.is_some_and(|n| n > 0) {
                                    Chrome::BLUE
                                } else {
                                    Chrome::MUTED
                                };
                                d.child(
                                    div()
                                        .relative()
                                        .flex_shrink_1()
                                        .min_w(px(40.))
                                        .child(
                                            div()
                                                .id(("remote-pane-branch", pane))
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .px_1()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .text_color(hex(tint))
                                                .hover(|s| s.bg(hex(Chrome::HOVER)).text_color(hex(Chrome::BRIGHT)))
                                                .when(git_open, |d| d.bg(hex(Chrome::HOVER)))
                                                .child(crate::ui::icon("git-branch", crate::ui::IconSize::INLINE, hex(tint)))
                                                .child(div().min_w_0().max_w(px(220.)).truncate().child(name.clone()))
                                                .when(dirty, |d| d.child(div().flex_shrink_0().text_color(hex(Chrome::WARNING)).child("*")))
                                                .when_some(ahead.filter(|n| *n > 0), |d, n| {
                                                    d.child(div().flex_shrink_0().text_color(hex(Chrome::BLUE)).child(format!("↑{n}")))
                                                })
                                                .child(crate::ui::icon("chevron-down", 12., hex(Chrome::MUTED)))
                                                .when(!git_open, |d| d.tooltip(crate::ui::Tooltip::text(name, None)))
                                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_git(pane, window, cx);
                                                })),
                                        )
                                        .children(git_menu.map(|menu| {
                                            div().absolute().top(px(22.)).right_0().child(crate::ui::snapped(
                                                menu,
                                                gpui::Anchor::TopRight,
                                                3,
                                            ))
                                        })),
                                )
                            })
                            .when_some(status, |d, (status, color)| d.child(div().flex_shrink_0().text_color(hex(color)).child(status)))
                            .when(can_chat, |d| {
                                let label = if chat { t(cx, "remote_mode.terminal") } else { t(cx, "remote_mode.chat") };
                                d.child(crate::ui::icon_button(
                                    ("remote-pane-view", pane),
                                    label,
                                    cx.listener(move |this, _, window, cx| this.toggle_chat(pane, window, cx)),
                                ))
                            }),
                    )
                    .when_some(asks.filter(|_| !chat), |d, asks| {
                        d.child(
                            div().px_2().py_1().t_small().bg(hex_alpha(Chrome::ERROR, 0.15)).text_color(hex(Chrome::BRIGHT)).child(asks),
                        )
                    })
                    .child(div().flex_1().min_h_0().child(content))
                    .into_any_element(),
            );
        }
        if cells.is_empty() {
            return center(div().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.no_tabs")).into_any_element());
        }
        // Split as the tab is split there, with only the panes in view. A server from before it
        // told how lists them: side by side then.
        let layout = tab
            .as_ref()
            .and_then(|tab| tab.layout.as_ref())
            .and_then(|layout| layout.only(&panes))
            .filter(|layout| {
                let mut inside = Vec::new();
                layout_panes(layout, &mut inside);
                inside.len() == panes.len()
            })
            .unwrap_or_else(|| match panes.as_slice() {
                [pane] => Layout::Pane(*pane),
                panes => {
                    Layout::Split { down: false, sizes: vec![1.; panes.len()], children: panes.iter().copied().map(Layout::Pane).collect() }
                }
            });
        let sizes = session.split_sizes.clone();
        let dragging = match &self.drag {
            Some(Drag::Split { key, index, .. }) => Some((key.clone(), *index)),
            _ => None,
        };
        let tree = render_layout(&layout, &mut cells, &sizes, dragging.as_ref(), cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(notice, |d, notice| d.child(div().px_3().py_1().t_small().text_color(hex(Chrome::WARNING)).child(notice)))
            .when(uploading, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .t_small()
                        .text_color(hex(Chrome::MUTED))
                        .child(crate::ui::spinner(crate::ui::IconSize::INLINE, hex(Chrome::MUTED)))
                        .child(t(cx, "remote_mode.uploading")),
                )
            })
            // Panes of the split past those in view: one click brings one in.
            .when(!hidden.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .border_b_1()
                        .border_color(hex(Chrome::BORDER))
                        .child(crate::ui::icon("columns-2", 12., hex(Chrome::MUTED)))
                        .children(hidden.into_iter().map(|(pane, title)| {
                            crate::ui::icon_button(
                                ("remote-hidden-pane", pane),
                                title,
                                cx.listener(move |this, _, window, cx| this.focus_pane(pane, window, cx)),
                            )
                        })),
                )
            })
            .child(div().flex_1().min_h_0().child(tree))
            .into_any_element()
    }
}

/// A tab's split, drawn: each part takes its share of the room, with a divider to drag between
/// two of them.
fn render_layout(
    layout: &Layout,
    cells: &mut HashMap<u64, AnyElement>,
    dragged: &HashMap<Vec<u64>, Vec<f32>>,
    dragging: Option<&(Vec<u64>, usize)>,
    cx: &mut Context<RemoteView>,
) -> AnyElement {
    let (down, sizes, children) = match layout {
        Layout::Pane(pane) => return cells.remove(pane).unwrap_or_else(|| div().into_any_element()),
        Layout::Split { down, sizes, children } => (*down, sizes, children),
    };
    let mut key = Vec::new();
    layout_panes(layout, &mut key);
    let sizes: Vec<f32> = dragged.get(&key).filter(|own| own.len() == children.len()).unwrap_or(sizes).clone();
    let sizes = if sizes.len() == children.len() { sizes } else { vec![1.; children.len()] };
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let mut row = div().relative().size_full().flex().when(down, |d| d.flex_col()).child({
        // Where this split is on screen, for a divider dragged across it.
        let bounds = bounds.clone();
        gpui::canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {}).absolute().size_full()
    });
    for (index, child) in children.iter().enumerate() {
        if index > 0 {
            let at = index - 1;
            // Named after every pane of the split: one nested in another starts with the same pane.
            let panes = key.iter().map(u64::to_string).collect::<Vec<_>>().join("-");
            let group = SharedString::from(format!("remote-divider-{panes}-{at}"));
            let lit = dragging.is_some_and(|(held, held_at)| *held == key && *held_at == at);
            let (key, sizes, bounds) = (key.clone(), sizes.clone(), bounds.clone());
            let line = div().bg(hex(Chrome::BORDER)).map(|d| if down { d.h(px(1.)).w_full() } else { d.w(px(1.)).h_full() });
            row = row.child(
                div()
                    .id(group.clone())
                    .group(group.clone())
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .items_center()
                    .map(|d| {
                        if down {
                            d.h(px(5.)).w_full().cursor(gpui::CursorStyle::ResizeUpDown)
                        } else {
                            d.w(px(5.)).h_full().cursor(gpui::CursorStyle::ResizeLeftRight)
                        }
                    })
                    .child(
                        line.group_hover(group, move |s| {
                            if down {
                                s.h(px(5.)).bg(hex(Chrome::ACCENT))
                            } else {
                                s.w(px(5.)).bg(hex(Chrome::ACCENT))
                            }
                        })
                        .when(lit, |d| {
                            if down {
                                d.h(px(5.)).bg(hex(Chrome::ACCENT))
                            } else {
                                d.w(px(5.)).bg(hex(Chrome::ACCENT))
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(session) = this.session.as_mut() {
                                // From the shares on screen now.
                                session.split_sizes.entry(key.clone()).or_insert_with(|| sizes.clone());
                            }
                            this.drag = Some(Drag::Split { key: key.clone(), index: at, down, bounds: bounds.clone() });
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut part = div().min_w_0().min_h_0().overflow_hidden();
        let style = part.style();
        style.flex_grow = Some(sizes[index].max(0.01));
        style.flex_shrink = Some(1.);
        style.flex_basis = Some(gpui::relative(0.).into());
        row = row.child(part.child(render_layout(child, cells, dragged, dragging, cx)));
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: u64, name: &str, group: Option<&str>, sleeping: bool, branch: Option<&str>) -> Workspace {
        Workspace {
            id,
            name: name.into(),
            group: group.map(str::to_string),
            sleeping,
            branch: branch.map(str::to_string),
            ..Default::default()
        }
    }

    fn names(parts: &[Part]) -> Vec<(Option<String>, Vec<String>)> {
        parts.iter().map(|part| (part.group.map(str::to_string), part.members.iter().map(|w| w.name.clone()).collect())).collect()
    }

    #[test]
    fn the_list_is_grouped_ordered_and_filtered() {
        let all = vec![
            workspace(1, "web", Some("Work"), false, Some("feat/x")),
            workspace(2, "api", Some("Work"), true, Some("main")),
            workspace(3, "notes", None, false, None),
            workspace(4, "Docs", Some("Work"), false, Some("main")),
        ];
        let work = |members: &[&str]| (Some("Work".to_string()), members.iter().map(|m| m.to_string()).collect::<Vec<_>>());
        let loose = (None, vec!["notes".to_string()]);
        // As the other computer lists them, a group's workspaces under its one heading.
        let plain = RemoteModeList::default();
        assert_eq!(names(&listed(&all, &plain, None)), vec![work(&["web", "api", "Docs"]), loose.clone()]);
        let by_name = RemoteModeList { by_name: true, ..Default::default() };
        assert_eq!(names(&listed(&all, &by_name, None)), vec![work(&["api", "Docs", "web"]), loose.clone()]);
        let awake = RemoteModeList { by_name: true, awake_first: true, ..Default::default() };
        assert_eq!(names(&listed(&all, &awake, None)), vec![work(&["Docs", "web", "api"]), loose.clone()]);
        let filtered = RemoteModeList { hide_sleeping: true, hide_default_branch: true, ..Default::default() };
        assert_eq!(names(&listed(&all, &filtered, None)), vec![work(&["web"]), loose.clone()]);
        // The workspace in front stays, whatever the filters say.
        assert_eq!(names(&listed(&all, &filtered, Some(2))), vec![work(&["web", "api"]), loose]);
    }

    #[test]
    fn the_branch_menu_lists_what_is_typed_and_offers_a_new_branch() {
        let branch = |name: &str, remote: bool| GitBranch { name: name.into(), remote, current: false };
        let state = GitState {
            repo: true,
            branches: vec![branch("origin/main", true), branch("main", false), branch("origin/fix/list", true), branch("feature", false)],
            ..Default::default()
        };
        let names = |typed: &str| {
            let (shown, new) = branches_shown(&state, typed);
            (shown.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), new)
        };
        assert_eq!(names(""), (vec!["main", "feature", "origin/main", "origin/fix/list"], false), "local ones first");
        assert_eq!(names("MAIN"), (vec!["main", "origin/main"], true), "another case is another name");
        assert_eq!(names(" main "), (vec!["main", "origin/main"], false), "it is there already");
        assert_eq!(names("fix/list"), (vec!["origin/fix/list"], true), "only on the remote: a local one can be made");
        assert_eq!(names("nothing"), (vec![], true));
    }

    #[test]
    fn a_divider_trades_room_between_its_two_parts() {
        let close = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(close(&dragged_sizes(&[0.5, 0.5], 0, 0.3), &[0.3, 0.7]));
        // The second divider of three: the first part keeps its share.
        assert!(close(&dragged_sizes(&[0.25, 0.25, 0.5], 1, 0.6), &[0.25, 0.35, 0.4]));
        // Never past what a part needs to stay usable.
        assert!(close(&dragged_sizes(&[0.5, 0.5], 0, 0.0), &[0.1, 0.9]));
        assert!(close(&dragged_sizes(&[0.5, 0.5], 0, 2.0), &[0.9, 0.1]));
        assert!(close(&dragged_sizes(&[1.], 0, 0.5), &[1.]), "nothing to trade with");
    }

    #[test]
    fn the_list_keeps_the_terminals_their_room() {
        assert_eq!(sidebar_width(300., 1400.), 300.);
        assert_eq!(sidebar_width(40., 1400.), MIN_SIDEBAR);
        assert_eq!(sidebar_width(900., 1400.), MAX_SIDEBAR);
        assert_eq!(sidebar_width(400., 700.), 280., "a narrow window");
        assert_eq!(sidebar_width(400., 500.), MIN_SIDEBAR, "never under its minimum");
    }

    #[test]
    fn addresses_show_their_port_only_when_unusual() {
        assert_eq!(super::shown_address("https://studio.tail1234.ts.net:8743"), "studio.tail1234.ts.net");
        assert_eq!(super::shown_address("http://127.0.0.1:59938"), "127.0.0.1:59938");
    }
}
