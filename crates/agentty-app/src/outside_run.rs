//! `agentty run …`: a script or another program, outside Agentty's own terminals, starts an agent
//! with a prompt in a folder. The one request besides `open` that a process which is not in a pane
//! may make, and nothing runs until the user has agreed: Agentty shows the whole prompt and asks,
//! each time, until the user picks "Always allow" there (Settings → AI settings takes it back or turns the
//! command off). A request that comes from a pane always asks, so an agent can't use the user's
//! standing yes to get around the question `agentty tasks` puts.

use crate::agents::AgentPick;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const HELP: &str = "agentty run — start an agent in Agentty from a script or another terminal

  agentty run --prompt <text> [--agent <agent>] [--title <title>] [--cwd <folder>] [--worktree]
  agentty run --prompt-file <file> …

  --agent      claude, codex or another agent CLI Agentty knows (default: the first one installed)
  --title      name of the workspace (default: the prompt's first line)
  --cwd        folder the agent works in (default: the current one)
  --worktree   work in a new git worktree, on a new branch from the project's default branch

Agentty has to be running. It shows the request and starts nothing until you agree; choose
\"Always allow\" there to let later requests start without asking (Settings → AI settings changes it back).

Prints the started agent as JSON (title, agent, branch, folder) and does not wait for it to finish;
exits 1 when the request was declined or nothing could be started.";

const MAX_TITLE: usize = 80;
const MAX_PROMPT: usize = 40_000;
/// Requests that may wait for the user at once: a script in a loop must not pile up questions.
pub const MAX_WAITING: usize = 6;
/// How long the user has to answer.
pub const ANSWER_WAIT: Duration = Duration::from_secs(15 * 60);

/// What to start, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub prompt: String,
    pub title: String,
    /// An agent id [`AgentPick::from_id`] knows; `None`: whichever runs here.
    pub agent: Option<String>,
    pub cwd: PathBuf,
    pub worktree: bool,
}

/// A [`RunSpec`] waiting for its answer.
#[derive(Debug, Clone)]
pub struct RunRequest {
    /// The pane it came from; `None` from outside Agentty.
    pub pane: Option<u64>,
    pub spec: RunSpec,
    pub asked: Instant,
    /// One JSON line, as `agent_signal::browser_reply` makes it.
    pub reply: std::sync::mpsc::Sender<String>,
}

/// Reads a request; both the command and the app check it with this.
pub fn parse(value: &serde_json::Value) -> Result<RunSpec, String> {
    let text = |key: &str| value[key].as_str().filter(|s| !s.trim().is_empty());
    let prompt = text("prompt").ok_or("--prompt or --prompt-file is needed (see agentty run --help)")?;
    if prompt.chars().count() > MAX_PROMPT {
        return Err(format!("the prompt must be at most {MAX_PROMPT} characters"));
    }
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
    let title = match text("title").map(clean).filter(|t| !t.is_empty()) {
        Some(title) if title.chars().count() > MAX_TITLE => return Err(format!("the title must be at most {MAX_TITLE} characters")),
        Some(title) => title,
        None => {
            let first = prompt.lines().map(clean).find(|line| !line.is_empty()).unwrap_or_default();
            first.chars().take(40).collect::<String>().trim().to_string()
        }
    };
    let agent = match text("agent").map(str::to_lowercase) {
        Some(name) => Some(AgentPick::from_id(&name).ok_or_else(|| format!("unknown agent \"{name}\""))?.id().to_string()),
        None => None,
    };
    let cwd = PathBuf::from(value["cwd"].as_str().unwrap_or_default());
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err(format!("{} is not a folder", cwd.display()));
    }
    Ok(RunSpec { prompt: prompt.to_string(), title, agent, cwd, worktree: value["worktree"].as_bool().unwrap_or(false) })
}

