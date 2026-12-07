//! A pane of the remote Agentty shown as its conversation (`/api/chat`): a chat workspace's lead,
//! or an agent the desktop there draws as a chat. Read again every moment while in view, and
//! only what changed (`rev`); written to from the box below.

use agentty_bridge::remote_client::{Client, Input};
use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, Focusable, ScrollHandle, Window};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

use crate::i18n::t;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::TypeScale;

/// How often the conversation is asked for while it is in view; while it answers "unchanged",
/// a little less often.
const POLL: Duration = Duration::from_millis(1500);
const POLL_IDLE: Duration = Duration::from_secs(4);
const POLL_AWAY: Duration = Duration::from_secs(20);

pub struct RemoteChat {
    pane: u64,
    /// A chat workspace's lead takes chat messages; any other agent takes prompts.
    lead: bool,
    client: Arc<Client>,
    inputs: super::link::Inputs,
    data: Option<Value>,
    rev: Option<String>,
    composer: Option<Entity<TextInput>>,
    scroll: ScrollHandle,
    error: Option<String>,
}

impl gpui::EventEmitter<super::terminal::PastedFiles> for RemoteChat {}

impl RemoteChat {
    pub fn new(pane: u64, lead: bool, client: Arc<Client>, inputs: super::link::Inputs, cx: &mut Context<Self>) -> Self {
        // Polled while this view lives: it is dropped as soon as the pane leaves view.
        cx.spawn(async move |this, cx| loop {
            let Ok((client, rev)) = this.read_with(cx, |chat, _| (chat.client.clone(), chat.rev.clone())) else { break };
            let answer = cx.background_executor().spawn(async move { client.chat(pane, rev.as_deref()) }).await;
            let unchanged = matches!(answer, Ok(None));
            let Ok(()) = this.update(cx, |chat, cx| chat.take(answer, cx)) else { break };
            // Nobody looking (no Agentty window in front): far less often.
            let looking = cx.update(|cx| cx.active_window().is_some());
            let wait = if !looking {
                POLL_AWAY
            } else if unchanged {
                POLL_IDLE
            } else {
                POLL
            };
            cx.background_executor().timer(wait).await;
        })
        .detach();
        RemoteChat { pane, lead, client, inputs, data: None, rev: None, composer: None, scroll: ScrollHandle::new(), error: None }
    }

