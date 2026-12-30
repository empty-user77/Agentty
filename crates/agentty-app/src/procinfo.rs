//! Process queries used to follow where the user actually is (e.g. after `cd`).

use std::path::PathBuf;

/// Current working directory of a process.
#[cfg(target_os = "macos")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::mem::{size_of, MaybeUninit};

    let mut info = MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: the buffer is exactly the size proc_pidinfo expects for PROC_PIDVNODEPATHINFO.
    let written = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDVNODEPATHINFO, 0, info.as_mut_ptr().cast(), size) };
    if written != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled the whole struct; vip_path is a NUL-terminated C string.
    let info = unsafe { info.assume_init() };
    let raw = &info.pvi_cdir.vip_path;
    // libc models the MAXPATHLEN buffer as [[c_char; 32]; 32]; read it as one flat byte slice.
    // SAFETY: the slice covers exactly the bytes of `raw`, which outlives it.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(raw.as_ptr().cast(), std::mem::size_of_val(raw)) };
    let path = CStr::from_bytes_until_nul(bytes).ok()?.to_str().ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(target_os = "linux")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Windows: the folder in the process's parameters block. PowerShell keeps its location apart
/// from that folder; the prompt Agentty installs (`shell_integration`) brings the two together.
#[cfg(windows)]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    windows::cwd_of(pid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn cwd_of(_pid: u32) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn reads_own_cwd() {
        let expected = std::env::current_dir().unwrap().canonicalize().unwrap();
        let actual = super::cwd_of(std::process::id()).unwrap().canonicalize().unwrap();
        assert_eq!(actual, expected);
    }
}

/// A terminal's controller descriptor (`-1` placeholder on Windows).
#[cfg(unix)]
pub type TtyFd = std::os::fd::RawFd;
#[cfg(not(unix))]
pub type TtyFd = i32;

/// Process group currently in the foreground of a terminal (what the user is running).
#[cfg(unix)]
pub fn foreground_pid(tty_fd: TtyFd) -> Option<u32> {
    // SAFETY: tcgetpgrp only reads the terminal state of a valid descriptor; errors return -1.
    let pgid = unsafe { libc::tcgetpgrp(tty_fd) };
    (pgid > 0).then_some(pgid as u32)
}

/// The parent of a process, while it is alive.
#[cfg(target_os = "macos")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is exactly the size proc_pidinfo expects for PROC_PIDTBSDINFO.
    let written = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if written != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled the whole struct.
    Some(unsafe { info.assume_init() }.pbi_ppid)
}

/// Linux: the 4th field of `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    stat_parent(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// Windows panes are identified by their token, not their process tree.
#[cfg(windows)]
#[allow(dead_code)]
pub fn parent_pid(pid: u32) -> Option<u32> {
    windows::processes().get(&pid).copied()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
#[allow(dead_code)]
pub fn parent_pid(_pid: u32) -> Option<u32> {
    None
}

/// What a process has used so far (Windows; elsewhere `ps` says).
#[cfg(windows)]
pub struct ProcessUsage {
    /// Kernel and user time together, in 100-nanosecond units.
    pub cpu_100ns: u64,
    pub memory_bytes: u64,
    pub running_seconds: u64,
    pub read_bytes: u64,
    pub written_bytes: u64,
}

/// Every process: its pid, its parent and its program's file name.
#[cfg(windows)]
pub fn process_list() -> Vec<(u32, u32, String)> {
    windows::process_list()
}

#[cfg(windows)]
pub fn process_usage(pid: u32) -> Option<ProcessUsage> {
    windows::process_usage(pid)
}

/// ConPTY has no foreground process group; callers fall back to the shell's pid.
#[cfg(not(unix))]
pub fn foreground_pid(_tty_fd: TtyFd) -> Option<u32> {
    None
}

/// Absolute path of a process's executable.
#[cfg(target_os = "macos")]
pub fn executable_path(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is PROC_PIDPATHINFO_MAXSIZE bytes as proc_pidpath requires.
    let len = unsafe { libc::proc_pidpath(pid as libc::c_int, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (len > 0).then(|| PathBuf::from(String::from_utf8_lossy(&buffer[..len as usize]).to_string()))
}

#[cfg(target_os = "linux")]
pub fn executable_path(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(windows)]
pub fn executable_path(pid: u32) -> Option<PathBuf> {
    windows::executable_path(pid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn executable_path(_pid: u32) -> Option<PathBuf> {
    None
}

/// A program's name without the folder and without Windows' `.exe` (`claude`, `node`).
fn program_name(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lower = file.to_ascii_lowercase();
    // A program that updated itself while it ran keeps running from its renamed old file on
    // Windows: Claude Code's `claude.exe.old.<time>.<pid>`.
    let stem = lower.split_once(".exe.old.").map(|(stem, _)| stem).or_else(|| lower.strip_suffix(".exe"));
    match stem {
        Some(stem) => stem.to_string(),
        None => file.to_string(),
    }
}

/// Which agent CLI (by `crate::brand` id) a process is running: its executable, or for script
/// runtimes (node, bun, python) the script path in its arguments.
pub fn tool_for_process(path: &std::path::Path, args: &[String]) -> Option<&'static str> {
    // Windows paths are compared with forward slashes, and programs without their `.exe`.
    let text = path.to_string_lossy().replace('\\', "/");
    let name = program_name(&text);
    if name.is_empty() {
        return None;
    }
    if name == "claude" || text.contains("/claude/versions/") {
        return Some("claude");
    }
    if name == "codex" || (text.contains("/codex/") && name.starts_with("codex")) {
        return Some("codex");
    }
    if let Some(agent) = crate::agents::OTHER_AGENTS.iter().find(|a| a.binary == name) {
        return Some(agent.id);
    }
    // CLIs whose process is not called like their command. Cursor's `agent` / `cursor-agent` start
    // `~/.local/share/cursor-agent/versions/<version>/…` (its own node, or a single executable);
    // xAI's `grok` / `agent` are links to `~/.grok/downloads/grok-<os>-<arch>`.
    if text.contains("/cursor-agent/versions/")
        || args.iter().skip(1).take(3).any(|a| a.replace('\\', "/").contains("/cursor-agent/versions/"))
    {
        return Some("cursor");
    }
    if name.starts_with("grok-") && text.contains("/.grok/") {
        return Some("grok");
    }
    if matches!(name.as_str(), "node" | "bun" | "deno" | "python" | "python3") {
        // `node /…/bin/gemini …`, `node /…/@openai/codex/bin/codex.js`
        for arg in args.iter().skip(1).take(3) {
            let arg = &arg.replace('\\', "/");
            let file = arg.rsplit('/').next().unwrap_or(arg);
            let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string();
            if arg.contains("@openai/codex") || stem == "codex" {
                return Some("codex");
            }
            if arg.contains("@anthropic-ai/claude-code") {
                return Some("claude");
            }
            if let Some(agent) =
                crate::agents::OTHER_AGENTS.iter().find(|a| a.binary == stem || (!a.package.is_empty() && arg.contains(a.package)))
            {
                return Some(agent.id);
            }
        }
    }
    None
}

/// Process ids in a process group.
#[cfg(target_os = "macos")]
pub fn group_pids(pgid: u32) -> Vec<u32> {
    let mut pids = vec![0 as libc::pid_t; 256];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    // SAFETY: the buffer holds `bytes` bytes of pid_t; the call returns the count written.
    let count = unsafe { libc::proc_listpgrppids(pgid as libc::pid_t, pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter().filter(|p| *p > 0).map(|p| p as u32).collect()
}

/// Linux: every process whose `/proc/<pid>/stat` names `pgid` as its group.
#[cfg(target_os = "linux")]
pub fn group_pids(pgid: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return vec![pgid] };
    let mut pids: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|stat| stat_group(&stat)) == Some(pgid))
        .take(256)
        .collect();
    if pids.is_empty() {
        pids.push(pgid);
    }
    pids
}

/// Parent pid (4th field) of a `/proc/<pid>/stat` line; see [`stat_group`] for the parsing.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn stat_parent(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Process group (5th field) of a `/proc/<pid>/stat` line; the command name may contain spaces
/// and parentheses, so fields are counted after its closing parenthesis.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn stat_group(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(2)?.parse().ok()
}

/// Windows has no process groups: every process below the pane's shell, nearest first.
#[cfg(windows)]
pub fn group_pids(root: u32) -> Vec<u32> {
    let mut pids = vec![root];
    pids.extend(nearest_first(root, &windows::processes()));
    pids
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn group_pids(pgid: u32) -> Vec<u32> {
    vec![pgid]
}

/// Every pid below `root`, children before grandchildren: the program the user started comes
/// before whatever it runs itself (an agent's MCP servers, a build it started).
#[cfg_attr(not(windows), allow(dead_code))]
fn nearest_first(root: u32, parents: &std::collections::HashMap<u32, u32>) -> Vec<u32> {
    let mut found = Vec::new();
    let mut level = vec![root];
    while !level.is_empty() && found.len() < 256 {
        let mut next: Vec<u32> = parents
            .iter()
            .filter(|(pid, parent)| level.contains(parent) && **pid != **parent && !found.contains(*pid) && **pid != root)
            .map(|(pid, _)| *pid)
            .collect();
        next.sort_unstable();
        found.extend(&next);
        level = next;
    }
    found
}

/// Command-line arguments of a process (`KERN_PROCARGS2`).
#[cfg(target_os = "macos")]
pub fn process_args(pid: u32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    // SAFETY: querying the size first with a null buffer is the documented sysctl pattern.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: `buffer` is `size` bytes long, as reported by the previous call.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return Vec::new();
    }
    parse_procargs(&buffer[..size.min(buffer.len())])
}

#[cfg(target_os = "linux")]
pub fn process_args(pid: u32) -> Vec<String> {
    let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return Vec::new() };
    raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).to_string()).collect()
}

