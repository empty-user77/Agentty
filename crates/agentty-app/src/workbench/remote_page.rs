//! Remote access on the workbench side: what the remote page may see and touch (every terminal
//! outside plugin workspaces), its input applied the way typing would, and Settings → Remote.

use super::settings_page::{row_with_hint, switch};
use super::Workbench;
use crate::context_menu::Copyable;
use crate::i18n::{t, tf};
use crate::remote::server::Command;
use crate::remote::snapshot::{PortInfo, Screen, SessionInfo, TabInfo, WorkspaceInfo};
use crate::remote::{self, Phase, Problem};
use crate::settings::{settings, terminal_theme, update_settings};
use crate::terminal::AgentStatus;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::{action_button, TypeScale};
use agentty_bridge::voice;
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Window};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TAILSCALE_ADMIN_DNS: &str = "https://login.tailscale.com/admin/dns";
const TAILSCALE_IOS: &str = "https://apps.apple.com/app/tailscale/id1470499037";
const TAILSCALE_ANDROID: &str = "https://play.google.com/store/apps/details?id=com.tailscale.ipn";
const TAILSCALE_DOWNLOAD: &str = "https://tailscale.com/download";

#[derive(Default)]
pub(super) struct RemotePageState {
    /// The address's QR code, kept while the address stays the same: (address, rows of modules).
    qr: Option<(String, Vec<Vec<bool>>)>,
    password: Option<Entity<TextInput>>,
    confirm: Option<Entity<TextInput>>,
    /// The last thing to tell about the password: (text, is an error).
    message: Option<(String, bool)>,
    saving: bool,
    /// The password popup is open, and what it has to say (a rule not met, a save that failed).
    dialog_open: bool,
    dialog_error: Option<String>,
    input_events: Vec<gpui::Subscription>,
    looked_up: bool,
    /// Keeps looking at Tailscale while the page is open.
    pub(super) tailscale_watch: Option<gpui::Task<()>>,
    /// A voice model being downloaded in the setup flow, if any.
    voice_dl: Option<VoiceDl>,
    /// The last voice-setup error to show (a failed or corrupt download).
    voice_error: Option<String>,
    /// When the page last stopped a turn of a pane not drawn as a chat, by pane.
    stops: std::collections::HashMap<u64, std::time::Instant>,
}

impl RemotePageState {
    /// Whether the password popup is open (drawn over the rest of the window).
    pub(super) fn dialog_open(&self) -> bool {
        self.dialog_open
    }

    /// Whether `pane`'s turn may be stopped now: a second Stop right after the first (a double tap)
    /// would be a second Esc, which opens Claude Code's rewind menu.
    pub(super) fn stop_due(&mut self, pane: u64) -> bool {
        const AGAIN_AFTER: Duration = Duration::from_millis(1500);
        self.stops.retain(|_, at| at.elapsed() < AGAIN_AFTER);
        if self.stops.contains_key(&pane) {
            return false;
        }
        self.stops.insert(pane, std::time::Instant::now());
        true
    }
}

/// A voice model download in flight: shared counters the background task writes and the page reads
/// each tick for its progress bar, and where the task leaves its result.
struct VoiceDl {
    model_id: &'static str,
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    finished: Arc<Mutex<Option<Result<(), String>>>>,
}

