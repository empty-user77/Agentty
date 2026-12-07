//! Remote mode: working in another Agentty (on another device of the same Tailscale account)
//! through that Agentty's remote access, instead of in this computer's own workspaces.
//!
//! It opens either in the window it is started from, switching with local mode by the status bar's
//! button, or in a window of its own (`window`), which has no local mode to switch to. Which one is
//! a setting (`RemoteModeWindow`), asked at the start by default.
//!
//! In a window's remote mode the local workspaces keep running; remote streams stop while local
//! mode is in front (`RemoteView::set_shown`). The window shows only the remote side and none of
//! the local workbench's shortcuts, so nothing typed or pressed reaches a local terminal the user
//! can't see. What a local terminal asks still shows (the waiting banner, notifications), and going
//! to it brings local mode back (`leave_remote_mode`).

mod chat;
mod link;
mod terminal;
mod view;
mod window;

use super::Workbench;
use gpui::{div, prelude::*, px, AnyElement, App, ClickEvent, Context, Entity, MouseButton, MouseDownEvent, Window};
use view::Link;
pub use view::RemoteView;
pub use window::drop_on_window;

use crate::i18n::{t, tf};
use crate::settings::{settings, RemoteModeWindow};
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::TypeScale;

/// The status bar's fill in remote mode: unlike anything the local window shows.
const REMOTE_BAR: u32 = 0x6941c6;

#[derive(Default)]
pub struct RemoteMode {
    /// Remote mode is in front.
    pub active: bool,
    view: Option<Entity<RemoteView>>,
    /// Asking where remote mode opens (this window or a new one).
    choosing: bool,
}

impl Workbench {
    pub(super) fn remote_mode_active(&self) -> bool {
        self.remote_mode.active
    }