#[cfg(windows)]
pub fn process_args(pid: u32) -> Vec<String> {
    windows::command_line(pid).map(|line| split_command_line(&line)).unwrap_or_default()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn process_args(_pid: u32) -> Vec<String> {
    Vec::new()
}

/// A Windows command line split into arguments the way the C runtime does: spaces separate,
/// double quotes group, and backslashes escape only the quotes they come before.
#[cfg_attr(not(windows), allow(dead_code))]
fn split_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut slashes = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    slashes += 1;
                }
                if chars.peek() == Some(&'"') {
                    current.extend(std::iter::repeat_n('\\', slashes / 2));
                    if slashes % 2 == 1 {
                        current.push('"');
                        chars.next();
                    }
                } else {
                    current.extend(std::iter::repeat_n('\\', slashes));
                }
                started = true;
            }
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ' ' | '\t' if !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            _ => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// Environment of a process of this user, as `KEY=value` strings (empty when it cannot be read).
#[cfg(target_os = "macos")]
pub fn process_env(pid: u32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    // SAFETY: as in `process_args`.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: `buffer` is `size` bytes long, as reported by the previous call.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return Vec::new();
    }
    parse_procargs_env(&buffer[..size.min(buffer.len())])
}

#[cfg(target_os = "linux")]
pub fn process_env(pid: u32) -> Vec<String> {
    let Ok(raw) = std::fs::read(format!("/proc/{pid}/environ")) else { return Vec::new() };
    raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).to_string()).collect()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[allow(dead_code)]
pub fn process_env(_pid: u32) -> Vec<String> {
    Vec::new()
}

/// The environment in a `KERN_PROCARGS2` buffer: the strings after the `argc` arguments.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_procargs_env(buffer: &[u8]) -> Vec<String> {
    if buffer.len() < 4 {
        return Vec::new();
    }
    let argc = i32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]).max(0) as usize;
    let mut rest = &buffer[4..];
    let path_end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    rest = &rest[path_end..];
    let start = rest.iter().position(|b| *b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    rest.split(|b| *b == 0)
        .skip(argc)
        .take_while(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).to_string())
        .filter(|entry| entry.contains('='))
        .collect()
}

/// `argc` (i32), the executable path, NUL padding, then `argc` NUL-terminated arguments.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_procargs(buffer: &[u8]) -> Vec<String> {
    if buffer.len() < 4 {
        return Vec::new();
    }
    let argc = i32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]).max(0) as usize;
    let mut rest = &buffer[4..];
    // Skip the executable path and its padding.
    let path_end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    rest = &rest[path_end..];
    let start = rest.iter().position(|b| *b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    rest.split(|b| *b == 0).take(argc).map(|a| String::from_utf8_lossy(a).to_string()).collect()
}