impl Workbench {
    /// Terminals the remote page may use: everything except plugins' own workspaces, whose
    /// automations are not the user's to type into.
    pub(super) fn remote_panes(&self) -> impl Iterator<Item = (&super::Workspace, super::Pane)> + '_ {
        self.workspaces
            .iter()
            .filter(|ws| ws.plugin.is_none() && !ws.remote_hidden)
            .flat_map(|ws| ws.tabs.iter().flat_map(|tab| tab.root.leaves()).map(move |p| (ws, p)))
    }

    /// This window as the remote page tells it apart: its slot and the account it runs.
    pub fn remote_window(&self) -> crate::remote::snapshot::WindowInfo {
        crate::remote::snapshot::WindowInfo { slot: self.slot, account: self.window_account_label() }
    }

    /// What the remote page shows, laid out as the sidebar is: workspaces in its order (outside
    /// any group first, then each group's), each with its tabs and their split panes, and every
    /// terminal's state.
    pub fn remote_overview(&self, cx: &gpui::App) -> (Vec<WorkspaceInfo>, Vec<SessionInfo>) {
        let hex_color = |c: u32| format!("#{c:06x}");
        let user = |ws: &&super::Workspace| ws.plugin.is_none() && !ws.remote_hidden;
        let ungrouped_label = (!self.groups.is_empty()).then(|| t(cx, "ungrouped").to_string());
        let mut order: Vec<(&super::Workspace, Option<&super::Group>)> =
            self.workspaces.iter().filter(user).filter(|ws| ws.group.is_none()).map(|ws| (ws, None)).collect();
        for group in &self.groups {
            order.extend(self.workspaces.iter().filter(user).filter(|ws| ws.group == Some(group.id)).map(|ws| (ws, Some(group))));
        }
        let mut workspaces = Vec::new();
        let mut sessions = Vec::new();
        for (ws, group) in order {
            let name = self.workspace_label(ws, cx);
            let active = ws.tabs.get(ws.active_tab).map(|t| t.active.read(cx));
            // A chat's lead works in a worktree of the chat's own: the workspace is its project's.
            let cwd =
                if self.is_chat_workspace(ws) { ws.cwd.clone() } else { active.map(|v| v.display_cwd()).unwrap_or_else(|| ws.cwd.clone()) };
            let branch = active
                .and_then(|v| v.git_branch.clone())
                .or_else(|| self.folder_branch(&cwd).map(str::to_string))
                .or_else(|| ws.dormant.as_ref().and_then(|d| d.branch.clone()));
            let mut tabs = Vec::new();
            for (index, tab) in ws.tabs.iter().enumerate() {
                let panes: Vec<u64> = tab.root.leaves().iter().map(|p| p.read(cx).pane_id).collect();
                tabs.push(TabInfo {
                    title: tab.title(cx),
                    active_pane: tab.active.read(cx).pane_id,
                    layout: (panes.len() > 1).then(|| layout_info(&tab.root, cx)),
                    panes,
                    chat: self.remote_chat(tab, cx),
                });
                for pane in tab.root.leaves() {
                    let view = pane.read(cx);
                    let (status, color) = super::status_label(view, cx);
                    let asks = match &view.status {
                        AgentStatus::Permission(Some(what)) | AgentStatus::Question(Some(what)) => Some(what.chars().take(300).collect()),
                        _ => None,
                    };
                    // Files the page may open from this terminal's output: in the working tree it
                    // is in, or its workspace's folder (and that folder's tree).
                    let dir = view.current_dir();
                    let mut roots: Vec<std::path::PathBuf> = [Some(&dir), Some(&ws.cwd)]
                        .into_iter()
                        .flatten()
                        .map(|d| agentty_bridge::worktree::tree_root(d).unwrap_or_else(|| d.clone()))
                        .collect();
                    roots.sort();
                    roots.dedup();
                    let chat_source = self.remote_chat_source(&pane, cx);
                    sessions.push(SessionInfo {
                        pane: view.pane_id,
                        workspace: name.clone(),
                        workspace_id: ws.id,
                        tab: index,
                        title: view.display_title(),
                        tool: view.tool_id().to_string(),
                        status,
                        color: hex_color(color),
                        needs_user: view.status.needs_user(),
                        working: view.status.in_turn(),
                        unread: view.attention,
                        elapsed: view.working_since.map(|t| t.elapsed().as_secs()),
                        last_activity_ms: view.last_activity_ms,
                        asks,
                        branch: view.git_branch.clone(),
                        dirty: view.git_dirty,
                        ahead: view.git_ahead,
                        chat_capable: chat_source.is_some(),
                        chat_view: self.remote_chat_shown(&pane),
                        chat_source,
                        agent_since_ms: view.agent_since_ms.unwrap_or(view.launched_at_ms),
                        dir,
                        roots,
                    });
                }
            }
            workspaces.push(WorkspaceInfo {
                id: ws.id,
                name,
                account: self.window_account_label(),
                group: group.map(|g| g.name.clone()).or_else(|| ungrouped_label.clone()),
                group_color: group.and_then(|g| super::accent_color(g.color)).map(hex_color),
                color: super::accent_color(ws.color).map(hex_color),
                branch,
                note: ws.marks.note.clone(),
                folder: crate::ui::tilde(&cwd),
                root: ws.cwd.clone(),
                sleeping: ws.tabs.is_empty(),
                active_tab: ws.active_tab.min(tabs.len().saturating_sub(1)),
                tabs,
                // Addresses are filled in by `remote` for the ones it shows on the tailnet.
                ports: self
                    .ports_of(ws.tabs.iter().flat_map(|t| t.root.leaves()).map(|p| p.read(cx).pane_id))
                    .into_iter()
                    .map(|port| PortInfo { port, url: None, error: None })
                    .collect(),
            });
        }
        (workspaces, sessions)
    }

    /// The screen of `pane_id` and the mark it was copied at, unless it is still as it was at
    /// `seen` (`TerminalView::remote_changes` and the theme's colours): then `None`, and nothing
    /// is copied. A thousand lines of scrollback are not read again for a screen nobody changed.
    pub fn remote_screen(&self, pane_id: u64, seen: Option<(u64, u32, u32)>, cx: &gpui::App) -> Option<((u64, u32, u32), Screen)> {
        let (_, pane) = self.remote_panes().find(|(_, p)| p.read(cx).pane_id == pane_id)?;
        let theme = terminal_theme(cx).clone();
        let view = pane.read(cx);
        let mark = (view.remote_changes()?, theme.foreground, theme.background);
        if seen == Some(mark) {
            return None;
        }
        view.remote_screen(&theme).map(|screen| (mark, screen))
    }

    /// Applies one of the page's inputs if its terminal is in this window.
    pub fn remote_apply(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match command {
            Command::Wake { workspace } => return self.remote_wake(*workspace, cx),
            Command::Sleep { workspace } => {
                if self.remote_workspace(*workspace).is_none() {
                    return false;
                }
                self.sleep_workspace(*workspace, window, cx);
                return true;
            }
            // To the trash only, with its worktrees and sync data left for a decision at the Mac.
            Command::Trash { workspace } => {
                if self.remote_workspace(*workspace).is_none() {
                    return false;
                }
                self.move_workspace_to_trash(*workspace, Vec::new(), false, window, cx);
                return true;
            }
            Command::CloseTab { workspace, pane } => return self.remote_close_tab(*workspace, *pane, window, cx),
            Command::Note { workspace, text } => {
                if self.remote_workspace(*workspace).is_none() {
                    return false;
                }
                self.set_note(*workspace, text.clone(), window, cx);
                return true;
            }
            Command::NewTab { workspace, kind } => return self.remote_new_tab(*workspace, self.kind_here(*kind, cx), cx),
            Command::Split { workspace, pane, kind, down } => {
                return self.remote_split(*workspace, *pane, self.kind_here(*kind, cx), *down, cx)
            }
            // For another window, which takes it in its turn.
            Command::OpenFolder { window: Some(slot), .. } if *slot != self.slot => return false,
            Command::OpenFolder { folder, kind, group, title, .. } => {
                return self.remote_open_folder(folder.clone(), group.clone(), title.clone(), self.kind_here(*kind, cx), cx)
            }
            // To a chat's lead the page may reach (in a workspace it is allowed in).
            Command::Chat { pane, text } => {
                if !self.remote_panes().any(|(_, p)| p.read(cx).pane_id == *pane) {
                    return false;
                }
                return self.remote_chat_message(*pane, text.clone(), cx);
            }
            Command::Orchestration(asked) => return self.remote_orchestration(asked, cx),
            // Taken by the window that runs the bots; the others leave it.
            Command::Bot { handle, text } => {
                if !self.hosts_bots() || !self.remote_reaches_bot(handle, cx) {
                    return false;
                }
                if let Err(why) = self.bot_post(handle, super::bots::Origin::User, text.clone(), 0, cx) {
                    eprintln!("agentty: a message for bot @{handle} from the remote page was not taken: {why}");
                }
                return true;
            }
            Command::BotSwitch { handle, on } => {
                if !self.hosts_bots() || !self.remote_reaches_bot(handle, cx) {
                    return false;
                }
                let on = *on;
                self.change_bot(handle, |bot| bot.enabled = on, cx);
                return true;
            }
            Command::Stop { pane } => {
                let Some((_, found)) = self.remote_panes().find(|(_, p)| p.read(cx).pane_id == *pane) else { return false };
                self.remote_stop_turn(&found, cx);
                return true;
            }
            Command::Choice { pane, option } => {
                let Some((_, found)) = self.remote_panes().find(|(_, p)| p.read(cx).pane_id == *pane) else { return false };
                self.remote_answer_choice(&found, *option, cx);
                return true;
            }
            _ => {}
        }
        let Some((_, pane)) = self.remote_panes().find(|(_, p)| Some(p.read(cx).pane_id) == command.pane()) else { return false };
        pane.update(cx, |view, cx| match command {
            Command::Key { key, ctrl, alt, shift, .. } => {
                let modifiers = gpui::Modifiers { control: *ctrl, alt: *alt, shift: *shift, ..Default::default() };
                view.remote_key(&gpui::Keystroke { modifiers, key: key.clone(), key_char: None }, cx);
            }
            Command::Text { text, .. } => view.remote_text(text, cx),
            Command::Prompt { text, images, .. } if images.is_empty() => view.submit_prompt(text.clone(), cx),
            // The images first, on their own, as a drop on the terminal pastes them; the prompt
            // once the program has taken them in (one paste right after another would merge).
            Command::Prompt { text, images, .. } => {
                view.drop_paths(images);
                let text = text.clone();
                cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                    let _ = view.update(cx, |view, cx| view.submit_prompt(text, cx));
                })
                .detach();
            }
            Command::Resize { cols, rows, .. } => view.set_remote_size(Some((*cols as usize, *rows as usize)), cx),
            Command::Scroll { lines, .. } => view.remote_scroll(*lines, cx),
            Command::Release { .. } => view.set_remote_size(None, cx),
            // Pulled, pushed or switched from a page: its bar says so at once.
            Command::GitChanged { .. } => view.probe_git(cx),
            Command::Wake { .. }
            | Command::Split { .. }
            | Command::NewTab { .. }
            | Command::Sleep { .. }
            | Command::Trash { .. }
            | Command::CloseTab { .. }
            | Command::OpenFolder { .. }
            | Command::Chat { .. }
            | Command::Bot { .. }
            | Command::BotSwitch { .. }
            | Command::OpenPort { .. }
            | Command::Stop { .. }
            | Command::Choice { .. }
            | Command::Plugin { .. }
            | Command::Note { .. }
            | Command::Orchestration(_) => {}
        });
        true
    }

    /// A plugin turned off from the page: its panel here goes, as with its switch in the Plugins page.
    pub fn remote_plugin_off(&mut self, plugin: &str, cx: &mut Context<Self>) {
        self.drop_plugin_panel(plugin, cx);
        cx.notify();
    }

    /// The index of a workspace the remote page may act on: the user's own, not left out.
    pub(super) fn remote_workspace(&self, id: u64) -> Option<usize> {
        self.workspaces.iter().position(|ws| ws.id == id && ws.plugin.is_none() && !ws.remote_hidden)
    }

    /// Brings a sleeping workspace back, as opening it would, but leaves the desktop on the
    /// workspace it shows: whoever sits at the Mac is not thrown elsewhere.
    fn remote_wake(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.remote_workspace(id) else { return false };
        let ws = &mut self.workspaces[index];
        if let Some(snapshot) = ws.dormant.take() {
            self.revive(index, snapshot, cx);
            self.persist(cx);
            cx.notify();
        }
        true
    }

    /// Closes the tab holding `pane`, with all its splits, as its close button does. Its worktree
    /// stays: whether that goes is asked at the Mac.
    fn remote_close_tab(&mut self, id: u64, pane: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.remote_workspace(id) else { return false };
        let Some(panes) = self.workspaces[index]
            .tabs
            .iter()
            .map(|tab| tab.root.leaves())
            .find(|leaves| leaves.iter().any(|leaf| leaf.read(cx).pane_id == pane))
        else {
            return false;
        };
        self.perform_close(super::confirm::CloseTarget::Tabs(panes), window, cx);
        true
    }

    /// A new tab in a workspace, started where the workspace is (a sleeping one wakes first), added
    /// as its last tab. It becomes the active tab only of a workspace the desktop is not showing:
    /// whoever sits at the Mac keeps the tab they are looking at.
    /// The page offers Claude Code and Codex: the one asked for when it runs here, else the other.
    fn kind_here(&self, kind: crate::launch::PaneKind, cx: &gpui::App) -> crate::launch::PaneKind {
        let Some(agent) = kind.agent() else { return kind };
        self.pick_agent(Some(agent.id()), true, cx).and_then(crate::agents::AgentPick::first_class).map_or(kind, Into::into)
    }

    fn remote_new_tab(&mut self, id: u64, kind: crate::launch::PaneKind, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.remote_workspace(id) else { return false };
        let cwd = {
            let ws = &self.workspaces[index];
            match ws.tabs.get(ws.active_tab) {
                Some(tab) => tab.active.read(cx).current_dir(),
                None => self.dormant_cwd(ws),
            }
        };
        self.wake_for_new_tab(index, cx);
        let pane = self.spawn_pane(crate::launch::LaunchSpec::new(kind, cwd), cx);
        let shown = index == self.active_workspace;
        let ws = &mut self.workspaces[index];
        ws.tabs.push(super::Tab { root: super::PaneNode::Leaf(pane.clone()), active: pane, instance: None, name: None });
        if !shown {
            ws.active_tab = ws.tabs.len() - 1;
        }
        self.persist(cx);
        cx.notify();
        true
    }

    /// Splits the tab's pane `pane`, as the split buttons do, with `kind` in the new half, started
    /// where that pane is. The pane focused at the Mac stays the focused one.
    fn remote_split(&mut self, id: u64, pane: u64, kind: crate::launch::PaneKind, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.remote_workspace(id) else { return false };
        let found = self.workspaces[index].tabs.iter().enumerate().find_map(|(at, tab)| {
            if tab.instance.is_some() {
                return None;
            }
            tab.root.leaves().into_iter().find(|leaf| leaf.read(cx).pane_id == pane).map(|leaf| (at, leaf))
        });
        let Some((tab, target)) = found else { return false };
        let cwd = target.read(cx).current_dir();
        let new = self.spawn_pane(crate::launch::LaunchSpec::new(kind, cwd), cx);
        let axis = if down { super::Axis::Vertical } else { super::Axis::Horizontal };
        self.workspaces[index].tabs[tab].root.split(&target, new, axis);
        self.persist(cx);
        cx.notify();
        true
    }

    /// A folder under the remote folder (the server checked it) opened from the page: a new tab in
    /// the workspace already there (its group unchanged), otherwise a new workspace at the end of
    /// the list, under `group` when given. Like a new
    /// tab, it leaves the desktop on the workspace it shows.
    fn remote_open_folder(
        &mut self,
        folder: std::path::PathBuf,
        group: Option<String>,
        title: Option<String>,
        kind: crate::launch::PaneKind,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(id) = self.workspaces.iter().find(|ws| ws.cwd == folder && ws.plugin.is_none() && !ws.remote_hidden).map(|ws| ws.id) {
            return self.remote_new_tab(id, kind, cx);
        }
        // The board's and the plugins' groups are found by name, so a page can't use theirs:
        // a workspace put there would join the board's projects or the plugins' list.
        let built_in = |name: &str| {
            use crate::settings::Language;
            ["group.board", "group.plugins"].iter().any(|key| {
                [Language::En, Language::Ko, Language::Ja, Language::Zh, Language::De].iter().any(|&l| crate::i18n::tr(l, key) == name)
            })
        };
        let group = group.filter(|name| !built_in(name)).map(|name| match self.groups.iter().find(|g| g.name == name) {
            Some(found) => found.id,
            None => {
                let id = self.next_id();
                self.groups.push(super::Group { id, name, collapsed: false, color: None });
                id
            }
        });
        let pane = self.spawn_pane(crate::launch::LaunchSpec::new(kind, folder.clone()), cx);
        self.remote_add_workspace(pane, folder, title, group, cx);
        true
    }

    /// A new workspace around `pane`, at the end of the list. It leaves the desktop on the workspace
    /// it shows, unless nothing was open before.
    pub(super) fn remote_add_workspace(
        &mut self,
        pane: super::Pane,
        folder: std::path::PathBuf,
        title: Option<String>,
        group: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_id();
        self.workspaces.push(super::Workspace {
            id,
            name: title,
            group,
            cwd: folder,
            tabs: vec![super::Tab { root: super::PaneNode::Leaf(pane.clone()), active: pane, instance: None, name: None }],
            active_tab: 0,
            dormant: None,
            asleep_on_close: false,
            closed_tabs: Vec::new(),
            color: None,
            plugin: None,
            remote_hidden: false,
            marks: Default::default(),
            parked: Vec::new(),
        });
        // With nothing open before, the desktop shows it: there is nothing else to show.
        if self.workspaces.len() == 1 {
            self.welcome = false;
            self.active_workspace = 0;
        }
        self.persist(cx);
        cx.notify();
    }

    /// The tabs of plugins' workspaces (their automations), for the page's plugin list:
    /// (plugin, automation id, title, workspace asleep).
    pub fn remote_automations(&self, cx: &gpui::App) -> Vec<(String, String, String, bool)> {
        let mut found = Vec::new();
        for ws in &self.workspaces {
            let Some(plugin) = &ws.plugin else { continue };
            for tab in &ws.tabs {
                let Some(instance) = &tab.instance else { continue };
                let title = instance.title.clone().unwrap_or_else(|| tab.active.read(cx).display_title());
                found.push((plugin.clone(), instance.id.clone(), title, false));
            }
            if let Some(dormant) = &ws.dormant {
                for tab in &dormant.tabs {
                    let Some(instance) = &tab.instance else { continue };
                    found.push((plugin.clone(), instance.id.clone(), instance.title.clone().unwrap_or_default(), true));
                }
            }
        }
        found
    }

    /// Leaves a workspace out of remote access, or lets it back in. Left out, the page loses it at
    /// its next update (its terminals refuse input from then on) and its terminals go back to
    /// their panes' size.
    pub(super) fn toggle_remote_hidden(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == id) else { return };
        ws.remote_hidden = !ws.remote_hidden;
        if ws.remote_hidden {
            let panes: Vec<_> = ws.tabs.iter().flat_map(|t| t.root.leaves()).collect();
            for pane in panes {
                pane.update(cx, |view, cx| view.set_remote_size(None, cx));
            }
        }
        self.workspace_menu = None;
        self.persist(cx);
        cx.notify();
    }

    /// Every terminal back to its pane's own size (the server stopped).
    pub fn remote_release_all(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<_> = self.remote_panes().map(|(_, pane)| pane.clone()).collect();
        for pane in panes {
            pane.update(cx, |view, cx| view.set_remote_size(None, cx));
        }
    }

    /// The Remote access page, opened from its activity-bar item.
    pub(super) fn render_remote_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("remote-page")
            .size_full()
            .overflow_y_scroll()
            .child(div().w_full().px_6().py_5().child(self.render_remote_settings(window, cx)))
    }

    /// Redraws the Remote access page when it is the one showing (its counters and log move).
    pub fn refresh_remote_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Some(super::Page::Remote) {
            cx.notify();
        }
    }

    /// The feature was turned off: its page goes with it.
    pub fn close_remote_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Some(super::Page::Remote) {
            self.page = None;
            cx.notify();
        }
    }

    /// Debug driver: `on`, `off`, `dialog`, `disable`, `state` (printed; never the password).
    /// There is no way to set the password from here, in any build: it is only ever typed into
    /// the popup by the user. Turning it on only in a debug build: in a release, anything running
    /// as this user could otherwise open the Mac's terminals to the tailnet through the driver's
    /// socket whenever `AGENTTY_DEBUG=1` happens to be set.
    pub(super) fn debug_remote(&mut self, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let dev = cfg!(debug_assertions);
        match argument.split_once(' ').unwrap_or((argument, "")) {
            ("on", _) if dev => remote::set_enabled(true, cx),
            ("off", _) => remote::set_enabled(false, cx),
            ("dialog", _) if dev => self.open_password_dialog(window, cx),
            // A throwaway password for testing the page (saved the real way, in this data folder's
            // Keychain item); `forget` removes it again.
            ("password", password) if dev => {
                let saved = |result: Result<(), String>, _: &mut gpui::App| eprintln!("remote: saved: {:?}", result.is_ok()); // audit: ok — whether the save worked, never the value
                remote::set_password(password.to_string(), cx, saved)
            }
            ("forget", _) if dev => remote::remove_password(cx),
            // Remote mode: switch it, connect it to an address, sign in with a password.
            ("mode", _) if dev => self.toggle_remote_mode(window, cx),
            ("mode-connect" | "mode-password" | "mode-qr" | "mode-window" | "mode-snap", value) if dev => {
                self.debug_remote_mode(argument.split(' ').next().unwrap_or(""), value, window, cx)
            }
            // A test's own `tailscale` tools (`:` between them, `-` for the real ones, nothing for none).
            #[cfg(debug_assertions)]
            ("tool", paths) => {
                *remote::tailscale::test_override::TOOLS.lock().unwrap_or_else(|e| e.into_inner()) = match paths {
                    "-" => None,
                    _ => Some(paths.split(':').filter(|p| !p.is_empty()).map(std::path::PathBuf::from).collect()),
                };
                remote::refresh_tailscale(cx);
            }
            // What macOS says about the extension, in a test (`-` for what it really says).
            #[cfg(debug_assertions)]
            ("ext", list) => {
                *remote::tailscale::test_override::EXTENSIONS.lock().unwrap_or_else(|e| e.into_inner()) =
                    (list != "-").then(|| list.to_string());
                remote::refresh_tailscale(cx);
            }
            // This account can't read Tailscale's access file, in a test.
            #[cfg(debug_assertions)]
            ("notadmin", on) => {
                *remote::tailscale::test_override::NOT_ADMIN.lock().unwrap_or_else(|e| e.into_inner()) = on == "1";
                remote::refresh_tailscale(cx);
            }
            // A start that Tailscale refused, in a test: only what the page shows, nothing is started.
            #[cfg(debug_assertions)]
            ("refused", said) => {
                cx.global_mut::<remote::Remote>().phase = Phase::Failed(Problem::Other(said.to_string()));
                cx.refresh_windows();
            }
            // What macOS says about the VPN, in a test (`-` for what it really says, `\\n` between lines).
            #[cfg(debug_assertions)]
            ("vpn", list) => {
                *remote::tailscale::test_override::VPN.lock().unwrap_or_else(|e| e.into_inner()) =
                    (list != "-").then(|| list.replace("\\n", "\n"));
                remote::refresh_tailscale(cx);
            }
            // What the page's "Disable remote access" button does, from inside a workbench update as it is.
            ("disable", _) => {
                remote::set_feature(false, cx);
                self.page = Some(super::Page::Settings);
                self.settings_section = super::settings_page::SettingsSection::General;
                cx.notify();
            }
            _ => {
                let state = cx.global::<remote::Remote>();
                eprintln!(
                    "remote: phase={:?} password_set={:?} tailscale={:?} devices={} log={:?}",
                    state.phase,
                    state.password_set,
                    state.tailscale,
                    remote::hub(cx).map_or(0, |h| h.devices().len()),
                    remote::hub(cx).map(|h| h.log().iter().map(|e| e.what).collect::<Vec<_>>()).unwrap_or_default()
                );
            }
        }
    }

    /// The address as a QR code a phone's camera opens: dark modules on white, with the quiet
    /// border scanners need, drawn as runs of cells.
    fn remote_qr(&mut self, url: &str, hint: &'static str) -> gpui::AnyElement {
        const CELL: f32 = 4.;
        const QUIET: usize = 3;
        if self.remote_page.qr.as_ref().is_none_or(|(cached, _)| cached != url) {
            let modules = qrcode::QrCode::new(url.as_bytes()).ok().map(|code| {
                let width = code.width();
                let colors = code.to_colors();
                (0..width).map(|y| (0..width).map(|x| colors[y * width + x] == qrcode::Color::Dark).collect()).collect()
            });
            self.remote_page.qr = modules.map(|m| (url.to_string(), m));
        }
        let Some((_, modules)) = &self.remote_page.qr else { return div().into_any_element() };
        let mut grid = div().flex().flex_col().bg(gpui::white()).p(gpui::px(CELL * QUIET as f32)).rounded_md();
        for row in modules {
            let mut line = div().flex().h(gpui::px(CELL));
            let mut x = 0;
            while x < row.len() {
                let dark = row[x];
                let run = row[x..].iter().take_while(|m| **m == dark).count();
                line = line.child(div().w(gpui::px(CELL * run as f32)).h_full().when(dark, |d| d.bg(gpui::black())));
                x += run;
            }
            grid = grid.child(line);
        }
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(grid)
            .child(div().t_caption().text_color(hex(Chrome::MUTED)).child(hint))
            .into_any_element()
    }

    fn remote_input(&mut self, which: u8, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextInput> {
        let slot = if which == 0 { &mut self.remote_page.password } else { &mut self.remote_page.confirm };
        if let Some(input) = slot {
            return input.clone();
        }
        let hint = if which == 0 { t(cx, "remote.password_new") } else { t(cx, "remote.password_again") };
        let input = cx.new(|cx| TextInput::new("", hint, window, cx).masked());
        // Enter in either field saves, as the button does; Tab and Shift+Tab move between the two
        // fields; Esc closes the popup.
        let events = cx.subscribe_in(&input, window, move |this, _, event: &TextInputEvent, window, cx| match event {
            TextInputEvent::Confirmed if !this.remote_page.saving => this.save_remote_password(cx),
            TextInputEvent::Next | TextInputEvent::Previous => {
                let other = if which == 0 { this.remote_page.confirm.clone() } else { this.remote_page.password.clone() };
                if let Some(other) = other {
                    window.focus(&gpui::Focusable::focus_handle(other.read(cx), cx), cx);
                    cx.notify();
                }
            }
            TextInputEvent::Cancelled => this.close_password_dialog(cx),
            // The warning under the fields (Korean input, Caps Lock) follows what was typed.
            TextInputEvent::Changed | TextInputEvent::Blurred => cx.notify(),
            _ => {}
        });
        self.remote_page.input_events.push(events);
        let slot = if which == 0 { &mut self.remote_page.password } else { &mut self.remote_page.confirm };
        *slot = Some(input.clone());
        input
    }

    /// Opens the password popup with empty fields, the first one focused.
    pub(super) fn open_password_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.remote_input(0, window, cx);
        let second = self.remote_input(1, window, cx);
        for input in [&first, &second] {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        window.focus(&gpui::Focusable::focus_handle(first.read(cx), cx), cx);
        self.remote_page.dialog_open = true;
        self.remote_page.dialog_error = None;
        cx.notify();
    }

    fn close_password_dialog(&mut self, cx: &mut Context<Self>) {
        self.remote_page.dialog_open = false;
        self.remote_page.dialog_error = None;
        for input in [&self.remote_page.password, &self.remote_page.confirm].into_iter().flatten() {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    /// Checks the two fields against the rules here, so the popup says what is wrong at once, then
    /// saves (hashing takes a moment) and closes on success.
    fn save_remote_password(&mut self, cx: &mut Context<Self>) {
        let (Some(first), Some(second)) = (self.remote_page.password.clone(), self.remote_page.confirm.clone()) else { return };
        let (a, b) = (first.read(cx).text().to_string(), second.read(cx).text().to_string());
        let problem = remote::auth::password_problem(&a).map(|key| t(cx, key).to_string());
        if let Some(problem) = problem.or_else(|| (a != b).then(|| t(cx, "remote.password_mismatch").to_string())) {
            self.remote_page.dialog_error = Some(problem);
            return cx.notify();
        }
        self.remote_page.saving = true;
        self.remote_page.dialog_error = None;
        cx.notify();
        let page = cx.entity().downgrade();
        remote::set_password(a, cx, move |result, cx| {
            let _ = page.update(cx, |wb, cx| {
                wb.remote_page.saving = false;
                match result {
                    Ok(()) => {
                        let saved = t(cx, "remote.password_saved").to_string();
                        wb.remote_page.message = Some((saved.clone(), false));
                        wb.close_password_dialog(cx);
                        // Said once, then gone: the button above already shows the password is set.
                        cx.spawn(async move |page, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
                            let _ = page.update(cx, |wb, cx| {
                                if wb.remote_page.message.as_ref().is_some_and(|(text, _)| *text == saved) {
                                    wb.remote_page.message = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Err(err) => wb.remote_page.dialog_error = Some(err),
                }
                cx.notify();
            });
        });
    }

    /// The password popup: two masked fields, the rules, and what is wrong; removing the
    /// password lives here too.
    pub(super) fn render_remote_password_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.remote_page.dialog_open {
            return None;
        }
        let password_set = cx.try_global::<remote::Remote>().is_some_and(|r| r.password_set == Some(true));
        let first = self.remote_input(0, window, cx);
        let second = self.remote_input(1, window, cx);
        // The eye beside each field shows or hides both: they hold the same password.
        let revealed = first.read(cx).revealed();
        let inputs = [first.clone(), second.clone()];
        let field = |input: Entity<TextInput>, id: &'static str| {
            let focus = input.clone();
            let inputs = inputs.clone();
            let eye = div()
                .id(id)
                .flex_shrink_0()
                .p_0p5()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(hex_alpha(Chrome::FOREGROUND, 0.08)))
                .tooltip(crate::ui::Tooltip::text(t(cx, if revealed { "remote.password_hide" } else { "remote.password_show" }), None))
                .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, _, cx| {
                    for input in &inputs {
                        input.update(cx, |input, cx| input.set_revealed(!revealed, cx));
                    }
                })
                .child(crate::ui::icon(if revealed { "eye-off" } else { "eye" }, 14., hex(Chrome::MUTED)));
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    window.focus(&gpui::Focusable::focus_handle(&focus, cx), cx);
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .cursor_text()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(hex_alpha(NEON_CYAN, 0.35))
                .bg(hex(0x0b0e11))
                .t_body()
                .child(div().flex_1().min_w_0().child(input))
                .child(eye)
        };
        let saving = self.remote_page.saving;
        let warning = [&first, &second].into_iter().find_map(|input| input.read(cx).typing_warning(window));
        Some(
            div()
                .id("remote-password-overlay")
                // Caps Lock turned on or off: the warning follows.
                .on_modifiers_changed(cx.listener(|_, _: &gpui::ModifiersChangedEvent, _, cx| cx.notify()))
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hex_alpha(0x000000, 0.55))
                .occlude()
                .child(
                    div()
                        .w(gpui::px(420.))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_xl()
                        .bg(hex(PANEL))
                        .border_1()
                        .border_color(hex_alpha(NEON_CYAN, 0.4))
                        .shadow_lg()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(gpui::px(3.)).h(gpui::px(16.)).rounded_sm().bg(hex(NEON_CYAN)))
                                .child(div().t_caption().text_color(hex(NEON_CYAN)).child("KEY.WEB"))
                                .child(
                                    div()
                                        .t_title()
                                        .font_weight(crate::theme::EMPHASIS)
                                        .text_color(hex(Chrome::BRIGHT))
                                        .child(t(cx, "remote.password_dialog")),
                                ),
                        )
                        .child(div().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote.password_rules")))
                        .child(field(first, "remote-password-eye-1"))
                        .child(field(second, "remote-password-eye-2"))
                        .children(warning.map(|key| div().t_small().text_color(hex(Chrome::WARNING)).child(t(cx, key))))
                        .children(
                            self.remote_page
                                .dialog_error
                                .clone()
                                .map(|e| div().t_small().text_color(hex(Chrome::ERROR)).copyable(e.clone()).child(e)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .when(password_set, |d| {
                                    d.child(action_button(
                                        "remote-remove-password",
                                        t(cx, "remote.remove_password"),
                                        cx.listener(|this, _: &ClickEvent, _, cx| {
                                            remote::remove_password(cx);
                                            this.remote_page.message = Some((t(cx, "remote.password_removed").to_string(), false));
                                            this.close_password_dialog(cx);
                                        }),
                                    ))
                                })
                                .child(div().flex_1())
                                .child(action_button(
                                    "remote-password-cancel",
                                    t(cx, "remote.cancel"),
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.close_password_dialog(cx)),
                                ))
                                .child(action_button(
                                    "remote-save-password",
                                    if saving { t(cx, "remote.saving") } else { t(cx, "remote.save_password") },
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if !this.remote_page.saving {
                                            this.save_remote_password(cx)
                                        }
                                    }),
                                )),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Begin downloading a voice model: the fetch runs on a background thread while a ticker task
    /// re-renders the progress bar, and when it finishes voice turns itself on.
    fn start_voice_download(&mut self, model: &'static voice::Model, cx: &mut Context<Self>) {
        if self.remote_page.voice_dl.is_some() {
            return;
        }
        let dl = VoiceDl {
            model_id: model.id,
            done: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(model.bytes.max(1))),
            finished: Arc::new(Mutex::new(None)),
        };
        let (done, total, finished) = (dl.done.clone(), dl.total.clone(), dl.finished.clone());
        self.remote_page.voice_dl = Some(dl);
        self.remote_page.voice_error = None;
        cx.notify();

        cx.background_executor()
            .spawn(async move {
                let result = voice::download_model(model, |d, t| {
                    done.store(d, Ordering::Relaxed);
                    total.store(t.max(1), Ordering::Relaxed);
                });
                *finished.lock().unwrap_or_else(|e| e.into_inner()) = Some(result.map_err(|e| e.to_string()));
            })
            .detach();

        cx.spawn(async move |page, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let stop = page.update(cx, |wb, cx| {
                let outcome = wb.remote_page.voice_dl.as_ref().and_then(|d| d.finished.lock().unwrap_or_else(|e| e.into_inner()).take());
                match outcome {
                    Some(result) => {
                        wb.remote_page.voice_dl = None;
                        match result {
                            Ok(()) => {
                                super::voice_input::refresh_installed();
                                remote::refresh_voice(cx);
                            }
                            Err(err) => wb.remote_page.voice_error = Some(err),
                        }
                        cx.notify();
                        true
                    }
                    None => {
                        // Only the Remote page and the status bar's mic setup show the bar; don't redraw the whole workbench
                        // several times a second while the user is on a terminal.
                        if wb.page == Some(super::Page::Remote) || wb.voice_setup_open() {
                            cx.notify();
                        }
                        false
                    }
                }
            });
            if !matches!(stop, Ok(false)) {
                break;
            }
        })
        .detach();
    }

    /// The voice-to-text card: pick a model, download it (with a progress bar), and voice input
    /// becomes available on the remote page. Models are small, pinned, and verified on download.
    pub(super) fn render_voice_card(&self, cx: &mut Context<Self>) -> Div {
        let muted = |text: String| div().t_small().text_color(hex(Chrome::MUTED)).child(text);
        let mut body = card("VOX.STT", t(cx, "remote.voice.title")).child(muted(t(cx, "remote.voice.intro").to_string()));
        // Nothing to download when this build or this processor cannot transcribe: say why instead.
        if let Some(reason) = voice::unavailable() {
            let key = match reason {
                voice::Unavailable::NotBuilt => "remote.voice.not_built",
                voice::Unavailable::Cpu => "remote.voice.cpu_unsupported",
            };
            return body.child(div().t_small().text_color(hex(Chrome::WARNING)).child(t(cx, key)));
        }
        for model in voice::MODELS {
            let installed = voice::model_present(model);
            let mb = tf(cx, "remote.voice.size", &[("mb", &((model.bytes + 500_000) / 1_000_000).to_string())]);
            let name = if model.id == "small" { t(cx, "remote.voice.small") } else { t(cx, "remote.voice.turbo") };
            let recommended = model.id == voice::DEFAULT_MODEL;
            let dl = self.remote_page.voice_dl.as_ref().filter(|d| d.model_id == model.id);
            let right = if let Some(d) = dl {
                let done = d.done.load(Ordering::Relaxed);
                let total = d.total.load(Ordering::Relaxed).max(1);
                let pct = done.saturating_mul(100).checked_div(total).unwrap_or(0).min(100);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(gpui::px(170.))
                    .child(div().t_caption().text_color(hex(NEON_CYAN)).child(tf(
                        cx,
                        "remote.voice.downloading",
                        &[("pct", &pct.to_string())],
                    )))
                    .child(
                        div()
                            .w(gpui::px(170.))
                            .h(gpui::px(6.))
                            .rounded_full()
                            .bg(hex(0x0b0e11))
                            .child(div().h(gpui::px(6.)).rounded_full().bg(hex(NEON_CYAN)).w(gpui::px(170.0 * pct as f32 / 100.0))),
                    )
            } else if installed {
                // Installed: which one is used, make another the default, or delete it.
                let in_use = voice::installed_model().is_some_and(|m| m.id == model.id);
                let m = model;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(if in_use {
                        div().t_small().text_color(hex(NEON_GREEN)).child(format!("✓ {}", t(cx, "remote.voice.in_use"))).into_any_element()
                    } else {
                        action_button(
                            gpui::SharedString::from(format!("voice-default-{}", model.id)),
                            t(cx, "remote.voice.make_default"),
                            cx.listener(move |_, _: &ClickEvent, _, cx| {
                                crate::settings::update_settings(cx, move |s| s.voice.model = Some(m.id.to_string()));
                                voice::set_preferred_model(Some(m.id));
                                remote::refresh_voice(cx);
                                cx.notify();
                            }),
                        )
                        .into_any_element()
                    })
                    .child(action_button(
                        gpui::SharedString::from(format!("voice-remove-{}", model.id)),
                        t(cx, "remote.voice.delete"),
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Err(err) = voice::remove_model(m) {
                                this.remote_page.voice_error = Some(err.to_string());
                            }
                            super::voice_input::refresh_installed();
                            remote::refresh_voice(cx);
                            cx.notify();
                        }),
                    ))
            } else if self.remote_page.voice_dl.is_some() {
                // Another model is downloading; don't offer a second one that would just no-op.
                div().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote.voice.download"))
            } else {
                let m = model;
                div().child(action_button(
                    gpui::SharedString::from(format!("voice-dl-{}", model.id)),
                    t(cx, "remote.voice.download"),
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.start_voice_download(m, cx)),
                ))
            };
            // The name wraps and the buttons keep their size: in the status bar's narrow popover a
            // long name in Korean or Japanese pushed them out of the box.
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_x_2()
                                    .child(div().min_w_0().t_body().text_color(hex(Chrome::BRIGHT)).child(name))
                                    .when(recommended, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .px_1p5()
                                                .rounded_md()
                                                .t_caption()
                                                .whitespace_nowrap()
                                                .bg(hex(NEON_GREEN).opacity(0.15))
                                                .text_color(hex(NEON_GREEN))
                                                .child(t(cx, "remote.voice.recommended")),
                                        )
                                    }),
                            )
                            .child(muted(mb)),
                    )
                    .child(right.flex_none().whitespace_nowrap()),
            );
        }
        // The language prompts are spoken in: detection is often wrong for a short prompt.
        let current = settings(cx).voice.language;
        let mut languages = div().flex().flex_wrap().gap_1();
        for language in crate::settings::VoiceLanguage::ALL {
            languages = languages.child(crate::ui::chip(
                gpui::SharedString::from(format!("voice-lang-{language:?}")),
                t(cx, language.label_key()),
                current == language,
                move |_, _, cx| {
                    crate::settings::update_settings(cx, move |s| s.voice.language = language);
                    remote::refresh_voice(cx);
                },
            ));
        }
        // The chips go under the label, wrapping: five of them never fit beside it in the popover.
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .py_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().t_body().text_color(hex(Chrome::BRIGHT)).child(t(cx, "voice.language")))
                        .child(muted(t(cx, "voice.language_hint").to_string())),
                )
                .child(languages),
        );
        if let Some(err) = &self.remote_page.voice_error {
            body = body.child(div().t_small().text_color(hex(Chrome::ERROR)).copyable(err.clone()).child(err.clone()));
        }
        body
    }

    /// The Remote access page as a dashboard: a status panel with the address and its QR code,
    /// live counters, the security checks, the activity log, and the cards to set it up.
    /// The steps before remote access can be turned on, in order, each with what does it: Tailscale
    /// connected, HTTPS certificates on for the tailnet, a web password, and this machine's
    /// certificate (issued here: Tailscale would otherwise get it on the first request, slower
    /// than a start waits for).
    fn render_remote_setup(&mut self, tailscale: Option<&remote::tailscale::Status>, password_set: bool, cx: &mut Context<Self>) -> Div {
        let mono = crate::settings::terminal_font(cx);
        let connected = tailscale.map(|s| s.running && s.login.is_some() && s.dns_name.is_some());
        let https = connected.and_then(|c| c.then(|| tailscale.is_some_and(|s| s.https)));
        let certificate = https.and_then(|h| h.then(|| remote::certificate_ready(cx)));
        let job = cx.global::<remote::Remote>().certificate.clone();
        let host = tailscale.and_then(|s| s.dns_name.clone()).unwrap_or_default();
        let step = |n: usize, done: Option<bool>, label: String, sub: String, action: Option<gpui::AnyElement>| {
            let (mark, color) = match done {
                Some(true) => ("✓".to_string(), NEON_GREEN),
                Some(false) => (n.to_string(), NEON_AMBER),
                None => ("·".to_string(), Chrome::MUTED),
            };
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .w(gpui::px(16.))
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(hex(color))
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().t_body().text_color(hex(if done == Some(true) { Chrome::MUTED } else { Chrome::BRIGHT })).child(label))
                        .when(!sub.is_empty(), |d| d.child(div().t_small().text_color(hex(Chrome::MUTED)).child(sub)))
                        .when_some(action.filter(|_| done == Some(false)), |d, action| d.child(div().flex().child(action))),
                )
        };
        let tailscale_sub = if connected == Some(true) { host.clone() } else { String::new() };
        // Not connected: what is wrong and what helps, in place of the step's line.
        let help = tailscale.filter(|_| connected == Some(false)).map(|s| self.render_tailscale_help(s, false, cx).into_any_element());
        let admin = action_button("remote-setup-dns", t(cx, "remote.open_admin_dns"), |_, _, cx| cx.open_url(TAILSCALE_ADMIN_DNS));
        let password = action_button(
            "remote-setup-password",
            t(cx, "remote.setup.set_password"),
            cx.listener(|this, _: &ClickEvent, window, cx| this.open_password_dialog(window, cx)),
        );
        let (certificate_sub, issue) = match &job {
            remote::Certificate::Issuing => (t(cx, "remote.setup.cert_issuing").to_string(), None),
            remote::Certificate::Failed(why) => (
                super::remote_trouble::with_refusal_help(tf(cx, "remote.setup.cert_failed", &[("reason", why)]), why, cx),
                Some(action_button("remote-setup-cert", t(cx, "remote.setup.issue_cert"), |_, _, cx| remote::issue_certificate(cx))),
            ),
            remote::Certificate::Idle if certificate.is_none() => (t(cx, "remote.setup.cert_waiting").to_string(), None),
            remote::Certificate::Idle => (
                tf(cx, "remote.setup.cert_sub", &[("host", &host)]),
                Some(action_button("remote-setup-cert", t(cx, "remote.setup.issue_cert"), |_, _, cx| remote::issue_certificate(cx))),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(hex_alpha(NEON_AMBER, 0.3))
            .bg(hex_alpha(NEON_AMBER, 0.04))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().t_body().font_weight(gpui::FontWeight::SEMIBOLD).child(t(cx, "remote.setup.title")))
                    .child(action_button("remote-setup-recheck", t(cx, "remote.setup.recheck"), |_, _, cx| remote::refresh_tailscale(cx))),
            )
            .child(step(1, connected, t(cx, "remote.setup.tailscale").to_string(), tailscale_sub, help))
            .child(step(
                2,
                https,
                t(cx, "remote.setup.https").to_string(),
                t(cx, "remote.setup.https_sub").to_string(),
                Some(admin.into_any_element()),
            ))
            .child(step(
                3,
                Some(password_set),
                t(cx, "remote.sec.password").to_string(),
                t(cx, "remote.sec.password_sub").to_string(),
                Some(password.into_any_element()),
            ))
            .child(step(4, certificate, t(cx, "remote.setup.cert").to_string(), certificate_sub, issue.map(|b| b.into_any_element())))
    }

    pub(super) fn render_remote_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.remote_page.looked_up {
            self.remote_page.looked_up = true;
            remote::refresh_tailscale(cx);
            self.watch_tailscale_from_page(cx);
        }
        let prefs = settings(cx).remote.clone();
        let state = cx.global::<remote::Remote>();
        let phase = state.phase.clone();
        let tailscale = state.tailscale.clone();
        let password_set = state.password_set == Some(true);
        let hub = remote::hub(cx);
        let mono = crate::settings::terminal_font(cx);
        let muted = |text: String| div().t_small().text_color(hex(Chrome::MUTED)).child(text);
        let online = matches!(phase, Phase::On { .. });

        // ── Status panel ─────────────────────────────────────────────────────────────────
        let (word, color) = match &phase {
            Phase::Off => (t(cx, "remote.dash.offline"), Chrome::MUTED),
            Phase::Starting => (t(cx, "remote.dash.starting"), NEON_AMBER),
            Phase::On { .. } => (t(cx, "remote.dash.online"), NEON_GREEN),
            Phase::Failed(_) => (t(cx, "remote.dash.error"), Chrome::ERROR),
        };
        let detail = match &phase {
            Phase::Off => t(cx, "remote.off").to_string(),
            Phase::Starting => t(cx, "remote.starting").to_string(),
            Phase::On { .. } => t(cx, "remote.on").to_string(),
            Phase::Failed(problem) => match problem {
                // The help below says it, and says why.
                Problem::NotInstalled | Problem::NotRunning if prefs.enabled && tailscale.is_some() => String::new(),
                Problem::NotInstalled => t(cx, "remote.problem_not_installed").to_string(),
                Problem::NotRunning => t(cx, "remote.problem_not_running").to_string(),
                Problem::NoHttps => t(cx, "remote.problem_no_https").to_string(),
                Problem::NoPassword => t(cx, "remote.problem_no_password").to_string(),
                Problem::NeedsEnabling(_) => t(cx, "remote.problem_enable_serve").to_string(),
                Problem::Funnel => t(cx, "remote.problem_funnel").to_string(),
                Problem::PortTaken(port) => tf(cx, "remote.problem_port_taken", &[("port", &port.to_string())]),
                Problem::Other(text) => tf(cx, "remote.problem_other", &[("reason", text)]),
            },
        };
        let lamp = div().size(gpui::px(12.)).rounded_full().bg(hex(color)).when(online, |d| {
            d.shadow(vec![gpui::BoxShadow {
                inset: false,
                color: hex_alpha(NEON_GREEN, 0.75),
                offset: gpui::point(gpui::px(0.), gpui::px(0.)),
                blur_radius: gpui::px(12.),
                spread_radius: gpui::px(1.),
            }])
        });
        let mut status = div()
            .flex_1()
            .min_w(gpui::px(300.))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div().flex().items_center().gap_3().child(lamp).child(
                    div()
                        .font_family(mono.clone())
                        .text_size(gpui::px(30.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(hex(color))
                        .child(word),
                ),
            )
            .when(!detail.is_empty(), |d| d.child(div().t_body().text_color(hex(Chrome::BRIGHT)).child(detail)));
        if let Phase::On { url } = &phase {
            let (copy, open) = (url.clone(), url.clone());
            status = status.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(hex_alpha(NEON_CYAN, 0.35))
                    .bg(hex_alpha(NEON_CYAN, 0.06))
                    .child(div().font_family(mono.clone()).text_color(hex(NEON_CYAN)).child("›"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .t_body()
                            .text_color(hex(NEON_CYAN))
                            .child(url.clone()),
                    )
                    .child(action_button("remote-copy", t(cx, "remote.copy"), move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()))
                    }))
                    .child(action_button("remote-open", t(cx, "remote.open"), move |_, _, cx| cx.open_url(&open))),
            );
        }
        match &phase {
            Phase::Failed(Problem::NeedsEnabling(url)) => {
                let url = url.clone();
                status = status.child(
                    div().child(action_button("remote-enable-serve", t(cx, "remote.enable_serve"), move |_, _, cx| cx.open_url(&url))),
                );
            }
            Phase::Failed(Problem::NoHttps) => {
                status = status
                    .child(div().child(action_button("remote-admin-dns", t(cx, "remote.open_admin_dns"), |_, _, cx| {
                        cx.open_url(TAILSCALE_ADMIN_DNS)
                    })))
                    .child(muted(t(cx, "remote.https_note").to_string()));
            }
            Phase::Failed(Problem::Other(said)) => {
                if let Some(help) = super::remote_trouble::refusal_help(said, cx) {
                    status = status.child(help);
                }
            }
            Phase::Failed(Problem::NotInstalled | Problem::NotRunning) if prefs.enabled => {
                if let Some(found) = tailscale.as_ref() {
                    status = status.child(self.render_tailscale_help(found, true, cx));
                }
            }
            _ => {}
        }
        // Off: what turning it on takes, step by step. The switch turns it on only once every
        // step is done (off it always turns).
        let ready = remote::ready_to_turn_on(cx);
        let on = prefs.enabled;
        if !on {
            status = status.child(self.render_remote_setup(tailscale.as_ref(), password_set, cx));
        }
        status = status.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .pt_1()
                .child(
                    switch(
                        "remote-enabled",
                        on,
                        cx.listener(move |_, _: &ClickEvent, _, cx| {
                            if on {
                                remote::set_enabled(false, cx);
                            } else if ready {
                                remote::set_enabled(true, cx);
                            }
                        }),
                    )
                    .when(!on && !ready, |d| d.opacity(0.4).cursor_default()),
                )
                .child(
                    div().flex().flex_col().child(div().t_body().text_color(hex(Chrome::BRIGHT)).child(t(cx, "remote.enable"))).child(
                        muted(if on || ready { t(cx, "remote.enable_hint") } else { t(cx, "remote.enable_needs_setup") }.to_string()),
                    ),
                ),
        );
        let mut hero = div().flex().flex_wrap().gap_6().items_start().child(status);
        if let Phase::On { url } = &phase {
            let hint = t(cx, "remote.qr_hint");
            hero = hero.child(self.remote_qr(url, hint));
        }
        let hero = card("SYS.LINK", t(cx, "page.remote")).child(muted(t(cx, "remote.intro").to_string())).child(hero);

        // ── Counters ─────────────────────────────────────────────────────────────────────
        let (panes, waiting) = self.remote_panes().fold((0, 0), |(n, w), (_, p)| (n + 1, w + p.read(cx).status.needs_user() as usize));
        let devices_now = hub.as_ref().map_or(0, |h| h.devices().len());
        let pages_now = hub.as_ref().map_or(0, |h| h.viewers());
        let ts_value = match &tailscale {
            Some(s) if s.running => t(cx, "remote.dash.ts_on").to_string(),
            Some(s) if s.installed => t(cx, "remote.dash.ts_off").to_string(),
            Some(_) => t(cx, "remote.dash.ts_missing").to_string(),
            None => "…".to_string(),
        };
        let ts_sub = tailscale.as_ref().and_then(|s| s.dns_name.clone()).unwrap_or_default();
        let stat = |code: &'static str, label: &str, value: String, sub: String, accent: u32| {
            div()
                .flex_1()
                .min_w(gpui::px(150.))
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(hex_alpha(accent, 0.3))
                .bg(hex(PANEL))
                .child(div().font_family(mono.clone()).t_caption().text_color(hex(accent)).child(format!("{code} · {label}")))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(gpui::px(24.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(hex(Chrome::BRIGHT))
                        .child(value),
                )
                .child(div().t_caption().truncate().text_color(hex(Chrome::MUTED)).copyable(sub.clone()).child(sub))
        };
        let stats = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(stat(
                "DEV",
                t(cx, "remote.dash.devices"),
                devices_now.to_string(),
                t(cx, "remote.dash.devices_sub").to_string(),
                NEON_CYAN,
            ))
            .child(stat("WEB", t(cx, "remote.dash.pages"), pages_now.to_string(), t(cx, "remote.dash.pages_sub").to_string(), NEON_CYAN))
            .child(stat(
                "TTY",
                t(cx, "remote.dash.sessions"),
                panes.to_string(),
                tf(cx, "remote.dash.waiting", &[("n", &waiting.to_string())]),
                if waiting > 0 { NEON_AMBER } else { NEON_CYAN },
            ))
            .child(stat(
                "NET",
                "Tailscale",
                ts_value,
                ts_sub,
                if tailscale.as_ref().is_some_and(|s| s.running) { NEON_GREEN } else { Chrome::MUTED },
            ));

        // ── Security checks ──────────────────────────────────────────────────────────────
        let login = tailscale.as_ref().and_then(|s| s.login.clone());
        let check = |ok: Option<bool>, label: String, sub: String| {
            let (mark, color) = match ok {
                Some(true) => ("✓", NEON_GREEN),
                Some(false) => ("✗", Chrome::ERROR),
                None => ("·", Chrome::MUTED),
            };
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .w(gpui::px(16.))
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(hex(color))
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().t_body().text_color(hex(Chrome::BRIGHT)).child(label))
                        .when(!sub.is_empty(), |d| d.child(muted(sub))),
                )
        };
        let security = card("SEC.LAYERS", t(cx, "remote.sec.title"))
            .child(check(
                login.as_ref().map(|_| true),
                t(cx, "remote.sec.identity").to_string(),
                login.clone().unwrap_or_else(|| t(cx, "remote.ts_stopped").to_string()),
            ))
            .child(check(Some(password_set), t(cx, "remote.sec.password").to_string(), t(cx, "remote.sec.password_sub").to_string()))
            .child(check(
                tailscale.as_ref().map(|s| s.https),
                t(cx, "remote.sec.https").to_string(),
                tailscale.as_ref().and_then(|s| s.dns_name.clone()).unwrap_or_default(),
            ))
            .child(check(online.then_some(true), t(cx, "remote.sec.private").to_string(), t(cx, "remote.sec.private_sub").to_string()))
            .child(check(
                Some(true),
                t(cx, "remote.sec.local").to_string(),
                match hub.as_ref().map(|h| &h.endpoint) {
                    #[cfg(unix)]
                    Some(remote::conn::Endpoint::Unix(_)) => t(cx, "remote.sec.local_socket").to_string(),
                    Some(_) => t(cx, "remote.sec.local_secret").to_string(),
                    None => "127.0.0.1".to_string(),
                },
            ));

        // ── Activity log and devices ─────────────────────────────────────────────────────
        let mut activity = card("LOG.ACCESS", t(cx, "remote.log"));
        match &hub {
            None => activity = activity.child(muted(t(cx, "remote.devices_off").to_string())),
            Some(hub) => {
                let now = crate::ui::now_ms();
                let devices = hub.devices();
                if devices.is_empty() {
                    activity = activity.child(muted(t(cx, "remote.devices_none").to_string()));
                }
                for (device, idle) in devices {
                    activity = activity.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(gpui::px(7.)).rounded_full().bg(hex(NEON_GREEN)))
                            .child(div().flex_1().t_body().child(device))
                            .child(
                                div()
                                    .t_small()
                                    .text_color(hex(Chrome::MUTED))
                                    .child(crate::ui::relative_time(now, now.saturating_sub(idle.as_millis() as u64))),
                            ),
                    );
                }
                let mut lines =
                    div().flex().flex_col().gap_1().p_3().rounded_md().bg(hex(0x0b0e11)).border_1().border_color(hex(Chrome::BORDER));
                let log = hub.log();
                if log.is_empty() {
                    lines = lines.child(
                        div().font_family(mono.clone()).t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "remote.dash.no_events")),
                    );
                }
                for entry in log.iter().take(14) {
                    let warn = matches!(entry.what, "remote.log.wrong_password" | "remote.log.locked" | "remote.log.refused_login");
                    lines = lines.child(
                        div()
                            .flex()
                            .gap_2()
                            .font_family(mono.clone())
                            .t_small()
                            .child(
                                div()
                                    .w(gpui::px(80.))
                                    .flex_shrink_0()
                                    .text_color(hex(Chrome::MUTED))
                                    .child(crate::ui::relative_time(now, entry.at_ms)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(hex(if warn { Chrome::ERROR } else { NEON_GREEN }))
                                    .child(t(cx, entry.what)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(hex(Chrome::MUTED))
                                    .child(format!("{} · {}", entry.login, entry.device)),
                            ),
                    );
                }
                // Locked by wrong passwords: maybe by someone else on purpose. The owner, here at
                // the Mac, can lift it.
                if let Some(left) = hub.locked_for() {
                    let minutes = left.as_secs().div_ceil(60).max(1).to_string();
                    let unlock = hub.clone();
                    activity = activity.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(hex_alpha(Chrome::ERROR, 0.5))
                            .child(div().flex_1().min_w(gpui::px(200.)).t_body().text_color(hex(Chrome::ERROR)).child(tf(
                                cx,
                                "remote.locked_now",
                                &[("minutes", &minutes)],
                            )))
                            .child(action_button("remote-unlock", t(cx, "remote.unlock"), move |_, _, cx| {
                                unlock.unlock();
                                cx.refresh_windows();
                            })),
                    );
                }
                activity = activity.child(lines).child(div().child(action_button(
                    "remote-sign-out-all",
                    t(cx, "remote.sign_out_all"),
                    |_, _, cx| remote::sign_out_everywhere(cx),
                )));
            }
        }

        // ── Web password: its state as a button; setting it happens in a popup ─────────────
        let (badge, badge_color) = if password_set {
            (format!("✓  {}", t(cx, "remote.password_is_set")), NEON_GREEN)
        } else {
            (format!("!  {}", t(cx, "remote.password_not_set")), NEON_AMBER)
        };
        let mut password = card("KEY.WEB", t(cx, "remote.password")).child(muted(t(cx, "remote.password_intro").to_string())).child(
            div()
                .id("remote-password-state")
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_3()
                .rounded_md()
                .cursor_pointer()
                .border_1()
                .border_color(hex_alpha(badge_color, 0.55))
                .bg(hex_alpha(badge_color, 0.08))
                .hover(|s| s.bg(hex_alpha(badge_color, 0.16)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_password_dialog(window, cx)))
                .child(
                    div().font_family(mono.clone()).t_body().font_weight(gpui::FontWeight::BOLD).text_color(hex(badge_color)).child(badge),
                )
                .child(div().t_small().text_color(hex(badge_color)).child(if password_set {
                    t(cx, "remote.password_change")
                } else {
                    t(cx, "remote.password_set_now")
                })),
        );
        if let Some((text, error)) = &self.remote_page.message {
            password = password.child(
                div().t_small().text_color(hex(if *error { Chrome::ERROR } else { NEON_GREEN })).copyable(text.clone()).child(text.clone()),
            );
        }

        // ── From another device ──────────────────────────────────────────────────────────
        let login_text = login.unwrap_or_else(|| "—".into());
        let url = match &phase {
            Phase::On { url } => Some(url.clone()),
            _ => None,
        };
        let step = |n: &str, text: String| {
            div()
                .flex()
                .gap_2()
                .t_small()
                .child(
                    div()
                        .flex_shrink_0()
                        .size(gpui::px(20.))
                        .rounded_md()
                        .border_1()
                        .border_color(hex_alpha(NEON_CYAN, 0.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(mono.clone())
                        .t_caption()
                        .text_color(hex(NEON_CYAN))
                        .child(n.to_string()),
                )
                .child(div().flex_1().min_w_0().pt(gpui::px(2.)).child(text))
        };
        let guide = card("OPS.CONNECT", t(cx, "remote.howto"))
            .child(step("1", t(cx, "remote.howto_install").to_string()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .pl(gpui::px(28.))
                    .child(action_button("remote-app-store", "App Store", |_, _, cx| cx.open_url(TAILSCALE_IOS)))
                    .child(action_button("remote-play-store", "Google Play", |_, _, cx| cx.open_url(TAILSCALE_ANDROID)))
                    .child(action_button("remote-other-download", t(cx, "remote.howto_other_devices"), |_, _, cx| {
                        cx.open_url(TAILSCALE_DOWNLOAD)
                    })),
            )
            .child(step("2", tf(cx, "remote.howto_account", &[("login", &login_text)])))
            .child(step(
                "3",
                match &url {
                    Some(url) => tf(cx, "remote.howto_open", &[("url", url)]),
                    None => t(cx, "remote.howto_open_later").to_string(),
                },
            ))
            .child(step("4", t(cx, "remote.howto_password").to_string()));

        // ── Options ──────────────────────────────────────────────────────────────────────
        // Keeping the Mac awake is done with `caffeinate`: elsewhere there is no such option (Settings →
        // General's Prevent sleep covers it).
        let options = card("CFG.OPTIONS", t(cx, "remote.options"))
            .when(cfg!(target_os = "macos"), |card| {
                card.child(row_with_hint(
                    t(cx, "remote.keep_awake"),
                    t(cx, "remote.keep_awake_hint"),
                    switch("remote-keep-awake", prefs.keep_awake, move |_, _, cx| {
                        update_settings(cx, |s| s.remote.keep_awake = !s.remote.keep_awake);
                        // Takes effect now: restarting re-reads it (and keeps the password, not the sessions).
                        if settings(cx).remote.enabled {
                            remote::start(cx);
                        }
                    }),
                ))
            })
            .child(row_with_hint(
                t(cx, "remote.folder"),
                &tf(cx, "remote.folder_hint", &[("path", &format!("~/{}", remote::folders::ROOT_NAME))]),
                action_button("remote-open-folder", t(cx, "remote.folder_open"), |_, _, _| {
                    if let Some(root) = remote::folders::root() {
                        let _ = std::fs::create_dir_all(&root);
                        crate::platform::open_folder(&root);
                    }
                }),
            ))
            .child(row_with_hint(
                t(cx, "remote.disable"),
                t(cx, "remote.disable_hint"),
                action_button(
                    "remote-disable-feature",
                    t(cx, "remote.disable"),
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        remote::set_feature(false, cx);
                        // Straight to where it comes back on.
                        this.page = Some(super::Page::Settings);
                        this.settings_section = super::settings_page::SettingsSection::General;
                        cx.notify();
                    }),
                ),
            ));

        let voice_card = self.render_voice_card(cx);

        // Two columns where there is room, one otherwise.
        let column = || div().flex_1().min_w(gpui::px(340.)).flex().flex_col().gap_4();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(hero)
            .child(stats)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .items_start()
                    .child(column().child(security).child(options))
                    .child(column().child(activity).child(voice_card))
                    .child(column().child(password).child(guide)),
            )
            .child(muted(tf(cx, "remote.warning", &[("login", &login_text)])))
    }
}