    /// The local status bar's button: into remote mode, where the setting says, or asks.
    fn start_remote_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A remote window already open is the one to go to.
        if window::focus_open(cx) {
            return;
        }
        // Connected in this window already: straight back to it.
        if self.remote_mode.view.as_ref().is_some_and(|v| !matches!(v.read(cx).link(), Link::None)) {
            self.toggle_remote_mode(window, cx);
            return;
        }
        match settings(cx).remote.mode_window {
            RemoteModeWindow::Same => self.toggle_remote_mode(window, cx),
            RemoteModeWindow::New => window::open(cx),
            RemoteModeWindow::Ask => {
                self.remote_mode.choosing = !self.remote_mode.choosing;
                cx.notify();
            }
        }
    }

    /// Switches this window between local mode and remote mode.
    pub(super) fn toggle_remote_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_mode.choosing = false;
        let active = !self.remote_mode.active;
        self.remote_mode.active = active;
        let view = match self.remote_mode.view.clone() {
            Some(view) => view,
            None => {
                let view = cx.new(|cx| RemoteView::new(window, cx));
                let workbench = cx.weak_entity();
                view.update(cx, |view, _| {
                    view.set_back(move |window, cx| {
                        let _ = workbench.update(cx, |this, cx| {
                            if this.remote_mode.active {
                                this.toggle_remote_mode(window, cx);
                            }
                        });
                    })
                });
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                self.remote_mode.view = Some(view.clone());
                view
            }
        };
        view.update(cx, |view, cx| view.set_shown(active, window, cx));
        if !active {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn close_remote_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.remote_mode.view.clone() {
            view.update(cx, |view, cx| view.close_front_tab(cx));
        }
    }

    /// Back to local mode, when remote mode is in front (a local terminal was asked for).
    pub(super) fn leave_remote_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote_mode.active {
            self.toggle_remote_mode(window, cx);
        }
    }

    /// Debug commands (`remote mode-connect <address>`, `remote mode-password <password>`, …),
    /// for this window's remote mode or else the remote window's.
    pub(super) fn debug_remote_mode(&mut self, what: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if what == "mode-window" {
            window::open(cx);
            return;
        }
        if what == "mode-snap" {
            window::debug(what, value, cx);
            return;
        }
        match self.remote_mode.view.clone().filter(|_| self.remote_mode.active) {
            Some(view) => view.update(cx, |view, cx| view.debug(what, value, window, cx)),
            None => window::debug(what, value, cx),
        }
    }

    /// Files dropped on the window in remote mode: sent to the other computer's pane under them,
    /// or a picture of a QR code on the connect page; nothing ever goes to a local terminal from here.
    pub(super) fn remote_mode_drop(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.remote_mode.view.clone() else { return };
        if view.update(cx, |view, cx| view.drop_files(at, paths.to_vec(), cx)) {
            return;
        }
        if let Some(path) = paths.iter().find(|p| view::is_picture(p)).cloned() {
            view.update(cx, |view, cx| view.take_picture(path, window, cx));
        }
    }

    /// The window in remote mode: a title bar, the remote side, and its status bar.
    pub(super) fn render_remote_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.remote_mode.view.clone().expect("remote mode has its view");
        let title = window_title(&view.read(cx).link(), cx);
        if title != self.native_title {
            window.set_window_title(&title);
            self.native_title = title.clone();
        }
        let back = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| this.toggle_remote_mode(window, cx));
        div()
            .id("workbench")
            .key_context("RemoteWorkbench")
            .track_focus(&self.focus_handle)
            // ⌘W (the menu's Close) closes the remote tab in front, as in local mode.
            .on_action(cx.listener(|this, _: &super::ClosePane, _, cx| this.close_remote_tab(cx)))
            .on_action(cx.listener(|this, _: &super::CloseTab, _, cx| this.close_remote_tab(cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(hex(Chrome::EDITOR))
            .text_color(hex(Chrome::FOREGROUND))
            .font_family(".SystemUIFont")
            .child(title_bar(&title, window))
            .child(div().flex_1().min_h_0().child(view.clone()))
            .child(status_bar(view.read(cx), Some(Box::new(back)), cx))
            // What a local terminal asks still shows; a click goes back to it in local mode.
            .children(self.render_waiting_banner(cx))
            .children(self.render_toast(cx))
            .children(crate::platform::decorations::resize_edges(window))
            .into_any_element()
    }

    /// The local status bar's way into remote mode, saying which server it is connected to.
    /// There whether or not this computer's own remote access is in use: connecting to another
    /// Agentty needs nothing served from here.
    pub(super) fn render_remote_mode_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let link = self.remote_mode.view.as_ref().map(|v| v.read(cx).link()).or_else(|| window::link(cx));
        let connected = link.and_then(|link| match link {
            Link::Live(name) | Link::Offline(name) => Some(name),
            _ => None,
        });
        let choosing = self.remote_mode.choosing;
        let option = |id: &'static str, icon: &'static str, label: &'static str, new: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .flex()
                .items_center()
                .gap_2()
                .rounded_sm()
                .cursor_pointer()
                .text_color(hex(Chrome::FOREGROUND))
                .hover(|s| s.bg(hex(Chrome::HOVER)))
                .child(crate::ui::icon(icon, 13., hex(Chrome::FOREGROUND)))
                .child(t(cx, label))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.remote_mode.choosing = false;
                    if new {
                        window::open(cx);
                    } else {
                        this.toggle_remote_mode(window, cx);
                    }
                    cx.notify();
                }))
        };
        Some(
            div()
                .relative()
                .h_full()
                .flex_shrink_0()
                .child(
                    div()
                        .id("remote-mode-chip")
                        .h_full()
                        .px_1p5()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                        .on_click(cx.listener(|this, _, window, cx| this.start_remote_mode(window, cx)))
                        .child(crate::ui::icon("remote-desktop", 12., hex(if connected.is_some() { Chrome::BLUE } else { Chrome::MUTED })))
                        .child(match connected {
                            Some(name) => tf(cx, "remote_mode.connected_to", &[("name", &name)]),
                            None => t(cx, "remote_mode.chip").to_string(),
                        }),
                )
                .when(choosing, |d| {
                    d.child(
                        gpui::deferred(
                            crate::ui::popover()
                                .id("remote-mode-choose")
                                .occlude()
                                .absolute()
                                .bottom(px(super::chrome::STATUS_BAR_HEIGHT + 2.))
                                .right_0()
                                .p_1()
                                .min_w(px(200.))
                                .t_small()
                                .child(div().px_3().pt_1().pb_1p5().text_color(hex(Chrome::MUTED)).child(t(cx, "remote_mode.open_where")))
                                .child(option("remote-mode-here", "app-window", "remote_mode.open_here", false, cx))
                                .child(option("remote-mode-new", "picture-in-picture-2", "remote_mode.open_new", true, cx))
                                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                    this.remote_mode.choosing = false;
                                    cx.notify();
                                })),
                        )
                        .with_priority(3),
                    )
                })
                .into_any_element(),
        )
    }
}