/// The agent CLI running in the foreground of a terminal, if any, and the process that runs it.
pub fn foreground_tool(tty_fd: TtyFd, fallback_pid: u32) -> Option<(&'static str, u32)> {
    let pgid = foreground_pid(tty_fd).unwrap_or(fallback_pid);
    let mut pids = group_pids(pgid);
    if !pids.contains(&pgid) {
        pids.insert(0, pgid);
    }
    pids.into_iter().take(32).find_map(|pid| {
        let path = executable_path(pid)?;
        let name = program_name(&path.to_string_lossy());
        let args = if matches!(name.as_str(), "node" | "bun" | "deno" | "python" | "python3") { process_args(pid) } else { Vec::new() };
        tool_for_process(&path, &args).map(|tool| (tool, pid))
    })
}

/// Current git branch (or short commit when detached) for a directory, without spawning git.
pub fn git_branch(dir: &std::path::Path) -> Option<String> {
    let mut current = Some(dir);
    while let Some(path) = current {
        let dot_git = path.join(".git");
        let git_dir = if dot_git.is_dir() {
            Some(dot_git)
        } else if dot_git.is_file() {
            // Worktrees and submodules: `gitdir: <path>`.
            std::fs::read_to_string(&dot_git).ok().and_then(|s| s.strip_prefix("gitdir:").map(|p| path.join(p.trim())))
        } else {
            None
        };
        if let Some(git_dir) = git_dir {
            let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
            let head = head.trim();
            return Some(match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(7).collect(),
            });
        }
        current = path.parent();
    }
    None
}

#[cfg(test)]
mod agent_tests {
    use super::*;
    use std::path::Path;

    /// A local server that reads a request and answers `reply` (or nothing, and holds on).
    fn local_server(reply: Option<&'static [u8]>) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 512];
            let _ = stream.read(&mut buffer);
            match reply {
                Some(reply) => {
                    let _ = stream.write_all(reply);
                }
                None => std::thread::sleep(std::time::Duration::from_millis(2000)),
            }
        });
        (port, handle)
    }

    #[test]
    fn sign_in_commands_are_recognized() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        for line in [
            "python3 /sdk/lib/gcloud.py auth login",
            "python3 /sdk/lib/gcloud.py auth application-default login",
            "python -m azure.cli login",
            "aws sso login",
            "node /x/bin/firebase login:ci",
            "node /x/bin/wrangler LOGIN",
        ] {
            assert!(is_login_command(&args(line)), "{line}");
        }
        for line in ["node server.js", "npx vite --port 5173", "python manage.py runserver", "login --port 3000", "next dev --auth-url x"] {
            assert!(!is_login_command(&args(line)), "{line}");
        }
    }

    #[test]
    fn a_new_port_is_asked_only_after_a_wait_and_a_sign_in_never() {
        use std::time::Duration;
        let mut answers = HttpAnswers::default();
        let start = std::time::Instant::now();
        let (server, login) = ((10, 3000), (20, 8085));
        let is_login = |pid: u32| pid == 20;
        // First seen: nobody is asked.
        assert!(ports_to_ask(&mut answers, &[server, login], start, is_login).is_empty());
        // Still too early.
        let early = start + HTTP_FIRST_ASK - Duration::from_millis(1);
        assert!(ports_to_ask(&mut answers, &[server, login], early, is_login).is_empty());
        // After the wait the server is asked once; the sign-in's callback port never.
        let later = start + HTTP_FIRST_ASK;
        assert_eq!(ports_to_ask(&mut answers, &[server, login], later, is_login), vec![(server, 0)]);
        assert!(matches!(answers.get(&login), Some((HttpAnswer::Other, _))));
    }

    #[test]
    fn only_ports_answering_http_count_as_servers() {
        for (reply, expected) in [
            (Some(&b"HTTP/1.1 404 Not Found\r\n\r\n"[..]), Some(true)),
            (Some(&[0x15, 0x03, 0x01, 0x00, 0x02][..]), Some(true)), // a TLS alert: an https server
            (Some(&b"\x00\x00\x00\x08SFATAL"[..]), Some(false)),     // a database's own protocol
            (Some(&b""[..]), Some(false)),                           // closes without a word
            (None, None),                                            // still building
        ] {
            let (port, server) = local_server(reply);
            assert_eq!(speaks_http(port), expected, "{reply:?}");
            server.join().unwrap();
        }
    }

    #[test]
    fn recognizes_agent_binaries() {
        assert_eq!(tool_for_process(Path::new("/Users/me/.local/share/claude/versions/2.1.273"), &[]), Some("claude"));
        assert_eq!(tool_for_process(Path::new("/opt/homebrew/bin/codex"), &[]), Some("codex"));
        assert_eq!(tool_for_process(Path::new("/bin/zsh"), &[]), None);
        let node = Path::new("/opt/homebrew/bin/node");
        assert_eq!(tool_for_process(node, &["node".into(), "/x/lib/node_modules/@openai/codex/bin/codex.js".into()]), Some("codex"));
        assert_eq!(tool_for_process(node, &["node".into(), "/x/bin/gemini".into()]), Some("gemini"));
        assert_eq!(tool_for_process(Path::new("/Users/me/.local/bin/agy"), &[]), Some("agy"));
        assert_eq!(tool_for_process(node, &["node".into(), "server.js".into()]), None);
    }

    #[test]
    fn parses_process_arguments() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/usr/bin/node\0\0\0node\0/x/codex.js\0PATH=/bin\0");
        assert_eq!(parse_procargs(&raw), vec!["node".to_string(), "/x/codex.js".to_string()]);
        // Our own process has at least its program name.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert!(!process_args(std::process::id()).is_empty());
    }

    #[test]
    fn reads_proc_stat_groups() {
        assert_eq!(stat_group("123 (my (odd) prog) S 1 456 456 0 -1"), Some(456));
        assert_eq!(stat_parent("123 (my (odd) prog) S 77 456 456 0 -1"), Some(77));
        assert_eq!(stat_group("garbage"), None);
    }

    #[test]
    fn finds_git_branch() {
        let dir = std::env::temp_dir().join(format!("agentty-git-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(git_branch(&dir.join("sub/deeper")).as_deref(), Some("feature/x"));
        std::fs::remove_dir_all(dir).ok();
    }
}

/// A process under a pane's shell that listens on a TCP port: a dev server, most of the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Listener {
    pub pid: u32,
    pub port: u16,
}

