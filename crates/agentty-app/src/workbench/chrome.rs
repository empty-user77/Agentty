//! Title bar, activity bar, side bar (workspaces / local sessions), tab strip, launcher and status bar.

use super::session_list::session_key;
use super::{other_agent, LaunchTarget, Page, RenameTarget, SessionFilter, SidePanel, Workbench, Workspace};
use crate::context_menu::Copyable;
use crate::i18n::{t, tf};
use crate::launch::{LaunchChoice, PaneKind};
use crate::settings::settings;
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::TypeScale;
use crate::ui::{action_button, chip, hint, icon, icon_only, icon_only_sized, menu_item, now_ms, popover, relative_time, tilde, IconSize};
use agentty_bridge::model::Agent;
use gpui::{
    div, prelude::*, px, AnyElement, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString, Window,
};

type WindowAction = Box<dyn Fn(&mut Workbench, &mut Window, &mut Context<Workbench>)>;
type ViewAction = Box<dyn Fn(&mut Workbench, &mut Context<Workbench>)>;

pub const TITLE_BAR_HEIGHT: f32 = 36.;
/// Links shown under the start page.
const RELEASES_URL: &str = "https://github.com/empty-user77/Agentty/releases";
const GITHUB_URL: &str = "https://github.com/empty-user77/Agentty";
const AUTHOR_URL: &str = "https://raylee.app";
/// Where to read how to install the agent CLIs Agentty is built around.
pub(super) const CLAUDE_INSTALL_URL: &str = "https://code.claude.com/docs/en/quickstart";
pub(super) const CODEX_INSTALL_URL: &str = "https://learn.chatgpt.com/docs/codex/cli#getting-started";
const COPYRIGHT_YEAR: &str = "2026";
pub const ACTIVITY_BAR_WIDTH: f32 = 48.;
const TAB_HEIGHT: f32 = 35.;
/// A tab is shorter than the strip: the one in front stands on the content below it as a card.
pub(super) const TAB_CARD_HEIGHT: f32 = 29.;
/// The same in the title bar: taller, its label lifted by [`TITLE_TAB_LIFT`], so the labels sit on
/// the bar's middle line with the window buttons and the sidebar toggle.
const TITLE_TAB_CARD_HEIGHT: f32 = 33.;
/// A card standing on the bar's bottom edge has its middle line below the bar's by half the room above
/// it: lifting the label by all of that room puts it back on the bar's.
const TITLE_TAB_LIFT: f32 = TITLE_BAR_HEIGHT - TITLE_TAB_CARD_HEIGHT;

/// The strip's tabs in order, for the thin line between two that are not in front.
#[derive(Default)]
pub(super) struct TabRun {
    /// The tab before is neither in front nor under the pointer.
    plain_before: bool,
    /// The strip is in the title bar (its labels line up with the window buttons).
    in_title_bar: bool,
}
pub const STATUS_BAR_HEIGHT: f32 = 26.;
/// The pull request and the subagents on a card open on ⌘-click only; a plain click belongs to the card.
pub(super) const PR_LINK_HINT: &str = "⌘ click → open";

