//! Remote mode in a window of its own: only the other Agentty, beside this computer's own windows,
//! so there is no local mode to switch to. One such window at a time; closing it disconnects.

use super::view::{Link, RemoteView};
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, Context, Entity, Global, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions,
};

use crate::theme::{hex, Chrome};

pub struct RemoteWindow {
    view: Entity<RemoteView>,
    title: String,
}

#[derive(Default)]
struct OpenRemoteWindow(Option<WindowHandle<RemoteWindow>>);

impl Global for OpenRemoteWindow {}

fn handle(cx: &App) -> Option<WindowHandle<RemoteWindow>> {
    cx.try_global::<OpenRemoteWindow>().and_then(|open| open.0)
}

/// Brings the remote window forward; false when none is open.
pub fn focus_open(cx: &mut App) -> bool {
    let Some(handle) = handle(cx) else { return false };
    handle.update(cx, |_, window, _| window.activate_window()).is_ok()
}

/// How the remote window's connection is, for the local status bar.
pub fn link(cx: &App) -> Option<Link> {
    let window = handle(cx)?.read(cx).ok()?;
    Some(window.view.read(cx).link())
}

/// Opens the remote window, or brings it forward.
pub fn open(cx: &mut App) {
    if focus_open(cx) {
        return;
    }
    let min_size = size(px(720.), px(440.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1300.), px(820.)), cx))),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::i18n::t(cx, "remote_mode.chip").into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: Some(point(px(12.), px(11.))),
        }),
        window_decorations: crate::platform::decorations::requested(cx.compositor_name()),
        window_min_size: Some(min_size),
        app_id: Some(crate::APP_ID.into()),
        icon: crate::window_icon(),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        window.set_app_id(crate::APP_ID);
        cx.new(|cx| {
            let view = cx.new(|cx| RemoteView::new(window, cx));
            view.update(cx, |view, cx| view.set_shown(true, window, cx));
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            RemoteWindow { view, title: String::new() }
        })
    });
    if let Ok(handle) = opened {
        cx.set_global(OpenRemoteWindow(Some(handle)));
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

/// Debug commands for the remote window's view; `mode-snap <path>` takes a picture of the window.
pub fn debug(what: &str, value: &str, cx: &mut App) {
    let Some(handle) = handle(cx) else { return };
    #[cfg(target_os = "macos")]
    if what == "mode-snap" {
        let path = std::path::PathBuf::from(value);
        let _ = handle.update(cx, |_, window, cx| {
            let Some(ns) = crate::native::ns_window(window) else { return };
            crate::native::order_front_regardless(ns);
            window.refresh();
            let number = crate::native::window_number(ns) as u32;
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                let _ = crate::debug::capture_window(number, &path);
            })
            .detach();
        });
        return;
    }
    let (what, value) = (what.to_string(), value.to_string());
    let _ = handle.update(cx, |remote, window, cx| remote.view.update(cx, |view, cx| view.debug(&what, &value, window, cx)));
}

/// A file dropped on the remote window (the app's drop handling queues every window's drops): a
/// picture of a QR code for the connect page.
pub fn drop_on_window(window_number: isize, paths: &[std::path::PathBuf], cx: &mut App) {
    let Some(handle) = handle(cx) else { return };
    let paths = paths.to_vec();
    let _ = handle.update(cx, |remote, window, cx| {
        if !crate::native::ns_window(window).is_some_and(|w| crate::native::window_number(w) == window_number) {
            return;
        }
        if let Some(path) = paths.iter().find(|p| super::view::is_picture(p)).cloned() {
            remote.view.update(cx, |view, cx| view.take_picture(path, window, cx));
        }
    });
}

impl Render for RemoteWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = super::window_title(&self.view.read(cx).link(), cx);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title.clone();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            // ⌘W (the menu's Close) closes the remote tab in front.
            .on_action(cx.listener(|this, _: &crate::workbench::ClosePane, _, cx| {
                this.view.update(cx, |view, cx| view.close_front_tab(cx));
            }))
            .bg(hex(Chrome::EDITOR))
            .text_color(hex(Chrome::FOREGROUND))
            .font_family(".SystemUIFont")
            .child(super::title_bar(&title, window))
            .child(div().flex_1().min_h_0().child(self.view.clone()))
            .child(super::status_bar(self.view.read(cx), None, cx))
            .children(crate::platform::decorations::resize_edges(window))
    }
}