/// The dashboard's colours: phosphor green for what is live, cyan for the network, amber for
/// what waits, on a panel a shade off the background.
pub(super) const NEON_GREEN: u32 = 0x3dff9a;
const NEON_CYAN: u32 = 0x35d4e8;
const NEON_AMBER: u32 = 0xffb340;
const PANEL: u32 = 0x12171c;

/// A dashboard card: a code label in the network colour beside its title, on a framed panel.
fn card(code: &'static str, title: impl Into<gpui::SharedString>) -> Div {
    div().flex().flex_col().gap_3().p_4().rounded_lg().border_1().border_color(hex_alpha(NEON_CYAN, 0.22)).bg(hex(PANEL)).child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .pb_2()
            .border_b_1()
            .border_color(hex_alpha(NEON_CYAN, 0.12))
            .child(div().w(gpui::px(3.)).h(gpui::px(14.)).rounded_sm().bg(hex(NEON_CYAN)))
            .child(div().t_caption().text_color(hex(NEON_CYAN)).child(code))
            .child(div().t_body().font_weight(crate::theme::EMPHASIS).text_color(hex(Chrome::BRIGHT)).child(title.into())),
    )
}

/// A tab's split as the page is told it.
fn layout_info(node: &super::PaneNode<super::Pane>, cx: &gpui::App) -> crate::remote::snapshot::LayoutInfo {
    use crate::remote::snapshot::LayoutInfo;
    match node {
        super::PaneNode::Leaf(pane) => LayoutInfo::Pane(pane.read(cx).pane_id),
        super::PaneNode::Split { axis, children, sizes } => LayoutInfo::Split {
            down: *axis == super::Axis::Vertical,
            sizes: sizes.clone(),
            children: children.iter().map(|child| layout_info(child, cx)).collect(),
        },
    }
}