/// What the tooltip of a card's "same files" line says: a line per pull request with the files
/// both change, the ones not named counted.
fn overlap_told(overlaps: &[agentty_bridge::github::Overlap]) -> String {
    overlaps
        .iter()
        .map(|other| {
            let rest = other.count.saturating_sub(other.files.len());
            let files = other.files.join(", ");
            let files = if rest > 0 { format!("{files} +{rest}") } else { files };
            format!("#{} {} — {files}", other.number, other.title)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
/// How close to the sidebar's edge a dragged card has to come for the list to scroll, and how far
/// it scrolls per tick at the very edge.
const DRAG_EDGE: f32 = 44.;
const DRAG_SCROLL_STEP: f32 = 12.;
const DRAG_SCROLL_TICK: std::time::Duration = std::time::Duration::from_millis(30);
/// The start page: a column this wide, with as many launch cards to a row as fit (four at most).
const WELCOME_WIDTH: f32 = 920.;
const WELCOME_CARD_MIN_WIDTH: f32 = 190.;
const WELCOME_RECENT: usize = 6;
/// How far a workspace listed under a parent is moved in, per level.
const NEST_INDENT: f32 = 14.;
/// The sidebar's header drops its title under this width, where it no longer fits whole.
const TITLE_FROM_WIDTH: f32 = 216.;
/// A sleeping workspace's card: faded enough to read as not running, still legible.
const SLEEPING_OPACITY: f32 = 0.45;

/// What a colour swatch row colours.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColorTarget {
    Workspace(u64),
    Group(u64),
}

#[derive(Clone)]
pub struct DraggedWorkspace {
    pub id: u64,
    pub title: SharedString,
}

/// A tab of the active workspace being dragged (to reorder it or move it to another workspace).
#[derive(Clone)]
pub struct DraggedTab {
    pub workspace: u64,
    pub index: usize,
    pub title: SharedString,
}

#[derive(Clone)]
pub struct DraggedGroup {
    pub id: u64,
    pub title: SharedString,
}

pub struct DragPreview {
    pub title: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(hex(Chrome::ACCENT))
            .t_body()
            .text_color(hex(Chrome::ON_ACCENT))
            .shadow_lg()
            .child(self.title.clone())
    }
}

/// Icon-only button in the tab strip, with a delayed name + shortcut tooltip.
pub(super) fn header_icon(
    id: &'static str,
    glyph: &'static str,
    active: bool,
    tooltip: (&str, Option<&'static str>),
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .tooltip(crate::ui::Tooltip::text(tooltip.0.to_string(), tooltip.1))
        .flex_shrink_0()
        .my_auto()
        .size(px(crate::ui::ICON_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .when(active, |d| d.bg(hex(Chrome::SELECTED)))
        .hover(|s| s.bg(hex(Chrome::HOVER)))
        .on_click(on_click)
        .child(icon(glyph, IconSize::BUTTON, hex(if active { Chrome::BRIGHT } else { Chrome::FOREGROUND })))
}

/// Strip along the bottom of the start page holding its links.
const FOOTER_HEIGHT: f32 = 44.0;

/// Group headers are a single line of text, so their buttons are smaller than a toolbar's.
const GROUP_ICON_BUTTON: f32 = 20.0;
const GROUP_ICON: f32 = 12.0;

/// Aggregated AI state of a workspace for its sidebar row. The card shows no status word any
/// more, so only what it counts is left: panes waiting for the user, and panes in total.
struct WorkspaceSummary {
    attention: usize,
    panes: usize,
}

impl Workbench {
    fn summarize(&self, ws: &Workspace, cx: &gpui::App) -> WorkspaceSummary {
        let panes: Vec<_> = ws.tabs.iter().flat_map(|t| t.root.leaves()).collect();
        let attention = panes.iter().filter(|p| p.read(cx).attention).count();
        WorkspaceSummary { attention, panes: panes.len() }
    }

    /// Agentty's own title bar. macOS draws the traffic lights over it; Windows and Linux use the
    /// system title bar, except on Wayland (see `platform::decorations`), where this bar also
    /// moves the window and carries its buttons.
    pub(super) fn render_title_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let client_side = crate::platform::decorations::client_side(window);
        if !cfg!(target_os = "macos") && !client_side {
            return div().into_any_element();
        }
        let title = self.workspaces.get(self.active_workspace).map(|ws| self.workspace_title(ws, cx)).unwrap_or_default();
        // The unified header: the tabs move up here, next to the sidebar button, and the bar stops
        // being a row of its own. A plugin's workspace keeps its tabs with its own layout.
        let unified = self.unified_header(cx) && self.front_plugin_workspace(cx).filter(|_| self.page.is_none()).is_none();
        // With the tabs up here AppKit must not move the window on a drag: that drag is the tab's.
        // The bar's empty space moves the window itself (below).
        if let Some(ns) = crate::native::ns_window(window).filter(|_| !client_side) {
            crate::native::set_movable(ns, !unified);
        }
        div()
            .id("title-bar")
            .h(px(TITLE_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .when(!unified, |bar| bar.justify_center())
            .relative()
            .bg(hex(if unified { Chrome::TAB_INACTIVE } else { Chrome::ACTIVITY_BAR }))
            // With the tabs up here the edge is drawn under them (the tab in front covers it).
            .when(!unified, |bar| bar.border_b_1().border_color(hex(Chrome::BORDER)))
            .when(unified, |bar| bar.child(bottom_edge()))
            .t_small()
            .text_color(hex(Chrome::MUTED))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, _| {
                    if event.click_count == 2 {
                        this.title_drag_from = None;
                        // macOS only; Agentty's own frame maximises like a system title bar.
                        window.titlebar_double_click();
                        if client_side {
                            window.zoom_window();
                        }
                    } else if client_side {
                        window.start_window_move();
                    } else if unified {
                        // Not at once: a press on a button here is a click, not a move.
                        this.title_drag_from = Some(event.position);
                    }
                }),
            )
            .when(unified && !client_side, |bar| {
                bar.on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, window, _| {
                    let Some(from) = this.title_drag_from else { return };
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.title_drag_from = None;
                        return;
                    }
                    let moved = event.position - from;
                    if moved.x.abs() + moved.y.abs() > px(4.) {
                        this.title_drag_from = None;
                        if let Some(ns) = crate::native::ns_window(window) {
                            crate::native::perform_window_drag(ns);
                        }
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.title_drag_from = None))
            })
            .when(client_side, |bar| {
                bar.on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, _| window.show_window_menu(event.position))
            })
            .when(unified, |bar| {
                bar.child(self.render_unified_header(window, cx)).child(
                    // In line with the tabs, not over them: the strip's own buttons end where these start.
                    div()
                        .flex_shrink_0()
                        .pr_2()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.render_sync_button(cx))
                        .when(!self.notices_in_sidebar(cx), |d| d.child(self.render_notices_button(cx))),
                )
            })
            .when(!unified, |bar| bar.child(if title.is_empty() { "Agentty".to_string() } else { format!("{title} — Agentty") }))
            // Notifications live at the far right of the title bar, clear of everything else.
            .when(!client_side && !unified, |bar| {
                bar.child(
                    div()
                        .absolute()
                        .right(px(8.))
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        // The bell must not start a window move.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.render_sync_button(cx))
                        .when(!self.notices_in_sidebar(cx), |d| d.child(self.render_notices_button(cx))),
                )
            })
            .when(client_side, |bar| {
                let slot = self.slot;
                bar.child(
                    div()
                        .absolute()
                        .right(px(6.))
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        // Buttons must not start a window move.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.render_sync_button(cx))
                        .child(icon_only("window-minimize", "minus", |_, window, _| window.minimize_window()))
                        .child(icon_only("window-zoom", "square", |_, window, _| window.zoom_window()))
                        .child(icon_only(
                            "window-close",
                            "x",
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.persist(cx);
                                // Without a menu bar item, closing the main window ends Agentty.
                                if slot == 0 {
                                    cx.defer(crate::request_quit_asking);
                                } else if !this.ask_about_unsaved_files(crate::editor::AfterDiscard::CloseWindow, window, cx) {
                                    window.remove_window();
                                }
                            }),
                        )),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_activity_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.tour_target();
        // A window on another account names it on the account icon's tooltip (the blue dot).
        let account_label = self.window_account_label.clone();
        let item = move |id: &'static str,
                         glyph: &'static str,
                         active: bool,
                         tooltip: &'static str,
                         on_click: ViewAction,
                         cx: &mut Context<Self>| {
            // Panel titles are upper-case headings; the tooltip uses the menu names.
            let (key, shortcut) = match tooltip {
                "panel.workspaces" => ("menu.show_workspaces", crate::shortcuts::hint("show_workspaces", cx).unwrap_or("")),
                "panel.sessions" => ("menu.show_sessions", crate::shortcuts::hint("show_sessions", cx).unwrap_or("")),
                "page.git" => (tooltip, crate::shortcuts::hint("git", cx).unwrap_or("")),
                "page.flow" => (tooltip, crate::shortcuts::hint("flow", cx).unwrap_or("")),
                "page.monitoring" => (tooltip, crate::shortcuts::hint("monitoring", cx).unwrap_or("")),
                "page.extensions" => (tooltip, crate::shortcuts::hint("extensions", cx).unwrap_or("")),
                "page.plugins" => (tooltip, ""),
                "page.settings" => (tooltip, crate::shortcuts::hint("settings", cx).unwrap_or("")),
                _ => (tooltip, ""),
            };
            div()
                .id(id)
                .group(id)
                .when(!(id == "activity-account" && active), |d| {
                    let text = match (id, &account_label) {
                        ("activity-account", Some(label)) => format!("{} · {label}", t(cx, key)),
                        _ => t(cx, key).to_string(),
                    };
                    d.tooltip(crate::ui::Tooltip::text(text, (!shortcut.is_empty()).then_some(shortcut)))
                })
                .w_full()
                .h(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_l_2()
                .border_color(if active { hex(Chrome::BRIGHT) } else { hex_alpha(0, 0.) })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_click(this, cx)))
                .child(
                    icon(glyph, IconSize::ACTIVITY, if active { hex(Chrome::BRIGHT) } else { hex(0x858585) })
                        .group_hover(id, |s| s.text_color(hex(Chrome::BRIGHT))),
                )
                // The onboarding tour points here.
                .when(target == Some(id), |d| d.relative().child(crate::ui::pulse_ring(id, false)))
        };
        // One active item at a time: an open page wins over the side panel's item. A folded sidebar
        // still has its panel: the item stays lit, and a click on it unfolds it.
        let in_plugin = self.front_plugin_workspace(cx).is_some();
        let sidebar = |panel| self.page.is_none() && !in_plugin && self.panel == panel;
        div()
            .w(px(ACTIVITY_BAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(hex(Chrome::ACTIVITY_BAR))
            .border_r_1()
            .border_color(hex(Chrome::BORDER))
            .child(
                div()
                    .id("activity-items")
                    .flex_1()
                    .min_h_0()
                    // More plugins than fit: the bar scrolls rather than pushing Settings off it.
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(item(
                        "activity-workspaces",
                        "layout-panel-left",
                        sidebar(SidePanel::Workspaces),
                        "panel.workspaces",
                        Box::new(|this, cx| this.toggle_panel(SidePanel::Workspaces, cx)),
                        cx,
                    ))
                    .child(item(
                        "activity-sessions",
                        "history",
                        sidebar(SidePanel::Sessions),
                        "panel.sessions",
                        Box::new(|this, cx| this.toggle_panel(SidePanel::Sessions, cx)),
                        cx,
                    ))
                    .child(item(
                        "activity-flow",
                        "orbit",
                        self.page == Some(Page::Flow),
                        "page.flow",
                        Box::new(|this, cx| this.open_page(Page::Flow, cx)),
                        cx,
                    ))
                    .when(settings(cx).board.enabled, |d| {
                        d.child(item(
                            "activity-board",
                            "square-kanban",
                            self.page == Some(Page::Board),
                            "page.board",
                            Box::new(|this, cx| this.open_board(cx)),
                            cx,
                        ))
                    })
                    .child(item(
                        "activity-git",
                        "git-branch",
                        self.page == Some(Page::Git),
                        "page.git",
                        Box::new(|this, cx| this.open_page(Page::Git, cx)),
                        cx,
                    ))
                    .child(item(
                        "activity-usage",
                        "chart-column",
                        matches!(
                            self.page,
                            Some(Page::Usage | Page::Processes | Page::Worktrees | Page::Disk | Page::Browsers | Page::Trash)
                        ),
                        "page.monitoring",
                        Box::new(|this, cx| this.open_page(Page::Browsers, cx)),
                        cx,
                    ))
                    // Extensions has no icon here any more: it is reached from the command palette
                    // (⇧⌘X) and from where an extension is actually needed.
                    .when(settings(cx).remote.feature, |d| {
                        // On and reachable: a green dot at the icon's lower right corner, ringed
                        // in the bar's colour so it stands off the glyph.
                        let online =
                            cx.try_global::<crate::remote::Remote>().is_some_and(|r| matches!(r.phase, crate::remote::Phase::On { .. }));
                        const DOT: f32 = 9.;
                        let corner = |extent: f32| extent / 2. + IconSize::ACTIVITY / 2. - DOT + 1.;
                        d.child(
                            item(
                                "activity-remote",
                                "remote-desktop",
                                self.page == Some(Page::Remote),
                                "page.remote",
                                Box::new(|this, cx| this.open_page(Page::Remote, cx)),
                                cx,
                            )
                            .relative()
                            .when(online, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(corner(ACTIVITY_BAR_WIDTH)))
                                        .top(px(corner(48.)))
                                        .size(px(DOT))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(hex(Chrome::ACTIVITY_BAR))
                                        .bg(hex(super::remote_page::NEON_GREEN)),
                                )
                            }),
                        )
                    })
                    .child(item(
                        "activity-plugins",
                        "puzzle",
                        self.page == Some(Page::Plugins),
                        "page.plugins",
                        Box::new(|this, cx| this.open_page(Page::Plugins, cx)),
                        cx,
                    ))
                    .children(self.render_plugin_activity_items(cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(
                        item(
                            "activity-account",
                            "circle-user",
                            self.account_menu_open,
                            "account.title",
                            Box::new(|this, cx| this.toggle_account_menu(cx)),
                            cx,
                        )
                        .relative()
                        // A window on another account than the agents' own says so at a glance.
                        .when(self.window_account_label.is_some(), |d| {
                            const DOT: f32 = 9.;
                            let corner = |extent: f32| extent / 2. + IconSize::ACTIVITY / 2. - DOT + 1.;
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(corner(ACTIVITY_BAR_WIDTH)))
                                    .top(px(corner(48.)))
                                    .size(px(DOT))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(hex(Chrome::ACTIVITY_BAR))
                                    .bg(hex(Chrome::BLUE)),
                            )
                        })
                        // A login that ends soon (or an added one signed out): a warning sign at
                        // the upper right corner, on a disc of the bar's colour.
                        .when(self.login_needs_attention(), |d| {
                            const BADGE: f32 = 13.;
                            let left = ACTIVITY_BAR_WIDTH / 2. + IconSize::ACTIVITY / 2. - BADGE + 3.;
                            let top = 48. / 2. - IconSize::ACTIVITY / 2. - 3.;
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(left))
                                    .top(px(top))
                                    .size(px(BADGE))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(hex(Chrome::ACTIVITY_BAR))
                                    .child(icon("triangle-alert", 10., hex(Chrome::WARNING))),
                            )
                        }),
                    )
                    .child(item(
                        "activity-settings",
                        "settings",
                        self.page == Some(Page::Settings),
                        "page.settings",
                        Box::new(|this, cx| this.open_page(Page::Settings, cx)),
                        cx,
                    ))
                    .children(self.render_account_menu(cx)),
            )
    }

    pub(super) fn render_side_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.prefs(cx).sidebar_width;
        let (title, body): (&str, AnyElement) = match self.panel {
            SidePanel::Workspaces => (t(cx, "panel.workspaces"), self.render_workspaces_panel(window, cx).into_any_element()),
            SidePanel::Sessions => (t(cx, "panel.sessions"), self.render_sessions_panel(cx).into_any_element()),
        };
        let collapse = icon_only(
            "sidebar-collapse",
            "panel-left-close",
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.sidebar_open = false;
                this.focus_active(window, cx);
                cx.notify();
            }),
        )
        .tooltip(crate::ui::Tooltip::text(t(cx, "tooltip.hide_sidebar"), crate::shortcuts::hint("toggle_sidebar", cx)));
        // With the unified header the sidebar button lives in the title bar, by the traffic lights.
        let collapse = (!self.unified_header(cx)).then_some(collapse);
        let bell = self.notices_in_sidebar(cx).then(|| self.render_notices_button(cx));
        let actions = match self.panel {
            SidePanel::Workspaces => div()
                .flex()
                .items_center()
                .gap_0p5()
                // Without the search box, the moon that sits in it comes here.
                .when(!self.prefs(cx).workspace_search_bar, |d| d.child(div().px_1().child(self.render_sleeping_toggle(cx))))
                .children(bell)
                .child(
                    icon_only(
                        "sidebar-new-group",
                        "folder-plus",
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.create_group(window, cx);
                        }),
                    )
                    .tooltip(crate::ui::Tooltip::text(t(cx, "new.group"), None)),
                )
                .child(
                    icon_only(
                        "sidebar-new-workspace",
                        "plus",
                        cx.listener(|this, _: &ClickEvent, window, cx| this.open_new_workspace_page(window, cx)),
                    )
                    .tooltip(crate::ui::Tooltip::text(t(cx, "new.workspace"), crate::shortcuts::hint("new_workspace", cx))),
                )
                // How the list is laid out, grouped, ordered and filtered.
                .child(self.render_workspace_options_button(cx))
                .children(collapse),
            SidePanel::Sessions => div()
                .flex()
                .gap_0p5()
                .children(bell)
                .child(if self.sessions_loading {
                    div()
                        .size(px(crate::ui::ICON_BUTTON))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::spinner(IconSize::BUTTON, hex(Chrome::FOREGROUND)))
                        .into_any_element()
                } else {
                    icon_only("sidebar-refresh", "refresh-cw", cx.listener(|this, _: &ClickEvent, _, cx| this.refresh_sessions(cx)))
                        .tooltip(crate::ui::Tooltip::text(t(cx, "tooltip.refresh"), None))
                        .into_any_element()
                })
                .children(collapse),
        };
        // Title and session content, debounced the same way the sessions panel searches: title
        // matches show at once, content matches trail in from the background.
        let workspace_search = (self.panel == SidePanel::Workspaces && self.prefs(cx).workspace_search_bar).then(|| {
            let running = self.workspace_search_running(cx);
            // Sleeping workspaces shown or hidden, at the box's right end.
            let moon = self.render_sleeping_toggle(cx);
            self.render_search_box_with("workspace-search", &self.workspace_search, running, Some(moon), cx).px_2().pb_2()
        });

        div()
            .id("side-bar")
            .key_context("Sidebar")
            .track_focus(&self.sidebar_focus)
            // Clicking the list gives it keyboard focus (⌘N then makes a workspace).
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| window.focus(&this.sidebar_focus, cx)))
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(hex(Chrome::SIDE_BAR))
            .border_r_1()
            .border_color(hex(Chrome::BORDER))
            .child(
                div()
                    .h(px(35.))
                    .flex_shrink_0()
                    .pl_4()
                    .pr_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .t_small()
                    .text_color(hex(Chrome::MUTED))
                    // Too narrow for the title beside its buttons: a title cut to its first two
                    // letters names nothing, and the lit icon in the activity bar already does.
                    .when(width >= TITLE_FROM_WIDTH, |d| d.child(div().flex_1().min_w_0().truncate().child(title)))
                    .child(div().flex_shrink_0().child(actions)),
            )
            .children(workspace_search)
            .child(match self.panel {
                // Sessions manage their own virtualized scrolling.
                SidePanel::Sessions => div().flex_1().min_h_0().child(body).into_any_element(),
                SidePanel::Workspaces => div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("sidebar-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll)
                            .pb_4()
                            // A held pointer can't scroll the list: nearing an edge scrolls it, so
                            // a card can be dropped below what the sidebar happens to show.
                            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<DraggedWorkspace>, _, cx| {
                                this.drag_autoscroll(event.event.position, cx)
                            }))
                            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<DraggedGroup>, _, cx| {
                                this.drag_autoscroll(event.event.position, cx)
                            }))
                            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<DraggedTab>, _, cx| {
                                this.drag_autoscroll(event.event.position, cx)
                            }))
                            .child(body),
                    )
                    .group(crate::ui::SCROLL_GROUP)
                    .child(crate::ui::scrollbar(self.sidebar_scroll.clone()))
                    .into_any_element(),
            })
            // The bots stay at the foot of the sidebar, under the workspaces and their groups:
            // met by face, not through a menu, and never pushing the user's own work down.
            .when(self.panel == SidePanel::Workspaces && self.prefs(cx).bots_enabled, |d| d.child(self.render_bots_sidebar(cx)))
            .child(
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.))
                    .w(px(6.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(|s| s.bg(hex_alpha(Chrome::ACCENT, 0.6)))
                    .when(self.sidebar_resizing, |d| d.bg(hex(Chrome::ACCENT)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.sidebar_resizing = true;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }

    /// A sidebar search box: a spinner while conversations are still being searched, and a ✕
    /// that empties it (as does Escape, and deleting every letter).
    pub(super) fn render_search_box(
        &self,
        id: &'static str,
        input: &gpui::Entity<crate::text_input::TextInput>,
        running: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.render_search_box_with(id, input, running, None, cx)
    }

    /// A search box with `trailing` at its right end, after the clear button.
    pub(super) fn render_search_box_with(
        &self,
        id: &'static str,
        input: &gpui::Entity<crate::text_input::TextInput>,
        running: bool,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let has_text = !input.read(cx).text().is_empty();
        let clear = input.clone();
        div()
            .flex_shrink_0()
            // Without this, a click here still focuses the text field first (it is the deeper
            // element) but then bubbles up to the sidebar's own mouse-down handler, which
            // immediately hands focus to the list instead — the box takes the click but never
            // keeps the caret, so nothing typed goes anywhere.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(hex(Chrome::BORDER))
                    .bg(hex(0x1a1a1a))
                    .child(if running {
                        crate::ui::spinner(IconSize::INLINE, hex(Chrome::MUTED)).into_any_element()
                    } else {
                        icon("search", IconSize::INLINE, hex(Chrome::MUTED)).into_any_element()
                    })
                    .child(div().flex_1().min_w_0().t_body().text_color(hex(Chrome::BRIGHT)).child(input.clone()))
                    .when(has_text, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("{id}-clear")))
                                .flex_shrink_0()
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|s| s.bg(hex_alpha(0xffffff, 0.1)))
                                .tooltip(crate::ui::Tooltip::text(t(cx, "search.clear"), None))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.clear_search(&clear, window, cx);
                                }))
                                .child(icon("x", IconSize::INLINE, hex(Chrome::MUTED))),
                        )
                    })
                    .children(trailing),
            )
    }

    fn render_workspaces_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A narrow sidebar gives its margins to the cards (see `render_workspace_row`).
        let mini = self.prefs(cx).sidebar_mini();
        let mut list = div().flex().flex_col().pt_1().gap_px().map(|d| if mini { d.px_1() } else { d.px_2() });
        // How far a group's cards sit in from its header.
        let group_indent = if mini { 4. } else { 12. };
        if self.workspaces.is_empty() && self.groups.is_empty() {
            return list.child(hint(crate::shortcuts::in_text(t(cx, "hint.no_workspaces"), cx)));
        }
        // While searching the list becomes a list of results: every match on its own, whatever
        // group, fold or link it sits in, with what matched and where.
        let query = self.workspace_query(cx);
        if !query.is_empty() {
            return self.render_workspace_results(&query, list, cx);
        }

        // Workspaces linked into one session sit together under the one the link started from,
        // wherever they are in the list; unlinking puts them straight back. A workspace whose
        // leader is folded away is listed in its own place instead: it must never go missing.
        let mut linked = self.linked_workspaces(cx);
        // Grouped another way than by the user's groups (the options menu): with no grouping
        // nothing folds; projects fold like groups do.
        let grouping = self.prefs(cx).workspace_list.grouping;
        if grouping != crate::settings::WorkspaceGrouping::Groups {
            let all = self.list_order((0..self.workspaces.len()).filter(|i| !linked.followers.contains(i)).collect(), cx);
            if grouping == crate::settings::WorkspaceGrouping::None {
                // Pinned first and children under their parents, as in the groups.
                for (index, depth) in self.nested_order(&all) {
                    list =
                        list.child(div().pl(px(NEST_INDENT * depth as f32)).child(self.render_workspace_entry(index, &linked, window, cx)));
                }
                return list;
            }
            // A folded project hides its workspaces; one linked to a leader folded away is listed
            // in its own project instead, as with groups.
            let folded: Vec<usize> =
                linked.members.keys().copied().filter(|leader| self.collapsed_projects.contains(&self.project_of(*leader, cx))).collect();
            for leader in folded {
                for follower in linked.members.remove(&leader).unwrap_or_default() {
                    linked.followers.remove(&follower);
                }
            }
            let all = self.list_order((0..self.workspaces.len()).filter(|i| !linked.followers.contains(i)).collect(), cx);
            for (project, members) in self.by_project(&all, cx) {
                let collapsed = self.collapsed_projects.contains(&project);
                let key = project.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("project-header-{project}")))
                        .mt_1p5()
                        .px_2()
                        .py_0p5()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .rounded_md()
                        .t_small()
                        .text_color(hex(Chrome::MUTED))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            match this.collapsed_projects.iter().position(|p| *p == key) {
                                Some(at) => {
                                    this.collapsed_projects.remove(at);
                                }
                                None => this.collapsed_projects.push(key.clone()),
                            }
                            this.persist(cx);
                            cx.notify();
                        }))
                        .child(if collapsed { "▸" } else { "▾" })
                        .child(icon("folder", IconSize::INLINE, hex(Chrome::MUTED)))
                        .child(div().flex_1().min_w_0().truncate().t_body().font_weight(crate::theme::EMPHASIS).child(project))
                        .child(members.len().to_string()),
                );
                if collapsed {
                    continue;
                }
                for (index, depth) in self.nested_order(&members) {
                    list = list.child(
                        div()
                            .pl(px(group_indent + NEST_INDENT * depth as f32))
                            .child(self.render_workspace_entry(index, &linked, window, cx)),
                    );
                }
            }
            return list;
        }
        let shown = |index: usize| match self.workspaces[index].group {
            None => self.groups.is_empty() || !self.ungrouped_collapsed,
            Some(gid) => self.groups.iter().any(|g| g.id == gid && !g.collapsed),
        };
        let folded: Vec<usize> = linked.members.keys().copied().filter(|leader| !shown(*leader)).collect();
        for leader in folded {
            for follower in linked.members.remove(&leader).unwrap_or_default() {
                linked.followers.remove(&follower);
            }
        }
        let ungrouped: Vec<usize> = self.list_order(
            (0..self.workspaces.len()).filter(|i| self.workspaces[*i].group.is_none() && !linked.followers.contains(i)).collect(),
            cx,
        );
        // The "ungrouped" header matters once groups exist and something is (or is being dragged)
        // outside them.
        let dragging = cx.has_active_drag();
        let mut ungrouped_open = true;
        if !self.groups.is_empty() && (!ungrouped.is_empty() || dragging) {
            ungrouped_open = !self.ungrouped_collapsed;
            let label = t(cx, "ungrouped").into();
            list = list.child(self.render_group_header(None, label, self.ungrouped_collapsed, ungrouped.len(), window, cx).mt_1p5());
        }
        if ungrouped_open {
            // A workspace given a parent is listed under it, indented a step per level.
            for (index, depth) in self.nested_order(&ungrouped) {
                list = list.child(div().pl(px(NEST_INDENT * depth as f32)).child(self.render_workspace_entry(index, &linked, window, cx)));
            }
        }
        for group in &self.groups {
            let members: Vec<usize> = self.list_order(
                (0..self.workspaces.len())
                    .filter(|i| self.workspaces[*i].group == Some(group.id) && !linked.followers.contains(i))
                    .collect(),
                cx,
            );
            // A group with a colour gets a rail of it down its left edge, header to last row, over a
            // faint wash of the same colour, as tab groups in a vertical tab strip do. The rail sits
            // in the rows' left padding, so a coloured group lines up with the others.
            let accent = super::accent_color(group.color);
            let mut block = div().relative().mt_1p5().flex().flex_col().gap_px().when_some(accent, |d, color| {
                d.rounded_md()
                    .bg(hex_alpha(color, 0.07))
                    .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).rounded_full().bg(hex(color)))
            });
            let header = self.render_group_header(Some(group.id), group.name.clone(), group.collapsed, members.len(), window, cx);
            block = block.child(header);
            if group.collapsed {
                list = list.child(block);
                continue;
            }
            // The mini layout leaves the row out: an empty group is one line, and its header's
            // plus (in place of the count, under the pointer) adds the workspace.
            if members.is_empty() && !mini {
                let gid = group.id;
                block = block.child(
                    div()
                        .id(SharedString::from(format!("group-empty-add-{gid}")))
                        .ml_3()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .t_small()
                        .cursor_pointer()
                        .text_color(hex(Chrome::MUTED))
                        .hover(|s| s.bg(hex(Chrome::HOVER)).text_color(hex(Chrome::BRIGHT)))
                        .child(icon("plus", IconSize::INLINE, hex(Chrome::MUTED)))
                        .child(t(cx, "group.add_workspace"))
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.open_new_workspace_page_in(Some(gid), window, cx)),
                        ),
                );
            }
            for (index, depth) in self.nested_order(&members) {
                block = block.child(
                    div().pl(px(group_indent + NEST_INDENT * depth as f32)).child(self.render_workspace_entry(index, &linked, window, cx)),
                );
            }
            list = list.child(block);
        }
        list
    }

    /// The workspace list while searching: one card per workspace that matches, the ones named
    /// like the query first, each saying what matched — its name, its folder, or something said in one of its
    /// conversations (with the sentence around it).
    fn render_workspace_results(&self, query: &str, mut list: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        use super::content_search::{marked, match_block, match_line, role_label, snippet, tag};
        // Ungrouped first, then each group in its order: the order the plain list shows them in.
        let group_rank = |ws: &Workspace| ws.group.and_then(|gid| self.groups.iter().position(|g| g.id == gid)).map_or(0, |p| p + 1);
        let mut order: Vec<usize> = (0..self.workspaces.len()).filter(|i| self.workspace_matches(*i, cx)).collect();
        // A workspace whose name or folder name is what was typed comes first, then one whose name
        // contains it; one found only by what was said in it comes last. Within each, list order.
        order.sort_by_cached_key(|i| {
            let ws = &self.workspaces[*i];
            let (label, title) = (self.workspace_label(ws, cx), self.workspace_title(ws, cx));
            let rank = super::content_search::workspace_rank(label.as_ref(), title.as_ref(), &self.workspace_folder(ws, cx), query);
            (rank, group_rank(ws))
        });
        let running = self.workspace_search_running(cx);
        let summary = if order.is_empty() && !running {
            t(cx, "workspaces.no_matches").to_string()
        } else {
            tf(cx, "search.results", &[("n", &order.len().to_string())])
        };
        list = list.child(
            div()
                .px_2()
                .pb_1()
                .flex()
                .items_center()
                .gap_1p5()
                .t_small()
                .text_color(hex(Chrome::MUTED))
                .child(summary)
                .when(running, |d| d.child(div().t_caption().child(t(cx, "search.searching_conversations")))),
        );
        for index in order {
            let ws = &self.workspaces[index];
            let id = ws.id;
            // Named as its card names it; the whole path goes on the line below.
            let title = self.workspace_label(ws, cx);
            let folder_path = self.workspace_folder(ws, cx);
            let folder = tilde(&folder_path);
            let folder_full = folder_path.to_string_lossy().to_string();
            let by_name = title.to_lowercase().contains(query);
            let by_folder = folder.to_lowercase().contains(query);
            let group = ws.group.and_then(|gid| self.groups.iter().find(|g| g.id == gid)).map(|g| g.name.clone());
            let active = index == self.active_workspace && self.page.is_none_or(Workbench::page_keeps_sidebar);
            let hit = self.workspace_content_hit(id, cx).cloned();
            let mut card = div()
                .id(SharedString::from(format!("ws-result-{id}")))
                .px_2()
                .py_1p5()
                .rounded_md()
                .flex()
                .flex_col()
                .gap_1()
                .cursor_pointer()
                .border_1()
                .border_color(if active { hex_alpha(Chrome::BRIGHT, 0.45) } else { hex(Chrome::BORDER) })
                .hover(|s| s.bg(hex(Chrome::HOVER)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let Some(i) = this.workspaces.iter().position(|w| w.id == id) else { return };
                    if this.page == Some(Page::Git) {
                        this.select_workspace_for_page(i, cx);
                        window.focus(&this.sidebar_focus, cx);
                    } else {
                        this.activate_workspace(i, window, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .children(super::accent_color(ws.color).map(|c| div().flex_shrink_0().size(px(8.)).rounded_full().bg(hex(c))))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .t_body()
                                .text_color(hex(Chrome::FOREGROUND))
                                .child(marked(title, if by_name { query } else { "" })),
                        )
                        .when(by_name, |d| d.child(tag(t(cx, "search.in_name"))))
                        .children(group.map(|name| {
                            div().flex_shrink_0().max_w(px(90.)).truncate().t_caption().text_color(hex(Chrome::MUTED)).child(name)
                        })),
                );
            card = if by_folder {
                card.child(match_line(t(cx, "search.in_folder"), marked(folder, query)).copyable(folder_full))
            } else {
                card.child(div().truncate().t_small().text_color(hex(Chrome::MUTED)).child(folder).copyable(folder_full))
            };
            if let Some(found) = hit {
                let label = format!("{} · {}", t(cx, "search.in_conversation"), role_label(found.hit.role, cx));
                let said = format!("{}{}{}", found.hit.before, found.hit.matched, found.hit.after);
                card = card.child(match_block(label, snippet(&found.hit, 24)).copyable(said)).child(
                    div().pl_1().truncate().t_caption().text_color(hex(Chrome::MUTED)).child(if found.sessions > 1 {
                        tf(cx, "search.session_and_more", &[("title", &found.session_title), ("n", &(found.sessions - 1).to_string())])
                    } else {
                        tf(cx, "search.session", &[("title", &found.session_title)])
                    }),
                );
            }
            list = list.child(card);
        }
        list
    }

    /// A workspace row, with the workspaces linked to it gathered underneath when there are any.
    fn render_workspace_entry(
        &self,
        index: usize,
        linked: &super::flow::LinkedWorkspaces,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(followers) = linked.members.get(&index).filter(|f| !f.is_empty()) else {
            return self.render_workspace_row(index, window, cx).into_any_element();
        };
        let mut block = div()
            .flex()
            .flex_col()
            .gap_px()
            .rounded_md()
            .border_1()
            .border_color(hex_alpha(Chrome::BLUE, 0.45))
            .p_px()
            // Why these cards are together, in one line above them.
            .child(
                div()
                    .px_2()
                    .pt_0p5()
                    .flex()
                    .items_center()
                    .gap_1()
                    .t_caption()
                    .text_color(hex_alpha(Chrome::BLUE, 0.9))
                    .child(icon("link", 10., hex_alpha(Chrome::BLUE, 0.9)))
                    .child(tf(cx, "collab.linked_group", &[("n", &(followers.len() + 1).to_string())])),
            )
            .child(self.render_workspace_row(index, window, cx));
        for member in followers {
            block = block.child(div().pl_3().child(self.render_workspace_row(*member, window, cx)));
        }
        block.into_any_element()
    }

    fn render_group_header(
        &self,
        group: Option<u64>,
        name: String,
        collapsed: bool,
        count: usize,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = SharedString::from(format!("group-header-{}", group.unwrap_or(0)));
        let drag_title: SharedString = name.clone().into();
        let mini = self.prefs(cx).sidebar_mini();
        div()
            .id(id)
            .relative()
            .group("group-header")
            .px_2()
            .py_0p5()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .t_small()
            .text_color(hex(Chrome::MUTED))
            .cursor_pointer()
            .drag_over::<DraggedWorkspace>(|style, _, _, _| style.bg(hex_alpha(Chrome::ACCENT, 0.3)))
            .on_drop(cx.listener(move |this, dragged: &DraggedWorkspace, _, cx| this.move_to_group(dragged.id, group, cx)))
            .when_some(group, |d, gid| {
                // Groups reorder by dragging their headers onto each other.
                d.on_drag(DraggedGroup { id: gid, title: drag_title.clone() }, |dragged, _, _, cx| {
                    cx.new(|_| DragPreview { title: dragged.title.clone() })
                })
                .drag_over::<DraggedGroup>(|style, _, _, _| style.border_t_2().border_color(hex(Chrome::ACCENT)))
                .on_drop(cx.listener(move |this, dragged: &DraggedGroup, _, cx| this.move_group(dragged.id, gid, cx)))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let Some(gid) = group else {
                    // "Ungrouped" has no name to rename, but it folds away like the rest.
                    this.ungrouped_collapsed = !this.ungrouped_collapsed;
                    this.persist(cx);
                    return cx.notify();
                };
                if event.click_count() == 2 {
                    return this.start_rename(RenameTarget::Group(gid), window, cx);
                }
                if let Some(g) = this.groups.iter_mut().find(|g| g.id == gid) {
                    g.collapsed = !g.collapsed;
                }
                this.persist(cx);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    let Some(gid) = group else { return };
                    cx.stop_propagation();
                    this.group_menu = if this.group_menu == Some(gid) { None } else { Some(gid) };
                    if this.group_menu.is_some() {
                        this.refresh_window_targets(cx);
                    }
                    cx.notify();
                }),
            )
            .child(if collapsed { "▸" } else { "▾" })
            // Shown as it was typed: lower case, emoji and punctuation are all a valid name.
            .child(div().flex_1().truncate().t_body().font_weight(crate::theme::EMPHASIS).child(name.clone()))
            // The mini layout keeps the row for the name: its buttons would take half of it even
            // while hidden. Renaming and deleting stay a double click and a right click away.
            .when_some(group.filter(|_| !mini), |d, gid| {
                d.child(
                    div()
                        .flex()
                        .invisible()
                        .group_hover("group-header", |s| s.visible())
                        .child(
                            icon_only_sized(
                                SharedString::from(format!("group-add-{gid}")),
                                "plus",
                                GROUP_ICON_BUTTON,
                                GROUP_ICON,
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_new_workspace_page_in(Some(gid), window, cx);
                                }),
                            )
                            .tooltip(crate::ui::Tooltip::text(t(cx, "group.add_workspace"), None)),
                        )
                        .child(icon_only_sized(
                            SharedString::from(format!("group-rename-{gid}")),
                            "pencil",
                            GROUP_ICON_BUTTON,
                            GROUP_ICON,
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.start_rename(RenameTarget::Group(gid), window, cx);
                            }),
                        ))
                        .child(icon_only_sized(
                            SharedString::from(format!("group-delete-{gid}")),
                            "x",
                            GROUP_ICON_BUTTON,
                            GROUP_ICON,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.delete_group(gid, cx);
                            }),
                        )),
                )
            })
            // Last, so the count sits at the right edge of every header: a group's buttons take
            // their space even while hidden, and would otherwise push the number off the edge.
            .child(match group.filter(|_| mini) {
                None => div().child(count.to_string()),
                // Under the pointer the count gives its place to the plus, as a card's time does
                // to its menu button.
                Some(gid) => div()
                    .relative()
                    .flex_shrink_0()
                    .min_w(px(GROUP_ICON_BUTTON))
                    .h(px(GROUP_ICON_BUTTON))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(div().group_hover("group-header", |s| s.invisible()).child(count.to_string()))
                    .child(
                        div().absolute().top_0().right_0().invisible().group_hover("group-header", |s| s.visible()).child(
                            icon_only_sized(
                                SharedString::from(format!("group-add-{gid}")),
                                "plus",
                                GROUP_ICON_BUTTON,
                                GROUP_ICON,
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_new_workspace_page_in(Some(gid), window, cx);
                                }),
                            )
                            .tooltip(crate::ui::Tooltip::text(t(cx, "group.add_workspace"), None)),
                        ),
                    ),
            })
            .children(group.filter(|gid| self.group_menu == Some(*gid)).map(|gid| {
                div().absolute().top(px(26.)).left(px(8.)).child(crate::ui::snapped(
                    self.render_group_menu(gid, cx),
                    gpui::Anchor::TopLeft,
                    3,
                ))
            }))
    }

    /// Right-click menu of a group: rename it, colour it, put its workspaces to sleep, remove it.
    fn render_group_menu(&self, gid: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.groups.iter().find(|g| g.id == gid).and_then(|g| g.color);
        let awake = self.workspaces.iter().any(|w| w.group == Some(gid) && !w.tabs.is_empty());
        popover()
            .id("group-menu")
            .w(px(220.))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.group_menu = None;
                cx.notify();
            }))
            .child(menu_item(
                "gm-rename",
                t(cx, "rename"),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.group_menu = None;
                    this.start_rename(RenameTarget::Group(gid), window, cx);
                }),
            ))
            .child(self.render_color_row("gm", ColorTarget::Group(gid), current, cx))
            .child(div().my_1().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER)))
            .when(awake, |d| {
                d.child(menu_item(
                    "gm-sleep",
                    t(cx, "group.sleep"),
                    cx.listener(move |this, _: &ClickEvent, window, cx| this.sleep_group(gid, window, cx)),
                ))
            })
            .when(!self.window_targets.is_empty() && self.workspaces.iter().any(|w| w.group == Some(gid)), |d| {
                let mut d = d.child(div().px_2().pt_1().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "window.move_group_to")));
                for target in &self.window_targets {
                    let slot = target.slot;
                    d = d.child(menu_item(
                        SharedString::from(format!("gm-window-{slot}")),
                        target.name.clone(),
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.send_group_to_window(gid, slot, cx)),
                    ));
                }
                d.child(div().my_1().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER)))
            })
            .child(menu_item(
                "gm-delete",
                t(cx, "group.delete"),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.group_menu = None;
                    this.delete_group(gid, cx);
                }),
            ))
    }

    fn render_workspace_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = &self.workspaces[index];
        let id = ws.id;
        let active = index == self.active_workspace && self.page.is_none_or(Workbench::page_keeps_sidebar) && self.session_viewer.is_none();
        let title = self.workspace_label(ws, cx);
        let summary = self.summarize(ws, cx);
        let renaming = matches!(&self.rename, Some(r) if r.target == RenameTarget::Workspace(id));
        let ws_colored = ws.color.is_some();
        // The fill this card is actually drawn in, and the ink that stays readable on it. A colour
        // the user picked can be anything the colour panel offers: pale amber wants dark letters,
        // deep blue light ones. Measured, not assumed — see `theme::ink_on`.
        let fill = super::accent_color(ws.color).map(|color| if active { crate::theme::lighten_rgb(color, 0.14) } else { color });
        let ink = fill.map_or(Chrome::BRIGHT, crate::theme::ink_on);
        // A step behind the name: smaller, and dimmer than the title on both kinds of card.
        let sub_color = if ws_colored { hex_alpha(ink, 0.7) } else { hex(Chrome::MUTED) };
        let panes: Vec<_> = ws.tabs.iter().flat_map(|t| t.root.leaves()).collect();
        // A workspace with nothing running answers from its saved layout instead of from its
        // panes, so the card says the same thing before and after it is opened.
        let dormant = ws.tabs.is_empty().then(|| self.dormant_info(ws));
        // Tools in use, AI agents first: shown as overlapping logos.
        let mut tools: Vec<String> = Vec::new();
        for pane in &panes {
            let tool = pane.read(cx).tool_id().to_string();
            if !tools.contains(&tool) {
                tools.push(tool);
            }
        }
        tools.sort_by_key(|t| t.as_str() == "shell");
        if let Some(dormant) = &dormant {
            tools = dormant.tools.clone();
        }
        if tools.is_empty() {
            tools.push("shell".to_string());
        }
        let last_activity = match &dormant {
            Some(dormant) => dormant.last_activity_ms,
            None => panes.iter().map(|p| p.read(cx).last_activity_ms).max(),
        };
        let counts = {
            let (tabs, pane_count) = match &dormant {
                Some(dormant) => (dormant.tabs, dormant.panes),
                None => (ws.tabs.len(), summary.panes),
            };
            let mut parts = Vec::new();
            if tabs > 1 {
                parts.push(tf(cx, "count.tabs", &[("n", &tabs.to_string())]));
            }
            if pane_count > tabs.max(1) {
                parts.push(tf(cx, "count.panes", &[("n", &pane_count.to_string())]));
            }
            parts.join(" · ")
        };
        // A workspace that has not been opened yet has no pane to ask: its saved layout says where
        // it works, and its branch comes from that folder.
        let cwd = match &dormant {
            Some(dormant) => dormant.cwd.clone(),
            None => ws.tabs.get(ws.active_tab).map(|t| t.active.read(cx).display_cwd()).unwrap_or_else(|| ws.cwd.clone()),
        };
        // A plugin's workspace works in the plugin's own folder: say whose it is instead, or what
        // one of its automations is doing right now while it works.
        let plugin_working_text = ws.plugin.as_deref().and_then(|id| crate::plugins::plugin_working_text(cx, id));
        // A bot's workspace says whose conversations it holds.
        let bot: Option<String> = match &ws.dormant {
            Some(saved) if ws.tabs.is_empty() => saved.tabs.iter().find_map(|tab| super::bots::snapshot_bot(&tab.layout)),
            _ => ws.tabs.iter().flat_map(|tab| tab.root.leaves()).find_map(|pane| pane.read(cx).spec.bot.clone()),
        };
        // A chat says so, and names its project: its lead works in a worktree of the chat's own.
        let chat = ws.plugin.is_none() && self.is_chat_workspace(ws);
        let path = match (&ws.plugin, &plugin_working_text) {
            (Some(_), Some(text)) => text.clone(),
            (Some(_), None) => t(cx, "workspace.plugin_card").to_string(),
            // A bot's conversations: its handle, then where it works.
            (None, _) if bot.is_some() => {
                format!("{} @{} · {}", t(cx, "workspace.bot_card"), bot.as_deref().unwrap_or_default(), tilde(&cwd))
            }
            (None, _) if chat => tf(cx, "workspace.chat_card", &[("folder", &tilde(&ws.cwd))]),
            (None, _) => tilde(&cwd),
        };
        // The path is shortened on its own; the counts are short and go after it whole, so a cut
        // never lands in the middle of "탭 2개".
        let detail = {
            let path = crate::ui::middle_ellipsis(&path, 24);
            if counts.is_empty() {
                path
            } else {
                format!("{path} · {counts}")
            }
        };
        // What the workspace is on, like cmux's cards: branch, pull request, and the last thing
        // said in the pane the user worked in.
        let last_pane = ws.tabs.get(ws.active_tab).map(|t| t.active.clone()).or_else(|| panes.first().cloned());
        // Folded away, the folder is read again in the background; until that answer arrives the
        // branch saved when the workspace closed stands in for it.
        let branch = last_pane
            .as_ref()
            .and_then(|p| p.read(cx).git_branch.clone())
            .or_else(|| self.folder_branch(&cwd).map(str::to_string))
            .or_else(|| dormant.as_ref().and_then(|d| d.branch.clone()));
        let pull_request = branch
            .as_ref()
            .and_then(|branch| Some((self.repo_root_of(&cwd)?.to_path_buf(), branch.clone())))
            .and_then(|(repo, branch)| self.pull_request_of(&repo, &branch).cloned());
        // Other open pull requests on the same files: the line's words, its tooltip (each with the
        // files shared), and the first one's page.
        let overlaps = pull_request.as_ref().filter(|pr| pr.is_open()).and_then(|pr| {
            let first = pr.overlaps.first()?;
            let n = first.number.to_string();
            let label = match pr.overlaps.len() - 1 {
                0 => tf(cx, "pr.overlap", &[("n", &n)]),
                more => tf(cx, "pr.overlap_more", &[("n", &n), ("more", &more.to_string())]),
            };
            Some((label, overlap_told(&pr.overlaps), first.url.clone()))
        });
        // A pane running a turn, or — for a plugin's workspace — any of its automations reporting
        // `working` (it may be doing something out of sight, in the browser or over the network,
        // with no pane of its own running).
        let working = panes.iter().any(|p| p.read(cx).status.in_turn())
            || ws.plugin.as_deref().is_some_and(|id| crate::plugins::plugin_working(cx, id));
        // The logo is only worth the room when there is more than one kind of agent to tell apart:
        // with a single CLI on the machine every card carried the same mark. Without it the name
        // starts at the edge, and the lines under it follow — nothing is left indented under a
        // logo that is not there. Whether a card is working still shows, since that differs.
        let show_logo = self.installed.as_ref().map_or(2, crate::agents::Installed::agent_count) > 1;
        // A plugin's workspace carries the plugin's own mark, not the terminal it runs in.
        let mut plugin_mark = ws.plugin.as_deref().and_then(|id| crate::plugins::plugin(cx, id)).map(|plugin| {
            let manifest = plugin.manifest.as_ref();
            let glyph = crate::ui::icon_named(
                manifest.and_then(|m| m.contributes.panel.as_ref().and_then(|p| p.icon.as_deref()).or(m.icon.as_deref())),
            );
            crate::ui::plugin_mark(agentty_bridge::plugins::store::logo_file(plugin), glyph, 16., hex(ink))
        });
        // A chat carries a chat mark, like a plugin its own: told apart at a glance in the list.
        if chat {
            plugin_mark = Some(crate::ui::icon("message-square", 16., hex(ink)).into_any_element());
        }
        // An orchestration's workspace carries the orchestration mark, in the colour of its stage.
        let orchestration = self.orchestration_mark(index, cx);
        if let Some(color) = orchestration {
            plugin_mark = Some(crate::ui::icon("orbit", 16., hex(if ws_colored { ink } else { color })).into_any_element());
        }
        let marked = chat || orchestration.is_some();
        let indent = px(if show_logo || marked { 24. } else { 2. });
        let layout = self.prefs(cx).card_layout();
        // Both short layouts drop the detailed card's lines; the mini one then adds one of its own.
        let compact = layout != crate::settings::CardLayout::Cards;
        let mini = layout == crate::settings::CardLayout::Mini;

        // Last activity, like the session history; the menu button takes its place on hover. On
        // the name's row, except in the mini layout: there the name gets its row to itself.
        let trailing = div()
            .relative()
            .flex_shrink_0()
            .map(|d| if mini { d.min_w(px(20.)).h(px(14.)) } else { d.min_w(px(26.)).h(px(20.)) })
            .flex()
            .items_center()
            .justify_end()
            .children(last_activity.map(|at| {
                div().group_hover("workspace-row", |s| s.invisible()).t_caption().text_color(sub_color).child(relative_time(now_ms(), at))
            }))
            .child(
                div()
                    .absolute()
                    .top(px(if mini { -6. } else { -3. }))
                    .right(px(-4.))
                    .invisible()
                    .group_hover("workspace-row", |s| s.visible())
                    .child(crate::ui::icon_only_in(
                        ("workspace-menu", id as usize),
                        "ellipsis",
                        ink,
                        cx.listener(move |this, event: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if this.just_dismissed("workspace-menu") {
                                return;
                            }
                            if this.workspace_menu == Some(id) {
                                this.workspace_menu = None;
                            } else {
                                this.open_workspace_menu(id, f32::from(event.position().y), cx);
                            }
                            cx.notify();
                        }),
                    )),
            );
        let mut trailing = Some(trailing);

        // The mini card's second line, made for a sidebar too narrow for a line per fact: the
        // agents' state in a word (and how many subagents are running), then the branch — its
        // glyph in the pull request's colour when it has one — or the folder, then when it was
        // last busy. Everything left out is in the card's tooltip, whole.
        let mut mini_tip = None;
        let mini_line = mini.then(|| {
            let state = self.mini_state(ws, cx);
            let strong = if ws_colored { hex_alpha(ink, 0.9) } else { hex(Chrome::FOREGROUND) };
            // Under the logo, so what follows starts where the name does.
            let lead = |mark: AnyElement| {
                div().flex_shrink_0().mr(px(2.)).when(show_logo || marked, |d| d.w(px(16.))).flex().justify_center().child(mark)
            };
            let folder = match (&ws.plugin, chat) {
                (None, false) => cwd.file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().to_string()),
                _ => path.clone(),
            };
            let pr_color = pull_request.as_ref().map(|pr| {
                let color = if pr.is_merged() {
                    Chrome::PURPLE
                } else if pr.is_open() {
                    use agentty_bridge::github::Needs;
                    match pr.needs {
                        Some(Needs::ChecksFailing | Needs::Conflicts | Needs::ChangesRequested) => Chrome::ERROR,
                        Some(Needs::ChecksRunning | Needs::Review) => Chrome::ORANGE,
                        Some(Needs::Nothing) | None => Chrome::GREEN,
                    }
                } else {
                    Chrome::MUTED
                };
                if ws_colored {
                    hex_alpha(ink, 0.9)
                } else {
                    hex(color)
                }
            });
            let (glyph, glyph_color, place) = match &branch {
                Some(name) if pr_color.is_some() => ("git-pull-request", pr_color.unwrap_or(sub_color), name.clone()),
                Some(name) => ("git-branch", sub_color, name.clone()),
                None => ("folder", sub_color, folder),
            };
            let mut tip = vec![title.clone(), if counts.is_empty() { path.clone() } else { format!("{path} · {counts}") }];
            if let Some(name) = &branch {
                tip.push(match &pull_request {
                    Some(pr) => format!("{name} · #{}", pr.number),
                    None => name.clone(),
                });
            }
            let mut line = div().pt_px().flex().items_center().gap_1p5().min_w_0().t_caption().text_color(sub_color);
            match state {
                Some(state) => {
                    tip.push(state.summary);
                    let dot = if ws_colored { hex_alpha(ink, 0.95) } else { hex(state.color) };
                    line = line
                        .child(lead(div().size(px(6.)).rounded_full().bg(dot).into_any_element()))
                        .child(div().flex_shrink_0().max_w(px(76.)).truncate().text_color(strong).child(state.label))
                        .when(state.subagents > 0, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(icon("bot", 10., sub_color))
                                    .child(state.subagents.to_string()),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(icon(glyph, 10., glyph_color))
                                .child(div().min_w_0().truncate().child(place)),
                        );
                }
                None => {
                    line = line
                        .child(lead(icon(glyph, 10., glyph_color).into_any_element()))
                        .child(div().flex_1().min_w_0().truncate().child(place));
                }
            }
            mini_tip = Some(tip.join("\n"));
            line.children(trailing.take())
        });

        // A bar down the left edge, for the one thing a colour cannot say: a pane in here is
        // waiting for the user. A card that already carries a colour would only clash with it, so
        // there the mark sits next to the name instead.
        // Marked unread from the menu shows the same mark, until the workspace is opened.
        let attention = summary.attention > 0 || ws.marks.unread;
        let attention_bar = (attention && ws.color.is_none()).then_some(Chrome::ATTENTION);
        let attention_dot = attention && ws.color.is_some();
        let pinned = ws.marks.pinned;
        let has_note = ws.marks.note.is_some();
        // Put to sleep from the menu: the whole card fades, a coloured one included, and a moon
        // beside the name says why. Hovering brings it back to full strength to show it can wake.
        // Nothing running is asleep, whether put to sleep or not opened since Agentty started (the one
        // in front is never drawn faded, even with every tab set aside in TODO).
        let asleep = ws.tabs.is_empty() && index != self.active_workspace;
        // Opaque, never a wash: a translucent fill over the dark chrome comes out muddy. The
        // selected card is the same colour a shade lighter, with a rim. (`fill` is already the
        // lightened tone when the card is selected.)
        let background = match (fill, active) {
            (Some(color), _) => hex(color),
            (None, true) => hex_alpha(Chrome::ACCENT, 0.16),
            (None, false) => hex_alpha(0, 0.),
        };
        let row = div()
            .id(("workspace", id as usize))
            .group("workspace-row")
            .relative()
            .when(asleep, |d| d.opacity(SLEEPING_OPACITY))
            .map(|d| match layout {
                crate::settings::CardLayout::Cards => d.pl(px(10.)).pr_2p5().py_1p5(),
                crate::settings::CardLayout::Compact => d.pl(px(10.)).pr_2p5().py_0p5(),
                crate::settings::CardLayout::Mini => d.pl(px(8.)).pr_1p5().py_1(),
            })
            .when_some(mini_tip, |d, tip| d.tooltip(crate::ui::Tooltip::text(tip, None)))
            .rounded_md()
            .cursor_pointer()
            .border_1()
            // A colour the user gave a workspace fills its whole card, so the sidebar can be read
            // as blocks of colour. Selected is the same fill, brighter, with a light rim; an
            // uncoloured card keeps the quiet tint that does not wash its own text out.
            .border_color(if active { hex_alpha(Chrome::BRIGHT, 0.55) } else { hex_alpha(0, 0.) })
            .bg(background)
            .children(
                attention_bar.map(|color| div().absolute().left(px(2.)).top(px(5.)).bottom(px(5.)).w(px(3.)).rounded_full().bg(hex(color))),
            )
            // Hover lightens rather than washes out: a translucent fill would darken a pale
            // colour back towards the chrome, and the ink was chosen for the opaque tone.
            .when(!active, |d| {
                d.hover(move |s| {
                    let s = s.bg(match fill {
                        Some(color) => crate::theme::lighten(color, 0.10),
                        None => hex(Chrome::HOVER),
                    });
                    // A sleeping card comes back to nearly full strength under the pointer.
                    if asleep {
                        s.opacity(0.85)
                    } else {
                        s
                    }
                })
            })
            .on_drag(DraggedWorkspace { id, title: title.clone().into() }, |dragged, _, _, cx| {
                cx.new(|_| DragPreview { title: dragged.title.clone() })
            })
            // Dropping another workspace here puts it just above this one (and in this group).
            .drag_over::<DraggedWorkspace>(|style, _, _, _| style.border_t_2().border_color(hex(Chrome::BLUE)))
            .on_drop(cx.listener(move |this, dragged: &DraggedWorkspace, _, cx| this.move_workspace(dragged.id, id, cx)))
            .drag_over::<DraggedTab>(
                move |style, dragged, _, _| {
                    if dragged.workspace == id {
                        style
                    } else {
                        style.bg(hex_alpha(Chrome::ACCENT, 0.3))
                    }
                },
            )
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                let source = this.workspaces.get(this.active_workspace).map(|w| w.id);
                if dragged.workspace != id && source == Some(dragged.workspace) {
                    this.move_tab(dragged.index, Some(id), window, cx);
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if let Some(i) = this.workspaces.iter().position(|w| w.id == id) {
                    if event.click_count() >= 2 || matches!(&this.rename, Some(r) if r.target == RenameTarget::Workspace(id)) {
                        return;
                    }
                    if this.page == Some(Page::Git) {
                        // AgentGit stays open and switches to this workspace's repositories.
                        this.select_workspace_for_page(i, cx);
                        window.focus(&this.sidebar_focus, cx);
                    } else {
                        // The terminal takes the keyboard: switching workspace and then having to
                        // click the pane before typing was the thing people kept tripping over.
                        this.activate_workspace(i, window, cx);
                    }
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // One logo: which agent it is, without a pile of icons down the sidebar. It
                    // breathes while a turn is running.
                    .map(|d| {
                        if let Some(mark) = plugin_mark.take().filter(|_| show_logo || marked) {
                            // A turn running in there still shows, beside the mark.
                            d.child(mark)
                                .when(working, |d| d.child(crate::ui::dot_spinner(("card-working", id as usize), 14., hex_alpha(ink, 0.9))))
                        } else if show_logo {
                            d.child(crate::brand::avatar_working(tools.first().map_or("shell", String::as_str), 16., working, id, ink))
                        } else if working {
                            d.child(crate::ui::dot_spinner(("card-working", id as usize), 14., hex_alpha(ink, 0.9)))
                        } else {
                            d
                        }
                    })
                    .when(attention_dot, |d| d.child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(hex_alpha(ink, 0.95))))
                    .child({
                        let _ = renaming;
                        div()
                            .id(("workspace-title", id as usize))
                            .flex_1()
                            .min_w(px(60.))
                            .truncate()
                            // Heavier and a size up from the lines under it: the name is what a
                            // card is found by, and at one size and weight they all read as one
                            // block. The chrome's own emphasis weight, not full bold — the size
                            // difference already does most of the separating.
                            .t_title()
                            .font_weight(crate::theme::EMPHASIS)
                            .text_color(hex(ink))
                            // Double-click the name to rename (handled on mouse down so the first
                            // click's focus change can't end the edit).
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    if event.click_count >= 2 {
                                        cx.stop_propagation();
                                        this.start_rename(RenameTarget::Workspace(id), window, cx);
                                    }
                                }),
                            )
                            .child(title)
                    })
                    .when(asleep, |d| d.child(icon("moon", 11., sub_color)))
                    .when(pinned, |d| d.child(icon("pin", 11., sub_color)))
                    // The lists without lines of their own still say a note is there.
                    .when(compact && has_note, |d| d.child(icon("sticky-note", 11., sub_color)))
                    // The list view drops the branch/path line below the title to fit more
                    // workspaces on screen; the branch is still worth a glance without opening
                    // the card, so a short form of it rides along the title row instead.
                    .when(compact && !mini, |d| {
                        d.children(
                            branch
                                .clone()
                                .map(|name| div().flex_shrink_0().max_w(px(96.)).truncate().t_caption().text_color(sub_color).child(name)),
                        )
                    })
                    .children(trailing.take()),
            )
            .children(mini_line)
            // A line each: a branch name and a path never fit side by side in a sidebar, and both
            // matter too much to be cut short so they can share one.
            .when(!compact, |d| {
                d.children(branch.map(|name| {
                    div()
                        .pl(indent)
                        .pt_0p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .t_caption()
                        .text_color(sub_color)
                        .overflow_hidden()
                        .child(icon("git-branch", 10., sub_color))
                        .child(div().min_w_0().truncate().child(name))
                }))
                .child(div().pl(indent).truncate().t_caption().text_color(sub_color).child(detail))
            })
            .children(pull_request.filter(|_| !compact).map(|pr| {
                let (label, state_color) = if pr.is_merged() {
                    (tf(cx, "pr.merged", &[("n", &pr.number.to_string())]), Chrome::PURPLE)
                } else if pr.is_open() {
                    // What it waits for, in the words and in the colour: red needs the user,
                    // orange is under way, green can be merged.
                    use agentty_bridge::github::Needs;
                    let n = pr.number.to_string();
                    match pr.needs {
                        Some(Needs::ChecksFailing) => (tf(cx, "pr.checks_failing", &[("n", &n)]), Chrome::ERROR),
                        Some(Needs::Conflicts) => (tf(cx, "pr.conflicts", &[("n", &n)]), Chrome::ERROR),
                        Some(Needs::ChangesRequested) => (tf(cx, "pr.changes_requested", &[("n", &n)]), Chrome::ERROR),
                        Some(Needs::ChecksRunning) => (tf(cx, "pr.checks_running", &[("n", &n)]), Chrome::ORANGE),
                        Some(Needs::Review) => (tf(cx, "pr.review", &[("n", &n)]), Chrome::ORANGE),
                        Some(Needs::Nothing) => (tf(cx, "pr.ready", &[("n", &n)]), Chrome::GREEN),
                        None => (tf(cx, "pr.open", &[("n", &n)]), Chrome::GREEN),
                    }
                } else {
                    (tf(cx, "pr.closed", &[("n", &pr.number.to_string())]), Chrome::MUTED)
                };
                // A card the user coloured keeps to that colour: a green line inside an amber card
                // is two colours fighting, and the state is in the words anyway.
                let color = if ws_colored { hex_alpha(ink, 0.9) } else { hex(state_color) };
                let url = pr.url.clone();
                div()
                    .id(("workspace-pr", id as usize))
                    .pl(indent)
                    .pt_0p5()
                    .flex()
                    .items_center()
                    .gap_1()
                    .t_caption()
                    .cursor_pointer()
                    .text_color(color)
                    .hover(|s| s.opacity(0.8))
                    .tooltip(crate::ui::Tooltip::text(pr.title.clone(), Some(PR_LINK_HINT)))
                    // Only on ⌘-click: a plain click anywhere on the card opens the workspace, and
                    // a pull request page is not where that click should land.
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if crate::keymap::link_modifier(&event.modifiers()) {
                            cx.stop_propagation();
                            this.open_link(url.clone(), cx);
                        }
                    }))
                    .child(icon("git-pull-request", 10., color))
                    .child(div().min_w_0().truncate().child(label))
            }))
            .children(overlaps.filter(|_| !compact).map(|(label, told, url)| {
                // Orange as "under way": nothing is broken yet, whichever lands second may have to merge.
                let color = if ws_colored { hex_alpha(ink, 0.9) } else { hex(Chrome::ORANGE) };
                div()
                    .id(("workspace-pr-overlap", id as usize))
                    .pl(indent)
                    .pt_0p5()
                    .flex()
                    .items_center()
                    .gap_1()
                    .t_caption()
                    .cursor_pointer()
                    .text_color(color)
                    .hover(|s| s.opacity(0.8))
                    .tooltip(crate::ui::Tooltip::text(told, Some(PR_LINK_HINT)))
                    // Only on ⌘-click, as the pull request's own line.
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if crate::keymap::link_modifier(&event.modifiers()) {
                            cx.stop_propagation();
                            this.open_link(url.clone(), cx);
                        }
                    }))
                    .child(icon("copy", 10., color))
                    .child(div().min_w_0().truncate().child(label))
            }))
            .children((!compact).then(|| self.render_note_line(ws, sub_color, indent, cx)).flatten())
            // What its agents are up to: state, time and tokens, to-dos, subagents.
            .children((!compact).then(|| self.render_session_lines(ws, fill.map(|_| ink), indent, cx)).flatten())
            .children((!compact).then(|| self.render_port_chips(ws, fill, active, indent, cx)).flatten());

        let menu_open = self.workspace_menu == Some(id);
        // A card near the bottom of the sidebar would have its menu cut off by the window edge, so
        // there the menu grows upwards from the card instead of downwards.
        let upwards =
            menu_open && self.workspace_menu_at + self.workspace_menu_height(id, cx) > f32::from(window.viewport_size().height) - 8.;
        // Deferred so the menu paints above the rows below it (e.g. the selected workspace).
        div()
            .relative()
            // The same menu the ellipsis opens: a card is a thing, and a right click on a thing is
            // where people look for what can be done to it.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_workspace_menu(id, f32::from(event.position.y), cx);
                    cx.notify();
                }),
            )
            .child(row)
            .when(menu_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .map(|d| if upwards { d.bottom(px(28.)) } else { d.top(px(28.)) })
                        .right(px(4.))
                        // Its right edge on the card's, as far as the window lets it: beside a
                        // narrow sidebar the menu is wider than what lies left of that edge, and
                        // it moves right to stay whole instead of running off the window.
                        .child(
                            gpui::deferred(
                                gpui::anchored()
                                    .anchor(if upwards { gpui::Anchor::BottomRight } else { gpui::Anchor::TopRight })
                                    .snap_to_window_with_margin(px(8.))
                                    .child(self.render_workspace_menu(id, cx)),
                            )
                            .with_priority(3),
                        ),
                )
            })
    }

    /// `:3000 :5173` chips for servers started in the workspace; a click opens them. On a card the
    /// user coloured the chips are cut from its own ink, so they read on a pale fill as on a dark one.
    fn render_port_chips(
        &self,
        ws: &Workspace,
        fill: Option<u32>,
        active: bool,
        indent: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panes: Vec<u64> = ws.tabs.iter().flat_map(|t| t.root.leaves()).map(|p| p.read(cx).pane_id).collect();
        let ports = self.ports_of(panes.iter().copied());
        if ports.is_empty() {
            return None;
        }
        // A chip has its own padding, so it lines up with the text above it a touch further in.
        let mut row = div().pl(indent + px(4.)).pt_0p5().flex().flex_wrap().gap_1();
        for port in ports.into_iter().take(6) {
            let panes = panes.clone();
            row = row.child(
                div()
                    .id(SharedString::from(format!("port-{}-{port}", ws.id)))
                    .px_1p5()
                    .rounded_sm()
                    .t_caption()
                    .cursor_pointer()
                    .map(|d| match fill.map(crate::theme::ink_on) {
                        Some(ink) => d.bg(hex_alpha(ink, 0.16)).text_color(hex(ink)).hover(|s| s.bg(hex_alpha(ink, 0.3))),
                        None => d
                            .bg(if active { hex_alpha(0xffffff, 0.18) } else { hex(0x2d2d30) })
                            .text_color(hex(if active { Chrome::BRIGHT } else { Chrome::FOREGROUND }))
                            .hover(|s| s.bg(hex(Chrome::SELECTED))),
                    })
                    .child(format!(":{port}"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let url = format!("http://localhost:{port}");
                        match this.terminal_of_port(port, panes.iter().copied()) {
                            Some(pane) => this.open_link_for_terminal(pane, url, super::terminal_browser::Opener::User, cx),
                            None => this.open_link(url, cx),
                        }
                    })),
            );
        }
        Some(row.into_any_element())
    }

    /// "Recently closed tabs" of the active workspace: reopening one brings its splits back.
    pub(super) fn render_reopen_tabs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ws = self.workspaces.get(self.active_workspace)?;
        if ws.closed_tabs.is_empty() {
            return None;
        }
        let workspace = ws.id;
        let mut list = div()
            .flex()
            .flex_col()
            // The rule goes above the heading: this section is last in the menu.
            .child(div().my_1().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER)))
            .child(div().px_3().pt_1().pb_1().t_caption().text_color(hex(Chrome::MUTED)).child(t(cx, "tabs.recently_closed")));
        for (index, tab) in ws.closed_tabs.iter().take(6).enumerate() {
            let (title, panes) = closed_tab_label(&tab.layout);
            let title = tab.name.clone().unwrap_or(title);
            let label = if panes > 1 { format!("{title} ({panes})") } else { title };
            list = list.child(
                menu_item(
                    SharedString::from(format!("reopen-tab-{index}")),
                    label,
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.launcher_open = false;
                        this.tab_menu = None;
                        this.reopen_closed_tab(workspace, index, window, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        Some(list)
    }

    /// Colour swatches for a workspace or a group: the eight quick ones, "none", and a palette of
    /// every shade behind "more", so a long sidebar can still give each workspace its own colour.
    pub(super) fn render_color_row(
        &self,
        prefix: &'static str,
        target: ColorTarget,
        current: Option<u32>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let swatch = |key: &str, color: Option<u32>, size: f32, cx: &mut Context<Self>| {
            let selected = current == color;
            div()
                .id(SharedString::from(format!("{prefix}-color-{key}")))
                .size(px(size + 6.))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .border_2()
                .border_color(if selected { hex(Chrome::BRIGHT) } else { hex_alpha(0, 0.) })
                .map(|d| match color {
                    Some(color) => d.child(div().size(px(size)).rounded_full().bg(hex(color))),
                    // "None": an empty ring, so clearing a colour is as easy as setting one.
                    None => d.child(div().size(px(size)).rounded_full().border_1().border_color(hex(Chrome::MUTED))),
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_color(target, color, cx)))
        };
        let mut row = div().px_3().py_1().flex().flex_wrap().gap_1p5().child(swatch("none", None, 12., cx));
        for color in super::ACCENTS {
            row = row.child(swatch(&format!("{color:06x}"), Some(color), 12., cx));
        }
        let open = self.color_palette_open == Some(target);
        row = row.child(
            div()
                .id(SharedString::from(format!("{prefix}-color-more")))
                .size(px(18.))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(hex(if open { Chrome::BRIGHT } else { Chrome::MUTED }))
                .tooltip(crate::ui::Tooltip::text(t(cx, "color.more"), None))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.color_palette_open = (!open).then_some(target);
                    cx.notify();
                }))
                .child(icon("ellipsis", 11., hex(Chrome::MUTED))),
        );
        // The system colour panel: the wheel, the sliders, the crayons and a hex field. What it
        // shows is applied live, so the card is the preview.
        row = row.child(
            div()
                .id(SharedString::from(format!("{prefix}-color-pick")))
                .size(px(18.))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(hex(Chrome::MUTED))
                .tooltip(crate::ui::Tooltip::text(t(cx, "color.custom"), None))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_custom_color(target, cx)))
                .child(icon("pencil", 10., hex(Chrome::MUTED))),
        );
        let mut palette = div().px_3().pb_2().flex().flex_wrap().gap_1();
        if open {
            for color in super::PALETTE {
                palette = palette.child(swatch(&format!("p{color:06x}"), Some(color), 14., cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .child(div().px_3().pt_2().pb_0p5().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "color.label")))
            .child(row)
            .when(open, |d| d.child(palette))
    }

    /// Sessions visible under the current filter, favorites first.
    pub(super) fn visible_sessions(&self, cx: &gpui::App) -> Vec<usize> {
        let favorites = &settings(cx).favorite_sessions;
        let query = self.session_query(cx);
        let hits = self.session_content_hits.as_ref().filter(|(q, _)| *q == query).map(|(_, hits)| hits);
        let mut indices: Vec<usize> = (0..self.sessions.len())
            .filter(|&i| match self.session_filter {
                SessionFilter::All => true,
                SessionFilter::Only(agent) => self.sessions[i].agent == agent,
                SessionFilter::Synced => false,
            })
            .filter(|&i| {
                let session = &self.sessions[i];
                query.is_empty()
                    || session.title.to_lowercase().contains(&query)
                    || session.cwd.as_deref().is_some_and(|c| c.to_lowercase().contains(&query))
                    || session.id.to_lowercase().starts_with(&query)
                    || hits.is_some_and(|h| h.contains_key(&session.path))
            })
            .collect();
        // Stable sort keeps recency order within favorites and non-favorites.
        indices.sort_by_key(|&i| !favorites.contains(&session_key(&self.sessions[i])));
        indices
    }

    fn render_sessions_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filter_chip = |id: &'static str, label: &str, filter: SessionFilter, cx: &mut Context<Self>| {
            chip(
                id,
                label.to_string(),
                self.session_filter == filter,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.session_filter = filter;
                    if filter == SessionFilter::Synced {
                        this.refresh_synced_local(cx);
                    }
                    cx.notify();
                }),
            )
        };
        let chips = div()
            .flex_shrink_0()
            .flex()
            .gap_1()
            .px_3()
            .pb_2()
            .flex_wrap()
            .child(filter_chip("filter-all", t(cx, "filter.all"), SessionFilter::All, cx))
            // One chip per agent that has local sessions.
            .children(
                Agent::ALL
                    .into_iter()
                    .filter(|a| self.sessions.iter().any(|s| s.agent == *a))
                    .map(|agent| filter_chip(agent.id(), agent.short_name(), SessionFilter::Only(agent), cx)),
            )
            // Sessions other computers synced that are not here (or were deleted here).
            .when(self.sync_connected(), |d| {
                d.child(filter_chip("filter-synced", t(cx, "sync.sessions_filter"), SessionFilter::Synced, cx))
            })
            // By project, or one list by time; and, by project, all of them folded or unfolded.
            .child(div().flex_1())
            .children((settings(cx).group_sessions && self.session_query(cx).is_empty()).then(|| {
                let open = self.any_session_group_open();
                icon_only_sized(
                    "sessions-fold-all",
                    if open { "fold-vertical" } else { "unfold-vertical" },
                    24.,
                    IconSize::INLINE,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.fold_session_groups(open, cx)),
                )
                .tooltip(crate::ui::Tooltip::text(t(cx, if open { "sessions.fold_all" } else { "sessions.unfold_all" }), None))
            }))
            .child({
                let by_project = settings(cx).group_sessions;
                icon_only_sized("sessions-by-project", "list-tree", 24., IconSize::INLINE, |_, _, cx| {
                    crate::settings::update_settings(cx, |s| s.group_sessions = !s.group_sessions);
                })
                .when(by_project, |d| d.bg(hex_alpha(Chrome::ACCENT, 0.25)))
                .tooltip(crate::ui::Tooltip::text(t(cx, "sessions.by_project"), None))
            });
        let running = self.session_search_running(cx);
        let search = self.render_search_box("session-search", &self.session_search, running, cx).px_3().pb_2();

        let visible = self.visible_sessions(cx);
        let body: AnyElement = if self.session_filter == SessionFilter::Synced {
            self.render_synced_sessions(cx).into_any_element()
        } else if self.sessions_loading && self.sessions.is_empty() {
            hint(t(cx, "sessions.scanning")).into_any_element()
        } else if visible.is_empty() {
            hint(t(cx, "sessions.empty")).into_any_element()
        } else {
            // Only rows in view are built, so long histories scroll smoothly; headings and
            // sessions differ in height, so it is a list that measures its rows.
            let rows = std::rc::Rc::new(self.session_rows(cx));
            self.sync_session_list(&rows);
            let this = cx.entity();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    gpui::list(self.sessions_list.clone(), move |row, _, cx| match rows.get(row) {
                        Some(row) => this.update(cx, |this, cx| this.render_session_list_row(row, cx)),
                        None => div().into_any_element(),
                    })
                    .size_full(),
                )
                .group(crate::ui::SCROLL_GROUP)
                .child(crate::ui::list_scrollbar(self.sessions_list.clone()))
                .into_any_element()
        };
        // While searching: how many sessions matched, and whether conversations are still read.
        let summary = (!self.session_query(cx).is_empty() && self.session_filter != SessionFilter::Synced).then(|| {
            div()
                .flex_shrink_0()
                .px_3()
                .pb_1()
                .flex()
                .items_center()
                .gap_1p5()
                .t_small()
                .text_color(hex(Chrome::MUTED))
                .child(tf(cx, "search.results", &[("n", &visible.len().to_string())]))
                .when(running, |d| d.child(div().t_caption().child(t(cx, "search.searching_conversations"))))
        });
        div().size_full().flex().flex_col().child(search).child(chips).children(summary).child(body)
    }

    /// What made a session a search result, as one line: the words in something said in it (with
    /// the sentence around them), else in its title, folder or id.
    fn session_match_line(&self, session: &agentty_bridge::model::SessionInfo, query: &str, cx: &gpui::App) -> Option<gpui::Div> {
        use super::content_search::{marked, match_line, role_label, snippet};
        let hit = self.session_content_hits.as_ref().filter(|(q, _)| q == query).and_then(|(_, hits)| hits.get(&session.path));
        if let Some(hit) = hit {
            let label = format!("{} · {}", t(cx, "search.in_conversation"), role_label(hit.role, cx));
            let said = format!("{}{}{}", hit.before, hit.matched, hit.after);
            return Some(match_line(label, snippet(hit, 10)).copyable(said));
        }
        if session.title.to_lowercase().contains(query) {
            return Some(match_line(t(cx, "search.in_title"), marked(session.title.clone(), query)).copyable(session.title.clone()));
        }
        if let Some(cwd) = session.cwd.as_deref().filter(|c| c.to_lowercase().contains(query)) {
            return Some(match_line(t(cx, "search.in_folder"), marked(cwd.to_string(), query)).copyable(cwd.to_string()));
        }
        session
            .id
            .to_lowercase()
            .starts_with(query)
            .then(|| match_line(t(cx, "search.in_id"), marked(session.id.clone(), query)).copyable(session.id.clone()))
    }

    /// One session. `place` is the line under its title (its folder; `None` leaves the line out),
    /// `alike` how many more sessions with the same conversation it stands for.
    pub(super) fn render_session_row(
        &self,
        index: usize,
        place: Option<String>,
        alike: usize,
        alike_shown: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = &self.sessions[index];
        let now = now_ms();
        let to = other_agent(session.agent);
        let migrate_from = session.agent;
        let key = session_key(session);
        let favorite = settings(cx).favorite_sessions.contains(&key);
        let (resume, migrate, view, delete) = (session.clone(), session.clone(), session.clone(), session.clone());
        // Already open in this window: continuing it again would only make a second copy.
        let open_here = self.pane_for_session(&session.id, cx).is_some();
        let selected = self.session_viewer.as_ref().is_some_and(|v| v.session.path == session.path);
        let summary = super::resume_hint::session_summary(session);
        // While searching, the line under the folder says what matched and where instead.
        let query = self.session_query(cx);
        let found = (!query.is_empty()).then(|| self.session_match_line(session, &query, cx)).flatten();
        let title_words = if session.title.to_lowercase().contains(&query) { query.as_str() } else { "" };
        div()
            .id(("session", index))
            .group("session-row")
            .px_3()
            .py_2()
            .mb_1()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |d| d.bg(hex(Chrome::SELECTED)))
            .when(!selected, |d| d.hover(|s| s.bg(hex(Chrome::HOVER))))
            // A click shows the conversation; the buttons below continue it.
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_session_viewer(view.clone(), cx)))
            .copyable(session.title.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(crate::brand::avatar_colored(session.agent.id(), 16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .t_body()
                            .text_color(hex(Chrome::FOREGROUND))
                            .child(super::content_search::marked(session.title.clone(), title_words)),
                    )
                    .children((alike > 0).then(|| self.render_alike_pill(index, alike, alike_shown, cx)))
                    .child(div().flex_shrink_0().t_small().text_color(hex(Chrome::MUTED)).child(relative_time(now, session.updated_at)))
                    .child(
                        div()
                            .id(("session-favorite", index))
                            .flex_shrink_0()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .when(!favorite, |d| d.invisible().group_hover("session-row", |s| s.visible()))
                            .hover(|s| s.bg(hex_alpha(0xffffff, 0.08)))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                let key = key.clone();
                                crate::settings::update_settings(cx, move |s| {
                                    if let Some(i) = s.favorite_sessions.iter().position(|k| k == &key) {
                                        s.favorite_sessions.remove(i);
                                    } else {
                                        s.favorite_sessions.insert(0, key);
                                    }
                                });
                            }))
                            .child(icon("star", IconSize::INLINE, hex(if favorite { Chrome::FAVORITE } else { Chrome::MUTED }))),
                    ),
            )
            .children(place.map(|place| {
                let full = session.cwd.clone().unwrap_or_else(|| place.clone());
                div().pl(px(24.)).truncate().t_small().text_color(hex(Chrome::MUTED)).child(place).copyable(full)
            }))
            .child(match found {
                Some(line) => div().pl(px(24.)).child(line),
                None => div().pl(px(24.)).truncate().t_small().text_color(hex(0xa8a8a8)).child(summary.unwrap_or_default()),
            })
            .child(
                div()
                    .pl(px(24.))
                    .pt_1()
                    .flex()
                    .gap_1()
                    .items_center()
                    .overflow_hidden()
                    .child(action_button(
                        ("session-resume", index),
                        if open_here { t(cx, "sessions.go_to") } else { t(cx, "sessions.resume") },
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.resume_session(&resume, window, cx)
                        }),
                    ))
                    // Handing the conversation to the other agent: an icon pair, with a question
                    // before anything runs — it starts a session and costs tokens.
                    .child(
                        div()
                            .id(("session-migrate", index))
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(hex(Chrome::HOVER)))
                            .tooltip(crate::ui::Tooltip::text(tf(cx, "sessions.migrate", &[("name", to.display_name())]), None))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.ask_migrate_session(migrate.clone(), cx);
                            }))
                            .child(crate::brand::avatar_colored(migrate_from.id(), 14.))
                            .child(icon("arrow-right", IconSize::INLINE, hex(Chrome::MUTED)))
                            .child(crate::brand::avatar_colored(to.id(), 14.)),
                    )
                    .child(div().flex_1())
                    // A session running in a pane cannot be deleted: the agent is still writing to
                    // the file, and the pane would be left pointing at nothing.
                    .children((!open_here).then(|| {
                        div()
                            .id(("session-delete", index))
                            .flex_shrink_0()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .invisible()
                            .group_hover("session-row", |s| s.visible())
                            .hover(|s| s.bg(hex_alpha(Chrome::ERROR, 0.18)))
                            .tooltip(crate::ui::Tooltip::text(t(cx, "sessions.delete"), None))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.ask_delete_session(delete.clone(), cx);
                            }))
                            .child(icon("trash-2", IconSize::INLINE, hex(Chrome::MUTED)))
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_tab_strip_in(false, cx)
    }

    /// The tab strip, as a row of its own or (`in_title_bar`) inside the unified header, where it
    /// fills the bar's height and its empty space acts as the title bar: a double-click there zooms
    /// the window instead of opening a tab.
    pub(super) fn render_tab_strip_in(&self, in_title_bar: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let in_plugin_workspace = self.front_plugin_workspace(cx).is_some() && self.page.is_none();
        // Tabs take the room they need (scrolling when crowded); the spacer gets the rest. In the
        // title bar a press on a tab is the tab's, never the bar's (a double-click must not zoom).
        let mut tabs = div()
            .id("tabs")
            .flex()
            .items_end()
            .flex_shrink_1()
            .min_w_0()
            .h_full()
            .px_1()
            .overflow_x_scroll()
            .track_scroll(&self.tab_strip_scroll)
            .when(in_title_bar, |d| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()));
        // The start page is always the first tab, whatever else is open: it is how everything else
        // is reached, and hunting for it depended on which screen you happened to be on.
        let home_active = self.welcome && self.page.is_none();
        let mut run = TabRun { in_title_bar, ..TabRun::default() };
        tabs = tabs.child(
            self.tab_card(div().id("page-tab-home"), "home", home_active, &mut run, cx)
                .flex()
                .items_center()
                .px_3()
                .cursor_pointer()
                .tooltip(crate::ui::Tooltip::text(t(cx, "welcome.open"), None))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_welcome(window, cx)))
                .child(icon("house", IconSize::INLINE, hex(if home_active { Chrome::BRIGHT } else { Chrome::MUTED }))),
        );
        // Tabs set aside for later in this workspace, right after the start page.
        tabs = tabs.children(self.render_todo_button(cx));
        // The workspace's tabs, on every screen: a click on one goes back to it from a page.
        if let Some(ws) = self.workspaces.get(self.active_workspace) {
            // While a file is shown in the editor, its tab is the active one.
            let editing = self.editor_visible(cx);
            for (index, tab) in ws.tabs.iter().enumerate() {
                let active = index == ws.active_tab && !editing && self.page.is_none() && !home_active;
                let card = self.tab_card(div().id(("tab", index)), SharedString::from(format!("tab-{index}")), active, &mut run, cx);
                let view = tab.active.read(cx);
                let leaves = tab.root.leaves();
                let attention = leaves.iter().any(|p| p.read(cx).attention);
                // Session links in this tab (from the Session Flow), shown as a link mark.
                let ids: Vec<u64> = leaves.iter().map(|p| p.read(cx).pane_id).collect();
                let linked =
                    self.flow.edges().iter().filter(|e| ids.contains(&e.from) || ids.contains(&e.to)).map(|e| e.live).reduce(|a, b| a || b);
                // An automation at work (`workspace/setInstanceStatus`): the tab turns and says
                // what it is doing, the whole line on hover.
                let plugin_work = match (&ws.plugin, &tab.instance) {
                    (Some(plugin), Some(instance)) => crate::plugins::instance_status(cx, plugin, &instance.id)
                        .filter(|status| status.state == crate::plugins::InstanceState::Working)
                        .map(|status| status.text.unwrap_or_default()),
                    _ => None,
                };
                let working = view.status.in_turn() || plugin_work.is_some();
                tabs = tabs.child(
                    card.group("tab")
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl_3()
                        .pr_1()
                        .max_w(px(if plugin_work.as_ref().is_some_and(|t| !t.is_empty()) { 360. } else { 240. }))
                        .cursor_pointer()
                        .t_body()
                        .text_color(if active { hex(Chrome::BRIGHT) } else { hex(Chrome::MUTED) })
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, window, cx| this.request_close_tabs(&[index], window, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_tab_menu(index, event.position, cx);
                            }),
                        )
                        // A double-click names the tab, as it does a workspace's card.
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.activate_tab(index, window, cx);
                            if event.click_count() == 2 {
                                this.rename_tab(index, window, cx);
                            }
                        }))
                        // Drag a tab onto another to reorder, or onto a workspace in the sidebar to move it.
                        .on_drag(DraggedTab { workspace: ws.id, index, title: tab.title(cx).into() }, move |dragged, _, _, cx| {
                            super::drop_split::note_tab_drag(dragged.workspace, dragged.index);
                            cx.new(|_| DragPreview { title: dragged.title.clone() })
                        })
                        // Holding a dragged tab over another one opens it, so the tab can be dropped
                        // into the split of that tab (dropping on the tab itself merges it too).
                        .on_drag_move(cx.listener(move |this, event: &gpui::DragMoveEvent<DraggedTab>, window, cx| {
                            if event.bounds.contains(&event.event.position) {
                                this.preview_tab_during_drag(index, window, cx);
                            }
                        }))
                        .drag_over::<DraggedTab>(move |style, dragged, _, _| {
                            if dragged.index == index {
                                style
                            } else if dragged.index > index {
                                style.border_l_2().border_color(hex(Chrome::ACCENT))
                            } else {
                                style.border_r_2().border_color(hex(Chrome::ACCENT))
                            }
                        })
                        .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                            // Dropped on a tab of another workspace, or on itself: just reorder.
                            if this.workspaces.get(this.active_workspace).is_some_and(|ws| ws.id == dragged.workspace) {
                                this.reorder_tab(dragged.workspace, dragged.index, index, cx)
                            } else {
                                this.move_tab_into_tab(dragged, index, window, cx)
                            }
                        }))
                        // No logo here: the tab strip sits right under the workspace card that
                        // already says which agent this is, and a row of them only drew the eye.
                        // What is left is the one thing a tab alone can say — it is working.
                        .when(working, |d| {
                            d.child(crate::ui::dot_spinner(("tab-working", view.pane_id as usize), 12., hex_alpha(Chrome::BRIGHT, 0.9)))
                        })
                        .child(
                            div().truncate().child(
                                // In a plugin's workspace a tab is an automation: the name the plugin gave
                                // it, else "Automation n".
                                match (&ws.plugin, &tab.instance) {
                                    (Some(_), Some(instance)) => instance
                                        .title
                                        .clone()
                                        .unwrap_or_else(|| tf(cx, "plugin_workspace.automation", &[("n", &(index + 1).to_string())])),
                                    _ => tab.title(cx),
                                },
                            ),
                        )
                        .when_some(plugin_work.filter(|text| !text.is_empty()), |d, text| {
                            d.child(div().min_w(px(40.)).truncate().t_small().text_color(hex(Chrome::MUTED)).child(text.clone()))
                                .tooltip(crate::ui::Tooltip::text(text, None))
                        })
                        .when(leaves.len() > 1, |d| {
                            d.child(div().t_small().text_color(hex(Chrome::MUTED)).child(format!("⊞{}", leaves.len())))
                        })
                        .when_some(linked, |d, live| d.child(icon("link", 12., hex(if live { Chrome::ATTENTION } else { Chrome::BLUE }))))
                        .when(attention, |d| d.child(div().size(px(7.)).rounded_full().bg(hex(Chrome::ATTENTION))))
                        .child(
                            div()
                                .id(("tab-close", index))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .when(!active, |d| d.invisible().group_hover("tab", |s| s.visible()))
                                .hover(|s| s.bg(hex_alpha(Chrome::BRIGHT, 0.1)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.request_close_tabs(&[index], window, cx);
                                }))
                                .child(icon("x", IconSize::INLINE, hex(Chrome::FOREGROUND))),
                        ),
                );
            }
        }

        // A page open in front is a tab of its own, after the workspace's.
        if let Some(page) = self.page {
            // Monitoring: AI usage, AI processes, the capture proxy and what the agents can use
            // (skills, subagents, MCP servers) are tabs of one page. The extension tabs carry the
            // category they open, since they are all the same page underneath.
            let category = self.extensions_category(cx);
            let monitoring = || {
                let mut tabs = vec![
                    (Page::Browsers, None, t(cx, "page.browsers")),
                    (Page::Usage, None, t(cx, "page.usage")),
                    (Page::Processes, None, t(cx, "page.processes")),
                    (Page::Worktrees, None, t(cx, "page.worktrees")),
                    (Page::Disk, None, t(cx, "page.disk")),
                    (Page::Extensions, Some("skills"), t(cx, "ext.skills")),
                    (Page::Extensions, Some("agents"), t(cx, "ext.agents")),
                    (Page::Extensions, Some("mcp"), t(cx, "ext.mcp")),
                ];
                // Everything else the extensions page can show (all of them, commands, plugins,
                // connectors) keeps one tab of its own, so no category is left unreachable.
                if page == Page::Extensions && !matches!(category, "skills" | "agents" | "mcp") {
                    tabs.push((Page::Extensions, Some(category), t(cx, "page.extensions")));
                }
                tabs.push((Page::Trash, None, t(cx, "page.trash")));
                tabs
            };
            let pages: Vec<(Page, Option<&'static str>, &str)> = match page {
                Page::Usage | Page::Processes | Page::Worktrees | Page::Disk | Page::Browsers | Page::Extensions | Page::Trash => {
                    monitoring()
                }
                Page::Git => vec![(page, None, t(cx, "page.git"))],
                Page::Flow => vec![(page, None, t(cx, "page.flow"))],
                Page::Settings => vec![(page, None, t(cx, "page.settings"))],
                Page::Plugins => vec![(page, None, t(cx, "page.plugins"))],
                Page::Remote => vec![(page, None, t(cx, "page.remote"))],
                Page::Idea => vec![(page, None, t(cx, "page.idea"))],
                Page::Database => vec![(page, None, t(cx, "page.database"))],
                Page::Board => vec![(page, None, t(cx, "page.board"))],
                Page::Bots => vec![(page, None, t(cx, "page.bots"))],
            };
            for (tab_page, tab_category, label) in pages {
                let active = tab_page == page && tab_category.is_none_or(|c| c == category);
                let key = SharedString::from(format!("page-tab-{label}"));
                // `tab_card` holds the card's hover style, and an element has only one.
                let hovered = self.tab_hover.as_ref() == Some(&key);
                tabs = tabs.child(
                    self.tab_card(div().id(key.clone()), key, active, &mut run, cx)
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl_3()
                        .pr(if active { px(8.) } else { px(12.) })
                        .t_body()
                        .when(active, |d| d.text_color(hex(Chrome::BRIGHT)))
                        .when(!active, |d| {
                            d.text_color(hex(if hovered { Chrome::BRIGHT } else { Chrome::MUTED })).cursor_pointer().on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| match tab_category {
                                    Some(category) => this.open_extensions(category, window, cx),
                                    None => {
                                        this.page = Some(tab_page);
                                        cx.notify();
                                    }
                                },
                            ))
                        })
                        .child(label.to_string())
                        // In a narrow window the page in front may be past the strip's end: brought
                        // into view once, so the strip can still be scrolled away from it.
                        .when(active, |d| {
                            let (strip, revealed, key) = (self.tab_strip_scroll.clone(), self.tab_revealed.clone(), label.to_string());
                            d.child(
                                gpui::canvas(
                                    move |_, _, _| {},
                                    move |bounds, _, window, _| {
                                        let width = f32::from(window.bounds().size.width) as i32;
                                        if revealed.borrow().as_ref() == Some(&(key.clone(), width)) {
                                            return;
                                        }
                                        *revealed.borrow_mut() = Some((key.clone(), width));
                                        let shown = strip.bounds();
                                        let past = bounds.origin.x + px(40.) - (shown.origin.x + shown.size.width);
                                        // The tab's start, before the strip's start (its close button
                                        // and words are after the point this is drawn at).
                                        let before = shown.origin.x + px(160.) - bounds.origin.x;
                                        let offset = strip.offset();
                                        if past > px(0.) {
                                            strip.set_offset(gpui::point(offset.x - past, offset.y));
                                            window.refresh();
                                        } else if before > px(0.) && offset.x < px(0.) {
                                            strip.set_offset(gpui::point((offset.x + before).min(px(0.)), offset.y));
                                            window.refresh();
                                        }
                                    },
                                )
                                .size_0(),
                            )
                        })
                        .when(active, |d| {
                            d.child(icon_only(
                                "page-close",
                                "x",
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.page = None;
                                    this.focus_active(window, cx);
                                    cx.notify();
                                }),
                            ))
                        }),
                );
            }
        }

        // Files open in the editor, after the terminals.
        tabs = tabs.children(self.render_file_tabs(&mut run, cx));

        let _header_button =
            |id: &'static str, glyph: &'static str, label: String, active: bool, on_click: WindowAction, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .h_full()
                    .px_2p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .child(icon(glyph, IconSize::BUTTON, hex(if active { Chrome::BRIGHT } else { Chrome::FOREGROUND })))
                    .t_small()
                    .text_color(if active { hex(Chrome::BRIGHT) } else { hex(Chrome::FOREGROUND) })
                    .when(active, |d| d.bg(hex(Chrome::SELECTED)))
                    .hover(|s| s.bg(hex(Chrome::HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)))
                    .when(!label.is_empty(), |d| d.child(label))
            };

        // The control the onboarding tour asks for gets a pulsing ring.
        let target = self.tour_target();
        let ringed = |button: gpui::Stateful<gpui::Div>, id: &'static str| {
            if target == Some(id) {
                button.child(crate::ui::pulse_ring(id, false))
            } else {
                button
            }
        };

        div()
            .id("tab-strip")
            .map(|d| if in_title_bar { d.h_full() } else { d.h(px(TAB_HEIGHT)) })
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .pr_1()
            .gap_0p5()
            .bg(hex(Chrome::TAB_INACTIVE))
            // The strip's bottom edge, under the tabs: the tab in front covers it, so the tab and
            // what it shows read as one surface.
            .child(bottom_edge())
            .child(tabs)
            // New tab / agent / workspace: right after the last tab, and pinned at the end of the
            // strip once the tabs scroll.
            .child(
                div()
                    .id("launcher-toggle")
                    .flex_shrink_0()
                    .ml_1()
                    .size(px(crate::ui::ICON_BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(self.launcher_open, |d| d.bg(hex(Chrome::SELECTED)))
                    .hover(|s| s.bg(hex(Chrome::HOVER)))
                    .tooltip(crate::ui::Tooltip::text(t(cx, "tooltip.new"), crate::shortcuts::hint("new_terminal", cx)))
                    .child(icon("plus", IconSize::BUTTON, hex(Chrome::FOREGROUND)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        if this.just_dismissed("launcher") {
                            return;
                        }
                        // In a plugin's workspace "+" starts a new automation, not a terminal.
                        if let Some(plugin) = this.front_plugin_workspace(cx).filter(|_| this.page.is_none()) {
                            return this.new_plugin_instance(&plugin, cx);
                        }
                        this.launcher_open = !this.launcher_open;
                        this.launcher_target = LaunchTarget::NewTab;
                        // The menu opens below the button.
                        let position = event.position();
                        this.launcher_at = Some(gpui::point(position.x - px(12.), position.y + px(20.)));
                        this.notices_open = false;
                        if this.launcher_open {
                            this.detect_agents(cx);
                        }
                        cx.notify();
                    })),
            )
            // Empty strip space: double-click opens a new tab, like VS Code.
            .child(
                div()
                    .id("tab-strip-empty")
                    .flex_1()
                    .min_w(px(24.))
                    .h_full()
                    // In the title bar the press goes on to the bar (zoom on double-click).
                    .when(!in_title_bar, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                if event.click_count == 2 {
                                    this.request_launch(PaneKind::Shell, LaunchTarget::NewTab, window, cx);
                                }
                            }),
                        )
                    })
                    // Right-click: the same menu as the + button, where the click was.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.launcher_at = Some(event.position);
                            this.launcher_open = true;
                            this.launcher_target = LaunchTarget::NewTab;
                            this.notices_open = false;
                            this.detect_agents(cx);
                            cx.notify();
                        }),
                    ),
            )
            // In a plugin's own workspace the strip holds its job tabs and the splits only: the
            // browser, the files panel and the other plugins belong to the ordinary layout.
            .when(in_plugin_workspace, |d| {
                d.child(ringed(
                    header_icon(
                        "header-split-right",
                        "columns-2",
                        false,
                        (t(cx, "split.right"), crate::shortcuts::hint("split_right", cx)),
                        cx.listener(|this, _: &ClickEvent, window, cx| this.split(super::Axis::Horizontal, window, cx)),
                    ),
                    "header-split-right",
                ))
            })
            .when(!in_plugin_workspace, |d| {
                d
                    // A tab of one pane has no pane bar: its run button sits here.
                    .children(self.single_pane_tab().and_then(|pane| self.render_run_control(&pane, cx)).map(|run| div().mr_1().child(run)))
                    // Plugins with a panel, then cmux-style quick actions: icons only.
                    .children(self.render_plugin_header_buttons(cx))
                    // Only where a clone makes sense: a plain terminal in an empty folder (or one of
                    // repositories side by side), never in a repository, `/` or the home folder.
                    .when(self.clone_dialog.is_some() || self.clone_offered(cx), |d| {
                        d.child(header_icon(
                            "header-git-clone",
                            "folder-git-2",
                            self.clone_dialog.is_some(),
                            (t(cx, "clone.tooltip"), None),
                            cx.listener(|this, _: &ClickEvent, window, cx| this.open_clone_dialog(window, cx)),
                        ))
                    })
                    // Off with links set to open in the external browser.
                    .when(crate::settings::settings(cx).in_app_browser(), |d| {
                        d.child(ringed(
                            header_icon(
                                "header-browser",
                                "globe",
                                self.browser.is_some(),
                                (t(cx, "tooltip.browser"), crate::shortcuts::hint("browser", cx)),
                                cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_browser(window, cx)),
                            ),
                            "header-browser",
                        ))
                    })
                    // With the tabs in the title bar the mini button sits by the sidebar button.
                    .when(crate::platform::HAS_MINI_MODE && !in_title_bar, |d| {
                        d.child(ringed(
                            header_icon(
                                "header-mini",
                                "picture-in-picture-2",
                                false,
                                (t(cx, "mini.enter"), crate::shortcuts::hint("mini", cx)),
                                cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_mini(window, cx)),
                            ),
                            "header-mini",
                        ))
                    })
                    .child(ringed(
                        header_icon(
                            "header-split-right",
                            "columns-2",
                            false,
                            (t(cx, "split.right"), crate::shortcuts::hint("split_right", cx)),
                            cx.listener(|this, _: &ClickEvent, window, cx| this.split(super::Axis::Horizontal, window, cx)),
                        ),
                        "header-split-right",
                    ))
                    .child(header_icon(
                        "header-split-down",
                        "rows-2",
                        false,
                        (t(cx, "split.down"), crate::shortcuts::hint("split_down", cx)),
                        cx.listener(|this, _: &ClickEvent, window, cx| this.split(super::Axis::Vertical, window, cx)),
                    ))
                    // The files panel docks at the right edge, so its button is the last one. A tree, not a
                    // framed panel: next to the split buttons a frame reads as one more way to split.
                    .child(ringed(self.files_button(cx), "header-files"))
            })
    }

    pub(super) fn render_launcher(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let entry = |id: SharedString,
                     logo: Option<&'static str>,
                     label: String,
                     shortcut: &'static str,
                     action: WindowAction,
                     cx: &mut Context<Self>| {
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
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| action(this, window, cx)))
                // The launcher is where a tool is chosen: its colour is the point here.
                .child(match logo {
                    Some(logo) => crate::brand::avatar_brand(logo, 18.),
                    None => div().flex_shrink_0().size(px(18.)).flex().items_center().justify_center().child(icon(
                        "square-plus",
                        IconSize::INLINE,
                        hex(Chrome::MUTED),
                    )),
                })
                .child(div().flex_1().min_w_0().truncate().t_body().child(label))
                .child(div().t_small().text_color(hex(Chrome::MUTED)).child(crate::keymap::display(shortcut).into_owned()))
        };
        let installed = self.installed.clone().unwrap_or_default();
        let detected = self.installed.is_some();

        let mut menu = popover()
            .id("launcher")
            .w(px(300.))
            // Never taller than the window leaves room for (a short window scrolls it).
            .max_h(px(560.).min(window.viewport_size().height - px(16.)))
            .overflow_y_scroll()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if std::mem::take(&mut this.launcher_open) {
                    this.note_dismissed("launcher");
                }
                cx.notify();
            }))
            // Where what is picked below opens. A split starts in the tab's folder — and an agent
            // there gets its own working tree when another one already works in the project.
            .child({
                let has_tab = self.active_pane().is_some();
                let target = |id: &'static str, glyph: &'static str, label: &'static str, value: LaunchTarget, cx: &mut Context<Self>| {
                    let active = self.launcher_target == value;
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
                        .text_color(hex(if active { Chrome::BRIGHT } else { Chrome::MUTED }))
                        .when(active, |d| d.bg(hex(Chrome::SELECTED)))
                        .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                        .child(icon(glyph, 12., hex(if active { Chrome::BRIGHT } else { Chrome::MUTED })))
                        .child(div().min_w_0().truncate().child(t(cx, label)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.launcher_target = value;
                            cx.notify();
                        }))
                };
                div()
                    .mx_2()
                    .mb_1()
                    .p_0p5()
                    .flex()
                    .gap_0p5()
                    .rounded_md()
                    .bg(hex(Chrome::PANEL))
                    .child(target("launch-target-tab", "plus", "launcher.target_tab", LaunchTarget::NewTab, cx))
                    .when(has_tab, |d| {
                        d.child(target("launch-target-right", "columns-2", "launcher.target_right", LaunchTarget::SplitRight, cx))
                            .child(target("launch-target-down", "rows-2", "launcher.target_down", LaunchTarget::SplitDown, cx))
                    })
            })
            .child(entry(
                "launch-shell".into(),
                Some("shell"),
                t(cx, "welcome.terminal").into(),
                crate::shortcuts::hint("new_terminal", cx).unwrap_or(""),
                Box::new(|this, w, cx| this.request_launch(PaneKind::Shell, this.launcher_target, w, cx)),
                cx,
            ));
        if self.offers_agent("claude", cx) {
            menu = menu.child(entry(
                "launch-claude".into(),
                Some("claude"),
                "Claude Code".into(),
                crate::shortcuts::hint("new_claude", cx).unwrap_or(""),
                Box::new(|this, w, cx| this.request_launch(PaneKind::Claude, this.launcher_target, w, cx)),
                cx,
            ));
        }
        if self.offers_agent("codex", cx) {
            menu = menu.child(entry(
                "launch-codex".into(),
                Some("codex"),
                "Codex".into(),
                crate::shortcuts::hint("new_codex", cx).unwrap_or(""),
                Box::new(|this, w, cx| this.request_launch(PaneKind::Codex, this.launcher_target, w, cx)),
                cx,
            ));
        }
        let agent_entry = |agent: &'static crate::agents::AgentCli, cx: &mut Context<Self>| {
            let (title, command) = (agent.name.to_string(), agent.binary.to_string());
            entry(
                SharedString::from(format!("launch-agent-{}", agent.id)),
                Some(agent.id),
                agent.name.into(),
                "",
                Box::new(move |this, w, cx| {
                    this.request_launch(
                        LaunchChoice::Command { title: title.clone(), command: command.clone() },
                        this.launcher_target,
                        w,
                        cx,
                    )
                }),
                cx,
            )
        };
        let enabled = |agent: &&crate::agents::AgentCli| crate::settings::settings(cx).agent_enabled(agent.id);
        let primary: Vec<_> = installed.other_agents().filter(|a| a.primary).filter(enabled).collect();
        let more: Vec<_> = installed.other_agents().filter(|a| !a.primary).filter(enabled).collect();
        for agent in primary {
            menu = menu.child(agent_entry(agent, cx));
        }
        if !more.is_empty() || !installed.ollama_models.is_empty() {
            let open = self.launcher_more;
            menu = menu.child(
                div()
                    .id("launch-more")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(hex(Chrome::HOVER)))
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, IconSize::INLINE, hex(Chrome::MUTED)))
                    .child(div().flex_1().t_body().text_color(hex(Chrome::FOREGROUND)).child(t(cx, "launcher.more_models")))
                    .child(
                        div()
                            .t_small()
                            .text_color(hex(Chrome::MUTED))
                            .child((more.len() + installed.ollama_models.len().min(8)).to_string()),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.launcher_more = !this.launcher_more;
                        cx.notify();
                    })),
            );
            if open {
                let mut list = div().pl_4().flex().flex_col();
                for agent in more {
                    list = list.child(agent_entry(agent, cx));
                }
                for model in installed.ollama_models.iter().take(8) {
                    let (title, command) = (format!("Ollama · {model}"), format!("ollama run {}", crate::launch::shell_quote(model)));
                    list = list.child(entry(
                        SharedString::from(format!("launch-ollama-{model}")),
                        Some("ollama"),
                        format!("Ollama · {model}"),
                        "",
                        Box::new(move |this, w, cx| {
                            this.request_launch(
                                LaunchChoice::Command { title: title.clone(), command: command.clone() },
                                this.launcher_target,
                                w,
                                cx,
                            )
                        }),
                        cx,
                    ));
                }
                menu = menu.child(list);
            }
        }
        if detected && !installed.has("claude") && !installed.has("codex") && installed.other_agents().next().is_none() {
            menu = menu.child(hint(t(cx, "launcher.no_agents")));
        }
        let menu = menu
            .child(div().my_1().h(px(1.)).bg(hex(Chrome::OVERLAY_BORDER)))
            .child(entry(
                "launch-workspace".into(),
                None,
                t(cx, "new.workspace").into(),
                crate::shortcuts::hint("new_workspace", cx).unwrap_or(""),
                Box::new(|this, w, cx| this.open_new_workspace_page(w, cx)),
                cx,
            ))
            .when_some(self.pick_agent(None, true, cx), |menu, lead| {
                menu.child(entry(
                    "launch-chat-workspace".into(),
                    Some(lead.id()),
                    t(cx, "new.chat_workspace").into(),
                    "",
                    Box::new(|this, w, cx| this.request_launch(LaunchChoice::Chat, LaunchTarget::NewWorkspace, w, cx)),
                    cx,
                ))
            })
            // Last: what opens something new comes first, putting something back comes after it.
            .children(self.render_reopen_tabs(cx));
        // Right-clicked on the tab strip: open where the click was; else under the + button.
        match self.launcher_at {
            Some(position) => gpui::deferred(
                gpui::anchored().position(position).snap_to_window_with_margin(px(8.)).child(crate::ui::fade_in("launcher-fade", menu)),
            )
            .with_priority(3)
            .into_any_element(),
            None => div()
                .absolute()
                .top(px(TAB_HEIGHT + 4.))
                .right(px(8.))
                .child(crate::ui::snapped(crate::ui::fade_in("launcher-fade", menu), gpui::Anchor::TopRight, 3))
                .into_any_element(),
        }
    }

    /// "Group: none / A / B" chips on the new-workspace page (only when groups exist).
    fn render_group_choice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.groups.is_empty() {
            return None;
        }
        let chip = |id: SharedString, label: String, selected: bool, group: Option<u64>, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .t_small()
                .cursor_pointer()
                .border_color(hex(if selected { Chrome::ACCENT } else { Chrome::BORDER }))
                .bg(if selected { hex_alpha(Chrome::ACCENT, 0.2) } else { hex_alpha(0, 0.) })
                .text_color(hex(if selected { Chrome::BRIGHT } else { Chrome::FOREGROUND }))
                .hover(|s| s.border_color(hex_alpha(Chrome::ACCENT, 0.7)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.new_workspace_group = group;
                    cx.notify();
                }))
        };
        let mut row = div().pt_1().flex().flex_wrap().items_center().gap_1();
        row = row.child(div().t_small().text_color(hex(Chrome::MUTED)).mr_1().child(t(cx, "welcome.group_label")));
        row = row.child(chip("new-ws-group-none".into(), t(cx, "ungrouped").to_string(), self.new_workspace_group.is_none(), None, cx));
        for group in &self.groups {
            row = row.child(chip(
                SharedString::from(format!("new-ws-group-{}", group.id)),
                group.name.clone(),
                self.new_workspace_group == Some(group.id),
                Some(group.id),
                cx,
            ));
        }
        Some(row)
    }

    /// First-run screen, and the start page of a new workspace (with a name field and cancel):
    /// what to start, what ran recently, and what else Agentty does.
    pub(super) fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let starting = self.new_workspace.as_ref().map(|(input, _)| input.clone());
        let tile = |id: SharedString, art: gpui::Div, label: String, body: String| {
            div()
                .id(id)
                .flex_1()
                .min_w(px(WELCOME_CARD_MIN_WIDTH))
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .rounded_lg()
                .cursor_pointer()
                .border_1()
                .border_color(hex(Chrome::BORDER))
                .bg(hex(Chrome::OVERLAY))
                .hover(|s| s.bg(hex(Chrome::HOVER)).border_color(hex_alpha(Chrome::ACCENT, 0.7)))
                .child(art)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(div().truncate().t_body().font_weight(FontWeight::MEDIUM).text_color(hex(Chrome::BRIGHT)).child(label))
                        .child(div().truncate().t_small().text_color(hex(Chrome::MUTED)).child(body)),
                )
        };
        // A card that shows an icon instead of a brand logo.
        let glyph_tile = |glyph: &'static str, color: u32| crate::brand::tinted_tile(color, 36.).child(icon(glyph, 20., hex(color)));
        let card = |id: SharedString, art: gpui::Div, label: String, body: String, choice: LaunchChoice, cx: &mut Context<Self>| {
            tile(id, art, label, body).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.request_launch(choice.clone(), LaunchTarget::NewWorkspace, window, cx)
            }))
        };
        // Claude Code and Codex are what Agentty is for: they are always offered, and picking one
        // that isn't installed explains how to get it — and only that: click listeners add up, so
        // this card must not carry the launch listener as well. Other CLIs only show up once they
        // are there.
        let missing = |id: &'static str, name: &'static str, url: &'static str, cx: &mut Context<Self>| {
            let not_installed = t(cx, "welcome.not_installed").to_string();
            tile(SharedString::from(format!("welcome-{id}")), crate::brand::tile(id, 36.), name.to_string(), not_installed).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.install_hint = Some((id, name, url));
                    cx.notify();
                }),
            )
        };
        let mut cards = div().w_full().flex().flex_wrap().gap_3();
        if starting.is_none() && settings(cx).idea_mode {
            let (label, body) = (t(cx, "idea.menu").to_string(), t(cx, "welcome.idea_body").to_string());
            cards = cards.child(
                tile("welcome-idea".into(), glyph_tile("lightbulb", Chrome::ORANGE), label, body)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_idea_page(window, cx))),
            );
        }
        let terminal_body = t(cx, "welcome.terminal_body").to_string();
        let shell = crate::brand::tile("shell", 36.);
        cards =
            cards.child(card("welcome-shell".into(), shell, t(cx, "welcome.terminal").into(), terminal_body, PaneKind::Shell.into(), cx));
        // An agent turned off in Settings → Agents has no card at all, installed or not.
        let prefs = crate::settings::settings(cx).clone();
        if !self.is_installed("claude") && prefs.agent_enabled("claude") {
            cards = cards.child(missing("claude", "Claude Code", CLAUDE_INSTALL_URL, cx));
        } else if self.offers_agent("claude", cx) {
            let body = tf(cx, "welcome.maker_body", &[("maker", "Anthropic")]);
            cards = cards.child(card(
                "welcome-claude".into(),
                crate::brand::tile("claude", 36.),
                "Claude Code".into(),
                body,
                PaneKind::Claude.into(),
                cx,
            ));
        }
        // An orchestrator: Claude Code (or Codex) leading a team of agents for one goal.
        if self.pick_agent(None, true, cx).is_some() && settings(cx).orchestration {
            let group = self.new_workspace_group;
            let body = t(cx, "orch.card_body").to_string();
            cards = cards.child(
                tile("welcome-orchestrator".into(), glyph_tile("orbit", Chrome::BLUE), t(cx, "orch.card").into(), body).on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_orchestrator_dialog(super::orchestrator::Place::NewWorkspace { group }, window, cx)
                    }),
                ),
            );
        }
        // A chat runs Claude Code or Codex as its lead, but gets its own icon and color so the cards don't look alike.
        if self.pick_agent(None, true, cx).is_some() {
            let body = t(cx, "welcome.chat_body").to_string();
            let art = glyph_tile("message-square-code", Chrome::PURPLE);
            cards = cards.child(card("welcome-chat".into(), art, t(cx, "welcome.chat").into(), body, LaunchChoice::Chat, cx));
        }
        if !self.is_installed("codex") && prefs.agent_enabled("codex") {
            cards = cards.child(missing("codex", "Codex", CODEX_INSTALL_URL, cx));
        } else if self.offers_agent("codex", cx) {
            let body = tf(cx, "welcome.maker_body", &[("maker", "OpenAI")]);
            cards = cards.child(card(
                "welcome-codex".into(),
                crate::brand::tile("codex", 36.),
                "Codex".into(),
                body,
                PaneKind::Codex.into(),
                cx,
            ));
        }
        for agent in self.installed.iter().flat_map(|i| i.other_agents()).filter(|a| a.primary && prefs.agent_enabled(a.id)) {
            let choice = LaunchChoice::Command { title: agent.name.to_string(), command: agent.binary.to_string() };
            let body = if agent.maker.is_empty() {
                t(cx, "welcome.agent_body").to_string()
            } else {
                tf(cx, "welcome.maker_body", &[("maker", agent.maker)])
            };
            let art = crate::brand::tile(agent.id, 36.);
            cards = cards.child(card(SharedString::from(format!("welcome-{}", agent.id)), art, agent.name.to_string(), body, choice, cx));
        }
        // Invisible cards keep the last row on the same columns as the rows above it. They carry a
        // card's padding and border width too: free space is shared on top of those.
        for _ in 0..3 {
            cards = cards.child(div().flex_1().min_w(px(WELCOME_CARD_MIN_WIDTH)).h_0().px(px(17.)));
        }
        let more = self
            .installed
            .as_ref()
            .is_some_and(|i| i.other_agents().any(|a| !a.primary && prefs.agent_enabled(a.id)) || !i.ollama_models.is_empty());
        let quiet_button = |id: &'static str, label: String| {
            div()
                .id(id)
                .flex_shrink_0()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .border_1()
                .border_color(hex(Chrome::BORDER))
                .t_small()
                .text_color(hex(Chrome::MUTED))
                .hover(|s| s.bg(hex(Chrome::HOVER)).text_color(hex(Chrome::BRIGHT)))
                .child(label)
        };
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap_4()
            .child(gpui::img("brand/logo.png").size(px(52.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(hex(Chrome::BRIGHT))
                            .child(if starting.is_some() { t(cx, "new.workspace").to_string() } else { "Agentty".to_string() }),
                    )
                    .child(div().truncate().t_body().text_color(hex(Chrome::MUTED)).child(t(cx, "tagline"))),
            )
            .when(starting.is_some() && !self.workspaces.is_empty(), |d| {
                d.child(quiet_button("welcome-cancel", t(cx, "confirm.cancel").to_string()).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.new_workspace = None;
                        this.focus_active(window, cx);
                        cx.notify();
                    },
                )))
            })
            // Opened from the sidebar with workspaces already running: a way back to them.
            .when(self.welcome && starting.is_none() && !self.workspaces.is_empty(), |d| {
                d.child(
                    quiet_button("welcome-back", t(cx, "welcome.back").to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_welcome(window, cx))),
                )
            });
        let heading = |label: String| div().t_body().font_weight(crate::theme::EMPHASIS).text_color(hex(Chrome::FOREGROUND)).child(label);
        // A short window scrolls rather than stacking the page on top of its own footer.
        // A definite width capped by the window, not a full width capped at WELCOME_WIDTH: the
        // cards wrap against the width the layout was given, and with `max_w` that was the whole
        // window, so a wide one put every card on one line, past the page's right edge.
        let page = div()
            .w(px(WELCOME_WIDTH))
            .max_w_full()
            .mx_auto()
            .flex()
            .flex_col()
            .gap_6()
            .px_6()
            .pt(px(48.))
            .pb_8()
            // Something important is missing: say so above everything else.
            .when(starting.is_none(), |d| d.children(self.render_setup_banner(cx)))
            .child(header)
            .when_some(starting.clone(), |d, input| {
                d.child(
                    div()
                        .w(px(360.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "welcome.name_label")))
                        .child(
                            div()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(hex(Chrome::ACCENT))
                                .bg(hex(0x1a1a1a))
                                .t_body()
                                .text_color(hex(Chrome::BRIGHT))
                                .child(input),
                        )
                        .children(self.render_group_choice(cx)),
                )
            })
            .child(div().w_full().flex().flex_col().gap_3().child(heading(t(cx, "welcome.start").to_string())).child(cards).when(
                more,
                |d| {
                    d.child(
                        div()
                            .id("welcome-more")
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .cursor_pointer()
                            .t_small()
                            .text_color(hex(Chrome::MUTED))
                            .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                            .child(t(cx, "launcher.more_models"))
                            .child(icon("chevron-down", IconSize::INLINE, hex(Chrome::MUTED)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.launcher_open = true;
                                this.launcher_more = true;
                                this.detect_agents(cx);
                                cx.notify();
                            })),
                    )
                },
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_6()
                    .child(self.render_welcome_recent(heading(t(cx, "welcome.recent").to_string()), cx))
                    .child(self.render_welcome_explore(heading(t(cx, "welcome.explore").to_string()), cx)),
            );
        div()
            .size_full()
            .relative()
            .bg(hex(Chrome::EDITOR))
            .child(
                div()
                    .id("welcome-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.welcome_scroll)
                    // Room for the footer, which sits over the bottom of the page.
                    .pb(px(FOOTER_HEIGHT))
                    .child(page),
            )
            .group(crate::ui::SCROLL_GROUP)
            .child(crate::ui::scrollbar(self.welcome_scroll.clone()))
            .child(self.render_welcome_footer(cx))
    }

    /// The sessions touched last, one click from running again.
    fn render_welcome_recent(&self, heading: gpui::Div, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let mut list = div().flex().flex_col();
        for (index, session) in self.sessions.iter().take(WELCOME_RECENT).enumerate() {
            let resume = session.clone();
            let folder = session.cwd.as_ref().map(|cwd| tilde(std::path::Path::new(cwd))).unwrap_or_default();
            list = list.child(
                div()
                    .id(("welcome-recent", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(hex(Chrome::HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.resume_session(&resume, window, cx)))
                    .child(crate::brand::avatar_colored(session.agent.id(), 18.))
                    .child(div().flex_1().min_w_0().truncate().t_body().text_color(hex(Chrome::FOREGROUND)).child(session.title.clone()))
                    .child(div().flex_shrink_0().max_w(px(170.)).truncate().t_small().text_color(hex(Chrome::MUTED)).child(folder))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(30.))
                            .flex()
                            .justify_end()
                            .t_small()
                            .text_color(hex(Chrome::MUTED))
                            .child(relative_time(now, session.updated_at)),
                    ),
            );
        }
        div().flex_1().min_w(px(320.)).flex().flex_col().gap_2().child(heading).child(if self.sessions.is_empty() {
            div().px_2().py_1p5().t_small().text_color(hex(Chrome::MUTED)).child(t(cx, "welcome.recent_empty")).into_any_element()
        } else {
            list.into_any_element()
        })
    }

    /// What else Agentty does besides terminals, each one click away.
    fn render_welcome_explore(&self, heading: gpui::Div, cx: &mut Context<Self>) -> impl IntoElement {
        let row =
            |id: &'static str, glyph: &'static str, color: u32, label: String, body: String, open: ViewAction, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(hex(Chrome::HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| open(this, cx)))
                    .child(crate::brand::tinted_tile(color, 28.).child(icon(glyph, 15., hex(color))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().t_body().text_color(hex(Chrome::FOREGROUND)).child(label))
                            .child(div().truncate().t_small().text_color(hex(Chrome::MUTED)).child(body)),
                    )
            };
        let launch = (t(cx, "launch.menu").to_string(), t(cx, "launch.menu_body").to_string());
        let flow = (t(cx, "page.flow").to_string(), t(cx, "welcome.flow_body").to_string());
        let usage = (t(cx, "page.monitoring").to_string(), t(cx, "welcome.usage_body").to_string());
        let plugins = (t(cx, "page.plugins").to_string(), t(cx, "welcome.plugins_body").to_string());
        div().flex_1().min_w(px(280.)).flex().flex_col().gap_2().child(heading).child(
            div()
                .flex()
                .flex_col()
                .child(row("welcome-launch", "rocket", Chrome::ORANGE, launch.0, launch.1, Box::new(|this, cx| this.open_launch(cx)), cx))
                .child(row(
                    "welcome-flow",
                    "orbit",
                    Chrome::PURPLE,
                    flow.0,
                    flow.1,
                    Box::new(|this, cx| this.open_page(Page::Flow, cx)),
                    cx,
                ))
                .child(row(
                    "welcome-usage",
                    "zap",
                    Chrome::GREEN,
                    usage.0,
                    usage.1,
                    Box::new(|this, cx| this.open_page(Page::Usage, cx)),
                    cx,
                ))
                .child(row(
                    "welcome-plugins",
                    "puzzle",
                    Chrome::BLUE,
                    plugins.0,
                    plugins.1,
                    Box::new(|this, cx| this.open_plugins_page(None, cx)),
                    cx,
                )),
        )
    }

    /// Links and copyright at the bottom of the start page, like the website's footer.
    fn render_welcome_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let link = |id: &'static str, label: String, url: &'static str| {
            div()
                .id(id)
                .px_1()
                .cursor_pointer()
                .text_color(hex(Chrome::MUTED))
                .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                .child(label)
                .on_click(move |_: &ClickEvent, _, cx| cx.open_url(url))
        };
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(FOOTER_HEIGHT))
            .bg(hex(Chrome::EDITOR))
            // Too narrow for one line (a docked panel beside it): it continues on a second line, and whatever
            // still doesn't fit is cut off instead of running out on both sides.
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .justify_center()
            .gap_x_3()
            .overflow_hidden()
            .t_caption()
            .text_color(hex(Chrome::MUTED))
            .child(link("welcome-about", t(cx, "welcome.about").to_string(), super::update::WEBSITE))
            .child(link("welcome-releases", t(cx, "welcome.releases").to_string(), RELEASES_URL))
            .child(link("welcome-github", "GitHub".to_string(), GITHUB_URL))
            .child(div().opacity(0.6).child(format!("© {COPYRIGHT_YEAR} Agentty ·")))
            .child(link("welcome-author", "raylee.app".to_string(), AUTHOR_URL))
    }

    /// Scrolls the workspace list while a card is dragged near its top or bottom edge, and keeps
    /// scrolling while the pointer stays there (drag events stop arriving once it holds still).
    pub(super) fn drag_autoscroll(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let bounds = self.sidebar_scroll.bounds();
        let (top, height) = (f32::from(bounds.origin.y), f32::from(bounds.size.height));
        if height <= 0. {
            return;
        }
        let y = f32::from(position.y);
        let delta = if y < top + DRAG_EDGE {
            ((top + DRAG_EDGE - y) / DRAG_EDGE).clamp(0., 1.) * DRAG_SCROLL_STEP
        } else if y > top + height - DRAG_EDGE {
            -((y - (top + height - DRAG_EDGE)) / DRAG_EDGE).clamp(0., 1.) * DRAG_SCROLL_STEP
        } else {
            0.
        };
        self.drag_scroll_delta = delta;
        if delta == 0. {
            self.drag_scroll = None;
            return;
        }
        if self.drag_scroll.is_some() {
            return;
        }
        self.drag_scroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DRAG_SCROLL_TICK).await;
                let running = this.update(cx, |this, cx| this.apply_drag_scroll(cx)).unwrap_or(false);
                if !running {
                    break;
                }
            }
            let _ = this.update(cx, |this, _| this.drag_scroll = None);
        }));
    }

    /// One auto-scroll tick; `false` once there is nothing left to scroll or no drag is running.
    fn apply_drag_scroll(&mut self, cx: &mut Context<Self>) -> bool {
        let delta = self.drag_scroll_delta;
        if delta == 0. {
            return false;
        }
        let max = f32::from(self.sidebar_scroll.max_offset().y);
        let offset = self.sidebar_scroll.offset();
        let next = (f32::from(offset.y) + delta).clamp(-max, 0.);
        if next == f32::from(offset.y) {
            return false;
        }
        self.sidebar_scroll.set_offset(gpui::point(offset.x, gpui::px(next)));
        cx.notify();
        true
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_pane().map(|p| p.read(cx));
        let kind = active.map(|v| match v.display_kind() {
            PaneKind::Shell => t(cx, "status.shell").to_string(),
            PaneKind::Claude => with_version("Claude Code", self.installed.as_ref().and_then(|i| i.version("claude"))),
            PaneKind::Codex => with_version("Codex", self.installed.as_ref().and_then(|i| i.version("codex"))),
        });
        // Where the active terminal is. It is the only place the path is shown now: the pane's own
        // bar had it too, and one of them was always cut short.
        let cwd = active.map(|v| v.display_cwd());
        let glyph = active.map_or("shell", |v| crate::brand::kind_id(v.display_kind()));
        // Two groups, like the window's title bar: where you are on the left (version, agent,
        // folder), what you can do on the right (tools, the agent's menus, sleep, voice). Every
        // item is a full-height chip of the same padding, and a thin rule parts the groups.
        let rule = || div().flex_shrink_0().w(px(1.)).h(px(12.)).mx_1().bg(hex(Chrome::BORDER));
        let tools: Vec<AnyElement> = self
            .render_plugin_status_items(cx)
            .into_iter()
            .chain(self.render_run_chip(cx))
            .chain(self.render_docker_chip(cx))
            .chain(self.render_db_chip(cx))
            .collect();
        let agent_menus: Vec<AnyElement> = self.render_status_icons(cx).into_iter().chain(self.render_advisor_chip(cx)).collect();
        let has_tools = !tools.is_empty();
        let has_agent_menus = !agent_menus.is_empty();
        div()
            .h(px(STATUS_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_1p5()
            .bg(hex(Chrome::STATUS_BAR))
            .border_t_1()
            .border_color(hex(Chrome::BORDER))
            .t_small()
            .text_color(hex(Chrome::MUTED))
            .child(div().flex_shrink_0().pr_1p5().child(self.render_version_status(cx)))
            .children(kind.map(|kind| {
                div()
                    .flex_shrink_0()
                    .h_full()
                    .px_1p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(crate::brand::avatar_colored(glyph, 12.))
                    .child(kind)
            }))
            .children(cwd.map(|cwd| {
                let reveal = cwd.clone();
                div()
                    .id("status-folder")
                    .flex_shrink_1()
                    .min_w_0()
                    .h_full()
                    .px_1p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .hover(|s| s.text_color(hex(Chrome::BRIGHT)))
                    .tooltip(crate::ui::Tooltip::text(tilde(&cwd), Some(super::layout::REVEAL_HINT)))
                    .on_click(move |event: &ClickEvent, _, _: &mut gpui::App| {
                        if crate::keymap::link_modifier(&event.modifiers()) {
                            crate::platform::reveal(&reveal);
                        }
                    })
                    .copyable(cwd.to_string_lossy().to_string())
                    .child(icon("folder", 12., hex(Chrome::MUTED)))
                    // Cut in the middle past 50 characters: a worktree path is mostly its ends, and
                    // the whole thing pushed everything else off the bar.
                    .child(div().min_w_0().truncate().child(crate::ui::middle_ellipsis(&tilde(&cwd), 50)))
            }))
            .child(div().flex_1().min_w_0().px_1p5().truncate().children(self.status.clone()))
            .children(tools)
            .when(has_tools && has_agent_menus, |d| d.child(rule()))
            .children(agent_menus)
            .when(has_tools || has_agent_menus, |d| d.child(rule()))
            .children(self.render_remote_mode_chip(cx))
            .child(self.render_sleep_chip(cx))
            .children(self.render_mic_button(cx))
    }
}

/// "Claude Code v2.1.274", or just the name while the CLI version is unknown.
fn with_version(name: &str, version: Option<&str>) -> String {
    version.map_or_else(|| name.to_string(), |v| format!("{name} v{v}"))
}

/// Title of a closed tab (its first pane) and how many panes it had.
fn closed_tab_label(node: &super::persist::NodeSnapshot) -> (String, usize) {
    match node {
        super::persist::NodeSnapshot::Pane(pane) => (pane.title.clone(), 1),
        super::persist::NodeSnapshot::Split { children, .. } => {
            let parts: Vec<(String, usize)> = children.iter().map(closed_tab_label).collect();
            let title = parts.first().map(|(t, _)| t.clone()).unwrap_or_default();
            (title, parts.iter().map(|(_, n)| n).sum())
        }
    }
}

/// A strip's bottom edge, drawn as its first child so the tab in front can paint over it.
fn bottom_edge() -> gpui::Div {
    div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(hex(Chrome::BORDER))
}

impl Workbench {
    /// The look every tab of the strip shares. The tab in front is a card with rounded top
    /// corners standing on the content below it; the others are text that lights up under the
    /// pointer, with a thin line between two of them.
    pub(super) fn tab_card(
        &self,
        tab: gpui::Stateful<gpui::Div>,
        key: impl Into<SharedString>,
        active: bool,
        run: &mut TabRun,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let key: SharedString = key.into();
        let plain = !active && self.tab_hover.as_ref() != Some(&key);
        let separator = plain && run.plain_before;
        run.plain_before = plain;
        tab.relative()
            .h(px(if run.in_title_bar { TITLE_TAB_CARD_HEIGHT } else { TAB_CARD_HEIGHT }))
            .when(run.in_title_bar, |d| d.pb(px(TITLE_TAB_LIFT)))
            .flex_shrink_0()
            .map(|d| {
                if active {
                    d.bg(hex(Chrome::EDITOR)).rounded_t(px(8.)).border_t_1().border_l_1().border_r_1().border_color(hex(Chrome::BORDER))
                } else {
                    d.rounded_md().hover(|s| s.bg(hex_alpha(Chrome::BRIGHT, 0.06)))
                }
            })
            .when(separator, |d| d.child(div().absolute().left(px(-2.)).top(px(7.)).h(px(15.)).w(px(1.)).bg(hex(Chrome::BORDER))))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.tab_hover = Some(key.clone());
                } else if this.tab_hover.as_ref() == Some(&key) {
                    this.tab_hover = None;
                } else {
                    return;
                }
                cx.notify();
            }))
    }
}
