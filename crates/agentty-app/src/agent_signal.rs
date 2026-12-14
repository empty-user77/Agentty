//! Local socket that agent hooks report to (`<pane id>\t<kind>\t<json payload>` per line).
//!
//! The socket is a Unix domain socket in the user's private temp folder (`0600`): nothing reaches it
//! over a network, and no other account can open it. Within the account it is closed as well: a
//! connection is only heard when the process on the other end descends from the shell of a pane
//! Agentty started — the kernel names that process (`LOCAL_PEERPID` on macOS, `SO_PEERCRED` on
//! Linux), so it cannot be claimed — and it may only speak for that pane. A plugin, another app or a
//! script outside a pane cannot report a pane's status, post notifications or drive the in-app
//! browser.
//!
//! Windows has no Unix sockets in the standard library; there it is a loopback port, and each pane
//! gets a token of its own in its environment (`$AGENTTY_SOCKET_TOKEN`). A connection must open with
//! a pane's token and then speaks for that pane only — the same rule, with the token standing in
//! for the process tree (children of a pane inherit it, nothing else has it).
//!
//! A second Agentty launch (Windows / Linux single instance, see `instance.rs`) may hand over links
//! and folders (`open`) and nothing else: same user on Unix, the launch token on Windows.

use crate::ipc::Stream;
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use gpui::Global;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::Mutex;
use std::time::Duration;

/// Shell process of every live pane → pane id.
static PANES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

pub fn register_pane(shell_pid: u32, pane_id: u64) {
    if let Ok(mut panes) = PANES.lock() {
        panes.get_or_insert_with(HashMap::new).insert(shell_pid, pane_id);
    }
}

pub fn unregister_pane(shell_pid: u32) {
    if let Ok(mut panes) = PANES.lock() {
        if let Some(panes) = panes.as_mut() {
            panes.remove(&shell_pid);
        }
    }
}

/// The pane whose shell is `pid` or one of its ancestors (Unix; Windows panes use tokens).
#[cfg_attr(windows, allow(dead_code))]
fn pane_of(pid: u32, parent_of: impl Fn(u32) -> Option<u32>) -> Option<u64> {
    let panes = PANES.lock().ok()?;
    let panes = panes.as_ref()?;
    let mut pid = pid;
    // Deeper than any real process tree; ends a loop if pids were ever to form one.
    for _ in 0..64 {
        if let Some(pane) = panes.get(&pid) {
            return Some(*pane);
        }
        pid = parent_of(pid).filter(|parent| *parent > 1 && *parent != pid)?;
    }
    None
}

/// Per-pane connection tokens (Windows) → pane id.
static PANE_TOKENS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// A fresh token for pane `pane_id`'s environment (Windows); forgotten with [`unregister_pane_token`].
#[cfg_attr(unix, allow(dead_code))]
pub fn register_pane_token(pane_id: u64) -> String {
    let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    if let Ok(mut tokens) = PANE_TOKENS.lock() {
        tokens.get_or_insert_with(HashMap::new).insert(token.clone(), pane_id);
    }
    token
}

#[cfg_attr(unix, allow(dead_code))]
pub fn unregister_pane_token(token: &str) {
    if let Ok(mut tokens) = PANE_TOKENS.lock() {
        if let Some(tokens) = tokens.as_mut() {
            tokens.remove(token);
        }
    }
}

#[cfg_attr(unix, allow(dead_code))]
fn pane_of_token(token: &str) -> Option<u64> {
    let tokens = PANE_TOKENS.lock().ok()?;
    let tokens = tokens.as_ref()?;
    // Compared in constant time against every entry, so timing says nothing about a guess.
    tokens.iter().filter(|(known, _)| crate::ipc::constant_time_eq(known.as_bytes(), token.as_bytes())).map(|(_, pane)| *pane).next()
}

/// Who is on the other end of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// A process of this pane: its signals, notifications and browser requests are heard.
    Pane(u64),
    /// A second Agentty launch of this user: may only hand over links and folders (`open`).
    Launcher,
    Nobody,
}

impl Caller {
    fn pane(self) -> Option<u64> {
        match self {
            Caller::Pane(pane) => Some(pane),
            _ => None,
        }
    }
}

/// Who a connection may speak for.
#[cfg(unix)]
fn authenticate(stream: &mut Stream, launcher_token: Option<&str>) -> Caller {
    let _ = launcher_token;
    if !stream.peer_is_this_user() {
        return Caller::Nobody;
    }
    let pid = stream.peer_pid();
    match pid.and_then(|pid| pane_of(pid, crate::procinfo::parent_pid)) {
        Some(pane) => Caller::Pane(pane),
        // A process Agentty started that is not in a pane is one of its plugins (or something a
        // plugin started): it speaks to Agentty through its own channel, with its permissions,
        // never here as if it were another launch of the app.
        None if pid.is_some_and(|pid| descends_from(pid, std::process::id(), crate::procinfo::parent_pid)) => Caller::Nobody,
        None => Caller::Launcher,
    }
}

/// Whether `ancestor` is among `pid`'s parents.
#[cfg(unix)]
fn descends_from(mut pid: u32, ancestor: u32, parent_of: impl Fn(u32) -> Option<u32>) -> bool {
    for _ in 0..64 {
        match parent_of(pid) {
            Some(parent) if parent == ancestor => return true,
            Some(parent) if parent > 1 && parent != pid => pid = parent,
            _ => return false,
        }
    }
    false
}