/// "Remote mode — Studio", or just "Remote mode" before a server is chosen.
fn window_title(link: &Link, cx: &App) -> String {
    match link {
        Link::Live(name) | Link::Offline(name) | Link::Connecting(name) if !name.is_empty() => {
            tf(cx, "remote_mode.window_title", &[("name", name)])
        }
        _ => t(cx, "remote_mode.chip").to_string(),
    }
}

/// The title bar of a window in remote mode: its title, and the window's moves (the traffic lights
/// are drawn over it on macOS).
fn title_bar(title: &str, window: &Window) -> AnyElement {
    let client_side = crate::platform::decorations::client_side(window);
    if !cfg!(target_os = "macos") && !client_side {
        return div().into_any_element();
    }
    if let Some(ns) = crate::native::ns_window(window).filter(|_| !client_side) {
        crate::native::set_movable(ns, true);
    }
    div()
        .id("remote-title-bar")
        .h(px(super::chrome::TITLE_BAR_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .bg(hex(Chrome::ACTIVITY_BAR))
        .border_b_1()
        .border_color(hex(Chrome::BORDER))
        .t_small()
        .text_color(hex(Chrome::MUTED))
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, window: &mut Window, _: &mut App| {
            if event.click_count == 2 {
                window.titlebar_double_click();
                if client_side {
                    window.zoom_window();
                }
            } else if client_side {
                window.start_window_move();
            }
        })
        .child(crate::ui::icon("remote-desktop", 13., hex(REMOTE_BAR)))
        .child(title.to_string())
        .into_any_element()
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The status bar in remote mode, in a colour of its own: that it is remote mode, which server,
/// how the connection is, the focused terminal there, and (`back`) the way to local mode.
fn status_bar(view: &RemoteView, back: Option<OnClick>, cx: &App) -> AnyElement {
    let ink = Chrome::ON_ACCENT;
    let (dot, state) = match view.link() {
        Link::Live(name) => (Chrome::SUCCESS, tf(cx, "remote_mode.connected_to", &[("name", &name)])),
        Link::Offline(name) => {
            (Chrome::WARNING, format!("{} · {}", tf(cx, "remote_mode.connected_to", &[("name", &name)]), t(cx, "remote_mode.offline")))
        }
        Link::Connecting(_) => (Chrome::MUTED, t(cx, "remote_mode.connecting").to_string()),
        Link::None => (Chrome::MUTED, t(cx, "remote_mode.chip").to_string()),
    };
    let host = view.host();
    let focused = view.focused_session();
    div()
        .h(px(super::chrome::STATUS_BAR_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .pl_2()
        .pr_1p5()
        .bg(hex(REMOTE_BAR))
        .t_small()
        .text_color(hex_alpha(ink, 0.85))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hex(ink))
                .child(crate::ui::icon("remote-desktop", 12., hex(ink)))
                .child(div().size(px(7.)).rounded_full().border_1().border_color(hex(ink)).bg(hex(dot)))
                .child(state),
        )
        .children(host.map(|host| div().flex_shrink_1().min_w_0().px_1p5().truncate().child(host)))
        .children(focused.map(|session| {
            div()
                .flex_shrink_0()
                .px_1p5()
                .flex()
                .items_center()
                .gap_1p5()
                .child(crate::brand::avatar_colored(&session.tool, 12.))
                .child(session.status)
        }))
        .child(div().flex_1())
        .children(back.map(|back| {
            div()
                .id("remote-mode-local")
                .flex_shrink_0()
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .hover(|s| s.bg(hex_alpha(0x000000, 0.18)))
                .on_click(back)
                .child(crate::ui::icon("laptop", 12., hex(ink)))
                .child(t(cx, "remote_mode.switch_local"))
        }))
        .into_any_element()
}