fn run_quiet(program: &str, args: &[&str]) -> String {
    std::process::Command::new(program)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

/// Every pid and its parent, from one `ps` call (empty on Windows).
pub fn process_parents() -> std::collections::HashMap<u32, u32> {
    if cfg!(windows) {
        return Default::default();
    }
    parse_ps(&run_quiet("/bin/ps", &["-A", "-o", "pid=,ppid="]))
}

/// Every process listening on a TCP port (empty on Windows: no `lsof`).
fn tcp_listeners() -> Vec<(u32, Vec<u16>)> {
    if cfg!(windows) {
        return Vec::new();
    }
    let lsof = if cfg!(target_os = "macos") { "/usr/sbin/lsof" } else { "lsof" };
    parse_lsof(&run_quiet(lsof, &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]))
}

/// Listeners in each of `roots`' process trees (like cmux's sidebar ports), keyed by root.
pub fn listeners(roots: &[u32]) -> std::collections::HashMap<u32, Vec<Listener>> {
    let mut result: std::collections::HashMap<u32, Vec<Listener>> = Default::default();
    if roots.is_empty() || cfg!(windows) {
        return result; // no ps / lsof; ports are not shown on Windows
    }
    let parents = process_parents();
    let mut found: Vec<(u32, u32, Vec<u16>)> = Vec::new();
    for (pid, ports) in tcp_listeners() {
        // Walk up to a pane's shell.
        let mut current = pid;
        for _ in 0..64 {
            if roots.contains(&current) {
                if !is_agent_cli(pid) {
                    found.push((current, pid, ports));
                }
                break;
            }
            match parents.get(&current) {
                Some(&parent) if parent > 1 && parent != current => current = parent,
                _ => break,
            }
        }
    }
    let web = web_ports(found.iter().map(|(_, pid, ports)| (*pid, ports.as_slice())));
    for (root, pid, ports) in found {
        let entry = result.entry(root).or_default();
        for port in ports.into_iter().filter(|port| web.contains(&(pid, *port))) {
            if !entry.iter().any(|l| l.port == port) {
                entry.push(Listener { pid, port });
            }
        }
    }
    result.retain(|_, found| !found.is_empty());
    result.values_mut().for_each(|found| found.sort_unstable_by_key(|l| l.port));
    result
}

/// Every pid below `root` in `parents` (the root itself is not included).
pub fn descendants(root: u32, parents: &std::collections::HashMap<u32, u32>) -> Vec<u32> {
    let mut found = Vec::new();
    for &pid in parents.keys() {
        let mut current = pid;
        for _ in 0..64 {
            match parents.get(&current) {
                Some(&parent) if parent == root => {
                    found.push(pid);
                    break;
                }
                Some(&parent) if parent > 1 && parent != current => current = parent,
                _ => break,
            }
        }
    }
    found.sort_unstable();
    found
}

/// Asks the local servers among `candidates` — processes of a pane that is closing — to stop.
///
/// Only a process that is listening on a TCP port *right now* gets the `SIGTERM`, so a pid that was
/// recycled in the meantime, or a child that never served anything, is left alone. Returns what was
/// signalled; `kill_remaining` a few seconds later ends whatever ignored it.
pub fn terminate_listeners(candidates: &[u32]) -> Vec<Listener> {
    let stopped = serving(candidates);
    for listener in &stopped {
        signal(listener.pid, false);
    }
    stopped
}

/// `SIGKILL` for the servers of `terminate_listeners` that are still listening.
pub fn kill_remaining(stopped: &[Listener]) {
    let pids: Vec<u32> = stopped.iter().map(|l| l.pid).collect();
    for listener in serving(&pids) {
        // Still the same server (same port), not a process that took over the pid.
        if stopped.contains(&listener) {
            signal(listener.pid, true);
        }
    }
}

/// An agent CLI listens for its own use (Claude Code's local port, …): that is no server of the
/// user's. What it starts itself (`npm run dev` from a tool call) is a child process and still counts.
fn is_agent_cli(pid: u32) -> bool {
    executable_path(pid).is_some_and(|path| tool_for_process(&path, &process_args(pid)).is_some())
}

/// What a port said when it was asked for a page.
#[derive(Clone, Copy)]
enum HttpAnswer {
    /// Seen, not asked yet (see `HTTP_FIRST_ASK`).
    Unasked {
        since: std::time::Instant,
    },
    Web,
    Other,
    /// Nothing yet (a dev server still building): asked again `HTTP_RETRY` later, `HTTP_TRIES`
    /// times in all — a port that keeps quiet (`nc -l`, a protocol where the client speaks first
    /// and waits) is no web server, and must not get a request every few seconds.
    Silent {
        at: std::time::Instant,
        tries: u8,
    },
}

const HTTP_RETRY: std::time::Duration = std::time::Duration::from_secs(5);
/// How long a new listener is left alone before it is asked anything.
const HTTP_FIRST_ASK: std::time::Duration = std::time::Duration::from_secs(5);
const HTTP_TRIES: u8 = 3;
/// An answer not needed for this long is dropped (its server is gone, or the pid was reused).
const HTTP_FORGET: std::time::Duration = std::time::Duration::from_secs(120);

/// Answers by (pid, port), so each port is asked once while its process lives, with when each was
/// last needed. Shared by the pane ports and the run panel.
type HttpAnswers = std::collections::HashMap<(u32, u16), (HttpAnswer, std::time::Instant)>;
static HTTP_ANSWERS: std::sync::Mutex<Option<HttpAnswers>> = std::sync::Mutex::new(None);

