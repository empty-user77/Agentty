//! One terminal of the remote Agentty: its screen as the server sends it, drawn on the grid the
//! local terminals use, and keys, text (input methods included), pastes, wheel and size sent back.
//!
//! The server turns key names into bytes for its own terminal (`remote/server.rs::allowed_key`),
//! so only names and text leave here.

use super::link::Inputs;
use agentty_bridge::remote_client::{Input, Run, Screen, BOLD, DIM, ITALIC, STRIKE, UNDERLINE, WIDE};
use gpui::{
    div, fill, font, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    FocusHandle, Focusable, FontStyle, FontWeight, GlobalElementId, Hsla, KeyDownEvent, LayoutId, MouseButton, Pixels, Point, ScrollEvent,
    ShapedLine, SharedString, StrikethroughStyle, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;

use crate::settings::settings;

/// How long the size has to stay as it is before the server is asked for it.
const RESIZE_REST: std::time::Duration = std::time::Duration::from_millis(140);

/// Named keys the server takes as they are.
const NAMED: &[&str] = &[
    "enter",
    "tab",
    "escape",
    "backspace",
    "delete",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
    "space",
    "insert",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

/// What a keystroke sends, or `None` when it is not the terminal's (an app shortcut, or a character
/// the input method types).
pub fn key_input(pane: u64, keystroke: &gpui::Keystroke, option_as_meta: bool) -> Option<Input> {
    let m = keystroke.modifiers;
    let key = keystroke.key.as_str();
    let named = |key: &str, ctrl: bool| Some(Input::Key { pane, key: key.to_string(), ctrl, alt: false, shift: false });
    if m.platform {
        // The Mac's line-editing shortcuts, as the local terminal sends them (^U ^K ^A ^E).
        if cfg!(target_os = "macos") && !m.control && !m.alt && !m.shift {
            return match key {
                "backspace" => named("u", true),
                "delete" => named("k", true),
                "left" => named("a", true),
                "right" => named("e", true),
                _ => None,
            };
        }
        return None;
    }
    let meta = option_as_meta || !cfg!(target_os = "macos");
    let alt = m.alt && meta;
    if NAMED.contains(&key) {
        // A plain space is text (it may end an input method's word).
        if key == "space" && !m.control && !alt {
            return None;
        }
        return Some(Input::Key { pane, key: key.to_string(), ctrl: m.control, alt: m.alt, shift: m.shift });
    }
    let single = key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_graphic());
    if single && (m.control || alt) {
        let key = if m.shift && !m.control { key.to_uppercase() } else { key.to_string() };
        return Some(Input::Key { pane, key, ctrl: m.control, alt, shift: false });
    }
    None
}

pub struct RemoteTerminal {
    pub pane: u64,
    inputs: Inputs,
    pub screen: Screen,
    focus: FocusHandle,
    marked_text: Option<String>,
    /// Lines scrolled up from the bottom, reading back through the scrollback the server sent.
    offset: usize,
    scroll_remainder: f32,
    /// The size last asked of the server, and the size that fits now.
    sent_size: Option<(u16, u16)>,
    pub fit: Option<(u16, u16)>,
    /// Bumped with every new fit: only the last one of a drag is sent.
    fit_seq: u64,
    /// Where the grid was drawn last: the input method's window goes at the cursor.
    layout: Option<Layout>,
}

#[derive(Clone, Copy)]
struct Layout {
    origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    cursor: Option<(usize, usize)>,
}

/// Files pasted into a pane (copied files, or a copied image written out as one): the view sends
/// them to the other computer.
pub struct PastedFiles(pub Vec<std::path::PathBuf>);

impl gpui::EventEmitter<PastedFiles> for RemoteTerminal {}

impl RemoteTerminal {
    pub fn new(pane: u64, inputs: Inputs, cx: &mut Context<Self>) -> Self {
        RemoteTerminal {
            pane,
            inputs,
            screen: Screen::default(),
            focus: cx.focus_handle(),
            marked_text: None,
            offset: 0,
            scroll_remainder: 0.,
            sent_size: None,
            fit: None,
            fit_seq: 0,
            layout: None,
        }
    }

    /// Sends `input` on a background thread; what the server says back shows in the next screen.
    fn send(&self, input: Input, cx: &mut Context<Self>) {
        let _ = cx;
        self.inputs.send(input);
    }

    /// Applies a `screen` event; whether anything changed.
    pub fn apply(&mut self, data: &str) -> bool {
        let before = self.screen.lines.len();
        if self.screen.apply(data).is_none() {
            return false;
        }
        // Reading back: stay on the same lines while new ones come in below.
        if self.offset > 0 {
            self.offset = (self.offset + self.screen.lines.len().saturating_sub(before)).min(self.screen.history);
        }
        true
    }

    /// Asks the server for the size that fits here, when it changed. A new stream starts at the
    /// server's own size, so `reset` sends it again.
    pub fn send_size(&mut self, reset: bool, cx: &mut Context<Self>) {
        if reset {
            self.sent_size = None;
        }
        let Some((cols, rows)) = self.fit else { return };
        if self.sent_size == Some((cols, rows)) {
            return;
        }
        self.sent_size = Some((cols, rows));
        self.send(Input::Resize { pane: self.pane, cols, rows }, cx);
    }

    /// What fits changed. The first size goes at once; while an edge is dragged only the size it
    /// comes to rest at does: the program there redraws for every size it is given, and each of
    /// those screens would flash by here one after another.
    fn fit_changed(&mut self, cx: &mut Context<Self>) {
        if self.sent_size.is_none() {
            return self.send_size(false, cx);
        }
        self.fit_seq += 1;
        let seq = self.fit_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_REST).await;
            this.update(cx, |terminal, cx| {
                if terminal.fit_seq == seq {
                    terminal.send_size(false, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform && keystroke.key == "v" && !keystroke.modifiers.shift {
            self.paste(cx);
            cx.stop_propagation();
            return;
        }
        let option_as_meta = settings(cx).option_as_meta;
        if let Some(input) = key_input(self.pane, keystroke, option_as_meta) {
            self.marked_text = None;
            self.offset = 0;
            self.send(input, cx);
            cx.stop_propagation();
            cx.notify();
        }
        let _ = window;
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let files = crate::platform::drops::pasted_paths(cx);
        // Text with a picture of it beside it (cells copied from a spreadsheet) is the text.
        let text_too = crate::platform::drops::is_written_image(&files)
            && cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|text| !text.trim().is_empty());
        if !files.is_empty() && !text_too {
            cx.emit(PastedFiles(files));
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        if text.is_empty() {
            return;
        }
        self.offset = 0;
        // The server takes so much at once; a long paste goes in pieces.
        let chars: Vec<char> = text.chars().collect();
        for piece in chars.chunks(4000) {
            self.send(Input::Text { pane: self.pane, text: piece.iter().collect() }, cx);
        }
    }

    fn copy_screen(&mut self, cx: &mut Context<Self>) {
        let text: Vec<String> = self.screen.lines.iter().map(|l| l.iter().map(|r| r.t.as_str()).collect::<String>()).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n").trim_end().to_string()));
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_height = self.layout.map_or(px(16.), |l| l.line_height);
        let delta = event.delta.pixel_delta(line_height).y;
        self.scroll_remainder += delta / line_height;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        if self.screen.program_scrolls {
            // Claude Code's full screen, vim, less: the wheel goes to the program.
            self.send(Input::Scroll { pane: self.pane, lines: lines.clamp(-60, 60) }, cx);
            return;
        }
        let offset = (self.offset as i64 + lines as i64).clamp(0, self.screen.history as i64) as usize;
        if offset != self.offset {
            self.offset = offset;
            cx.notify();
        }
    }
}

impl Focusable for RemoteTerminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RemoteTerminal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = self.screen.bg;
        div()
            .id(("remote-terminal", self.pane))
            .key_context("RemoteTerminal")
            .track_focus(&self.focus)
            .size_full()
            .bg(gpui::rgb(bg))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.copy_screen(cx);
                }),
            )
            .child(Grid { view: cx.entity() })
    }
}

