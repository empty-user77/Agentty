//! `agentty run` in the app: the question a request from outside Agentty puts to the user, and
//! starting the agent once they agreed (see `crate::outside_run`).

use super::{Pane, Workbench};
use crate::agent_signal::browser_reply;
use crate::agents::AgentPick;
use crate::context_menu::Copyable;
use crate::i18n::{t, tf};
use crate::outside_run::{RunRequest, ANSWER_WAIT, MAX_WAITING};
use crate::settings::OutsideRun;
use crate::theme::{hex, hex_alpha, Chrome};
use crate::ui::{icon, tilde, TypeScale};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Window};
use std::time::{Duration, Instant};

/// Whether a request starts at once, is put to the user, or is refused.
fn decide(setting: OutsideRun, from_pane: bool) -> OutsideRun {
    match setting {
        // The standing yes is for the user's own scripts, not for agents in Agentty's terminals.
        OutsideRun::Allow if from_pane => OutsideRun::Ask,
        setting => setting,
    }
}

/// How long a request has to be on screen before a click answers it: the second click of a double
/// click, or one meant for what was there before, must not approve a request nobody has read.
const READ_FIRST: Duration = Duration::from_millis(700);

/// `front`: the request a click would answer (its `asked`); `drawn`: the one last drawn, and since
/// when. Counted from the drawing: while a pane opens the window stands still, and a click made then
/// arrives late, before the next request was ever on screen.
fn may_answer(front: Instant, drawn: Option<(Instant, Instant)>, now: Instant) -> bool {
    drawn.is_some_and(|(request, since)| request == front && now.duration_since(since) >= READ_FIRST)
}

impl Workbench {
    pub fn ask_to_run(&mut self, request: RunRequest, window: &mut Window, cx: &mut Context<Self>) {
        let refuse = |request: RunRequest, why: &str| {
            let _ = request.reply.send(browser_reply(Err(why.into())));
        };
        match decide(crate::settings::settings(cx).outside_run, request.pane.is_some()) {
            OutsideRun::Off => refuse(request, "starting agents from outside is turned off in Agentty's settings"),
            OutsideRun::Allow => self.start_outside_run(request, false, cx),
            OutsideRun::Ask => {
                self.run_requests.retain(|waiting| waiting.asked.elapsed() < ANSWER_WAIT);
                if self.run_requests.len() >= MAX_WAITING {
                    return refuse(request, "too many requests are waiting for the user's answer");
                }
                self.run_requests.push_back(request);
                if self.mini.is_some() {
                    self.exit_mini(None, window, cx);
                }
                // Test runs (`AGENTTY_BACKGROUND=1`) don't take focus from the app in use.
                if std::env::var("AGENTTY_BACKGROUND").as_deref() != Ok("1") {
                    window.activate_window();
                    cx.activate(true);
                }
                cx.notify();
            }
        }
    }

    /// The agent a request runs as: the one it names, and no other in its place.
    fn outside_run_agent(&self, wanted: Option<&str>, cx: &gpui::App) -> Option<AgentPick> {
        self.pick_agent(wanted, false, cx).filter(|pick| wanted.is_none_or(|id| pick.id() == id))
    }

    fn answer_outside_run(&mut self, yes: bool, always: bool, cx: &mut Context<Self>) {
        let Some(front) = self.run_requests.front().map(|request| request.asked) else { return };
        if !may_answer(front, self.run_drawn.get(), Instant::now()) {
            return;
        }
        let Some(request) = self.run_requests.pop_front() else { return };
        cx.notify();
        if !yes {
            let _ = request.reply.send(browser_reply(Err("the user declined the request".into())));
            return;
        }
        // The command has already been told that nobody answered.
        if request.asked.elapsed() >= ANSWER_WAIT {
            return self.show_toast(t(cx, "run_outside.expired"), cx);
        }
        if always && request.pane.is_none() {
            crate::settings::update_settings(cx, |s| s.outside_run = OutsideRun::Allow);
        }
        self.start_outside_run(request, true, cx);
    }

    /// Debug driver: `run-answer decline|once|always`, or how many requests wait.
    pub(super) fn debug_answer_outside_run(&mut self, answer: &str, cx: &mut Context<Self>) {
        match answer {
            "decline" => self.answer_outside_run(false, false, cx),
            "once" => self.answer_outside_run(true, false, cx),
            "always" => self.answer_outside_run(true, true, cx),
            _ => eprintln!("run-requests: {}", self.run_requests.len()),
        }
    }