/// Which of `found`'s ports serve HTTP (a page, an API, `https`): the ports shown are servers to
/// open, not every socket a program keeps (a database, a debugger, a language server).
fn web_ports<'a>(found: impl Iterator<Item = (u32, &'a [u16])>) -> std::collections::HashSet<(u32, u16)> {
    use std::time::Instant;
    let pairs: Vec<(u32, u16)> = found.flat_map(|(pid, ports)| ports.iter().map(move |port| (pid, *port))).collect();
    let ask: Vec<((u32, u16), u8)> = {
        let mut answers = HTTP_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
        let answers = answers.get_or_insert_with(Default::default);
        let mut logins: std::collections::HashMap<u32, bool> = Default::default();
        let is_login = |pid: u32| *logins.entry(pid).or_insert_with(|| is_login_command(&process_args(pid)));
        ports_to_ask(answers, &pairs, Instant::now(), is_login)
    };
    let asked: Vec<((u32, u16), u8, Option<bool>)> = std::thread::scope(|scope| {
        let handles: Vec<_> =
            ask.iter().map(|&((pid, port), tries)| scope.spawn(move || ((pid, port), tries, speaks_http(port)))).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut answers = HTTP_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
    let answers = answers.get_or_insert_with(Default::default);
    let now = Instant::now();
    for (key, tries, answer) in asked {
        let answer = match answer {
            Some(true) => HttpAnswer::Web,
            Some(false) => HttpAnswer::Other,
            None if tries + 1 >= HTTP_TRIES => HttpAnswer::Other,
            None => HttpAnswer::Silent { at: now, tries: tries + 1 },
        };
        answers.insert(key, (answer, now));
    }
    pairs.into_iter().filter(|key| matches!(answers.get(key), Some((HttpAnswer::Web, _)))).collect()
}

/// Which of `pairs` to ask now, with the tries each had: a port seen for the first time waits
/// `HTTP_FIRST_ASK` (a one-shot sign-in callback takes the first request it gets as the browser's
/// redirect — `gcloud auth login` failed with "Missing code parameter"), a sign-in command's ports
/// are never asked, and a silent one is asked again after `HTTP_RETRY`.
fn ports_to_ask(
    answers: &mut HttpAnswers,
    pairs: &[(u32, u16)],
    now: std::time::Instant,
    mut is_login: impl FnMut(u32) -> bool,
) -> Vec<((u32, u16), u8)> {
    answers.retain(|_, (_, seen)| now.duration_since(*seen) < HTTP_FORGET);
    pairs
        .iter()
        .filter_map(|&key| match answers.get_mut(&key) {
            None => {
                let answer = if is_login(key.0) { HttpAnswer::Other } else { HttpAnswer::Unasked { since: now } };
                answers.insert(key, (answer, now));
                None
            }
            Some((answer, seen)) => {
                *seen = now;
                match *answer {
                    HttpAnswer::Unasked { since } if now.duration_since(since) >= HTTP_FIRST_ASK => Some((key, 0)),
                    HttpAnswer::Silent { at, tries } if now.duration_since(at) >= HTTP_RETRY => Some((key, tries)),
                    _ => None,
                }
            }
        })
        .collect()
}

/// A command that signs in (`gcloud auth login`, `az login`, `aws sso login`, `firebase login:ci`):
/// the port it opens is the browser's way back to it, not a server of the user's.
fn is_login_command(args: &[String]) -> bool {
    args.iter().skip(1).any(|arg| {
        let arg = arg.to_ascii_lowercase();
        arg == "login" || arg == "auth" || arg.starts_with("login:")
    })
}

/// Whether the local `port` answers a plain HTTP request like a web server (or with a TLS alert:
/// an `https` dev server). `None`: it accepted nothing or said nothing in time.
fn speaks_http(port: u16) -> Option<bool> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
    use std::time::Duration;
    let addresses = [SocketAddr::from((Ipv4Addr::LOCALHOST, port)), SocketAddr::from((Ipv6Addr::LOCALHOST, port))];
    let mut stream = addresses.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_millis(300)).ok())?;
    stream.set_read_timeout(Some(Duration::from_millis(1500))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(500))).ok()?;
    stream.write_all(format!("HEAD / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut head = [0u8; 5];
    let mut read = 0;
    while read < head.len() {
        match stream.read(&mut head[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) && read == 0 => return None,
            Err(_) => break,
        }
    }
    Some(answers_like_http(&head[..read]))
}

fn answers_like_http(head: &[u8]) -> bool {
    head.starts_with(b"HTTP/") || (head.len() >= 2 && head[0] == 0x15 && head[1] == 0x03)
}

/// Which of `candidates` listen on a TCP port now (never this app, never pid 1).
fn serving(candidates: &[u32]) -> Vec<Listener> {
    let own = std::process::id();
    tcp_listeners()
        .into_iter()
        .filter(|(pid, _)| *pid > 1 && *pid != own && candidates.contains(pid))
        .filter_map(|(pid, ports)| Some(Listener { pid, port: *ports.first()? }))
        .collect()
}

/// A process listening on TCP ports: what it is, and the folder it runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServingProcess {
    pub pid: u32,
    pub ports: Vec<u16>,
    /// The program and its arguments, shortened for a row (a JVM's class path left out).
    pub command: String,
    /// Its process group (a run of the log is one group).
    pub group: Option<u32>,
}

/// The process group of `pid`.
fn group_of(pid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        let group = unsafe { libc::getpgid(pid as libc::pid_t) };
        (group > 0).then_some(group as u32)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        None
    }
}

/// Every process serving a TCP port (never this app) that works in `root`, or that runs under one
/// of `shells` (the shells of panes in that project). Empty on Windows.
pub fn serving_in(root: &std::path::Path, shells: &[u32]) -> Vec<ServingProcess> {
    if cfg!(windows) {
        return Vec::new();
    }
    let own = std::process::id();
    let parents = process_parents();
    let under_shell = |pid: u32| {
        let mut current = pid;
        for _ in 0..64 {
            if shells.contains(&current) {
                return true;
            }
            match parents.get(&current) {
                Some(&parent) if parent > 1 && parent != current => current = parent,
                _ => return false,
            }
        }
        false
    };
    let candidates: Vec<(u32, Vec<u16>)> = tcp_listeners()
        .into_iter()
        .filter(|(pid, _)| *pid > 1 && *pid != own)
        .filter(|(pid, _)| under_shell(*pid) || cwd_of(*pid).is_some_and(|dir| dir.starts_with(root)))
        .filter(|(pid, _)| !is_agent_cli(*pid))
        .collect();
    let web = web_ports(candidates.iter().map(|(pid, ports)| (*pid, ports.as_slice())));
    let mut found: Vec<ServingProcess> = candidates
        .into_iter()
        .map(|(pid, ports)| (pid, ports.into_iter().filter(|port| web.contains(&(pid, *port))).collect::<Vec<_>>()))
        .filter(|(_, ports)| !ports.is_empty())
        .map(|(pid, mut ports)| {
            ports.sort_unstable();
            ports.dedup();
            ServingProcess { pid, ports, command: short_command(&process_args(pid)), group: group_of(pid) }
        })
        .collect();
    found.sort_by_key(|p| p.ports.first().copied().unwrap_or(u16::MAX));
    found
}

