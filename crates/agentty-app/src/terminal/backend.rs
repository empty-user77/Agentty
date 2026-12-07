//! PTY + VT state machine. `alacritty_terminal` owns parsing and the grid; its I/O thread reads the
//! PTY and reports through [`Listener`], which forwards events to the UI thread over a channel.

use crate::launch::LaunchSpec;
use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use anyhow::{Context as _, Result};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone)]
pub struct Listener(UnboundedSender<Event>, Arc<AtomicU64>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        // Counted for whoever copies the screen (`Backend::changes`): nothing new, nothing to copy.
        self.1.fetch_add(1, Ordering::Relaxed);
        let _ = self.0.unbounded_send(event);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

impl GridSize {
    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.lines as u16,
            num_cols: self.columns as u16,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }
}

pub struct Backend {
    pub term: Arc<FairMutex<Term<Listener>>>,
    /// Goes up with everything the terminal reports (new output above all) and with each resize.
    changes: Arc<AtomicU64>,
    notifier: Notifier,
    size: GridSize,
    pub child_pid: u32,
    /// PTY controller descriptor (`-1` on Windows, where ConPTY has no such descriptor). A copy
    /// of its own, kept open while this backend lives: the event loop closes the one it holds when
    /// the program ends, the number is handed out again (to the next pane's terminal, most
    /// likely), and asking it who is in front — or signalling that group when this pane closes —
    /// would then be about another pane.
    pub tty_fd: crate::procinfo::TtyFd,
    #[cfg(unix)]
    _tty: Option<std::os::fd::OwnedFd>,
    /// Windows: this pane's socket token (`$AGENTTY_SOCKET_TOKEN`), forgotten when the pane closes.
    socket_token: Option<String>,
}

pub struct SpawnOptions<'a> {
    pub spec: &'a LaunchSpec,
    pub pane_id: u64,
    /// `$AGENTTY_SOCKET`.
    pub signal_socket: Option<&'a str>,
    pub scrollback: usize,
}

static NEXT_WINDOW_ID: AtomicU64 = AtomicU64::new(1);

impl Backend {
    pub fn spawn(options: SpawnOptions, size: GridSize) -> Result<(Self, UnboundedReceiver<Event>)> {
        let spec = options.spec;
        let (tx, rx) = unbounded();
        let changes = Arc::new(AtomicU64::new(1));
        let listener = Listener(tx, changes.clone());

        // Credentials chosen in Settings → Accounts (nothing for the agents' own CLI login).
        let auth = spec.auth_setup()?;
        let (program, args) = spec.argv_with_auth(&auth);
        let mut env = HashMap::new();
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        env.insert("TERM_PROGRAM".into(), "Agentty".into());
        env.insert("TERM_PROGRAM_VERSION".into(), env!("CARGO_PKG_VERSION").into());
        env.insert("AGENTTY_PANE_ID".into(), options.pane_id.to_string());
        // `agentty browser …` / `agentty notify …` work in every pane.
        if let Ok(exe) = std::env::current_exe() {
            env.insert("AGENTTY_BIN".into(), exe.display().to_string());
            // Windows: this process's PATH plus what the registry has now (tools installed since
            // Agentty started); elsewhere `$PATH` as before.
            let path = if cfg!(windows) { Some(agentty_bridge::process::current_path()) } else { std::env::var_os("PATH") };
            if let (Some(dir), Some(path)) = (exe.parent(), path) {
                // macOS: the app bundle's own folder goes first. Elsewhere the executable may sit
                // in Downloads or another shared folder, so it goes last: a `git.exe` or `node`
                // lying next to it must never shadow the real ones.
                let mut paths: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
                if cfg!(target_os = "macos") {
                    paths.insert(0, dir.to_path_buf());
                } else {
                    paths.push(dir.to_path_buf());
                }
                if let Ok(joined) = std::env::join_paths(paths) {
                    env.insert("PATH".into(), joined.to_string_lossy().to_string());
                }
            }
        }
        // Claude Code on Windows runs hooks with Git Bash; point it at Git for Windows' bash so
        // WSL's `bash.exe` (or none) isn't picked, which would silence pane status.
        #[cfg(windows)]
        if std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").is_none() {
            if let Some(bash) = agentty_bridge::process::git_bash() {
                env.insert("CLAUDE_CODE_GIT_BASH_PATH".into(), bash.display().to_string());
            }
        }
        // Claude Code turns its fullscreen renderer off, for one launch or for good, when an earlier
        // launch on this machine went away before it counted as started; with many agents running
        // side by side that happens with nothing wrong in the renderer. Someone who chose
        // fullscreen keeps it.
        if agentty_bridge::claude::prefers_fullscreen() {
            env.insert("CLAUDE_CODE_NO_FLICKER".into(), "1".into());
        }
        // The newest copy of each agent CLI, for the shell wrappers to start when one is typed.
        env.extend(crate::agent_bins::pane_environment());
        // Where the shell wrapper finds Agentty's guide for a `claude` typed into the pane.
        if crate::agent_guide::enabled() && crate::agent_guide::guide_file().is_file() {
            env.insert("AGENTTY_GUIDE_FILE".into(), crate::agent_guide::guide_file().display().to_string());
            env.insert("AGENTTY_PLUGIN_DIR".into(), crate::agent_guide::plugin_dir().display().to_string());
        }
        env.extend(crate::shell_integration::environment(&program));
        env.extend(auth.pane_variables());
        env.extend(spec.shell_account_env()?);
        // A plugin's capture proxy (`terminal/setProxy`): tabs opened while it is on go through it.
        env.extend(crate::plugins::terminal_proxy::pane_environment(options.pane_id));
        let mut socket_token = None;
        if let Some(address) = options.signal_socket {
            env.insert("AGENTTY_SOCKET".into(), address.to_string());
            // Windows: a token of this pane's own, so what runs here speaks for this pane only
            // (Unix identifies the pane from the connecting process instead).
            if cfg!(windows) {
                let token = crate::agent_signal::register_pane_token(options.pane_id);
                env.insert(crate::ipc::TOKEN_VARIABLE.into(), token.clone());
                socket_token = Some(token);
            }
        }
        let scrollback = options.scrollback;
        let pane_id = options.pane_id;
        let options = tty::Options {
            shell: Some(tty::Shell::new(program, args)),
            working_directory: Some(spec.cwd.clone()),
            drain_on_exit: true,
            env,
            #[cfg(windows)]
            escape_args: true,
        };