    /// Starts the agent, in a new worktree first when asked. `show`: bring it on screen (the user
    /// just agreed to it); otherwise it opens behind what they are typing in.
    fn start_outside_run(&mut self, request: RunRequest, show: bool, cx: &mut Context<Self>) {
        let RunRequest { spec, reply, .. } = request;
        let Some(pick) = self.outside_run_agent(spec.agent.as_deref(), cx) else {
            let name = spec.agent.as_deref().unwrap_or("an agent");
            let _ = reply.send(browser_reply(Err(format!("{name} is not installed, or is turned off in Agentty's settings"))));
            return;
        };
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            let (mut cwd, mut branch) = (spec.cwd.clone(), None);
            if spec.worktree {
                let (source, label) = (spec.cwd.clone(), spec.title.clone());
                let made = cx.background_spawn(async move {
                    let root = agentty_bridge::worktree::tree_root(&source).ok_or("--worktree needs a git repository")?;
                    let tree = agentty_bridge::worktree::create(&source, &label).map_err(|e| format!("{e:#}"))?;
                    // The same folder inside the new tree, when the default branch has it.
                    let inside = source.strip_prefix(&root).ok().map(|rest| tree.path.join(rest)).filter(|dir| dir.is_dir());
                    Ok::<_, String>((inside.unwrap_or(tree.path), tree.branch))
                });
                match made.await {
                    Ok(made) => (cwd, branch) = made,
                    Err(err) => {
                        let _ = reply.send(browser_reply(Err(err)));
                        return;
                    }
                }
            }
            let opened = cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| -> Result<Pane, String> {
                    let pane = this.spawn_with_prompt_here(pick, &spec.prompt, Some(&spec.title), cwd, None, cx)?;
                    this.place_outside_run(&pane, &spec.title, cx);
                    if show {
                        this.show_outside_run(&pane, window, cx);
                    } else {
                        this.show_toast(tf(cx, "run_outside.started", &[("name", &spec.title)]), cx);
                    }
                    Ok(pane)
                })
            });
            let answer = match opened {
                Ok(Ok(Ok(pane))) => {
                    let folder = pane.read_with(cx, |view, _| view.spec.cwd.clone());
                    let started = serde_json::json!({ "title": spec.title, "agent": pick.id(), "branch": branch, "folder": folder });
                    Ok(started.to_string())
                }
                Ok(Ok(Err(err))) => Err(err),
                _ => Err("Agentty's window was closed".into()),
            };
            let _ = reply.send(browser_reply(answer));
        })
        .detach();
    }

    /// Puts `pane` in a tab of the workspace open in its folder, else in a workspace of its own,
    /// without changing what is on screen. A sleeping workspace is left asleep.
    fn place_outside_run(&mut self, pane: &Pane, title: &str, cx: &mut Context<Self>) {
        let folder = pane.read(cx).spec.cwd.clone();
        match self.workspaces.iter_mut().find(|ws| ws.cwd == folder && ws.plugin.is_none() && ws.dormant.is_none()) {
            Some(ws) => {
                ws.tabs.push(super::Tab {
                    root: super::panes::PaneNode::Leaf(pane.clone()),
                    active: pane.clone(),
                    instance: None,
                    name: Some(title.to_string()),
                });
                self.persist(cx);
                cx.notify();
            }
            None => self.remote_add_workspace(pane.clone(), folder, Some(title.to_string()), None, cx),
        }
    }

    fn show_outside_run(&mut self, pane: &Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some((w, tab)) = self.locate(pane) else { return };
        self.welcome = false;
        self.workspaces[w].active_tab = tab;
        self.activate_workspace(w, window, cx);
        self.page = None;
        self.focus_pane(pane, window, cx);
        cx.notify();
    }

    pub(super) fn render_outside_run_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let request = self.run_requests.front()?;
        if self.run_drawn.get().is_none_or(|(drawn, _)| drawn != request.asked) {
            self.run_drawn.set(Some((request.asked, Instant::now())));
        }
        let spec = &request.spec;
        let agent = match self.outside_run_agent(spec.agent.as_deref(), cx) {
            Some(pick) => pick.name().to_string(),
            None => spec.agent.clone().unwrap_or_else(|| "—".into()),
        };
        let from = match request.pane.and_then(|id| self.pane_by_id(id, cx)) {
            Some(pane) => tf(cx, "tasks.from", &[("name", &pane.read(cx).display_title()), ("folder", &tilde(&spec.cwd))]),
            None => t(cx, "run_outside.from").to_string(),
        };
        let waiting = self.run_requests.len() - 1;
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .t_body()
                .cursor_pointer()
                .bg(if primary { hex(Chrome::ACCENT) } else { hex(0x2d2d30) })
                .when(!primary && crate::theme::is_light(), crate::ui::outlined)
                .text_color(hex(if primary { Chrome::ON_ACCENT } else { Chrome::BRIGHT }))
                .hover(|s| s.opacity(0.85))
                .child(label)
        };
        let muted = |text: String| div().t_small().text_color(hex(Chrome::MUTED)).child(text);
        let mut place = tilde(&spec.cwd);
        if spec.worktree {
            place = format!("{place} · {}", t(cx, "run_outside.worktree"));
        }
        Some(
            div()
                .id("run-dialog-overlay")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hex_alpha(0x000000, 0.45))
                .occlude()
                .child(
                    div()
                        .id("run-dialog")
                        .w(px(620.))
                        .max_w(gpui::relative(0.95))
                        .max_h(gpui::relative(0.9))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_xl()
                        .bg(hex(Chrome::OVERLAY))
                        .border_1()
                        .border_color(hex(Chrome::OVERLAY_BORDER))
                        .shadow_lg()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon("terminal", crate::ui::IconSize::BUTTON, hex(Chrome::BRIGHT)))
                                .child(
                                    div().flex_1().t_title().font_weight(crate::theme::EMPHASIS).text_color(hex(Chrome::BRIGHT)).child(tf(
                                        cx,
                                        "run_outside.title",
                                        &[("name", &agent)],
                                    )),
                                )
                                .when(waiting > 0, |d| d.child(muted(tf(cx, "tasks.waiting", &[("n", &waiting.to_string())])))),
                        )
                        .child(muted(from))
                        .child(
                            // The whole prompt: what is approved here is what runs.
                            div()
                                .id("run-dialog-prompt")
                                .max_h(px(340.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded_md()
                                .bg(hex(0x1a1a1a))
                                .t_small()
                                .text_color(hex(Chrome::FOREGROUND))
                                .child(div().child(spec.prompt.clone()).copyable(spec.prompt.clone())),
                        )
                        .child(muted(place))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .gap_2()
                                .child(
                                    button("run-decline", t(cx, "tasks.decline"), false)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.answer_outside_run(false, false, cx))),
                                )
                                .when(request.pane.is_none(), |d| {
                                    d.child(
                                        button("run-always", t(cx, "run_outside.always"), false)
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.answer_outside_run(true, true, cx))),
                                    )
                                })
                                .child(
                                    button("run-once", t(cx, "run_outside.once"), true)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.answer_outside_run(true, false, cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_click_does_not_answer_the_next_request() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let (first, second) = (start, after(1));
        assert!(!may_answer(first, None, after(5000)), "not drawn yet");
        assert!(!may_answer(first, Some((first, after(100))), after(300)));
        assert!(may_answer(first, Some((first, after(100))), after(1100)));
        // The window stood still for seconds after the first answer: the second is not drawn yet.
        assert!(!may_answer(second, Some((first, after(100))), after(9000)));
        assert!(!may_answer(second, Some((second, after(9000))), after(9100)));
    }

    #[test]
    fn a_standing_yes_does_not_cover_agents_in_panes() {
        assert_eq!(OutsideRun::default(), OutsideRun::Ask);
        assert_eq!(decide(OutsideRun::Ask, false), OutsideRun::Ask);
        assert_eq!(decide(OutsideRun::Allow, false), OutsideRun::Allow);
        assert_eq!(decide(OutsideRun::Allow, true), OutsideRun::Ask);
        assert_eq!(decide(OutsideRun::Off, false), OutsideRun::Off);
        assert_eq!(decide(OutsideRun::Off, true), OutsideRun::Off);
    }
}