/// Whatever process listens on any of `ports`, wherever it runs (never this app). Empty on Windows.
pub fn serving_on(ports: &[u16]) -> Vec<ServingProcess> {
    if cfg!(windows) || ports.is_empty() {
        return Vec::new();
    }
    let own = std::process::id();
    tcp_listeners()
        .into_iter()
        .filter(|(pid, listening)| *pid > 1 && *pid != own && listening.iter().any(|p| ports.contains(p)))
        .map(|(pid, mut listening)| {
            listening.sort_unstable();
            listening.dedup();
            ServingProcess { pid, ports: listening, command: short_command(&process_args(pid)), group: group_of(pid) }
        })
        .collect()
}

/// `node …/bin/vite --port 5173` → `node vite --port 5173`; a JVM shows its main class or jar.
pub fn short_command(args: &[String]) -> String {
    let name = |arg: &str| std::path::Path::new(arg).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let Some(program) = args.first() else { return String::new() };
    let program = name(program);
    let mut words = vec![program.clone()];
    if program == "java" {
        let mut rest = args.iter().skip(1);
        while let Some(arg) = rest.next() {
            if arg == "-jar" {
                words.extend(rest.next().map(|jar| name(jar)));
                break;
            }
            if matches!(arg.as_str(), "-cp" | "-classpath" | "--class-path" | "-p" | "--module-path") {
                rest.next();
                continue;
            }
            if !arg.starts_with('-') {
                words.push(arg.rsplit('.').next().unwrap_or(arg).to_string());
                break;
            }
        }
    } else {
        for arg in args.iter().skip(1).take(6) {
            words.push(if arg.contains('/') && !arg.starts_with('-') { name(arg) } else { arg.clone() });
        }
    }
    let line = words.join(" ");
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line
    }
}

/// `SIGTERM` (or `SIGKILL` when `force`) to each of `pids`, never this app or pid 1.
pub fn signal_all(pids: &[u32], force: bool) {
    let own = std::process::id();
    for &pid in pids.iter().filter(|&&pid| pid > 1 && pid != own) {
        signal(pid, force);
    }
}

/// Stops a server the user picked: `SIGTERM`, then `SIGKILL` if it still serves `port` a few
/// seconds later (the same server, not a process that took over its pid). Blocks; call it off
/// the UI thread. Whether it is gone.
pub fn stop_serving(pid: u32, port: u16) -> bool {
    let still_serving = || tcp_listeners().iter().any(|(p, ports)| *p == pid && ports.contains(&port));
    if !still_serving() {
        return true;
    }
    signal_all(&[pid], false);
    // Waiting asks the kernel (cheap) whether the process is there, not `lsof` every time.
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if !alive(pid) {
            return true;
        }
    }
    // Still the same server (its pid could belong to another process by now): only then forced.
    if still_serving() {
        signal_all(&[pid], true);
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    !still_serving()
}

/// Whether a process `pid` exists (it may be someone else's, which still counts).
fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let found = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

#[cfg(unix)]
fn signal(pid: u32, force: bool) {
    unsafe {
        libc::kill(pid as libc::pid_t, if force { libc::SIGKILL } else { libc::SIGTERM });
    }
}

#[cfg(not(unix))]
fn signal(_pid: u32, _force: bool) {}

pub fn parse_ps(output: &str) -> std::collections::HashMap<u32, u32> {
    output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
        })
        .collect()
}