    /// The box to write in, made on the first draw (a text field needs the window).
    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(composer) = &self.composer {
            return composer.clone();
        }
        let composer = cx.new(|cx| {
            let mut input = TextInput::new("", "", window, cx).take_pasted_files();
            input.set_placeholder(t(cx, "remote_mode.message"), cx);
            input
        });
        cx.subscribe(&composer, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Confirmed => this.send(cx),
            TextInputEvent::PastedFiles(files) => cx.emit(super::terminal::PastedFiles(files.clone())),
            _ => {}
        })
        .detach();
        self.composer = Some(composer.clone());
        composer
    }

    fn take(&mut self, answer: Result<Option<Value>, agentty_bridge::remote_client::Error>, cx: &mut Context<Self>) {
        match answer {
            Ok(None) => {}
            Ok(Some(value)) => {
                self.rev = value["rev"].as_str().map(str::to_string);
                let grew = self.data.as_ref().map_or(0, |d| d["entries"].as_array().map_or(0, Vec::len))
                    != value["entries"].as_array().map_or(0, Vec::len);
                self.data = Some(value);
                self.error = None;
                if grew {
                    self.scroll.scroll_to_bottom();
                }
                cx.notify();
            }
            Err(error) => {
                let text = error.to_string();
                if self.error.as_ref() != Some(&text) {
                    self.error = Some(text);
                    cx.notify();
                }
            }
        }
    }

    /// Puts `text` at the end of what is being written: the path of a file just sent there.
    pub fn add_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(composer) = self.composer.clone() else { return };
        composer.update(cx, |input, cx| {
            let mut written = input.text().to_string();
            if !written.is_empty() && !written.ends_with(' ') {
                written.push(' ');
            }
            written.push_str(text);
            input.set_text(written, cx);
        });
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(composer) = &self.composer {
            let handle = composer.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(composer) = self.composer.clone() else { return };
        let text = composer.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        composer.update(cx, |input, cx| input.set_text("", cx));
        let input = if self.lead { Input::Chat { pane: self.pane, text } } else { Input::Prompt { pane: self.pane, text } };
        self.post(input, cx);
    }

    fn post(&mut self, input: Input, cx: &mut Context<Self>) {
        let _ = cx;
        // Asked again soon after: the answer shows in the conversation.
        self.rev = None;
        self.inputs.send(input);
    }

    fn render_entry(&self, index: usize, entry: &Value, cx: &App) -> Option<AnyElement> {
        let role = entry["role"].as_str().unwrap_or("");
        let text = |value: &Value| value.as_str().unwrap_or("").to_string();
        Some(match role {
            "user" => div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(px(560.))
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hex(Chrome::SELECTED))
                        .text_color(hex(Chrome::BRIGHT))
                        .child(text(&entry["text"])),
                )
                .into_any_element(),
            "assistant" => {
                let blocks = entry["blocks"].as_array().cloned().unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(blocks.iter().enumerate().map(|(b, block)| self.render_block(index, b, block, cx)))
                    .into_any_element()
            }
            "summary" | "report" | "lead" => div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(hex(Chrome::PANEL))
                .t_small()
                .text_color(hex(Chrome::FOREGROUND))
                .child(text(&entry["text"]))
                .into_any_element(),
            _ if entry["text"].is_string() => div().t_small().text_color(hex(Chrome::MUTED)).child(text(&entry["text"])).into_any_element(),
            _ => return None,
        })
    }

    fn render_block(&self, _entry: usize, _index: usize, block: &Value, _cx: &App) -> AnyElement {
        let text = |value: &Value| value.as_str().unwrap_or("").to_string();
        match block["type"].as_str().unwrap_or("") {
            "text" => div().text_color(hex(Chrome::FOREGROUND)).child(text(&block["text"])).into_any_element(),
            "tool" => {
                let failed = block["failed"].as_bool().unwrap_or(false);
                let detail = block["description"].as_str().or(block["detail"].as_str()).unwrap_or("").to_string();
                div()
                    .flex()
                    .gap_1p5()
                    .t_small()
                    .text_color(hex(if failed { Chrome::ERROR } else { Chrome::MUTED }))
                    .child(div().flex_shrink_0().child(format!("▸ {}", text(&block["name"]))))
                    .child(div().min_w_0().truncate().child(detail))
                    .into_any_element()
            }
            "todos" => {
                let items = block["items"].as_array().cloned().unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(hex(Chrome::PANEL))
                    .t_small()
                    .children(items.iter().map(|item| {
                        let status = item["status"].as_str().unwrap_or("");
                        let (mark, color) = match status {
                            "completed" => ("✓", Chrome::SUCCESS),
                            "in_progress" => ("●", Chrome::ORANGE),
                            _ => ("○", Chrome::MUTED),
                        };
                        let label =
                            if status == "in_progress" { item["active"].as_str().or(item["text"].as_str()) } else { item["text"].as_str() };
                        div()
                            .flex()
                            .gap_1p5()
                            .child(div().text_color(hex(color)).child(mark))
                            .child(div().text_color(hex(Chrome::FOREGROUND)).child(label.unwrap_or("").to_string()))
                    }))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}

impl Render for RemoteChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer = self.composer(window, cx);
        let entries: Vec<AnyElement> = self
            .data
            .as_ref()
            .and_then(|d| d["entries"].as_array())
            .map(|entries| entries.iter().enumerate().filter_map(|(i, e)| self.render_entry(i, e, cx)).collect())
            .unwrap_or_default();
        let busy = self.data.as_ref().is_some_and(|d| d["busy"].as_bool().unwrap_or(false));
        let status = self.data.as_ref().and_then(|d| d["status"].as_str()).unwrap_or("").to_string();
        let question = self.data.as_ref().map(|d| d["question"].clone()).filter(|q| q.is_object());
        let pane = self.pane;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hex(Chrome::EDITOR))
            .child(
                div().id(("remote-chat", pane)).flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).child(
                    div()
                        .w_full()
                        .max_w(px(820.))
                        .mx_auto()
                        .px_4()
                        .py_3()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .when(self.data.is_none(), |d| d.child(crate::ui::loading_row(t(cx, "remote_mode.connecting"))))
                        .children(entries),
                ),
            )
            .when_some(self.error.clone(), |d, error| d.child(div().px_4().py_1().t_small().text_color(hex(Chrome::WARNING)).child(error)))
            .when_some(question, |d, question| {
                let options = question["options"].as_array().cloned().unwrap_or_default();
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .bg(hex_alpha(Chrome::ATTENTION, 0.12))
                        .child(div().text_color(hex(Chrome::BRIGHT)).child(question["text"].as_str().unwrap_or("").to_string()))
                        .child(div().flex().flex_wrap().gap_1p5().children(options.iter().map(|option| {
                            let key: usize = option["key"].as_str().and_then(|k| k.parse().ok()).unwrap_or(1);
                            let label = format!("{key}. {}", option["label"].as_str().unwrap_or(""));
                            crate::ui::action_button(
                                ("remote-chat-option", key),
                                label,
                                cx.listener(move |this, _, _, cx| {
                                    this.post(Input::Choice { pane, option: key }, cx);
                                }),
                            )
                        }))),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(hex(Chrome::BORDER))
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(busy, |d| {
                        d.child(crate::ui::spinner(12., hex(Chrome::ORANGE)))
                            .child(div().flex_shrink_0().t_small().text_color(hex(Chrome::MUTED)).child(status))
                    })
                    .child(div().flex_1().min_w_0().px_2().py_1().rounded_md().border_1().border_color(hex(Chrome::BORDER)).child(composer))
                    .when(busy, |d| {
                        d.child(crate::ui::icon_only_sized(
                            ("remote-chat-stop", pane),
                            "circle-pause",
                            26.,
                            14.,
                            cx.listener(move |this, _, _, cx| {
                                this.post(Input::Stop { pane }, cx);
                            }),
                        ))
                    })
                    .child(crate::ui::icon_only_sized(
                        ("remote-chat-send", pane),
                        "send",
                        26.,
                        14.,
                        cx.listener(|this, _, _, cx| this.send(cx)),
                    )),
            )
    }
}