        let config = Config { scrolling_history: scrollback, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let window_id = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
        let pty = match tty::new(&options, size.window_size(), window_id) {
            Ok(pty) => pty,
            Err(err) => {
                // Nothing will hold this pane's token: forget it right away.
                if let Some(token) = &socket_token {
                    crate::agent_signal::unregister_pane_token(token);
                }
                return Err(anyhow::Error::from(err).context("failed to open PTY"));
            }
        };
        #[cfg(unix)]
        let (child_pid, tty_fd, tty) = {
            use std::os::fd::{AsFd, AsRawFd};
            // Where the copy cannot be made (out of descriptors), there is none to ask: `-1`.
            let own = pty.file().as_fd().try_clone_to_owned().ok();
            (pty.child().id(), own.as_ref().map_or(-1, |own| own.as_raw_fd()), own)
        };
        #[cfg(not(unix))]
        let (child_pid, tty_fd) = (pty.child_watcher().pid().map_or(0, |pid| pid.get()), -1);
        // Only this process and what it starts may speak for the pane on the signal socket.
        crate::agent_signal::register_pane(child_pid, pane_id);
        // Linux: a control group of its own for the pane, so memory running short ends one agent
        // and not the app with all of them.
        crate::platform::pane_scope::give(child_pid);
        let event_loop =
            EventLoop::new(term.clone(), listener, pty, options.drain_on_exit, false).context("failed to start PTY event loop")?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();

        Ok((
            Self {
                term,
                notifier,
                changes,
                size,
                child_pid,
                tty_fd,
                #[cfg(unix)]
                _tty: tty,
                socket_token,
            },
            rx,
        ))
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.notifier.0.send(Msg::Input(bytes));
        }
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    /// A number that is different whenever the screen may be: see `changes`.
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size || size.columns == 0 || size.lines == 0 {
            return;
        }
        self.size = size;
        self.changes.fetch_add(1, Ordering::Relaxed);
        self.notifier.on_resize(size.window_size());
        self.term.lock().resize(size);
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        crate::agent_signal::unregister_pane(self.child_pid);
        if let Some(token) = &self.socket_token {
            crate::agent_signal::unregister_pane_token(token);
        }
        // Closing the pane ends what runs in it. Some agents (Claude Code, Codex) ignore the hangup
        // the closed terminal sends and would keep running without a terminal, so signal the
        // foreground job and the shell's group directly.
        #[cfg(unix)]
        unsafe {
            let foreground = libc::tcgetpgrp(self.tty_fd);
            // The shell's pid is only signalled while it still leads its own group: once it exited and
            // was reaped, the pid (and group id) may belong to an unrelated process.
            let shell = self.child_pid as libc::pid_t;
            let shell_group = if libc::getpgid(shell) == shell { shell } else { -1 };
            let own = libc::getpgrp();
            for group in [foreground, shell_group] {
                if group > 1 && group != own {
                    libc::killpg(group, libc::SIGHUP);
                    libc::killpg(group, libc::SIGTERM);
                }
            }
        }
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}