/// `lsof -Fpn` output: `p<pid>` then `n<addr>:<port>` lines.
pub fn parse_lsof(output: &str) -> Vec<(u32, Vec<u16>)> {
    let mut out: Vec<(u32, Vec<u16>)> = Vec::new();
    for line in output.lines() {
        if let Some(pid) = line.strip_prefix('p').and_then(|p| p.parse().ok()) {
            out.push((pid, Vec::new()));
        } else if let (Some(addr), Some(last)) = (line.strip_prefix('n'), out.last_mut()) {
            if let Some(port) = addr.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
                if !last.1.contains(&port) {
                    last.1.push(port);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod port_tests {
    use super::*;

    #[test]
    fn recognises_clis_whose_process_has_another_name() {
        let path = |p: &str| std::path::PathBuf::from(p);
        // Cursor CLI: `agent` and `cursor-agent` are links into its versions folder.
        let sea = path("/Users/me/.local/share/cursor-agent/versions/2026.09.18-9a7762b/cursor-agent-sea");
        assert_eq!(tool_for_process(&sea, &[]), Some("cursor"));
        let node = path("/Users/me/.local/share/cursor-agent/versions/2026.09.18-9a7762b/node");
        let script = "/Users/me/.local/share/cursor-agent/versions/2026.09.18-9a7762b/index.js".to_string();
        assert_eq!(tool_for_process(&node, &["node".into(), script]), Some("cursor"));
        // xAI's Grok Build: `grok` and `agent` are links to a per-platform binary.
        assert_eq!(tool_for_process(&path("/Users/me/.grok/downloads/grok-macos-aarch64"), &[]), Some("grok"));
        assert_eq!(tool_for_process(&path("/Users/me/.grok/bin/grok"), &[]), Some("grok"));
        // Something else that merely starts with the same letters is not it.
        assert_eq!(tool_for_process(&path("/usr/local/bin/grok-exporter"), &[]), None);
        assert_eq!(tool_for_process(&path("/usr/bin/node"), &["node".into(), "/srv/app/index.js".into()]), None);
    }

    #[test]
    fn maps_listeners_to_pane_trees() {
        let lsof = "p900\nf5\nn*:5173\nf6\nn[::1]:5173\np901\nf3\nn127.0.0.1:8080\n";
        assert_eq!(parse_lsof(lsof), vec![(900, vec![5173]), (901, vec![8080])]);
        let ps = "  900   850\n  850   800\n  901     1\n";
        let parents = parse_ps(ps);
        assert_eq!(parents.get(&900), Some(&850));
        // Everything below a pane's shell, however deep; a process that left for pid 1 is not its.
        assert_eq!(descendants(800, &parents), vec![850, 900]);
        assert_eq!(descendants(850, &parents), vec![900]);
        assert!(descendants(900, &parents).is_empty());
    }
}

/// Process queries on Windows: the process table from a ToolHelp snapshot, the rest through the
/// process's handle. Only processes of the same user open; anything else reads as unknown.
#[cfg(windows)]
mod windows {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_BASIC_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was returned open by the call that created it and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(pid: u32, access: u32) -> Option<Handle> {
        // SAFETY: OpenProcess has no memory preconditions; a null handle means it failed.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(Handle(handle))
    }

    /// Every process and its parent. Several panes ask within the same second, so one snapshot
    /// serves them all for a moment.
    pub fn processes() -> HashMap<u32, u32> {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static CACHE: Mutex<Option<(Instant, HashMap<u32, u32>)>> = Mutex::new(None);
        if let Ok(cache) = CACHE.lock() {
            if let Some((_, table)) = cache.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_millis(500)) {
                return table.clone();
            }
        }
        let table = snapshot();
        if let Ok(mut cache) = CACHE.lock() {
            *cache = Some((Instant::now(), table.clone()));
        }
        table
    }

    fn snapshot() -> HashMap<u32, u32> {
        process_list().into_iter().map(|(pid, parent, _)| (pid, parent)).collect()
    }

    pub fn process_list() -> Vec<(u32, u32, String)> {
        let mut table = Vec::new();
        // SAFETY: a process snapshot has no preconditions; failure returns INVALID_HANDLE_VALUE.
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if raw == INVALID_HANDLE_VALUE {
            return table;
        }
        let snapshot = Handle(raw);
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        // SAFETY: `entry` is a PROCESSENTRY32W with dwSize set, as both calls require.
        let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) } != 0;
        while more {
            let name = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            table.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..name])));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.0, &mut entry) } != 0;
        }
        table
    }

    pub fn process_usage(pid: u32) -> Option<super::ProcessUsage> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
        use windows_sys::Win32::System::Threading::{GetProcessIoCounters, GetProcessTimes, IO_COUNTERS};
        let number = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let empty = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut ended, mut kernel, mut user, mut now) = (empty, empty, empty, empty, empty);
        // SAFETY: all four out-parameters are valid FILETIMEs for the call to write.
        if unsafe { GetProcessTimes(process.0, &mut created, &mut ended, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // SAFETY: `now` is a valid FILETIME for the call to write.
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        // SAFETY: zeroed is a valid value of this plain struct, whose size the call is told.
        let mut memory: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        memory.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: `memory` is `cb` bytes long. On failure it stays zero: no figure rather than no row.
        unsafe { K32GetProcessMemoryInfo(process.0, &mut memory, memory.cb) };
        // SAFETY: zeroed is a valid value of this plain struct.
        let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
        // SAFETY: `io` is a valid IO_COUNTERS to write. On failure it stays zero, as above.
        unsafe { GetProcessIoCounters(process.0, &mut io) };
        Some(super::ProcessUsage {
            cpu_100ns: number(kernel) + number(user),
            memory_bytes: memory.WorkingSetSize as u64,
            running_seconds: number(now).saturating_sub(number(created)) / 10_000_000,
            read_bytes: io.ReadTransferCount,
            written_bytes: io.WriteTransferCount,
        })
    }

    pub fn executable_path(pid: u32) -> Option<PathBuf> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buffer = vec![0u16; 32_768];
        let mut len = buffer.len() as u32;
        // SAFETY: `buffer` holds `len` UTF-16 units; the call writes at most that many.
        let ok = unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len) };
        (ok != 0 && len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize])))
    }

    /// The command line as the process was given it (Windows 8.1 and later).
    pub fn command_line(pid: u32) -> Option<String> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut size = 0u32;
        // SAFETY: asking for the size with an empty buffer; the status is expected to be an error.
        unsafe { NtQueryInformationProcess(process.0, ProcessCommandLineInformation, std::ptr::null_mut(), 0, &mut size) };
        if !(16..=1 << 20).contains(&size) {
            return None;
        }
        // u64s keep the UNICODE_STRING at the front aligned.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let bytes = (buffer.len() * 8) as u32;
        // SAFETY: `buffer` is `bytes` long, at least the size the previous call asked for.
        let status =
            unsafe { NtQueryInformationProcess(process.0, ProcessCommandLineInformation, buffer.as_mut_ptr().cast(), bytes, &mut size) };
        if status < 0 {
            return None;
        }
        // A UNICODE_STRING (length in bytes, then a pointer) whose text follows it in `buffer`.
        let length = (buffer[0] & 0xffff) as usize / 2;
        let text = buffer[1] as usize;
        let start = buffer.as_ptr() as usize;
        let end = start + buffer.len() * 8;
        if text < start || text + length * 2 > end {
            return None;
        }
        // SAFETY: the range was just checked to lie inside `buffer`, which is u16-aligned.
        let units = unsafe { std::slice::from_raw_parts(text as *const u16, length) };
        Some(String::from_utf16_lossy(units))
    }

    /// Reads a `T` from another process's memory.
    #[cfg(target_pointer_width = "64")]
    fn read<T: Copy + Default>(process: &Handle, address: usize) -> Option<T> {
        let mut value = T::default();
        let mut read = 0usize;
        let size = std::mem::size_of::<T>();
        // SAFETY: `value` is `size` bytes of plain data; the call writes at most that many.
        let ok = unsafe { ReadProcessMemory(process.0, address as *const _, (&mut value as *mut T).cast(), size, &mut read) };
        (ok != 0 && read == size).then_some(value)
    }

    /// The current folder in the process parameters (`PEB.ProcessParameters->CurrentDirectory`).
    /// Offsets are those of 64-bit Windows, the only Windows Agentty is built for.
    #[cfg(target_pointer_width = "64")]
    pub fn cwd_of(pid: u32) -> Option<PathBuf> {
        const PARAMETERS_IN_PEB: usize = 0x20;
        const CURRENT_DIRECTORY_IN_PARAMETERS: usize = 0x38;
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)?;
        // SAFETY: a zeroed PROCESS_BASIC_INFORMATION is a valid value of that plain struct.
        let mut info: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is exactly the size ProcessBasicInformation writes.
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                ProcessBasicInformation,
                (&mut info as *mut PROCESS_BASIC_INFORMATION).cast(),
                std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        if status < 0 || info.PebBaseAddress.is_null() {
            return None;
        }
        let parameters: usize = read(&process, info.PebBaseAddress as usize + PARAMETERS_IN_PEB)?;
        if parameters == 0 {
            return None;
        }
        // UNICODE_STRING: length in bytes (u16), capacity (u16), padding, then the text's address.
        let header: [u64; 2] = read(&process, parameters + CURRENT_DIRECTORY_IN_PARAMETERS)?;
        let length = (header[0] & 0xffff) as usize / 2;
        if length == 0 || header[1] == 0 {
            return None;
        }
        let mut units = vec![0u16; length];
        let mut read_bytes = 0usize;
        // SAFETY: `units` holds `length` u16s, the number of bytes asked for.
        let ok =
            unsafe { ReadProcessMemory(process.0, header[1] as usize as *const _, units.as_mut_ptr().cast(), length * 2, &mut read_bytes) };
        if ok == 0 || read_bytes != length * 2 {
            return None;
        }
        Some(PathBuf::from(super::trim_dir(&String::from_utf16_lossy(&units))))
    }

    #[cfg(not(target_pointer_width = "64"))]
    pub fn cwd_of(_pid: u32) -> Option<PathBuf> {
        None
    }
}