/// Windows: the connection's first line is `auth\t<token>` — a pane's token, or the launch token.
#[cfg(not(unix))]
fn authenticate(stream: &mut Stream, launcher_token: Option<&str>) -> Caller {
    let Some(token) = stream.read_token() else { return Caller::Nobody };
    if let Some(pane) = pane_of_token(&token) {
        return Caller::Pane(pane);
    }
    match launcher_token {
        Some(expected) if crate::ipc::constant_time_eq(expected.as_bytes(), token.as_bytes()) => Caller::Launcher,
        _ => Caller::Nobody,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalKind {
    /// A prompt was submitted or a tool is about to run.
    Working,
    /// The agent finished its turn.
    Stop,
    /// The agent needs the user (permission prompt, idle input request, …).
    Notification,
    /// A message sent with `agentty notify`.
    Notify,
    /// Account rate-limit usage (percent) reported by the statusline wrapper.
    Usage,
    /// The context window (tokens) of the model Claude Code runs, reported by the statusline wrapper.
    ContextWindow,
    /// A tool is waiting for the user's approval (Claude Code `PermissionRequest`).
    Permission,
    /// A subagent started / finished (Claude Code `SubagentStart` / `SubagentStop`).
    SubagentStart,
    SubagentStop,
    /// The agent session ended (the CLI is exiting).
    SessionEnd,
}

/// A message received on the Agentty socket.
#[derive(Debug, Clone)]
pub enum SocketMessage {
    /// Boxed: a signal with all its hook fields is far larger than any other message.
    Signal(Box<AgentSignal>),
    /// `browser\t{"pane":…,"command":…,"args":[…]}` from `agentty browser`; answered on `reply`.
    Browser(BrowserRequest),
    /// `worktree\t{"cwd":…,"label":…}` from `agentty worktree-for` (an agent typed into a shell);
    /// answered on `reply`.
    Worktree(WorktreeRequest),
    /// `account\t{"label":…}` from `agentty account-for` (an agent typed into a shell): which login it
    /// starts on, when its agent has more than one; answered on `reply` once the user picked.
    Account(AccountRequest),
    /// `tasks\t{"cwd":…,"tasks":[…]}` from `agentty tasks`: an agent asks to start work in parallel
    /// sessions; answered on `reply` once the user said yes or no.
    Tasks(TasksRequest),
    /// `tasksctl\t{"action":"status"|"send",…}` from `agentty tasks status|send`: a chat's lead
    /// asks about its workers or sends one a message; answered on `reply`.
    TasksCtl(TasksCtlRequest),
    Bot(BotRequest),
    /// `plan\t{"agents":[…]}` from `agentty plan`: an orchestrator hands over its plan, for the
    /// Orchestration page to draw every agent before it starts; answered on `reply`.
    Plan(PlanRequest),
    /// `db\t{"cwd":…,"action":…}` from `agentty db`: an agent reads a project database, or asks to
    /// change it; answered on `reply` (writes only after the user approved the exact statement).
    Db(DbRequest),
    /// `plugins\t{"action":"list"|"call",…}` from `agentty mcp-plugins`: an agent lists or calls
    /// the tools plugins offer; answered on `reply` once the plugin answered.
    Plugins(PluginsRequest),
    /// `debug\t<command>\t<argument>`; only accepted when `AGENTTY_DEBUG=1`.
    Debug(String, String),
    /// `open\t["agentty://…", "/folder", …]` from a second launch (Windows / Linux single instance).
    Open(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct AgentSignal {
    pub pane_id: u64,
    pub kind: SignalKind,
    pub message: Option<String>,
    /// Extra hook fields (tool, notification type, subagent), when the payload had them.
    pub detail: SignalDetail,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalDetail {
    /// `permission_prompt`, `idle_prompt`, `elicitation_dialog`, …
    pub notification_type: Option<String>,
    pub tool: Option<String>,
    /// Short description of what the tool does (command, file, task description).
    pub target: Option<String>,
    /// The same, whole enough to decide on: a command's every line (up to a few, clipped), shown
    /// where the request can be answered without the terminal (the notification's buttons).
    pub request: Option<String>,
    /// Subagent the event belongs to: (agent id, agent type).
    pub subagent: Option<(String, String)>,
    /// The hook that sent it (`PreToolUse`, `PostToolUse`, …), when the agent says.
    pub event: Option<String>,
    /// The session the event comes from, as the agent itself names it (Claude Code's `session_id`,
    /// Codex's `thread-id`): which transcript is this pane's, even when others share its folder.
    pub session: Option<String>,
    /// A file the tool writes (Claude Code's Edit, MultiEdit, Write), for the editor to show where.
    pub edit: Option<FileEdit>,
    /// What the user just asked (`UserPromptSubmit`), clipped.
    pub prompt: Option<String>,
    /// A change to the to-do list the agent keeps (Claude Code's TodoWrite / TaskCreate / TaskUpdate).
    pub plan: Option<Box<crate::session_plan::PlanEvent>>,
    /// A cron job or loop wake-up the agent just scheduled or cancelled (Claude Code).
    pub schedule: Option<Box<crate::agent_schedule::ScheduleEvent>>,
    /// The folder the session works in now, as the agent says (the hooks' `cwd`). An agent that
    /// changes folder inside its session (a `cd` in a command, into a working tree it made) keeps
    /// its process where it was started, so this is the only place the move shows.
    pub cwd: Option<Box<std::path::Path>>,
}

/// A file an agent's tool is about to change (or just changed).
#[derive(Debug, Clone, PartialEq)]
pub struct FileEdit {
    pub path: std::path::PathBuf,
    /// The first line of the text being replaced, to find the spot (none for a whole new file).
    pub anchor: Option<String>,
}

impl SignalDetail {
    /// The agent is putting a question to the user and waits for the answer (Claude Code's
    /// `AskUserQuestion`, before it runs; the `PostToolUse` after it means it was answered).
    pub fn asks_user(&self) -> bool {
        self.tool.as_deref() == Some("AskUserQuestion") && self.event.as_deref() == Some("PreToolUse") && self.subagent.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct BrowserRequest {
    pub pane: Option<u64>,
    pub command: String,
    pub args: Vec<String>,
    /// One JSON line: `{"ok":true,"result":…}` or `{"ok":false,"error":"…"}`.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// An agent about to start in a shell pane asks whether it should get a working tree of its own.
#[derive(Debug, Clone)]
pub struct WorktreeRequest {
    /// The pane the connection belongs to.
    pub pane: u64,
    pub cwd: std::path::PathBuf,
    /// `claude` or `codex`: folder name and branch suffix of the tree.
    pub label: String,
    /// One JSON line, as [`browser_reply`] makes it: the tree's path, or `null` to stay put.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// `agentty account-for`: an agent typed into a shell pane asks which login it starts on.
#[derive(Debug, Clone)]
pub struct AccountRequest {
    /// The pane the connection belongs to.
    pub pane: u64,
    /// `claude` or `codex`.
    pub label: String,
    /// One JSON line, as [`browser_reply`] makes it: `{"asking":true}` while the user is asked, then
    /// `{"env":[…]}` (the words `env` takes) or `{"cancel":true}`; `null` to start as typed.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// One piece of work an agent hands to a new session (`agentty tasks`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct TaskSpec {
    pub title: String,
    pub prompt: String,
    /// `claude` (default) or `codex`.
    #[serde(default)]
    pub agent: Option<String>,
}

/// Limits on what an agent may ask for at once.
pub const MAX_TASKS: usize = 6;
const MAX_TITLE: usize = 80;
const MAX_PROMPT: usize = 40_000;

impl TaskSpec {
    /// The task as it will be started, or why it can't be: a title and a prompt, bounded sizes, a
    /// known agent. Titles lose control characters (they become tab names and branch labels).
    pub fn checked(self) -> Result<TaskSpec, String> {
        let title: String = self.title.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
        if title.is_empty() || title.chars().count() > MAX_TITLE {
            return Err(format!("every task needs a title of 1–{MAX_TITLE} characters"));
        }
        if self.prompt.trim().is_empty() || self.prompt.chars().count() > MAX_PROMPT {
            return Err(format!("task \"{title}\": the prompt must be 1–{MAX_PROMPT} characters"));
        }
        let agent = self.agent.map(|a| a.to_lowercase());
        if agent.as_deref().is_some_and(|a| !is_agent_label(a)) {
            return Err(format!("task \"{title}\": agent must be claude or codex"));
        }
        Ok(TaskSpec { title, prompt: self.prompt, agent })
    }
}

/// Parses and checks the tasks of a request (1 to [`MAX_TASKS`]).
pub fn parse_tasks(value: &serde_json::Value) -> Result<Vec<TaskSpec>, String> {
    let tasks: Vec<TaskSpec> = serde_json::from_value(value.clone()).map_err(|e| format!("tasks: {e}"))?;
    if tasks.is_empty() || tasks.len() > MAX_TASKS {
        return Err(format!("ask for 1–{MAX_TASKS} tasks at a time"));
    }
    tasks.into_iter().map(TaskSpec::checked).collect()
}

/// An agent asks to start `tasks` next to its own pane, each in a working tree of its own.
#[derive(Debug, Clone)]
pub struct TasksRequest {
    /// The pane the connection belongs to (the asking agent).
    pub pane: u64,
    /// The asking agent's folder: the project the working trees are made from.
    pub cwd: std::path::PathBuf,
    pub tasks: Vec<TaskSpec>,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// An agent lists or calls the tools plugins offer (`agentty mcp-plugins`).
#[derive(Debug, Clone)]
pub struct PluginsRequest {
    /// The pane the connection belongs to (the asking agent).
    pub pane: u64,
    /// `{"action": "list"}` or `{"action": "call", "plugin": …, "tool": …, "arguments": {…}}`.
    pub args: serde_json::Value,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// What a chat's lead asks about one of its workers, or all of them (`agentty tasks status|send|
/// result|stop|review`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TasksCtl {
    pub action: String,
    /// The worker's title (every action but `status`).
    pub to: String,
    /// The message (`send`), or what a reviewer should look at (`review`, optional).
    pub prompt: String,
    /// `claude` or `codex` for a reviewer (`review`, optional: the chat's choice otherwise).
    pub agent: Option<String>,
}

/// An orchestration plan from a pane, answered on `reply`. Only the pane's own orchestration takes it.
#[derive(Debug, Clone)]
pub struct PlanRequest {
    /// The pane the connection belongs to (the orchestrator).
    pub pane: u64,
    pub plan: serde_json::Value,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// What a pane asks of the bots (`agentty bot list|send|result|status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotCtl {
    pub action: String,
    /// The bot's handle (every action but `list`; optional for `status`).
    pub to: String,
    /// The message (`send`).
    pub prompt: String,
}

/// A [`BotCtl`] from a pane, answered on `reply`.
#[derive(Debug, Clone)]
pub struct BotRequest {
    /// The pane the connection belongs to (the asking agent).
    pub pane: u64,
    pub ctl: BotCtl,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// Parses a `bot` request and checks it: a known action, a handle that can be one, bounded sizes.
/// There is no action that makes, changes or deletes a bot: those belong to the user, in the app.
pub fn parse_bot_ctl(value: &serde_json::Value) -> Result<BotCtl, String> {
    let action = value["action"].as_str().unwrap_or_default().to_string();
    let to = value["to"].as_str().unwrap_or_default().trim().trim_start_matches('@').to_string();
    let prompt = value["prompt"].as_str().unwrap_or_default().to_string();
    if prompt.chars().count() > MAX_PROMPT {
        return Err(format!("the prompt is at most {MAX_PROMPT} characters"));
    }
    if !to.is_empty() && agentty_bridge::bots::check_handle(&to).is_err() {
        return Err("a bot's handle is lowercase letters, digits and hyphens".into());
    }
    match action.as_str() {
        "list" | "status" => {}
        "send" if to.is_empty() || prompt.trim().is_empty() => {
            return Err("send needs a handle and --prompt <text> or --prompt-file <file>".into())
        }
        "result" if to.is_empty() => return Err("result needs a handle".into()),
        "send" | "result" => {}
        _ => return Err("unknown action (list, send, result or status)".into()),
    }
    Ok(BotCtl { action, to, prompt })
}

/// A [`TasksCtl`] from a pane, answered on `reply`.
#[derive(Debug, Clone)]
pub struct TasksCtlRequest {
    /// The pane the connection belongs to (the asking agent).
    pub pane: u64,
    pub ctl: TasksCtl,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// Parses a `tasksctl` request and checks it: a known action, the worker it names, bounded sizes.
pub fn parse_tasks_ctl(value: &serde_json::Value) -> Result<TasksCtl, String> {
    let action = value["action"].as_str().unwrap_or_default().to_string();
    let to: String = value["to"].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let to = to.trim().to_string();
    let prompt = value["prompt"].as_str().unwrap_or_default().to_string();
    let agent = value["agent"].as_str().map(str::to_lowercase);
    if to.chars().count() > MAX_TITLE || prompt.chars().count() > MAX_PROMPT {
        return Err(format!("the title is at most {MAX_TITLE} characters and the prompt at most {MAX_PROMPT}"));
    }
    if agent.as_deref().is_some_and(|a| !is_agent_label(a)) {
        return Err("agent must be claude or codex".into());
    }
    match action.as_str() {
        "status" => {}
        "send" if to.is_empty() || prompt.trim().is_empty() => return Err("send needs --to <title> and --prompt <text>".into()),
        "result" | "stop" if to.is_empty() => return Err(format!("{action} needs --to <title>")),
        "review" if to.is_empty() => return Err("review needs --worker <title>".into()),
        "send" | "result" | "stop" | "review" => {}
        _ => return Err("unknown action (status, send, result, stop or review)".into()),
    }
    Ok(TasksCtl { action, to, prompt, agent })
}

/// An agent asks something of a database of its project (`agentty db`).
#[derive(Debug, Clone)]
pub struct DbRequest {
    /// The pane the connection belongs to (the asking agent).
    pub pane: u64,
    /// The asking agent's folder: the project whose connections apply.
    pub cwd: std::path::PathBuf,
    /// `{"action": "list" | "tables" | "describe" | "preview" | "query" | "mongo", "conn": …, …}`.
    pub args: serde_json::Value,
    /// One JSON line, as [`browser_reply`] makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

pub fn browser_reply(result: Result<String, String>) -> String {
    match result {
        Ok(json) => {
            let value: serde_json::Value = serde_json::from_str(&json).unwrap_or(serde_json::Value::String(json));
            serde_json::json!({ "ok": true, "result": value }).to_string()
        }
        Err(error) => serde_json::json!({ "ok": false, "error": error }).to_string(),
    }
}

pub struct SignalSocket {
    /// `$AGENTTY_SOCKET` for panes (a socket path, or `127.0.0.1:<port>` on Windows).
    pub address: String,
    /// Windows: the token of a second Agentty launch (single instance), which may only send `open`.
    pub token: Option<String>,
}

impl Global for SignalSocket {}

impl Drop for SignalSocket {
    fn drop(&mut self) {
        crate::ipc::Listener::cleanup(&self.address);
    }
}

pub fn parse_line(line: &str) -> Option<AgentSignal> {
    let mut parts = line.splitn(3, '\t');
    let pane_id = parts.next()?.trim().parse().ok()?;
    let kind = match parts.next()?.trim() {
        "working" => SignalKind::Working,
        "stop" => SignalKind::Stop,
        "notification" => SignalKind::Notification,
        "notify" => SignalKind::Notify,
        "usage" => SignalKind::Usage,
        "context_window" => SignalKind::ContextWindow,
        "permission" => SignalKind::Permission,
        "subagent_start" => SignalKind::SubagentStart,
        "subagent_stop" => SignalKind::SubagentStop,
        "session_end" => SignalKind::SessionEnd,
        _ => return None,
    };
    let raw = parts.next().unwrap_or("").trim();
    let plain = |message: Option<String>| AgentSignal { pane_id, kind, message, detail: SignalDetail::default() };
    if kind == SignalKind::Usage {
        let percent: f64 = raw.parse().ok().filter(|p: &f64| p.is_finite())?;
        return Some(plain(Some(format!("{}", percent.clamp(0., 100.)))));
    }
    if kind == SignalKind::ContextWindow {
        let window: u64 = raw.parse().ok().filter(|w| (1_000..=100_000_000).contains(w))?;
        return Some(plain(Some(window.to_string())));
    }
    if kind == SignalKind::Notify {
        let message: String = raw.chars().take(300).collect();
        return Some(plain((!message.is_empty()).then_some(message)));
    }
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(raw) else { return Some(plain(None)) };
    let first_line = |text: &str| text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(160).collect::<String>();
    let text = |key: &str| payload[key].as_str().map(str::to_string).filter(|s| !s.is_empty());
    let message = ["message", "last-assistant-message", "last_assistant_message"].iter().find_map(|k| payload[*k].as_str()).map(first_line);
    let input = &payload["tool_input"];
    // A question to the user is shown by its first question.
    let question = input["questions"][0]["question"].as_str();
    let target = question
        .or_else(|| ["description", "command", "file_path", "pattern", "url", "prompt"].iter().find_map(|k| input[*k].as_str()))
        .map(first_line)
        .filter(|s| !s.is_empty());
    let request = ["command", "file_path", "url", "pattern", "description", "prompt"]
        .iter()
        .find_map(|k| input[*k].as_str())
        .map(request_text)
        .filter(|s| !s.is_empty());
    let subagent = text("agent_id").map(|id| (id, text("agent_type").unwrap_or_default()));
    let edit = file_edit(text("tool_name").as_deref(), input);
    let detail = SignalDetail {
        notification_type: text("notification_type"),
        tool: text("tool_name"),
        target,
        request,
        subagent,
        event: text("hook_event_name"),
        // Only an id's characters: it becomes part of a transcript path.
        session: ["session_id", "thread-id", "thread_id"]
            .iter()
            .find_map(|k| text(k))
            .filter(|id| id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')),
        edit,
        prompt: (text("hook_event_name").as_deref() == Some("UserPromptSubmit"))
            .then(|| text("prompt"))
            .flatten()
            .map(|p| p.chars().take(500).collect()),
        plan: crate::session_plan::PlanEvent::from_hook(text("hook_event_name").as_deref(), text("tool_name").as_deref(), &payload)
            .map(Box::new),
        schedule: crate::agent_schedule::ScheduleEvent::from_hook(
            text("hook_event_name").as_deref(),
            text("tool_name").as_deref(),
            &payload,
        )
        .map(Box::new),
        cwd: session_cwd(&payload).map(Into::into),
    };
    Some(AgentSignal { pane_id, kind, message, detail })
}

/// The folder a hook says its session works in: an absolute path of a sane length, and not a
/// subagent's (one may work in a tree of its own while the session stays where it is).
fn session_cwd(payload: &serde_json::Value) -> Option<std::path::PathBuf> {
    if payload["agent_id"].as_str().is_some_and(|id| !id.is_empty()) {
        return None;
    }
    let cwd = payload["cwd"].as_str().filter(|cwd| !cwd.is_empty() && cwd.len() <= 4096)?;
    Some(std::path::PathBuf::from(cwd)).filter(|cwd| cwd.is_absolute())
}

/// The file an editing tool works on, and a line of the text it replaces. Only an absolute path:
/// the editor matches it against the files it has open, nothing is opened or read from it here.
fn file_edit(tool: Option<&str>, input: &serde_json::Value) -> Option<FileEdit> {
    if !matches!(tool?, "Edit" | "MultiEdit" | "Write") {
        return None;
    }
    let path = std::path::PathBuf::from(input["file_path"].as_str()?);
    if !path.is_absolute() {
        return None;
    }
    let old = input["old_string"].as_str().or_else(|| input["edits"][0]["old_string"].as_str());
    let anchor =
        old.and_then(|old| old.lines().map(str::trim).find(|l| !l.is_empty())).map(|line| line.chars().take(200).collect::<String>());
    Some(FileEdit { path, anchor })
}

/// What a request asks, to be judged without the terminal: up to 6 non-empty lines and 500
/// characters, with "…" where anything was left out, so a clipped command never reads as whole.
fn request_text(text: &str) -> String {
    const LINES: usize = 6;
    const CHARS: usize = 500;
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    let mut out = String::new();
    let mut clipped = lines.len() > LINES;
    for line in lines.iter().take(LINES) {
        if !out.is_empty() {
            out.push('\n');
        }
        let room = CHARS.saturating_sub(out.chars().count());
        if line.chars().count() > room {
            out.extend(line.chars().take(room));
            clipped = true;
            break;
        }
        out.push_str(line);
    }
    if clipped {
        out.push('…');
    }
    out
}

/// Binds the socket and starts the accept thread.
pub fn start() -> anyhow::Result<(SignalSocket, UnboundedReceiver<SocketMessage>)> {
    start_with(crate::ipc::Listener::bind()?)
}

fn start_with(listener: crate::ipc::Listener) -> anyhow::Result<(SignalSocket, UnboundedReceiver<SocketMessage>)> {
    let socket = SignalSocket { address: listener.address.clone(), token: listener.token.clone() };
    let launcher_token = listener.token.clone();
    let (tx, rx) = unbounded();
    let debug = crate::debug::enabled();

    std::thread::Builder::new().name("agentty-signals".into()).spawn(move || {
        for mut stream in listener.incoming() {
            // Looked at right away on Unix: a hook's `nc` is gone a moment after it has written its
            // line. (Windows reads the token line in the connection's own thread, so a slow client
            // can't hold up the others.)
            let tx = tx.clone();
            let launcher_token = launcher_token.clone();
            #[cfg(unix)]
            let caller = authenticate(&mut stream, None);
            // The debug driver (`AGENTTY_DEBUG=1`, development only) connects from outside a pane,
            // so it arrives as `Caller::Launcher`. `Caller::Nobody` means another account on this
            // machine, which is refused even then: the driver types into the window and writes files.
            #[cfg(unix)]
            if caller == Caller::Nobody {
                continue;
            }
            // One thread per connection: a browser request waits for its answer, and signals from
            // other panes must not wait with it.
            let _ = std::thread::Builder::new().name("agentty-signal".into()).spawn(move || {
                #[cfg(not(unix))]
                let caller = authenticate(&mut stream, launcher_token.as_deref());
                #[cfg(unix)]
                let _ = &launcher_token;
                // Refused with or without the debug driver: on Windows a connection without a token
                // could be anyone who reaches the loopback port, and the driver types into the window.
                if caller == Caller::Nobody {
                    return;
                }
                serve(stream, caller, debug, tx)
            });
        }
    })?;
    Ok((socket, rx))
}

/// Reads one connection. `caller`: who it may speak for. Only a pane is heard for signals and
/// browser requests; a second Agentty launch only for `open` (Windows / Linux); anyone else only
/// with the debug driver on, and then only its `debug` lines.
fn serve(stream: Stream, caller: Caller, debug: bool, tx: UnboundedSender<SocketMessage>) {
    let pane = caller.pane();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut writer = stream.try_clone().ok();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        if let Some(json) = line.strip_prefix("browser\t").filter(|_| pane.is_some()) {
            // Request / response: the CLI waits for one line back.
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let (reply, answer) = std::sync::mpsc::channel();
            let message = SocketMessage::Browser(BrowserRequest {
                // The pane the connection belongs to, whatever the request says.
                pane,
                command: request["command"].as_str().unwrap_or_default().to_string(),
                args: request["args"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
                reply,
            });
            if tx.unbounded_send(message).is_err() {
                return;
            }
            let response = answer.recv_timeout(Duration::from_secs(120)).unwrap_or_else(|_| browser_reply(Err("timed out".into())));
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("worktree\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let cwd = std::path::PathBuf::from(request["cwd"].as_str().unwrap_or_default());
            let label = request["label"].as_str().unwrap_or_default();
            if !(cwd.is_absolute() && is_agent_label(label)) {
                if let Some(writer) = writer.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(writer, "{}", browser_reply(Err("bad request".into())));
                }
                continue;
            }
            let (reply, answer) = std::sync::mpsc::channel();
            let message = SocketMessage::Worktree(WorktreeRequest { pane, cwd, label: label.to_string(), reply });
            if tx.unbounded_send(message).is_err() {
                return;
            }
            // Creating a tree is a `git worktree add`: seconds at most. When the user is asked which
            // tree to use, a first line says so and the answer takes up to `ASK_WAIT` (the dialog
            // closes then), plus the tree for a late "new worktree".
            let mut wait = TREE_WAIT;
            loop {
                let response = answer.recv_timeout(wait).unwrap_or_else(|_| browser_reply(Err("timed out".into())));
                if let Some(writer) = writer.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(writer, "{response}");
                }
                if !is_asking(&response) {
                    break;
                }
                wait = ASK_WAIT + TREE_WAIT;
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("account\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let label = request["label"].as_str().unwrap_or_default();
            if !is_agent_label(label) {
                if let Some(writer) = writer.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(writer, "{}", browser_reply(Err("bad request".into())));
                }
                continue;
            }
            let (reply, answer) = std::sync::mpsc::channel();
            if tx.unbounded_send(SocketMessage::Account(AccountRequest { pane, label: label.to_string(), reply })).is_err() {
                return;
            }
            // The first answer says at once whether the user is asked; the pick then takes up to
            // `ACCOUNT_WAIT` (the question closes then).
            let mut wait = Duration::from_secs(5);
            loop {
                let response = answer.recv_timeout(wait).unwrap_or_else(|_| browser_reply(Err("timed out".into())));
                if let Some(writer) = writer.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(writer, "{response}");
                }
                if !is_asking(&response) {
                    break;
                }
                wait = ACCOUNT_WAIT + Duration::from_secs(5);
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("tasks\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let cwd = std::path::PathBuf::from(request["cwd"].as_str().unwrap_or_default());
            let response = match parse_tasks(&request["tasks"]) {
                Ok(tasks) if cwd.is_absolute() => {
                    let (reply, answer) = std::sync::mpsc::channel();
                    if tx.unbounded_send(SocketMessage::Tasks(TasksRequest { pane, cwd, tasks, reply })).is_err() {
                        return;
                    }
                    // The user decides in a dialog; give them time.
                    answer
                        .recv_timeout(Duration::from_secs(15 * 60))
                        .unwrap_or_else(|_| browser_reply(Err("no answer from the user in time".into())))
                }
                Ok(_) => browser_reply(Err("bad request".into())),
                Err(error) => browser_reply(Err(error)),
            };
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        // `agentty bot …`: only from inside a pane, like every request that acts for an agent.
        if let (Some(json), Some(pane)) = (line.strip_prefix("bot\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let response = match parse_bot_ctl(&request) {
                Ok(ctl) => {
                    let (reply, answer) = std::sync::mpsc::channel();
                    if tx.unbounded_send(SocketMessage::Bot(BotRequest { pane, ctl, reply })).is_err() {
                        return;
                    }
                    answer.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| browser_reply(Err("timed out".into())))
                }
                Err(error) => browser_reply(Err(error)),
            };
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("tasksctl\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let response = match parse_tasks_ctl(&request) {
                Ok(ctl) => {
                    let (reply, answer) = std::sync::mpsc::channel();
                    if tx.unbounded_send(SocketMessage::TasksCtl(TasksCtlRequest { pane, ctl, reply })).is_err() {
                        return;
                    }
                    answer.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| browser_reply(Err("timed out".into())))
                }
                Err(error) => browser_reply(Err(error)),
            };
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("plan\t"), pane) {
            let plan: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let (reply, answer) = std::sync::mpsc::channel();
            if tx.unbounded_send(SocketMessage::Plan(PlanRequest { pane, plan, reply })).is_err() {
                return;
            }
            let response = answer.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| browser_reply(Err("timed out".into())));
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("db\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let cwd = std::path::PathBuf::from(request["cwd"].as_str().unwrap_or_default());
            let response = if cwd.is_absolute() && request["action"].is_string() {
                let (reply, answer) = std::sync::mpsc::channel();
                if tx.unbounded_send(SocketMessage::Db(DbRequest { pane, cwd, args: request, reply })).is_err() {
                    return;
                }
                // A write waits for the user's approval; give them time.
                answer
                    .recv_timeout(Duration::from_secs(15 * 60))
                    .unwrap_or_else(|_| browser_reply(Err("no answer in time (a write needs the user's approval in Agentty)".into())))
            } else {
                browser_reply(Err("bad request".into()))
            };
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        if let (Some(json), Some(pane)) = (line.strip_prefix("plugins\t"), pane) {
            let request: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
            let response = if matches!(request["action"].as_str(), Some("list" | "call")) {
                let (reply, answer) = std::sync::mpsc::channel();
                if tx.unbounded_send(SocketMessage::Plugins(PluginsRequest { pane, args: request, reply })).is_err() {
                    return;
                }
                // The app gives up on a plugin after `plugins::mcp::CALL_TIMEOUT`; a little more here.
                answer
                    .recv_timeout(crate::plugins::mcp::CALL_TIMEOUT + Duration::from_secs(10))
                    .unwrap_or_else(|_| browser_reply(Err("the plugin did not answer in time".into())))
            } else {
                browser_reply(Err("bad request".into()))
            };
            if let Some(writer) = writer.as_mut() {
                use std::io::Write;
                let _ = writeln!(writer, "{response}");
            }
            continue;
        }
        // Single-instance hand-over (Windows / Linux only; macOS gets open events).
        if let Some(json) = line.strip_prefix("open\t").filter(|_| !cfg!(target_os = "macos") && caller != Caller::Nobody) {
            let arguments: Vec<String> = serde_json::from_str(json).unwrap_or_default();
            if tx.unbounded_send(SocketMessage::Open(arguments.into_iter().take(32).collect())).is_err() {
                return;
            }
            continue;
        }
        let message = match line.strip_prefix("debug\t") {
            Some(rest) if debug => {
                let (command, argument) = rest.split_once('\t').unwrap_or((rest, ""));
                Some(SocketMessage::Debug(command.to_string(), argument.to_string()))
            }
            Some(_) => None,
            // A pane reports for itself only.
            None => {
                let signal = parse_line(&line);
                let heard = signal.as_ref().is_some_and(|signal| pane == Some(signal.pane_id));
                if !heard {
                    // A signal nobody hears leaves a pane saying something that is no longer
                    // true (a turn that ended, still shown as going): say that one was dropped,
                    // and why, where a report can pick it up. Never the line's contents.
                    let kind = line.split('\t').nth(1).unwrap_or("").chars().take(24).collect::<String>();
                    let named = line.split('\t').next().unwrap_or("").chars().take(12).collect::<String>();
                    let why = match (&signal, pane) {
                        (None, _) => "it could not be read",
                        (Some(_), None) => "its sender is not a pane's process (gone before it was looked at?)",
                        (Some(_), Some(_)) => "it names another pane than its sender's",
                    };
                    eprintln!("agentty: a `{kind}` signal for pane {named} was dropped: {why} ({} bytes)", line.len());
                } else if debug {
                    let kind = line.split('\t').nth(1).unwrap_or("");
                    eprintln!("signal: {kind} pane={pane:?} bytes={}", line.len());
                }
                signal.filter(|_| heard).map(|signal| SocketMessage::Signal(Box::new(signal)))
            }
        };
        if let Some(message) = message {
            if tx.unbounded_send(message).is_err() {
                return;
            }
        }
    }
}

/// The agents a shell pane asks a working tree for (`label` of [`WorktreeRequest`]).
/// Codex names a new session in a side conversation of its own, and reports that one finishing too:
/// its "reply" is the name, as JSON (`{"title":"…"}`). That is not the end of the agent's turn.
pub fn is_codex_titling(message: Option<&str>) -> bool {
    let Some(message) = message.map(str::trim).filter(|m| m.starts_with('{')) else { return false };
    serde_json::from_str::<serde_json::Value>(message)
        .ok()
        .and_then(|value| value.as_object().map(|object| object.len() == 1 && object.contains_key("title")))
        .unwrap_or(false)
}

pub fn is_agent_label(label: &str) -> bool {
    matches!(label, "claude" | "codex")
}

/// How long an agent typed into a shell waits for the user to pick its working tree. Without an
/// answer by then (no dialog came up, or it was left open) the agent starts where it was typed,
/// and the dialog closes.
pub const ASK_WAIT: Duration = Duration::from_secs(30);

/// How long an agent typed into a shell waits for the user to pick its login. Without an answer by
/// then the question closes and the agent starts on the pane's login.
pub const ACCOUNT_WAIT: Duration = Duration::from_secs(120);

/// The exit status of `agentty account-for` when the user closed the question: the agent does not
/// start. Any other failure starts it as typed.
pub const ACCOUNT_CLOSED: i32 = 10;

/// How long creating a working tree may take (`git worktree add`).
const TREE_WAIT: Duration = Duration::from_secs(30);

/// A reply that only says the user is being asked; the real answer follows on the next line.
fn is_asking(reply: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(reply).is_ok_and(|v| v["result"]["asking"] == true)
}

/// `agentty worktree-for <claude|codex>`: run by the shell wrappers right before an agent starts
/// in a pane. Prints the working tree to start in when another agent already works in this folder
/// (Agentty created it), nothing otherwise. Always exits 0 and stays quiet on errors, so the agent
/// starts either way.
pub fn worktree_for(args: &[String]) -> i32 {
    use std::io::Write;
    let (Some(label), Ok(socket), Ok(cwd)) = (args.first(), std::env::var("AGENTTY_SOCKET"), std::env::current_dir()) else {
        return 0;
    };
    if !is_agent_label(label) {
        return 0;
    }
    let Ok(mut stream) = crate::ipc::connect(&socket) else { return 0 };
    let request = serde_json::json!({ "cwd": cwd, "label": label });
    if writeln!(stream, "worktree\t{request}").is_err() {
        return 0;
    }
    // The shell is waiting to start an agent: a busy or wedged Agentty must not hold the
    // command line. Agentty answers within this, or the agent starts where it was typed.
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let _ = reader.read_line(&mut line);
    let mut reply: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    // Another agent already works here and the user is asked where this one goes: wait for the
    // choice (Agentty's own dialog), not for a machine.
    if reply["result"]["asking"] == true {
        let _ = reader.get_ref().set_read_timeout(Some(ASK_WAIT + TREE_WAIT));
        line.clear();
        let _ = reader.read_line(&mut line);
        reply = serde_json::from_str(line.trim()).unwrap_or_default();
    }
    if let Some(path) = reply["result"]["path"].as_str() {
        if let Some(message) = reply["result"]["message"].as_str() {
            eprintln!("{message}");
        }
        println!("{path}");
    }
    0
}

/// `agentty account-for <claude|codex>`: run by the shell wrappers right before an agent starts in a
/// pane. When the agent has more than one login, Agentty asks which one, and this prints the words
/// `env` takes to start the agent on it (`-u NAME` and `NAME=value`), one per line. Exits
/// [`ACCOUNT_CLOSED`] when the user closed the question (the agent does not start), 0 otherwise —
/// quietly on errors, so the agent starts as typed.
pub fn account_for(args: &[String]) -> i32 {
    use std::io::Write;
    let (Some(label), Ok(socket)) = (args.first(), std::env::var("AGENTTY_SOCKET")) else { return 0 };
    if !is_agent_label(label) {
        return 0;
    }
    let Ok(mut stream) = crate::ipc::connect(&socket) else { return 0 };
    let request = serde_json::json!({ "label": label });
    if writeln!(stream, "account\t{request}").is_err() {
        return 0;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let _ = reader.read_line(&mut line);
    let mut reply: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    if reply["result"]["asking"] == true {
        let _ = reader.get_ref().set_read_timeout(Some(ACCOUNT_WAIT + Duration::from_secs(10)));
        line.clear();
        let _ = reader.read_line(&mut line);
        reply = serde_json::from_str(line.trim()).unwrap_or_default();
    }
    if reply["result"]["cancel"] == true {
        return ACCOUNT_CLOSED;
    }
    for word in env_words(&reply["result"]["env"]) {
        println!("{word}");
    }
    0
}

/// The words of an `account` answer, keeping only what `env` reads as an option or an assignment:
/// nothing that could start another program.
fn env_words(value: &serde_json::Value) -> Vec<String> {
    let words: Vec<&str> = value.as_array().map(|a| a.iter().filter_map(|w| w.as_str()).collect()).unwrap_or_default();
    let name_ok = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit())
    };
    // `env` reads options only before the first assignment: every `-u` goes first.
    let (mut unset, mut set) = (Vec::new(), Vec::new());
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        if word == "-u" {
            match words.next() {
                Some(name) if name_ok(name) => unset.extend(["-u".to_string(), name.to_string()]),
                _ => return Vec::new(),
            }
        } else if word.split_once('=').is_some_and(|(name, value)| name_ok(name) && !value.contains('\n')) {
            set.push(word.to_string());
        } else {
            return Vec::new();
        }
    }
    unset.extend(set);
    unset
}

/// `agentty notify <message>`: posts a notification for the pane this command runs in.
pub fn send_notify(message: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let socket = std::env::var("AGENTTY_SOCKET").map_err(|_| anyhow::anyhow!("not running inside a Agentty terminal"))?;
    let pane = std::env::var("AGENTTY_PANE_ID").map_err(|_| anyhow::anyhow!("not running inside a Agentty terminal"))?;
    let text: String = message.chars().filter(|c| *c != '\n' && *c != '\t').collect();
    let mut stream = crate::ipc::connect(&socket)?;
    writeln!(stream, "{pane}\tnotify\t{text}")?;
    linger(stream);
    Ok(())
}

/// Stays connected until Agentty has read the line: it checks who is on the other end when it
/// accepts the connection, and a process that has already exited is nobody.
pub fn linger(mut stream: Stream) {
    use std::io::Read;
    stream.shutdown_write();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.read(&mut [0u8; 1]);
}

/// `agentty signal <kind> [payload]`: forwards one agent hook event to the pane's Agentty. The
/// payload is the argument (Codex `notify`) or stdin (Claude Code hooks), newlines removed.
/// Used on platforms without `nc -U`; always exits 0 so a closed Agentty never breaks the agent.
pub fn forward_signal(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    let (Some(kind), Ok(socket), Ok(pane)) = (args.first(), std::env::var("AGENTTY_SOCKET"), std::env::var("AGENTTY_PANE_ID")) else {
        return 0;
    };
    let payload = match args.get(1) {
        Some(argument) => argument.clone(),
        None => {
            let mut input = Vec::new();
            let _ = std::io::stdin().take(1024 * 1024).read_to_end(&mut input);
            String::from_utf8_lossy(&input).into_owned()
        }
    };
    let payload: String = payload.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    if let Ok(mut stream) = crate::ipc::connect(&socket) {
        let _ = writeln!(stream, "{pane}\t{kind}\t{payload}");
        linger(stream);
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_account_answer_only_sets_and_unsets_variables() {
        let answer = serde_json::json!(["CLAUDE_CONFIG_DIR=/tmp/example accounts/a1", "-u", "ANTHROPIC_API_KEY"]);
        assert_eq!(super::env_words(&answer), ["-u", "ANTHROPIC_API_KEY", "CLAUDE_CONFIG_DIR=/tmp/example accounts/a1"]);
        // Anything `env` would run, or read as another option, refuses the whole answer.
        assert!(super::env_words(&serde_json::json!(["/bin/sh"])).is_empty());
        assert!(super::env_words(&serde_json::json!(["-i"])).is_empty());
        assert!(super::env_words(&serde_json::json!(["-u", "-i"])).is_empty());
        assert!(super::env_words(&serde_json::json!(["A B=1"])).is_empty());
        assert!(super::env_words(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn a_question_to_the_user_is_told_apart_from_the_answer() {
        // The wrapper keeps waiting after "asking", and starts the agent on anything else.
        let asking = browser_reply(Ok(serde_json::json!({ "asking": true, "message": "choose" }).to_string()));
        assert!(super::is_asking(&asking));
        assert!(!super::is_asking(&browser_reply(Ok("null".into()))));
        assert!(!super::is_asking(&browser_reply(Ok(serde_json::json!({ "path": "/tmp/tree" }).to_string()))));
        assert!(!super::is_asking(&browser_reply(Err("timed out".into()))));
        assert!(!super::is_asking("not json"));
    }

    use super::*;

    /// A plugin (a child of Agentty outside every pane) is not taken for another launch of it.
    #[cfg(unix)]
    #[test]
    fn a_child_of_agentty_is_told_apart_from_another_launch() {
        // 900 = Agentty; 950 = a plugin's node; 960 = something the plugin started; 42 = a launch from Finder.
        let parent = |pid: u32| match pid {
            960 => Some(950),
            950 => Some(900),
            900 => Some(1),
            42 => Some(1),
            _ => None,
        };
        assert!(descends_from(950, 900, parent));
        assert!(descends_from(960, 900, parent));
        assert!(!descends_from(42, 900, parent));
        assert!(!descends_from(900, 900, parent), "Agentty is not its own child");
    }

    /// Tests run in one process, in parallel: each gets a socket of its own.
    #[cfg(unix)]
    fn start_at(name: &str) -> (SignalSocket, UnboundedReceiver<SocketMessage>) {
        let path = std::env::temp_dir().join(format!("agentty-test-{}-{name}.sock", std::process::id()));
        start_with(crate::ipc::Listener::bind_path(path).unwrap()).unwrap()
    }

    #[test]
    fn tasks_are_checked_before_anyone_sees_them() {
        let ok = serde_json::json!([{ "title": "  Docker\tpanel ", "prompt": "Build it" }, { "title": "Editor", "prompt": "x", "agent": "Codex" }]);
        let tasks = parse_tasks(&ok).unwrap();
        assert_eq!(tasks[0].title, "Dockerpanel");
        assert_eq!(tasks[1].agent.as_deref(), Some("codex"));
        assert!(parse_tasks(&serde_json::json!([])).is_err());
        assert!(parse_tasks(&serde_json::json!([{ "title": "", "prompt": "x" }])).is_err());
        assert!(parse_tasks(&serde_json::json!([{ "title": "a", "prompt": "  " }])).is_err());
        assert!(parse_tasks(&serde_json::json!([{ "title": "a", "prompt": "x", "agent": "rm -rf" }])).is_err());
        let many: Vec<_> = (0..MAX_TASKS + 1).map(|i| serde_json::json!({ "title": format!("t{i}"), "prompt": "x" })).collect();
        assert!(parse_tasks(&serde_json::Value::Array(many)).is_err());
        assert!(parse_tasks(&serde_json::json!({ "title": "a" })).is_err());
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "status" })).is_ok());
        assert!(is_codex_titling(Some(r#"{"title":"Review API due date"}"#)));
        assert!(!is_codex_titling(Some(r#"{"title":"x","body":"y"}"#)));
        assert!(!is_codex_titling(Some("Done: the title is fixed.")));
        assert!(!is_codex_titling(None));
        let send = parse_tasks_ctl(&serde_json::json!({ "action": "send", "to": " API\n", "prompt": "go on" })).unwrap();
        assert_eq!((send.to.as_str(), send.prompt.as_str()), ("API", "go on"));
        let review = parse_tasks_ctl(&serde_json::json!({ "action": "review", "to": "API", "agent": "Codex" })).unwrap();
        assert_eq!(review.agent.as_deref(), Some("codex"));
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "review", "to": "API", "agent": "sh" })).is_err());
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "stop" })).is_err());
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "result", "to": "API" })).is_ok());
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "send", "to": "API" })).is_err());
        assert!(parse_tasks_ctl(&serde_json::json!({ "action": "rm" })).is_err());
    }

    /// The folder a session moved to comes with its hooks; a subagent's folder is its own business.
    #[test]
    fn a_hook_says_where_the_session_works() {
        let at = |payload: &str| parse_line(&format!("7\tworking\t{payload}")).unwrap().detail.cwd;
        // An absolute path of this platform (`/work/…` is not one on Windows).
        let folder = std::env::temp_dir().join("app-feature");
        assert!(folder.is_absolute());
        assert_eq!(at(&serde_json::json!({ "cwd": folder }).to_string()).as_deref(), Some(folder.as_path()));
        assert_eq!(at(&serde_json::json!({ "cwd": folder, "agent_id": "a1" }).to_string()), None);
        assert_eq!(at(r#"{"cwd":"app-feature"}"#), None);
        assert_eq!(at(r#"{"cwd":""}"#), None);
        assert_eq!(at(r#"{"tool_name":"Bash"}"#), None);
    }

    #[test]
    fn parses_claude_notification() {
        let s = parse_line("7\tnotification\t{\"message\":\"Claude is waiting for your input\"}").unwrap();
        assert_eq!(s.pane_id, 7);
        assert_eq!(s.kind, SignalKind::Notification);
        assert_eq!(s.message.as_deref(), Some("Claude is waiting for your input"));
    }

    #[test]
    fn a_clipped_request_says_so() {
        assert_eq!(super::request_text("a\n\n  \nb  \n"), "a\nb");
        let many = (1..=9).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        assert_eq!(super::request_text(&many), "1\n2\n3\n4\n5\n6…");
        let long = "x".repeat(800);
        let clipped = super::request_text(&long);
        assert_eq!(clipped.chars().count(), 501);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn parses_hook_details() {
        let s = parse_line(&format!("2\tpermission\t{}", r#"{"tool_name":"Bash","tool_input":{"command":"rm -rf target\nls"}}"#)).unwrap();
        assert_eq!(s.kind, SignalKind::Permission);
        assert_eq!((s.detail.tool.as_deref(), s.detail.target.as_deref()), (Some("Bash"), Some("rm -rf target")));
        // What is asked, in full: the second line of a command is part of what would be allowed.
        assert_eq!(s.detail.request.as_deref(), Some("rm -rf target\nls"));
        let s = parse_line(&format!(
            "2\tnotification\t{}",
            r#"{"message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#
        ))
        .unwrap();
        assert_eq!(s.detail.notification_type.as_deref(), Some("idle_prompt"));
        let s = parse_line(&format!(
            "2\tsubagent_stop\t{}",
            r#"{"agent_id":"a1","agent_type":"Explore","last_assistant_message":"\nFound 3 call sites.\nDetails follow."}"#
        ))
        .unwrap();
        assert_eq!(s.detail.subagent, Some(("a1".into(), "Explore".into())));
        assert_eq!(s.message.as_deref(), Some("Found 3 call sites."));
        let s =
            parse_line(&format!("2\tworking\t{}", r#"{"tool_name":"Agent","tool_input":{"description":"Find call sites","prompt":"…"}}"#))
                .unwrap();
        assert_eq!((s.detail.tool.as_deref(), s.detail.target.as_deref()), (Some("Agent"), Some("Find call sites")));
        assert!(!s.detail.asks_user());
    }

    #[test]
    fn a_question_to_the_user_is_told_apart_from_its_answer() {
        let asked = parse_line(&format!(
            "3\tworking\t{}",
            r#"{"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which post goes first?\nPick one.","header":"Post"}]}}"#
        ))
        .unwrap();
        assert!(asked.detail.asks_user());
        assert_eq!(asked.detail.target.as_deref(), Some("Which post goes first?"));
        let answered =
            parse_line(&format!("3\tworking\t{}", r#"{"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion","tool_input":{}}"#))
                .unwrap();
        assert!(!answered.detail.asks_user());
        let in_subagent = parse_line(&format!(
            "3\tworking\t{}",
            r#"{"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","agent_id":"x","agent_type":"Plan","tool_input":{}}"#
        ))
        .unwrap();
        assert!(!in_subagent.detail.asks_user(), "a subagent's question reaches the user through the main agent");
    }

    #[test]
    fn edits_name_the_file_and_where() {
        // An absolute path on this system (Windows wants a drive), as JSON writes it.
        let root = if cfg!(windows) { "C:/p" } else { "/p" };
        let line = |input: String| parse_line(&format!("2\tworking\t{input}")).unwrap();
        let edit = line(format!(
            r#"{{"hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{{"file_path":"{root}/src/app.ts","old_string":"\n  const total = 1;\n  return total;","new_string":"x"}}}}"#
        ));
        assert_eq!(edit.detail.edit, Some(FileEdit { path: format!("{root}/src/app.ts").into(), anchor: Some("const total = 1;".into()) }));
        let multi = line(format!(
            r#"{{"tool_name":"MultiEdit","tool_input":{{"file_path":"{root}/a.rs","edits":[{{"old_string":"fn a()","new_string":"fn b()"}}]}}}}"#
        ));
        assert_eq!(multi.detail.edit.and_then(|e| e.anchor).as_deref(), Some("fn a()"));
        let write = line(format!(r#"{{"tool_name":"Write","tool_input":{{"file_path":"{root}/new.py","content":"x"}}}}"#));
        assert_eq!(write.detail.edit, Some(FileEdit { path: format!("{root}/new.py").into(), anchor: None }));
        let relative = line(r#"{"tool_name":"Edit","tool_input":{"file_path":"a.rs","old_string":"x"}}"#.to_string());
        assert_eq!(relative.detail.edit, None);
        let read = line(format!(r#"{{"tool_name":"Read","tool_input":{{"file_path":"{root}/a.rs"}}}}"#));
        assert_eq!(read.detail.edit, None);
    }

    #[test]
    fn events_name_the_session_they_come_from() {
        let codex = parse_line(&format!(
            "4\tstop\t{}",
            r#"{"type":"agent-turn-complete","thread-id":"019a1b2c-3d4e-7f00-8a9b-0c1d2e3f4a5b","last-assistant-message":"Done."}"#
        ))
        .unwrap();
        assert_eq!(codex.detail.session.as_deref(), Some("019a1b2c-3d4e-7f00-8a9b-0c1d2e3f4a5b"));
        let claude = parse_line(&format!("4\tworking\t{}", r#"{"session_id":"abc-123","hook_event_name":"PreToolUse"}"#)).unwrap();
        assert_eq!(claude.detail.session.as_deref(), Some("abc-123"));
        let path_like = parse_line(&format!("4\tstop\t{}", r#"{"session_id":"../../etc/passwd"}"#)).unwrap();
        assert_eq!(path_like.detail.session, None);
    }

    #[test]
    fn parses_usage_percent() {
        let s = parse_line("3\tusage\t36.5").unwrap();
        assert_eq!((s.kind, s.message.as_deref()), (SignalKind::Usage, Some("36.5")));
        assert!(parse_line("3\tusage\tlots").is_none());
    }

    #[test]
    fn parses_context_window() {
        let s = parse_line("3\tcontext_window\t1000000").unwrap();
        assert_eq!((s.kind, s.message.as_deref()), (SignalKind::ContextWindow, Some("1000000")));
        assert!(parse_line("3\tcontext_window\t0").is_none());
        assert!(parse_line("3\tcontext_window\t-5").is_none());
        assert!(parse_line("3\tcontext_window\tbig").is_none());
    }

    #[test]
    fn parses_notify_text() {
        let s = parse_line("5\tnotify\tBuild finished: 0 errors").unwrap();
        assert_eq!(s.kind, SignalKind::Notify);
        assert_eq!(s.message.as_deref(), Some("Build finished: 0 errors"));
    }

    #[test]
    fn parses_bare_signal_and_rejects_garbage() {
        let s = parse_line("3\tworking\t").unwrap();
        assert_eq!(s.kind, SignalKind::Working);
        assert!(s.message.is_none());
        assert!(parse_line("x\tstop\t").is_none());
        assert!(parse_line("1\tunknown\t").is_none());
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn a_connection_speaks_only_for_the_pane_it_runs_in() {
        use std::io::Write;
        let (socket, mut rx) = start_at("pane");
        // This test process stands in for a pane's shell: what connects from it is pane 42.
        register_pane(std::process::id(), 42);
        let mut client = crate::ipc::connect(&socket.address).unwrap();
        // A line for another pane is dropped, the pane's own is heard.
        client.write_all(b"43\tstop\t{}\n42\tstop\t{}\n").unwrap();
        linger(client);
        let message = futures::executor::block_on(futures::StreamExt::next(&mut rx)).unwrap();
        assert!(matches!(message, SocketMessage::Signal(s) if s.pane_id == 42));

        // Once the pane is gone, nothing from this process is heard any more.
        unregister_pane(std::process::id());
        let mut stranger = crate::ipc::connect(&socket.address).unwrap();
        stranger.write_all(b"42\tstop\t{}\n").unwrap();
        linger(stranger);
        assert!(rx.try_recv().is_err(), "a process outside every pane was heard");
    }

    /// The real path of a hook: the pane's shell starts `sh`, which pipes into `nc` — a grandchild
    /// that Agentty has to trace back to the pane through the kernel's process table.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_hook_is_traced_back_to_its_pane() {
        let (socket, mut rx) = start_at("hook");
        let script = "sleep 0.3; printf '9\\tstop\\t{}\\n' | nc -U -w 1 \"$0\"";
        let mut shell = std::process::Command::new("sh").args(["-c", script]).arg(&socket.address).spawn().unwrap();
        register_pane(shell.id(), 9);
        let message = futures::executor::block_on(futures::StreamExt::next(&mut rx)).unwrap();
        assert!(matches!(message, SocketMessage::Signal(s) if s.pane_id == 9));
        let _ = shell.wait();
        unregister_pane(shell.id());

        // The same command from a shell that is not a pane is not heard.
        let mut outsider = std::process::Command::new("sh").args(["-c", script]).arg(&socket.address).spawn().unwrap();
        let _ = outsider.wait();
        std::thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err(), "a shell outside every pane was heard");
    }

    #[test]
    fn the_pane_is_found_through_the_process_tree() {
        // shell 900001 (pane 7) → claude 900002 → hook `sh` 900003 → `nc` 900004
        register_pane(900_001, 7);
        let parent_of = |pid: u32| match pid {
            900_004 => Some(900_003),
            900_003 => Some(900_002),
            900_002 => Some(900_001),
            900_001 => Some(1),
            // A plugin (900010) is a child of Agentty (900009), not of any pane.
            900_010 => Some(900_009),
            900_009 => Some(1),
            _ => None,
        };
        assert_eq!(pane_of(900_004, parent_of), Some(7));
        assert_eq!(pane_of(900_001, parent_of), Some(7));
        assert_eq!(pane_of(900_010, parent_of), None);
        // A process that has exited has no parent to follow.
        assert_eq!(pane_of(900_099, parent_of), None);
        unregister_pane(900_001);
        assert_eq!(pane_of(900_004, parent_of), None);
    }
}