/// The request the command line describes, for a command run in `here`.
fn from_args(args: &[String], here: &std::path::Path) -> Result<serde_json::Value, String> {
    let (mut prompt, mut title, mut agent, mut cwd, mut worktree) = (None, None, None, here.to_path_buf(), false);
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = || rest.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--prompt" | "--prompt-file" if prompt.is_some() => return Err("use one --prompt or --prompt-file".into()),
            "--prompt" => prompt = Some(value()?),
            "--prompt-file" => {
                let path = value()?;
                prompt = Some(std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?);
            }
            "--title" => title = Some(value()?),
            "--agent" => agent = Some(value()?),
            // `join` keeps an absolute path as it is.
            "--cwd" => cwd = here.join(value()?),
            "--worktree" => worktree = true,
            other => return Err(format!("unknown option {other} (see agentty run --help)")),
        }
    }
    let request = serde_json::json!({ "prompt": prompt, "title": title, "agent": agent, "cwd": cwd, "worktree": worktree });
    parse(&request)?;
    Ok(request)
}

/// Sends the request to the running Agentty and waits for the user's answer.
fn ask(request: &serde_json::Value) -> Result<String, String> {
    // In a pane its own socket (and, on Windows, its own token) says which pane asks.
    let stream = match std::env::var("AGENTTY_SOCKET") {
        Ok(socket) => crate::ipc::connect(&socket).ok(),
        Err(_) => crate::instance::connect(),
    };
    let mut stream = stream.ok_or("Agentty is not running (open it first)")?;
    let line = (|| -> std::io::Result<String> {
        writeln!(stream, "run\t{request}")?;
        stream.set_read_timeout(Some(ANSWER_WAIT + Duration::from_secs(60)))?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        Ok(line)
    })()
    .map_err(|e| e.to_string())?;
    let reply: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    match reply["ok"].as_bool() {
        Some(true) => Ok(reply["result"].to_string()),
        _ => Err(reply["error"].as_str().unwrap_or("no response from Agentty").to_string()),
    }
}

pub fn run(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "help" | "-h" | "--help") {
        println!("{HELP}");
        return 0;
    }
    let here = std::env::current_dir().unwrap_or_default();
    match from_args(args, &here).and_then(|request| ask(&request)) {
        Ok(result) => {
            println!("{result}");
            0
        }
        Err(err) => {
            eprintln!("agentty run: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<RunSpec, String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        parse(&from_args(&args, &std::env::temp_dir())?)
    }

    #[test]
    fn a_prompt_is_enough() {
        let spec = read(&["--prompt", "\nReview this branch\nthoroughly"]).unwrap();
        assert_eq!(spec.title, "Review this branch");
        assert_eq!((spec.agent, spec.worktree), (None, false));
        assert_eq!(spec.cwd, std::env::temp_dir());
    }

    #[test]
    fn options_are_read() {
        let spec = read(&["--prompt", "--help me", "--agent", "Codex", "--title", "My\tjob", "--worktree"]).unwrap();
        assert_eq!(spec.prompt, "--help me");
        assert_eq!(spec.agent.as_deref(), Some("codex"));
        assert_eq!(spec.title, "Myjob");
        assert!(spec.worktree);
    }

    #[test]
    fn what_can_not_start_is_refused() {
        assert!(read(&["--agent", "codex"]).is_err(), "no prompt");
        assert!(read(&["--prompt", "  "]).is_err());
        assert!(read(&["--prompt", "a", "--prompt", "b"]).is_err());
        assert!(read(&["--prompt", "a", "--agent", "sh"]).is_err());
        assert!(read(&["--prompt", "a", "--cwd", "no_such_folder_example"]).is_err());
        assert!(read(&["--prompt", "a", "--always-allow"]).is_err());
        assert!(read(&["--prompt", &"a".repeat(MAX_PROMPT + 1)]).is_err());
        assert!(parse(&serde_json::json!({ "prompt": "a", "cwd": "." })).is_err(), "a relative folder");
    }
}