impl EntityInputHandler for RemoteTerminal {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_text.as_ref().map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_text = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A finished syllable can come with the next one already begun (한 + ㄴ).
        self.marked_text = crate::platform::ime::pending_composition(window);
        if !text.is_empty() {
            self.offset = 0;
            self.send(Input::Text { pane: self.pane, text: text.to_string() }, cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = (!new_text.is_empty()).then(|| new_text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let layout = self.layout?;
        let (col, row) = layout.cursor.unwrap_or((0, 0));
        Some(Bounds::new(
            point(layout.origin.x + layout.cell_width * col as f32, layout.origin.y + layout.line_height * row as f32),
            size(layout.cell_width, layout.line_height),
        ))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

/// The grid, drawn like the local terminal's: each run at its cells, wide glyphs centred in two.
struct Grid {
    view: gpui::Entity<RemoteTerminal>,
}

struct Frame {
    backgrounds: Vec<gpui::PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    decorations: Vec<gpui::PaintQuad>,
    cursor: Option<gpui::PaintQuad>,
    marked: Option<(gpui::PaintQuad, Point<Pixels>, ShapedLine)>,
    line_height: Pixels,
}

impl IntoElement for Grid {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

fn color(value: u32) -> Hsla {
    gpui::rgb(value).into()
}

impl Element for Grid {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.).into();
        style.size.height = gpui::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let font_family = crate::settings::terminal_font(cx);
        let (font_size, letter_spacing, line_scale, padding) = {
            let s = settings(cx);
            (s.font_size, s.letter_spacing, s.line_height, s.padding)
        };
        let font_size = px(font_size);
        let base_font = font(font_family);
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&base_font);
        let scale = window.scale_factor();
        let snap = |value: Pixels| px((f32::from(value) * scale).round() / scale);
        let advance = text_system.advance(font_id, font_size, 'm').map(|s| s.width).unwrap_or(px(8.));
        let cell_width = snap(advance + px(letter_spacing.clamp(0., 8.)));
        let natural = text_system.ascent(font_id, font_size) + text_system.descent(font_id, font_size).abs();
        let line_height = snap(natural * line_scale).max(px(1.));
        let padding = px(padding);
        let origin = point(bounds.origin.x + padding, bounds.origin.y + padding / 2.);
        let cols = (((bounds.size.width - padding * 2.) / cell_width).floor() as u16)
            .clamp(*agentty_bridge::remote_client::COLS.start(), *agentty_bridge::remote_client::COLS.end());
        let rows = (((bounds.size.height - padding) / line_height).floor() as u16)
            .clamp(*agentty_bridge::remote_client::ROWS.start(), *agentty_bridge::remote_client::ROWS.end());

        let focused;
        let (lines, first, cursor, fg, marked) = {
            let view = self.view.read(cx);
            focused = view.focus.is_focused(window);
            let screen = &view.screen;
            let shown = rows as usize;
            let end = screen.lines.len().saturating_sub(view.offset);
            let start = end.saturating_sub(shown);
            let lines: Vec<Vec<Run>> = screen.lines[start..end].to_vec();
            let cursor =
                screen.cursor_line().filter(|(_, line)| (start..end).contains(line)).map(|(col, line)| (col as usize, line - start));
            (lines, start, cursor, screen.fg, view.marked_text.clone())
        };
        let _ = first;
        // Tell the view what fits, to size the server's terminal to it.
        let fit = Some((cols, rows));
        self.view.update(cx, |view, cx| {
            if view.fit != fit {
                view.fit = fit;
                view.fit_changed(cx);
            }
            view.layout = Some(Layout { origin, cell_width, line_height, cursor });
        });

        let mut frame =
            Frame { backgrounds: Vec::new(), lines: Vec::new(), decorations: Vec::new(), cursor: None, marked: None, line_height };
        let run_for = |text_len: usize, run: &Run| {
            let mut f = base_font.clone();
            if run.s & BOLD != 0 {
                f.weight = FontWeight::BOLD;
            }
            if run.s & ITALIC != 0 {
                f.style = FontStyle::Italic;
            }
            let mut fg_color = color(run.f.unwrap_or(fg));
            if run.s & DIM != 0 {
                fg_color = fg_color.opacity(0.6);
            }
            TextRun { len: text_len, font: f, color: fg_color, background_color: None, underline: None, strikethrough: None }
        };
        for (row, runs) in lines.iter().enumerate() {
            let top = origin.y + line_height * row as f32;
            let mut col = 0usize;
            for run in runs {
                let wide = run.s & WIDE != 0;
                let cells_each = if wide { 2 } else { 1 };
                let count = run.t.chars().count() * cells_each;
                let x = origin.x + cell_width * col as f32;
                if let Some(b) = run.b {
                    frame.backgrounds.push(fill(Bounds::new(point(x, top), size(cell_width * count as f32, line_height)), color(b)));
                }
                let fg_color = color(run.f.unwrap_or(fg));
                if run.s & UNDERLINE != 0 {
                    let y = top + line_height - px(2.);
                    frame.decorations.push(fill(Bounds::new(point(x, y), size(cell_width * count as f32, px(1.))), fg_color));
                }
                if run.s & STRIKE != 0 {
                    let y = top + line_height / 2.;
                    frame.decorations.push(fill(Bounds::new(point(x, y), size(cell_width * count as f32, px(1.))), fg_color));
                }
                if !run.t.trim().is_empty() {
                    if wide {
                        for (i, ch) in run.t.chars().enumerate() {
                            let text = ch.to_string();
                            let shaped =
                                text_system.shape_line(SharedString::from(text.clone()), font_size, &[run_for(text.len(), run)], None);
                            let slack = ((cell_width * 2.) - shaped.width).max(px(0.)) / 2.;
                            frame.lines.push((point(x + cell_width * (i * 2) as f32 + slack, top), shaped));
                        }
                    } else {
                        let shaped = text_system.shape_line(
                            SharedString::from(run.t.clone()),
                            font_size,
                            &[run_for(run.t.len(), run)],
                            Some(cell_width),
                        );
                        frame.lines.push((point(x, top), shaped));
                    }
                }
                col += count;
            }
        }
        if let Some((col, row)) = cursor {
            let at = point(origin.x + cell_width * col as f32, origin.y + line_height * row as f32);
            let cursor_color = color(fg);
            frame.cursor = Some(if focused {
                fill(Bounds::new(at, size(px(2.), line_height)), cursor_color)
            } else {
                gpui::outline(Bounds::new(at, size(cell_width, line_height)), cursor_color, gpui::BorderStyle::Solid)
            });
            if let Some(text) = marked {
                let run = TextRun {
                    len: text.len(),
                    font: base_font.clone(),
                    color: cursor_color,
                    background_color: None,
                    underline: Some(UnderlineStyle { color: Some(cursor_color), thickness: px(1.), wavy: false }),
                    strikethrough: None::<StrikethroughStyle>,
                };
                let shaped = text_system.shape_line(SharedString::from(text), font_size, &[run], None);
                let backdrop = fill(Bounds::new(at, size(shaped.width.max(cell_width), line_height)), color(self.view.read(cx).screen.bg));
                frame.marked = Some((backdrop, at, shaped));
            }
        }
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.view.read(cx).focus.clone();
        window.handle_input(&focus, crate::terminal::keys_first::KeysFirst(ElementInputHandler::new(bounds, self.view.clone())), cx);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in frame.backgrounds.drain(..) {
                window.paint_quad(quad);
            }
            for (origin, line) in &frame.lines {
                let _ = line.paint(*origin, frame.line_height, gpui::TextAlign::Left, None, window, cx);
            }
            for quad in frame.decorations.drain(..) {
                window.paint_quad(quad);
            }
            if let Some(cursor) = frame.cursor.take() {
                window.paint_quad(cursor);
            }
            if let Some((backdrop, origin, line)) = frame.marked.take() {
                window.paint_quad(backdrop);
                let _ = line.paint(origin, frame.line_height, gpui::TextAlign::Left, None, window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(text: &'static str) -> gpui::Keystroke {
        gpui::Keystroke::parse(text).unwrap()
    }

    #[test]
    fn keys_go_as_the_server_reads_them() {
        assert_eq!(
            key_input(1, &stroke("enter"), false),
            Some(Input::Key { pane: 1, key: "enter".into(), ctrl: false, alt: false, shift: false })
        );
        assert_eq!(
            key_input(1, &stroke("shift-tab"), false),
            Some(Input::Key { pane: 1, key: "tab".into(), ctrl: false, alt: false, shift: true })
        );
        assert_eq!(
            key_input(1, &stroke("ctrl-c"), false),
            Some(Input::Key { pane: 1, key: "c".into(), ctrl: true, alt: false, shift: false })
        );
        // Typed characters come through the input method, app shortcuts stay the app's.
        assert_eq!(key_input(1, &stroke("a"), false), None);
        assert_eq!(key_input(1, &stroke("space"), false), None);
        assert_eq!(key_input(1, &stroke("cmd-t"), false), None);
        if cfg!(target_os = "macos") {
            assert_eq!(
                key_input(1, &stroke("cmd-backspace"), false),
                Some(Input::Key { pane: 1, key: "u".into(), ctrl: true, alt: false, shift: false })
            );
            assert_eq!(key_input(1, &stroke("alt-b"), false), None, "Option types a character unless it is Meta");
            assert_eq!(
                key_input(1, &stroke("alt-b"), true),
                Some(Input::Key { pane: 1, key: "b".into(), ctrl: false, alt: true, shift: false })
            );
        }
    }
}
