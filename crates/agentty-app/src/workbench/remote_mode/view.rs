//! Remote mode's window content: choosing and signing in to another Agentty, then its groups,
//! workspaces, tabs and panes as this app lays out its own, live.

use super::chat::RemoteChat;
use super::link::{self, Found, Inputs, Msg, Refusal, Stream, Target};
use super::terminal::RemoteTerminal;
use agentty_bridge::remote_client::{Client, Error, Overview, Session as RemoteSession, Tab, Workspace};
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use gpui::{div, prelude::*, px, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, SharedString, Window};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::i18n::{t, tf};
use crate::settings::{settings, update_settings, RemoteServer};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::TypeScale;

/// Panes of a split tab shown side by side at most: the server gives one sign-in four live
/// streams, and the overview needs none of its own while a pane streams.
const MAX_SHOWN_PANES: usize = 3;
const SIDEBAR_WIDTH: f32 = 248.;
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
    /// What a workspace action answered, when it failed.
    notice: Option<String>,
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
        }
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

    /// Looks for Agenttys on the account's other devices.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.found = None;
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { link::discover() }).await;
            this.update(cx, |view, cx| {
                view.found = Some(found);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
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
            notice: None,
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
                session.terminals.insert(pane, cx.new(|cx| RemoteTerminal::new(pane, inputs, cx)));
            }
        }
        session.chats.retain(|pane, _| chats.contains(pane) && shown);
        for pane in chats {
            if shown && !session.chats.contains_key(&pane) {
                let client = client.clone();
                let lead =
                    session.overview.workspaces.iter().flat_map(|w| &w.tabs).any(|t| t.chat.as_ref().is_some_and(|c| c.lead == pane));
                let inputs = session.inputs.clone();
                session.chats.insert(pane, cx.new(|cx| RemoteChat::new(pane, lead, client, inputs, cx)));
            }
        }
    }

    fn select_workspace(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        session.workspace = Some(id);
        session.focused = None;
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

    /// `wake`, `new` (with `tool`) or `close` (with `pane`) for a workspace there.
    fn workspace_action(&mut self, body: serde_json::Value, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else { return };
        session.new_tab_menu = false;
        let client = session.client.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.workspace(&body) }).await;
            this.update(cx, |view, cx| {
                let message = result.err().map(|error| view.describe(&error, cx));
                if let Some(session) = view.session.as_mut() {
                    session.notice = message;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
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
    let mut panes: Vec<u64> = tab.panes.iter().copied().take(MAX_SHOWN_PANES).collect();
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
                    .child(div().flex().items_center().justify_between().child(heading(t(cx, "remote_mode.found"))).child(
                        crate::ui::icon_only_sized("remote-search", "refresh-cw", 22., 13., cx.listener(|this, _, _, cx| this.search(cx))),
                    ))
                    .child(div().flex().flex_col().gap_2().children(found_rows))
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

    fn render_session(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .child(self.render_sidebar(cx))
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(self.render_tabs(cx)).child(self.render_panes(window, cx)))
            .into_any_element()
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return div().into_any_element() };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last_group: Option<Option<String>> = None;
        for workspace in &session.overview.workspaces {
            if last_group.as_ref() != Some(&workspace.group) {
                last_group = Some(workspace.group.clone());
                if let Some(group) = &workspace.group {
                    let color = color_of(workspace.group_color.as_deref()).unwrap_or(Chrome::MUTED);
                    rows.push(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_3()
                            .pt_3()
                            .pb_1()
                            .t_caption()
                            .text_color(hex(Chrome::MUTED))
                            .child(div().size(px(7.)).rounded_full().bg(hex(color)))
                            .child(group.to_uppercase())
                            .into_any_element(),
                    );
                }
            }
            let sessions: Vec<&RemoteSession> = session.overview.sessions.iter().filter(|s| s.workspace_id == workspace.id).collect();
            let waiting = sessions.iter().filter(|s| s.needs_user).count();
            let working = sessions.iter().any(|s| s.working);
            let selected = session.workspace == Some(workspace.id);
            let id = workspace.id;
            let color = color_of(workspace.color.as_deref());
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
                            ),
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
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(hex(Chrome::SIDE_BAR))
            .border_r_1()
            .border_color(hex(Chrome::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(hex(Chrome::BORDER))
                    .child(div().size(px(8.)).rounded_full().bg(hex(dot)))
                    .child(
                        div().flex_1().min_w_0().child(div().truncate().text_color(hex(Chrome::BRIGHT)).child(name)).child(
                            div()
                                .t_caption()
                                .truncate()
                                .text_color(hex(Chrome::MUTED))
                                .child(state.map(str::to_string).unwrap_or_else(|| self.host().unwrap_or_default())),
                        ),
                    )
                    .child(crate::ui::icon_only_sized(
                        "remote-disconnect",
                        "unlink",
                        24.,
                        13.,
                        cx.listener(|this, _, _, cx| this.disconnect(false, cx)),
                    )),
            )
            .child(div().id("remote-ws-list").flex_1().min_h_0().overflow_y_scroll().py_1().children(rows))
            .into_any_element()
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
        let new_tab = |id: &'static str, label: String, tool: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .rounded_sm()
                .cursor_pointer()
                .t_small()
                .hover(|s| s.bg(hex(Chrome::HOVER)))
                .child(crate::brand::avatar_colored(tool, 12.))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.workspace_action(json!({ "workspace": workspace_id, "action": "new", "tool": tool }), cx)
                }))
        };
        let sleeping = workspace.sleeping;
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
                        .px_1()
                        .child(crate::ui::icon_only_sized(
                            "remote-new-tab",
                            "plus",
                            26.,
                            14.,
                            cx.listener(|this, _, _, cx| {
                                if let Some(session) = this.session.as_mut() {
                                    session.new_tab_menu = !session.new_tab_menu;
                                }
                                cx.notify();
                            }),
                        ))
                        .when(menu_open, |d| {
                            d.child(
                                gpui::deferred(
                                    crate::ui::popover()
                                        .absolute()
                                        .top(px(30.))
                                        .right_0()
                                        .p_1()
                                        .min_w(px(160.))
                                        .child(new_tab("remote-new-shell", t(cx, "status.shell").to_string(), "shell", cx))
                                        .child(new_tab("remote-new-claude", "Claude Code".into(), "claude", cx))
                                        .child(new_tab("remote-new-codex", "Codex".into(), "codex", cx)),
                                )
                                .with_priority(2),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn render_panes(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return div().into_any_element() };
        let notice = session.notice.clone();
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
        let mut columns: Vec<AnyElement> = Vec::new();
        for (index, pane) in panes.iter().copied().enumerate() {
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
            columns.push(
                div()
                    .id(("remote-pane", pane))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .when(index > 0, |d| d.border_l_1().border_color(hex(Chrome::BORDER)))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| this.focus_pane(pane, window, cx)))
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
        if columns.is_empty() {
            return center(div().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.no_tabs")).into_any_element());
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(notice, |d, notice| d.child(div().px_3().py_1().t_small().text_color(hex(Chrome::WARNING)).child(notice)))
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
            .child(div().flex_1().min_h_0().flex().children(columns))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_show_their_port_only_when_unusual() {
        assert_eq!(super::shown_address("https://studio.tail1234.ts.net:8743"), "studio.tail1234.ts.net");
        assert_eq!(super::shown_address("http://127.0.0.1:59938"), "127.0.0.1:59938");
    }
}