/// Windows keeps the current folder with a trailing backslash (`C:\work\`); only a drive's root
/// keeps it (`C:\`).
#[cfg_attr(not(windows), allow(dead_code))]
fn trim_dir(path: &str) -> String {
    let trimmed = path.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        path.to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod windows_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn recognizes_windows_agent_processes() {
        let native = Path::new(r"C:\Users\me\.local\bin\claude.exe");
        assert_eq!(tool_for_process(native, &[]), Some("claude"));
        // Still running after it updated itself, from the file it renamed.
        let updated = Path::new(r"C:\Users\me\.local\bin\claude.exe.old.1792997002763.7684");
        assert_eq!(tool_for_process(updated, &[]), Some("claude"));
        let codex = Path::new(r"C:\Users\me\AppData\Roaming\npm\node_modules\@openai\codex\vendor\x86_64-pc-windows-msvc\codex\codex.exe");
        assert_eq!(tool_for_process(codex, &[]), Some("codex"));
        let node = Path::new(r"C:\Program Files\nodejs\node.exe");
        let args = |script: &str| vec![node.display().to_string(), script.to_string()];
        assert_eq!(
            tool_for_process(node, &args(r"C:\Users\me\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js")),
            Some("claude")
        );
        assert_eq!(
            tool_for_process(node, &args(r"C:\Users\me\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js")),
            Some("codex")
        );
        assert_eq!(tool_for_process(node, &args(r"C:\work\server.js")), None);
        assert_eq!(tool_for_process(Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe"), &[]), None);
    }

    #[test]
    fn splits_command_lines_like_the_c_runtime() {
        assert_eq!(
            split_command_line(r#""C:\Program Files\nodejs\node.exe" C:\npm\cli.js --resume "a b""#),
            [r"C:\Program Files\nodejs\node.exe", r"C:\npm\cli.js", "--resume", "a b"]
        );
        assert_eq!(split_command_line(r#"a\\\"b "c\\" d"#), [r#"a\"b"#, r"c\", "d"]);
        assert_eq!(split_command_line(r#"x "" y"#), ["x", "", "y"]);
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn trims_windows_folders() {
        assert_eq!(trim_dir(r"C:\work\app\"), r"C:\work\app");
        assert_eq!(trim_dir(r"C:\"), r"C:\");
        assert_eq!(trim_dir(r"\\server\share\dir\"), r"\\server\share\dir");
    }

    #[test]
    fn lists_descendants_nearest_first() {
        // shell 10 → claude 20 → (mcp 40 → 50), 30 started later by the shell.
        let parents = std::collections::HashMap::from([(10, 1), (20, 10), (30, 10), (40, 20), (50, 40), (60, 1)]);
        assert_eq!(nearest_first(10, &parents), [20, 30, 40, 50]);
        // A recycled pid that names itself as its parent does not loop.
        let looped = std::collections::HashMap::from([(10, 10), (20, 10)]);
        assert_eq!(nearest_first(10, &looped), [20]);
    }

    /// The real queries against this test process and a child it starts.
    #[test]
    #[cfg(windows)]
    fn reads_processes_on_windows() {
        let me = std::process::id();
        let expected = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(cwd_of(me).unwrap().canonicalize().unwrap(), expected);
        let exe = executable_path(me).unwrap();
        assert_eq!(exe.canonicalize().unwrap(), std::env::current_exe().unwrap().canonicalize().unwrap());
        assert!(!process_args(me).is_empty());
        let dir = std::env::temp_dir();
        let mut child =
            std::process::Command::new("cmd.exe").args(["/d", "/c", "ping -n 30 127.0.0.1 >NUL"]).current_dir(&dir).spawn().unwrap();
        let pid = child.id();
        // Wait until the child shows up in the process tree instead of assuming a fixed delay: a
        // larger test binary or a busy CI runner can take a moment to register it, and a single
        // 600 ms check raced on Windows CI.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        let mut found = false;
        while !found && std::time::Instant::now() < deadline {
            found = group_pids(me).contains(&pid);
            if !found {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let parent = parent_pid(pid);
        let cwd = cwd_of(pid).and_then(|p| p.canonicalize().ok());
        let args = process_args(pid);
        let _ = child.kill();
        let _ = child.wait();
        assert!(found, "child {pid} not below {me}");
        assert_eq!(parent, Some(me));
        assert_eq!(cwd, dir.canonicalize().ok());
        assert!(args.iter().any(|a| a == "/c"), "{args:?}");
    }
}
