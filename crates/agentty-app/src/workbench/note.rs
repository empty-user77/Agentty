//! A workspace's note: a few lines of the user's own, kept with the workspace (what to do when the
//! work is done, who asked for it, which pull request has to land first). The card shows its first
//! line; a click there, or "Note" in the card's menu, opens it to write in. What is typed is kept
//! as it is typed, and an emptied note is gone.

use super::{Workbench, Workspace};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{hex, Chrome};
use crate::ui::{icon, popover, TypeScale};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Entity, Hsla, Pixels, Point, Subscription, Window};

/// The most a note holds, in bytes: it is written into the layout file with every save.
pub const NOTE_MAX: usize = 8_000;
/// How wide the note opens.
const WIDTH: f32 = 340.;

/// The note open to write in.
pub(super) struct NoteEditor {
    workspace: u64,
    input: Entity<TextInput>,
    at: Point<Pixels>,
    _subscription: Subscription,
}

/// What is kept of `typed`: nothing for a note of blanks only, and no more than [`NOTE_MAX`].
pub fn kept(typed: &str) -> Option<String> {
    if typed.trim().is_empty() {
        return None;
    }
    let mut end = typed.len().min(NOTE_MAX);
    while !typed.is_char_boundary(end) {
        end -= 1;
    }
    Some(typed[..end].to_string())
}

/// The line of `note` a card shows: its first one that says something.
pub fn first_line(note: &str) -> Option<&str> {
    note.lines().map(str::trim).find(|line| !line.is_empty())
}

impl Workbench {
    /// Opens the note of workspace `id` at `at`, the caret after what is already written.
    pub(super) fn open_note(&mut self, id: u64, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_menu = None;
        let Some(ws) = self.workspaces.iter().find(|w| w.id == id) else { return };
        let text = ws.marks.note.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextInput::localized(text.clone(), "note.placeholder", window, cx).multiline(4).growing(16);
            input.select_from(text.len(), cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &TextInputEvent, window, cx| match event {
            TextInputEvent::Changed => {
                let Some(id) = this.note_editor.as_ref().map(|editor| editor.workspace) else { return };
                let note = kept(input.read(cx).text());
                if let Some(ws) = this.workspaces.iter_mut().find(|w| w.id == id) {
                    if ws.marks.note != note {
                        ws.marks.note = note;
                        this.persist_soon(cx);
                        cx.notify();
                    }
                }
            }
            TextInputEvent::Cancelled => this.close_note(window, cx),
            _ => {}
        });
        window.focus(&gpui::Focusable::focus_handle(input.read(cx), cx), cx);
        self.note_editor = Some(NoteEditor { workspace: id, input, at, _subscription: subscription });
        cx.notify();
    }

    /// Rewrites the note of workspace `id` from elsewhere (remote access): the note open here on
    /// it closes, so what is on screen is what is kept.
    pub(super) fn set_note(&mut self, id: u64, note: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == id) else { return };
        if ws.marks.note == note {
            return;
        }
        ws.marks.note = note;
        if self.note_editor.as_ref().is_some_and(|editor| editor.workspace == id) {
            self.close_note(window, cx);
        }
        self.persist_soon(cx);
        cx.notify();
    }

    pub(super) fn close_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note_editor.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Whether a note is open to write in (the browser's native view steps aside for it).
    pub(super) fn note_open(&self) -> bool {
        self.note_editor.is_some()
    }

    /// The note's line on a card: its first line, and the whole of it on hover. A click opens it.
    pub(super) fn render_note_line(&self, ws: &Workspace, color: Hsla, indent: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = ws.marks.note.as_ref()?;
        let line = first_line(note)?.to_string();
        let id = ws.id;
        let whole = note.trim().to_string();
        Some(
            div()
                .id(("workspace-note", id as usize))
                .pl(indent)
                .pt_0p5()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .t_caption()
                .text_color(color)
                .cursor_pointer()
                .hover(|s| s.opacity(0.8))
                .when(whole != line, |d| d.tooltip(crate::ui::Tooltip::text(whole, None)))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if this.just_dismissed("note") {
                        return;
                    }
                    let position = event.position();
                    this.open_note(id, gpui::point(position.x - px(12.), position.y + px(12.)), window, cx);
                }))
                .child(icon("sticky-note", 10., color))
                .child(div().min_w_0().truncate().child(line))
                .into_any_element(),
        )
    }

    /// The note open to write in: whose it is, and the text.
    pub(super) fn render_note_editor(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let editor = self.note_editor.as_ref()?;
        let title = self.workspace_label(self.workspaces.iter().find(|w| w.id == editor.workspace)?, cx);
        let card = popover()
            .w(px(WIDTH))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.note_dismissed("note");
                this.close_note(window, cx);
            }))
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_1p5()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(icon("sticky-note", 12., hex(Chrome::MUTED)))
                    .child(div().min_w_0().truncate().t_small().text_color(hex(Chrome::MUTED)).child(title)),
            )
            .child(div().px_1().pb_1().child(editor.input.clone()));
        let card = crate::ui::fit_to_window(card, "workspace-note-editor", window);
        Some(gpui::deferred(gpui::anchored().position(editor.at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(3))
    }

    /// The debug driver's `note <index> [text]`: sets (or clears) a workspace's note, and
    /// `note open <index>` opens it to write in.
    pub(super) fn debug_note(&mut self, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (first, rest) = argument.trim().split_once(' ').unwrap_or((argument.trim(), ""));
        if first == "open" {
            if let Some(id) = rest.trim().parse::<usize>().ok().and_then(|i| self.workspaces.get(i)).map(|ws| ws.id) {
                self.open_note(id, gpui::point(px(120.), px(160.)), window, cx);
            }
        } else if first == "close" {
            self.close_note(window, cx);
        } else if let Some(ws) = first.parse::<usize>().ok().and_then(|i| self.workspaces.get_mut(i)) {
            ws.marks.note = kept(&rest.replace("\\n", "\n"));
            self.persist(cx);
            cx.notify();
        }
        let notes: Vec<String> = self.workspaces.iter().map(|ws| format!("{}={:?}", ws.id, ws.marks.note)).collect();
        eprintln!("notes: open={} {}", self.note_editor.as_ref().map_or(0, |e| e.workspace), notes.join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::{first_line, kept, NOTE_MAX};

    #[test]
    fn an_emptied_note_is_gone_and_a_long_one_is_cut_at_a_letter() {
        assert_eq!(kept(""), None);
        assert_eq!(kept(" \n\t "), None);
        assert_eq!(kept("merge #12 first\n").as_deref(), Some("merge #12 first\n"));
        let long = "가".repeat(NOTE_MAX);
        let cut = kept(&long).unwrap();
        assert!(cut.len() <= NOTE_MAX && cut.chars().all(|c| c == '가'));
    }

    #[test]
    fn a_card_shows_the_first_line_that_says_something() {
        assert_eq!(first_line("\n  \n  ask Mina about the release \nthen tag"), Some("ask Mina about the release"));
        assert_eq!(first_line(" \n"), None);
    }
}
