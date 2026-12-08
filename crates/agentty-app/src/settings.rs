//! User settings (`~/.agentty/settings.json`), held in a GPUI global so every view reads the
//! same values and re-renders when they change.

use crate::theme::{load_themes, TerminalTheme, DEFAULT_THEME, LEGACY_DEFAULT_THEME};
use gpui::{App, BorrowAppContext, Global};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Follow the macOS language (English when it isn't supported).
    System,
    En,
    Ko,
    Ja,
    Zh,
    De,
}

impl Language {
    pub const ALL: [Language; 6] = [Language::System, Language::En, Language::Ko, Language::Ja, Language::Zh, Language::De];

    /// The concrete language to show: `System` resolves to the macOS setting (read once).
    pub fn resolved(self) -> Language {
        static SYSTEM: std::sync::OnceLock<Language> = std::sync::OnceLock::new();
        match self {
            Language::System => *SYSTEM.get_or_init(Language::detect),
            other => other,
        }
    }

    /// `en`, `ko`, `ja`, `zh` or `de` for the language shown.
    pub fn code(self) -> &'static str {
        match self.resolved() {
            Language::System | Language::En => "en",
            Language::Ko => "ko",
            Language::Ja => "ja",
            Language::Zh => "zh",
            Language::De => "de",
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Language::System => "System",
            Language::En => "English",
            Language::Ko => "한국어",
            Language::Ja => "日本語",
            Language::Zh => "中文",
            Language::De => "Deutsch",
        }
    }

    /// First preferred system language (macOS languages, the Windows locale, `LANG` on Linux),
    /// then English.
    fn detect() -> Self {
        Self::from_code(&crate::platform::preferred_language())
    }

    /// `ko-KR` → Korean; unsupported languages → English.
    pub fn from_code(code: &str) -> Self {
        match code.to_lowercase().get(..2) {
            Some("ko") => Language::Ko,
            Some("ja") => Language::Ja,
            Some("zh") => Language::Zh,
            Some("de") => Language::De,
            _ => Language::En,
        }
    }
}

/// How the app's chrome is drawn. Terminals keep their own theme either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    /// Follows the system's light or dark setting.
    System,
    /// What Agentty has always been, and what a settings file from before this choice keeps.
    #[default]
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Dark, Appearance::Light];
}

/// Where links (⌘-click in terminals) open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkOpener {
    External,
    #[default]
    InApp,
}

/// How the workspace list in the sidebar groups its workspaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceGrouping {
    /// The groups the user made (the default).
    #[default]
    Groups,
    /// One heading per project: the repository's main folder, so its worktrees sit together.
    Project,
    /// One flat list.
    None,
}

/// The order of the workspaces within each part of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceSort {
    /// The order the user dragged them into (the default).
    #[default]
    Manual,
    /// The one something last happened in first.
    Activity,
    /// By name.
    Name,
}

/// The sidebar's options menu: how the workspace list is grouped, ordered and filtered.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceListOptions {
    pub grouping: WorkspaceGrouping,
    pub sort: WorkspaceSort,
    /// Leaves out workspaces with nothing running (asleep, or not opened since Agentty started).
    pub hide_sleeping: bool,
    /// Within each part of the list, the workspaces with something running come before the sleeping
    /// ones, each in the order chosen. Only how the list is drawn: off, the order is as it was.
    pub awake_first: bool,
    /// Leaves out workspaces on the repository's main branch (`main` / `master`).
    pub hide_default_branch: bool,
    /// Leaves out the workspaces plugins made.
    pub hide_plugin_workspaces: bool,
}

/// Where the file editor's "Open in editor" button sends a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExternalEditor {
    /// Visual Studio Code when it is installed, else the system's text editor.
    #[default]
    Auto,
    VsCode,
    Cursor,
    System,
}

impl ExternalEditor {
    pub const ALL: [ExternalEditor; 4] = [Self::Auto, Self::VsCode, Self::Cursor, Self::System];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Auto => "editor.external_auto",
            Self::VsCode => "editor.external_vscode",
            Self::Cursor => "editor.external_cursor",
            Self::System => "editor.external_system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorShapeSetting {
    Block,
    Beam,
    Underline,
}

/// A reserved word: when `keyword` is passed as a whole argument to `command`, it is replaced by
/// `expansion` (e.g. `zzzz` → `--dangerously-skip-permissions` for `claude`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAlias {
    pub keyword: String,
    pub expansion: String,
    pub command: String,
}

pub const SETTINGS_VERSION: u32 = 7;

pub const BUNDLED_FONT: &str = "JetBrains Mono";
/// The coding font Korean developers reach for: its Hangul is exactly two cells wide. Not bundled
/// (it is several times the size of Agentty itself); recommended when it is missing.
pub const KOREAN_FONT: &str = "D2Coding";
/// Where D2Coding is published (SIL Open Font License), for the recommendation to point at.
pub const KOREAN_FONT_URL: &str = "https://github.com/naver/d2-coding-font/releases/latest";

/// Whether D2Coding is installed. Asks for that one family rather than listing every font on the
/// computer, and only once a run: a font installed while Agentty runs counts from the next start.
pub fn korean_font_installed(cx: &App) -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let text = cx.text_system();
        // A family that is missing resolves to a fallback, which answers to its own name.
        text.get_font_for_id(text.resolve_font(&gpui::font(KOREAN_FONT))).is_some_and(|f| f.family.as_ref() == KOREAN_FONT)
    })
}

/// The font the terminals use when the user has not picked one: on macOS, D2Coding for someone
/// reading Agentty in Korean who has it installed; the bundled font otherwise, and always on Windows
/// and Linux, where D2Coding lacks glyphs PowerShell and other shells draw.
pub fn default_terminal_font(cx: &App) -> &'static str {
    let language = settings(cx).language.resolved();
    let mac = cfg!(target_os = "macos");
    // Asked only where it can matter: finding out means loading a font family.
    default_font_for(mac, language, mac && language == Language::Ko && korean_font_installed(cx))
}

fn default_font_for(mac: bool, language: Language, korean_font_installed: bool) -> &'static str {
    if mac && language == Language::Ko && korean_font_installed {
        KOREAN_FONT
    } else {
        BUNDLED_FONT
    }
}

/// The font the terminals, diffs and editor draw with: the one the user picked, else the default.
pub fn terminal_font(cx: &App) -> String {
    let picked = &settings(cx).font_family;
    if picked.is_empty() {
        default_terminal_font(cx).to_string()
    } else {
        picked.clone()
    }
}
/// Nerd Font-patched JetBrains Mono, used for Powerline / Nerd Font glyphs. (The symbols-only font
/// cannot be used: GPUI skips fonts without an `m` glyph.)
pub const SYMBOLS_FONT: &str = "JetBrainsMono Nerd Font Mono";

/// Which models an orchestration's team runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OrchestrationProfile {
    #[default]
    Balanced,
    Quality,
    Economy,
}

impl OrchestrationProfile {
    pub const ALL: [Self; 3] = [Self::Balanced, Self::Quality, Self::Economy];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Format version, for migrations. Missing in old files (→ 0).
    #[serde(default)]
    pub settings_version: u32,
    pub language: Language,
    pub theme: String,
    /// The font the user picked; empty until they pick one (see `terminal_font`).
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_shape: CursorShapeSetting,
    pub cursor_blink: bool,
    pub padding: f32,
    /// Extra width added to every cell, in points. A terminal is a grid, so tracking is the cell,
    /// not the glyph: widening it spaces the text out without breaking the columns.
    #[serde(default)]
    pub letter_spacing: f32,
    /// Draws ordinary text at bold weight (what the terminal marks bold then goes heavier still).
    #[serde(default)]
    pub bold_text: bool,
    /// Agent panes (Claude Code, Codex) are drawn as a chat over their session instead of their
    /// terminal. The terminal stays one click away in each pane.
    #[serde(default)]
    pub chat_view: bool,
    /// Colours of the chosen theme the user replaced, as `0xRRGGBB`. Unset means the theme's own.
    #[serde(default)]
    pub color_background: Option<u32>,
    #[serde(default)]
    pub color_foreground: Option<u32>,
    #[serde(default)]
    pub color_cursor: Option<u32>,
    #[serde(default)]
    pub color_selection: Option<u32>,
    pub option_as_meta: bool,
    pub scrollback: usize,
    pub sidebar_width: f32,
    /// The sidebar's width before the mini layout was picked from the list's options: where it
    /// goes back to when another layout is picked there.
    pub sidebar_width_wide: f32,
    /// Width of the files panel docked at the right edge.
    pub files_panel_width: f32,
    /// Width of the plugin panel docked right of the terminals.
    pub plugin_panel_width: f32,
    /// How each plugin's panel opens (`push`, `overlay`, `window`, `full`), when the user picked
    /// something other than what the plugin asks for.
    #[serde(default)]
    pub plugin_panel_modes: std::collections::BTreeMap<String, String>,
    /// Where each plugin's browser pages run (`background`, `visible`), when the user picked one
    /// instead of letting the plugin decide (`auto`, the default, is not stored).
    #[serde(default)]
    pub plugin_browser_modes: std::collections::BTreeMap<String, String>,
    /// Sites the user allowed each plugin to use the browser on (asked the first time it tries,
    /// and again when an update names a site that is not in here).
    #[serde(default)]
    pub plugin_browser_grants: std::collections::BTreeMap<String, Vec<String>>,
    /// Permissions the user allowed each plugin before its first start (asked again when an
    /// update asks for more).
    #[serde(default)]
    pub plugin_permission_grants: std::collections::BTreeMap<String, Vec<String>>,
    /// Plugins whose MCP connection the user turned off: their tools are not offered to agents.
    /// Only plugins that offer tools (`mcp.tools`) have the switch; it is on until turned off.
    #[serde(default)]
    pub plugin_mcp_off: std::collections::BTreeSet<String>,
    /// A plugin's own workspace: the width of its panel and the height of its terminals.
    pub plugin_workspace_panel_width: f32,
    pub plugin_workspace_terminal_height: f32,
    /// Width of the Docker panel docked right of the terminals.
    pub docker_panel_width: f32,
    /// Width of the database panel docked right of the terminals.
    #[serde(default = "default_db_panel_width")]
    pub db_panel_width: f32,
    /// Width of the orchestration page's list (orchestrations, sessions, runs).
    #[serde(default = "default_orch_threads_width")]
    pub orch_threads_width: f32,
    /// Height of the feed under the orchestration page's chart.
    #[serde(default = "default_orch_feed_height")]
    pub orch_feed_height: f32,
    /// Width of the session shown beside the file editor.
    #[serde(default = "default_editor_session_width")]
    pub editor_session_width: f32,
    /// Commands the user added to the run button, by project folder.
    #[serde(default)]
    pub run_configs: std::collections::BTreeMap<String, Vec<agentty_bridge::run_configs::CustomRun>>,
    /// Run configurations started last, newest first, by project folder: the run menu lists them first.
    #[serde(default)]
    pub run_recent: std::collections::BTreeMap<String, Vec<String>>,
    /// Height of the run log docked under the terminals.
    pub run_log_height: f32,
    /// Height of its working-tree list once the user dragged it (0: as tall as its rows, up to a few).
    pub files_panel_trees_height: f32,
    /// Ask for a starting folder whenever a new workspace is opened.
    pub ask_directory: bool,
    /// Also ask for new tabs (otherwise they open in the current tab's folder).
    pub ask_directory_for_tabs: bool,
    pub recent_dirs: Vec<PathBuf>,
    pub aliases: Vec<CommandAlias>,
    /// macOS notifications when an agent finishes or needs input while Agentty is in the background.
    pub system_notifications: bool,
    /// Local sessions pinned to the top (`claude:<id>`, `codex:<id>`).
    pub favorite_sessions: Vec<String>,
    /// The local sessions listed under the project they ran in, instead of as one run by time.
    pub group_sessions: bool,
    /// Sidebar plugins kept as icons of their own in the activity bar, by plugin id, however many
    /// are installed (the rest fold into one group once there are enough of them).
    pub pinned_plugins: Vec<String>,
    /// Set by the v7 migration, for this run only: the sidebar plugins installed before grouping
    /// came in are pinned once the plugins are known, so an upgrade keeps their icons.
    #[serde(skip)]
    pub pin_sidebar_plugins: bool,
    /// Notify even while Agentty is the focused app.
    pub notify_when_focused: bool,
    /// An agent asking for an answer (permission, question) always notifies, unless its pane is the
    /// one in front.
    pub notify_answer_requests: bool,
    /// Messages to Slack / Discord / Telegram (their secrets live in the credential store).
    pub chat_notify: ChatNotify,
    /// Remote access from a browser over the user's Tailscale network (`remote`). The password
    /// lives in the credential store, never here.
    #[serde(default)]
    pub remote: RemoteSettings,
    /// Speech recognition for voice prompts (the status bar mic and the remote page).
    #[serde(default)]
    pub voice: VoiceSettings,
    /// Menu bar icon; closing the window keeps Agentty running there.
    pub menu_bar: bool,
    pub link_opener: LinkOpener,
    /// Light or dark chrome (or the system's).
    pub appearance: Appearance,
    /// App the file editor's "Open in editor" button uses.
    pub external_editor: ExternalEditor,
    /// The file editor writes each error's and warning's message at the end of its line.
    #[serde(default = "yes")]
    pub editor_inline_problems: bool,
    /// The file editor's completion list opens by itself as a name is typed (⌃Space always does).
    #[serde(default = "yes")]
    pub editor_complete_while_typing: bool,
    /// The type or signature of the name the pointer rests on shows in the file editor.
    #[serde(default = "yes")]
    pub editor_hover_types: bool,
    /// The file editor pins the first lines of the definitions the top of the view is in.
    #[serde(default = "yes")]
    pub editor_sticky_scroll: bool,
    /// ⌘S in the file editor formats the file first (as `editor.formatOnSave` in VS Code).
    #[serde(default)]
    pub editor_format_on_save: bool,
    /// Language servers the user turned off, by name (`rust-analyzer`, `jdtls`).
    #[serde(default)]
    pub lsp_disabled: Vec<String>,
    /// Maven projects (their folders) whose build jdtls may read: reading it runs the plugins and
    /// extensions the pom names, so a project is only read once the user says so.
    #[serde(default)]
    pub lsp_trusted_builds: Vec<String>,
    pub browser: BrowserSettings,
    /// Offer earlier AI sessions when a terminal enters their folder.
    pub resume_bar: bool,
    /// Status bar (model, context, branch) above AI CLI panes.
    pub agent_bar: bool,
    /// Whether that bar (and the header of a split pane) sits above the terminal or under it.
    #[serde(deserialize_with = "crate::hud::lenient_position")]
    pub agent_bar_position: crate::hud::HudPosition,
    /// Items of that status bar, in order (`hud::normalized` fills in what a file is missing).
    #[serde(deserialize_with = "crate::hud::lenient")]
    pub hud: Vec<crate::hud::HudEntry>,
    /// Offer "Build my idea": the start page banner, the + menu and the command palette.
    pub idea_mode: bool,
    /// Ask before closing a pane, tab or workspace that was used.
    pub confirm_close: bool,
    /// Ask, when closing the last pane working in a linked working tree, whether to remove that
    /// tree and its branch. Off means never ask and never remove — the tree simply stays.
    pub ask_remove_trees: bool,
    /// Days a deleted workspace stays in the trash before it goes for good.
    pub trash_retention_days: u32,
    /// A new agent session in a project another agent already works in gets its own git worktree.
    pub auto_worktree: bool,
    /// Agents may ask (`agentty tasks`) to start parallel tasks in split panes; the user still
    /// confirms every request.
    pub agent_tasks: bool,
    /// Orchestration: a goal handed to an orchestrator agent that plans and runs a team. Off hides
    /// every way to start one, the strips on panes and the marks on workspaces, and stops following
    /// them (the Orchestration page still shows sessions and their links).
    pub orchestration: bool,
    /// The model profile a new orchestration starts with.
    pub orchestration_profile: OrchestrationProfile,
    /// Other agents (by command) a new orchestration leaves out unless switched on in its dialog.
    pub orchestration_helpers_off: Vec<String>,
    /// The folder the last orchestration started in: the next one's default (when it still exists).
    pub orchestration_folder: Option<PathBuf>,
    /// The orchestrator shows its plan and waits for the go; off, it starts right after showing it.
    pub orchestration_confirm_plan: bool,
    /// New orchestrations (from the home page or the Orchestration page) open as a tab of the
    /// workspace in front instead of a workspace of their own.
    pub orchestration_in_tab: bool,
    /// The shortcuts preset and the user's own keys (`shortcuts`).
    pub shortcuts: crate::shortcuts::ShortcutSettings,
    /// Agents started by Agentty get a short guide to what Agentty offers them (and Claude Code its
    /// Agentty skills).
    pub agent_guide: bool,
    /// Claude Code and Codex tabs Agentty starts skip every permission prompt (Claude Code's
    /// `--dangerously-skip-permissions`, Codex's full access). Off by default; the user opts in.
    pub always_bypass: bool,
    /// Closing a pane stops the local servers (dev servers) started in it.
    pub stop_servers_on_close: bool,
    /// Claude Code advisor for new Claude tabs.
    pub advisor: AdvisorChoice,
    /// The advisor's chip in the status bar, to change it for one tab. Off by default: most people
    /// set the advisor once (AI settings) and never look at it per tab.
    #[serde(default)]
    pub advisor_status: bool,
    /// Agent CLIs (by id: `claude`, `codex`, `gemini`, …) turned off in Settings → Agents: installed,
    /// but left out of the launcher, the start page and the command palette.
    #[serde(default)]
    pub hidden_agents: Vec<String>,
    /// Offer to start work through a project's agent harness when a terminal enters it.
    pub harness_detect: bool,
    /// Extra harness patterns (relative to the project), on top of the built-in ones.
    pub harness_patterns: Vec<String>,
    /// Send the harness prompt right away (otherwise it is typed in for review).
    pub harness_submit: bool,
    /// Agent that starts harness work.
    pub harness_agent: HarnessAgent,
    /// The development board (Settings → Development board): off until the user turns it on.
    pub board: BoardSettings,
    /// Consent to anonymous usage statistics (Google Analytics: which features were used, app and
    /// OS version, a random installation id — never personal data, paths, commands, prompts or
    /// output). `DO_NOT_TRACK=1` turns it off regardless, and builds without analytics credentials
    /// send nothing either way.
    pub analytics: bool,
    /// Thin workspace rows: title, colour and state only, for a sidebar with many workspaces.
    #[serde(default)]
    pub compact_workspaces: bool,
    /// A detailed card lists its agents' running subagents. On by default.
    #[serde(default = "yes")]
    pub card_subagents: bool,
    /// A detailed card's line of what its agents do: state, agents, time, tokens and cost. On by
    /// default.
    #[serde(default = "yes")]
    pub card_activity: bool,
    /// A workspace whose agent just finished jumps to the top of its group (or the ungrouped
    /// list). Off by default: a fixed order is what most people expect from a sidebar they
    /// arranged themselves, and the card already shows the result without moving.
    #[serde(default)]
    pub sort_finished_to_top: bool,
    /// The search box above the workspace list. On by default; off gives the list the row back
    /// (and stops filtering, whatever was typed before).
    #[serde(default = "yes")]
    pub workspace_search_bar: bool,
    /// The bots: their section in the sidebar, their schedules and their channels. Off, none of
    /// it runs or shows; the bots themselves are kept.
    #[serde(default = "yes")]
    pub bots_enabled: bool,
    /// The bots' section of the sidebar is folded to its bar.
    #[serde(default)]
    pub bots_folded: bool,
    /// How the workspace list is put together: grouping, order and what is left out (the
    /// sidebar's options menu).
    #[serde(default)]
    pub workspace_list: WorkspaceListOptions,
    /// Tabs sit in the title bar beside the traffic lights, with the sidebar button, instead of in
    /// a row of their own (macOS). On by default; off brings the separate tab row back.
    #[serde(default = "yes")]
    pub unified_header: bool,
    /// Keep the machine awake (display and system sleep) while Agentty runs. Off by default:
    /// it costs energy, so the user turns it on for a long unattended run.
    #[serde(default)]
    pub prevent_sleep: bool,
    /// How long "Prevent sleep" stays on once turned on: 0 = always (the default), else hours.
    #[serde(default)]
    pub prevent_sleep_hours: u32,
    /// When (Unix seconds) a timed "Prevent sleep" turns itself off; 0 while it is always on or off.
    #[serde(default)]
    pub prevent_sleep_until: u64,
    /// Keep the machine awake only while an agent works (a turn is running in any window). Apart
    /// from `prevent_sleep`: either one is the mode, never both.
    #[serde(default)]
    pub prevent_sleep_agents: bool,
    /// The first-launch system check ran (Windows / Linux).
    pub setup_check_shown: bool,
    /// The first-run onboarding was finished or skipped.
    pub onboarding_done: bool,
    /// Features announced once to people who updated from a version without them (a card at
    /// start), answered or not: never shown again. A new install's onboarding covers them.
    #[serde(default)]
    pub tips_seen: Vec<String>,
    /// "Later" in the update popup: the version it was for and when (Unix seconds) the popup may
    /// come back. Until then the update only shows in the status bar.
    #[serde(default)]
    pub update_later_version: String,
    #[serde(default)]
    pub update_later_until: u64,
    /// File types (extensions) the user said not to be asked about making Agentty their default app.
    #[serde(default)]
    pub default_app_dismissed: Vec<String>,
}

/// Speech recognition for voice prompts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceSettings {
    pub language: VoiceLanguage,
    /// The model to transcribe with (an id of `agentty_bridge::voice::MODELS`); `None` or a model
    /// that is not installed means the recommended one.
    pub model: Option<String>,
}

/// The language voice prompts are spoken in. Detecting it works for longer sentences, but a short
/// prompt is often taken for the wrong language; naming it avoids that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceLanguage {
    #[default]
    Auto,
    Korean,
    English,
}

impl VoiceLanguage {
    pub const ALL: [VoiceLanguage; 3] = [VoiceLanguage::Auto, VoiceLanguage::Korean, VoiceLanguage::English];

    /// The language code whisper takes, or `None` to detect it from the speech.
    pub fn code(self) -> Option<&'static str> {
        match self {
            VoiceLanguage::Auto => None,
            VoiceLanguage::Korean => Some("ko"),
            VoiceLanguage::English => Some("en"),
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            VoiceLanguage::Auto => "voice.lang_auto",
            VoiceLanguage::Korean => "voice.lang_ko",
            VoiceLanguage::English => "voice.lang_en",
        }
    }
}

/// How the development board works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BoardSettings {
    /// The board page, its icon and its commands are only there when this is on.
    pub enabled: bool,
    /// The agent a new ticket goes to.
    pub agent: BoardAgent,
    pub run_mode: BoardRunMode,
    pub split: BoardSplit,
    /// What happens to a ticket's workspace and worktrees when the user signs it off.
    pub cleanup: BoardCleanup,
    pub jira: JiraSettings,
}

impl Default for BoardSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            agent: BoardAgent::Claude,
            run_mode: BoardRunMode::Worktree,
            split: BoardSplit::Auto,
            cleanup: BoardCleanup::Ask,
            jira: JiraSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoardAgent {
    #[default]
    Claude,
    Codex,
}

impl BoardAgent {
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// Where a ticket's agent works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardRunMode {
    /// A new git worktree on a branch of its own (outside git: the project folder).
    #[default]
    Worktree,
    /// Right in the project folder, on whatever is checked out there.
    ProjectFolder,
}

/// What happens when a ticket's agent wants to split its work (`agentty tasks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardSplit {
    /// The tasks start without asking.
    #[default]
    Auto,
    /// The usual dialog asks first.
    Ask,
    /// One agent per ticket: it is told not to split, and requests are refused.
    Off,
}

/// Cleaning up a ticket's workspace and worktrees at the final sign-off. Branches with commits
/// the default branch does not have always stay; a tree with uncommitted changes is never removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardCleanup {
    /// A dialog shows what goes and what stays.
    #[default]
    Ask,
    /// Without asking, when nothing would be lost (otherwise the dialog after all).
    Always,
    Never,
}

/// Jira Cloud, for adding issues as tickets. The API token is in the Keychain, not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct JiraSettings {
    pub enabled: bool,
    /// `https://team.atlassian.net`.
    pub site: String,
    pub email: String,
}

/// Which agent starts work through a harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessAgent {
    /// The one the harness is built for (Claude Code when both).
    #[default]
    Auto,
    Claude,
    Codex,
}

impl HarnessAgent {
    pub fn resolve(self, harness: &agentty_bridge::harness::Harness) -> agentty_bridge::model::Agent {
        match self {
            Self::Auto => harness.preferred_agent(),
            Self::Claude => agentty_bridge::model::Agent::Claude,
            Self::Codex => agentty_bridge::model::Agent::Codex,
        }
    }
}

/// How Agentty keeps the machine awake: always, only while an agent works, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepMode {
    On,
    Agents,
    Off,
}

impl SleepMode {
    pub const ALL: [SleepMode; 3] = [Self::On, Self::Agents, Self::Off];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::On => "sleep.on",
            Self::Agents => "sleep.agents",
            Self::Off => "sleep.off",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            Self::On => "sleep.on_hint",
            Self::Agents => "sleep.agents_hint",
            Self::Off => "sleep.off_hint",
        }
    }
}

/// Claude Code's advisor tool (a stronger model Claude consults at key moments) for a Claude tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AdvisorChoice {
    /// No flag: whatever Claude Code itself is configured with (`/advisor`, `advisorModel`).
    #[default]
    Inherit,
    Off,
    Opus,
    Fable,
}

impl AdvisorChoice {
    pub const ALL: [AdvisorChoice; 4] = [Self::Inherit, Self::Off, Self::Opus, Self::Fable];

    /// Alias for `claude --advisor`.
    pub fn model(self) -> Option<&'static str> {
        match self {
            Self::Opus => Some("opus"),
            Self::Fable => Some("fable"),
            Self::Inherit | Self::Off => None,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Inherit => "advisor.inherit",
            Self::Off => "advisor.off",
            Self::Opus => "advisor.opus",
            Self::Fable => "advisor.fable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 3] = [Self::Google, Self::DuckDuckGo, Self::Bing];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
        }
    }

    /// Search URL prefix; the encoded query is appended.
    pub fn query_prefix(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search?q=",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Bing => "https://www.bing.com/search?q=",
        }
    }
}

/// Unknown or removed engines in older settings fall back to the default instead of failing the file.
/// Using the sign-ins Chrome holds when a page in the in-app browser asks to sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChromeSignIn {
    #[default]
    Ask,
    Always,
    Off,
}

fn lenient_chrome_sign_in<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<ChromeSignIn, D::Error> {
    let value = String::deserialize(deserializer)?;
    Ok(match value.as_str() {
        "always" => ChromeSignIn::Always,
        "off" => ChromeSignIn::Off,
        _ => ChromeSignIn::Ask,
    })
}

fn lenient_search_engine<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<SearchEngine, D::Error> {
    let value = String::deserialize(deserializer)?;
    Ok(match value.as_str() {
        "duckDuckGo" => SearchEngine::DuckDuckGo,
        "bing" => SearchEngine::Bing,
        _ => SearchEngine::Google,
    })
}

/// Remote access over Tailscale. Off until the user sets a password and turns it on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RemoteSettings {
    /// The feature itself: its item in the activity bar and its page. Off hides both and keeps
    /// remote access off, whatever `enabled` says.
    pub feature: bool,
    /// On: Agentty serves its web page to the user's tailnet whenever it runs.
    pub enabled: bool,
    /// The tailnet HTTPS port (`https://<machine>.<tailnet>.ts.net:<port>`). Not 443, which people
    /// often serve something else on.
    pub https_port: u16,
    /// Keeps the Mac from idle sleep while remote access is on, so the page stays reachable.
    pub keep_awake: bool,
    /// Tailnet names (`machine.tailnet.ts.net`) this machine has an HTTPS certificate for: issued
    /// from the Remote access page, or seen working by a start. Remote access is turned on only
    /// for one of these.
    pub certificates: Vec<String>,
    /// Remote mode: other Agenttys this app connected to, newest first. Only addresses and names;
    /// each one's sign-in is in the credential store, and the web password is never kept.
    pub servers: Vec<RemoteServer>,
    /// Where remote mode opens: asked each time, in the window it is started from, or in a window
    /// of its own.
    pub mode_window: RemoteModeWindow,
    /// Remote mode: how wide its workspace list is, dragged by its edge.
    pub mode_sidebar_width: f32,
    /// Remote mode: how its workspace list is ordered and filtered.
    pub mode_list: RemoteModeList,
}

/// Remote mode's workspace list, as its options menu sets it. The other computer's own list is
/// not changed by any of it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RemoteModeList {
    /// By name within each group, instead of the order they have there.
    pub by_name: bool,
    pub awake_first: bool,
    pub hide_sleeping: bool,
    /// Leaves out workspaces on `main` / `master`.
    pub hide_default_branch: bool,
    /// The groups folded shut, by name (the newest `MAX_COLLAPSED` of them).
    pub collapsed: Vec<String>,
}

impl RemoteModeList {
    pub const MAX_COLLAPSED: usize = 64;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteModeWindow {
    #[default]
    Ask,
    Same,
    New,
}

/// Another Agentty that remote mode connected to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteServer {
    /// `https://machine.tailnet.ts.net:8743`.
    pub url: String,
    /// Its machine name, as Tailscale calls it.
    pub name: String,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        RemoteSettings {
            feature: true,
            enabled: false,
            https_port: 8743,
            keep_awake: true,
            certificates: Vec::new(),
            servers: Vec::new(),
            mode_window: RemoteModeWindow::Ask,
            mode_sidebar_width: 248.,
            mode_list: RemoteModeList::default(),
        }
    }
}

/// Which chat services get a message, and what. The webhook URLs and the bot token are in the
/// credential store (`agentty_bridge::notify`), never here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChatNotify {
    pub slack: bool,
    pub discord: bool,
    pub telegram: bool,
    /// Telegram chat the bot writes to (a number, or `@channel`).
    pub telegram_chat: String,
    /// Slack with a bot token and a channel instead of a webhook URL.
    #[serde(default)]
    pub slack_bot: bool,
    /// Slack channel the bot writes to (`#general`, `general`, or a channel id).
    #[serde(default)]
    pub slack_channel: String,
    /// Discord with a bot token and a channel id instead of a webhook URL.
    #[serde(default)]
    pub discord_bot: bool,
    /// Discord channel id the bot writes to (the API posts to an id, not a name).
    #[serde(default)]
    pub discord_channel: String,
    /// Also when an agent finishes (by default only when one needs an answer).
    pub on_finish: bool,
    /// Include what the agent asks (the command, the question). Off: only who and where.
    pub details: bool,
    /// Also while that session is on screen in Agentty: the window can be up while the user works
    /// on it from elsewhere (remote desktop, another room).
    pub when_in_view: bool,
}

impl ChatNotify {
    /// How this channel sends: what the user picked for Slack and Discord, and always a bot for
    /// Telegram, which has no webhook form.
    pub fn transport(&self, channel: agentty_bridge::notify::Channel) -> agentty_bridge::notify::Transport {
        use agentty_bridge::notify::{Channel, Transport};
        let bot = match channel {
            Channel::Slack => self.slack_bot,
            Channel::Discord => self.discord_bot,
            Channel::Telegram => true,
        };
        if bot {
            Transport::Bot
        } else {
            Transport::Webhook
        }
    }

    pub fn set_transport(&mut self, channel: agentty_bridge::notify::Channel, transport: agentty_bridge::notify::Transport) {
        use agentty_bridge::notify::{Channel, Transport};
        let bot = transport == Transport::Bot;
        match channel {
            Channel::Slack => self.slack_bot = bot,
            Channel::Discord => self.discord_bot = bot,
            Channel::Telegram => {}
        }
    }

    /// The channel or chat this one writes to, for the transport in use. Empty when none is needed.
    pub fn target(&self, channel: agentty_bridge::notify::Channel) -> String {
        use agentty_bridge::notify::{Channel, Transport};
        if self.transport(channel) == Transport::Webhook {
            return String::new();
        }
        match channel {
            Channel::Slack => self.slack_channel.clone(),
            Channel::Discord => self.discord_channel.clone(),
            Channel::Telegram => self.telegram_chat.clone(),
        }
    }

    pub fn set_target(&mut self, channel: agentty_bridge::notify::Channel, value: String) {
        use agentty_bridge::notify::Channel;
        match channel {
            Channel::Slack => self.slack_channel = value,
            Channel::Discord => self.discord_channel = value,
            Channel::Telegram => self.telegram_chat = value,
        }
    }

    pub fn enabled(&self, channel: agentty_bridge::notify::Channel) -> bool {
        use agentty_bridge::notify::Channel;
        match channel {
            Channel::Slack => self.slack,
            Channel::Discord => self.discord,
            Channel::Telegram => self.telegram,
        }
    }

    pub fn set_enabled(&mut self, channel: agentty_bridge::notify::Channel, on: bool) {
        use agentty_bridge::notify::Channel;
        match channel {
            Channel::Slack => self.slack = on,
            Channel::Discord => self.discord = on,
            Channel::Telegram => self.telegram = on,
        }
    }
}

/// In-app browser preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    /// Page the browser opens with.
    pub home: String,
    /// Panel width in points.
    pub width: f32,
    /// Height of the network panel under the page, in points.
    pub network_height: f32,
    #[serde(deserialize_with = "lenient_search_engine")]
    pub search_engine: SearchEngine,
    pub javascript: bool,
    /// Let pages open windows (pop-ups) without a click.
    pub popups: bool,
    /// Page zoom (1.0 = 100%).
    pub zoom: f32,
    /// Ask sites for their mobile layout.
    pub mobile: bool,
    /// Don't keep cookies, cache or history on disk.
    pub private_mode: bool,
    /// Allow Safari's Web Inspector (Develop menu) to attach.
    pub inspectable: bool,
    /// Give Claude Code / Codex started in Agentty tools to control this browser (MCP).
    pub agent_tools: bool,
    /// A local server started in a tab opens here by itself (only while links open in-app).
    pub auto_open_servers: bool,
    /// Each terminal's tab keeps cookies and sign-ins of its own instead of sharing the browser's.
    #[serde(default)]
    pub separate_sessions: bool,
    /// What to do when a page asks to sign in: offer Chrome's sign-in, use it, or leave it.
    #[serde(deserialize_with = "lenient_chrome_sign_in")]
    pub chrome_sign_in: ChromeSignIn,
    /// The Chrome profile (its folder) to use; `None` looks in all of them, last used first.
    pub chrome_profile: Option<String>,
    /// Terminals' browsers kept running out of sight; beyond it the one seen longest ago is
    /// unloaded (and loads again when its terminal is selected).
    pub background_limit: u32,
    /// Share of this computer's memory (percent) the in-app browser's pages may use; above it the
    /// browsers out of sight are unloaded, oldest first.
    pub memory_limit: u32,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            home: "https://www.agentty.run".into(),
            width: 560.,
            network_height: 260.,
            search_engine: SearchEngine::Google,
            javascript: true,
            popups: false,
            zoom: 1.0,
            mobile: false,
            private_mode: false,
            inspectable: false,
            agent_tools: true,
            auto_open_servers: true,
            separate_sessions: false,
            chrome_sign_in: ChromeSignIn::Ask,
            chrome_profile: None,
            background_limit: 6,
            memory_limit: 30,
        }
    }
}

/// `#[serde(default = "yes")]`: a flag that is on unless the file says otherwise.
fn yes() -> bool {
    true
}

fn default_orch_threads_width() -> f32 {
    230.0
}

fn default_orch_feed_height() -> f32 {
    110.0
}

fn default_db_panel_width() -> f32 {
    crate::workbench::side_panels::DEFAULT_DATABASE_WIDTH
}

fn default_editor_session_width() -> f32 {
    crate::workbench::editor_session::DEFAULT_WIDTH
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            language: Language::System,
            theme: DEFAULT_THEME.into(),
            font_family: String::new(),
            font_size: 13.0,
            line_height: 1.0,
            cursor_shape: CursorShapeSetting::Beam,
            cursor_blink: true,
            letter_spacing: 0.0,
            bold_text: false,
            chat_view: false,
            color_background: None,
            color_foreground: None,
            color_cursor: None,
            color_selection: None,
            padding: 8.0,
            option_as_meta: true,
            scrollback: 10_000,
            sidebar_width: 300.0,
            sidebar_width_wide: 300.0,
            files_panel_width: 300.0,
            plugin_panel_width: crate::workbench::side_panels::DEFAULT_PLUGIN_WIDTH,
            plugin_panel_modes: std::collections::BTreeMap::new(),
            plugin_browser_modes: std::collections::BTreeMap::new(),
            plugin_browser_grants: std::collections::BTreeMap::new(),
            plugin_permission_grants: std::collections::BTreeMap::new(),
            plugin_mcp_off: std::collections::BTreeSet::new(),
            plugin_workspace_panel_width: 380.,
            plugin_workspace_terminal_height: 280.,
            docker_panel_width: crate::workbench::side_panels::DEFAULT_DOCKER_WIDTH,
            db_panel_width: crate::workbench::side_panels::DEFAULT_DATABASE_WIDTH,
            orch_threads_width: default_orch_threads_width(),
            orch_feed_height: default_orch_feed_height(),
            editor_session_width: crate::workbench::editor_session::DEFAULT_WIDTH,
            run_configs: std::collections::BTreeMap::new(),
            run_recent: std::collections::BTreeMap::new(),
            run_log_height: crate::workbench::log_panel::DEFAULT_HEIGHT,
            files_panel_trees_height: 0.0,
            ask_directory: true,
            ask_directory_for_tabs: false,
            recent_dirs: Vec::new(),
            aliases: Vec::new(),
            system_notifications: true,
            notify_when_focused: false,
            notify_answer_requests: true,
            chat_notify: ChatNotify::default(),
            remote: RemoteSettings::default(),
            voice: VoiceSettings::default(),
            menu_bar: true,
            link_opener: LinkOpener::InApp,
            appearance: Appearance::Dark,
            external_editor: ExternalEditor::Auto,
            editor_inline_problems: true,
            editor_complete_while_typing: true,
            editor_hover_types: true,
            editor_sticky_scroll: true,
            editor_format_on_save: false,
            lsp_disabled: Vec::new(),
            lsp_trusted_builds: Vec::new(),
            browser: BrowserSettings::default(),
            favorite_sessions: Vec::new(),
            group_sessions: true,
            pinned_plugins: Vec::new(),
            pin_sidebar_plugins: false,
            resume_bar: true,
            agent_bar: true,
            agent_bar_position: crate::hud::HudPosition::default(),
            hud: crate::hud::default_layout(),
            idea_mode: true,
            confirm_close: true,
            ask_remove_trees: true,
            trash_retention_days: crate::workbench::TRASH_RETENTION_DAYS,
            auto_worktree: true,
            agent_tasks: true,
            orchestration: true,
            orchestration_profile: OrchestrationProfile::default(),
            orchestration_helpers_off: Vec::new(),
            orchestration_folder: None,
            orchestration_confirm_plan: true,
            orchestration_in_tab: false,
            shortcuts: Default::default(),
            agent_guide: true,
            always_bypass: false,
            stop_servers_on_close: true,
            advisor: AdvisorChoice::Inherit,
            advisor_status: false,
            hidden_agents: Vec::new(),
            harness_detect: true,
            harness_patterns: Vec::new(),
            harness_submit: true,
            harness_agent: HarnessAgent::Auto,
            board: BoardSettings::default(),
            analytics: true,
            compact_workspaces: false,
            card_subagents: true,
            card_activity: true,
            sort_finished_to_top: false,
            workspace_search_bar: true,
            bots_enabled: true,
            bots_folded: false,
            workspace_list: WorkspaceListOptions::default(),
            unified_header: true,
            prevent_sleep: false,
            prevent_sleep_hours: 0,
            prevent_sleep_until: 0,
            prevent_sleep_agents: false,
            setup_check_shown: false,
            onboarding_done: false,
            tips_seen: Vec::new(),
            update_later_version: String::new(),
            update_later_until: 0,
            default_app_dismissed: Vec::new(),
        }
    }
}

impl Settings {
    /// Longest "Prevent sleep" time that can be set, in hours.
    pub const PREVENT_SLEEP_MAX_HOURS: u32 = 72;

    /// Turns "Prevent sleep" on or off; a timed one counts from now.
    pub fn set_prevent_sleep(&mut self, on: bool, now: u64) {
        self.prevent_sleep = on;
        if on {
            self.prevent_sleep_agents = false;
        }
        self.prevent_sleep_until = if on && self.prevent_sleep_hours > 0 { now + u64::from(self.prevent_sleep_hours) * 3600 } else { 0 };
    }

    /// "Always" (0) or a number of hours; while it is on, the new time counts from now.
    pub fn set_prevent_sleep_hours(&mut self, hours: u32, now: u64) {
        self.prevent_sleep_hours = hours.min(Self::PREVENT_SLEEP_MAX_HOURS);
        let on = self.prevent_sleep;
        self.set_prevent_sleep(on, now);
    }

    /// Which of the three ways to handle sleep is chosen (the status bar's menu).
    pub fn sleep_mode(&self) -> SleepMode {
        if self.prevent_sleep {
            SleepMode::On
        } else if self.prevent_sleep_agents {
            SleepMode::Agents
        } else {
            SleepMode::Off
        }
    }

    pub fn set_sleep_mode(&mut self, mode: SleepMode, now: u64) {
        self.set_prevent_sleep(mode == SleepMode::On, now);
        self.prevent_sleep_agents = mode == SleepMode::Agents;
    }

    /// Whether an agent CLI (by id) shows in the launcher, the start page and the palette.
    pub fn agent_enabled(&self, id: &str) -> bool {
        !self.hidden_agents.iter().any(|hidden| hidden == id)
    }

    pub fn set_agent_enabled(&mut self, id: &str, on: bool) {
        self.hidden_agents.retain(|hidden| hidden != id);
        if !on {
            self.hidden_agents.push(id.to_string());
        }
    }

    /// Whether the machine should be kept awake now, given whether an agent is working.
    pub fn keep_awake(&self, agents_working: bool) -> bool {
        self.prevent_sleep || (self.prevent_sleep_agents && agents_working)
    }

    /// Seconds a timed "Prevent sleep" has left; `None` when it is off or always on.
    pub fn prevent_sleep_left(&self, now: u64) -> Option<u64> {
        (self.prevent_sleep && self.prevent_sleep_until > 0).then(|| self.prevent_sleep_until.saturating_sub(now))
    }

    pub fn path() -> PathBuf {
        agentty_bridge::fsutil::data_dir().join("settings.json")
    }

    /// The saved settings, and whether saving over the file is safe. A file that doesn't parse is
    /// copied aside first (see [`set_aside_unreadable`]) and the defaults used; if even the copy
    /// fails, the file is left as it is and not saved over.
    fn load() -> (Self, bool) {
        let path = Self::path();
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
                Ok(settings) => (settings.migrate(), true),
                Err(err) => {
                    eprintln!("agentty: {} could not be read ({err}); using the default settings", path.display());
                    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
                    match set_aside_unreadable(&path, &bytes, &stamp) {
                        Ok(backup) => {
                            eprintln!("agentty: the unreadable settings were kept as {}", backup.display());
                            (Settings::default(), true)
                        }
                        Err(err) => {
                            eprintln!("agentty: could not keep a copy of {} ({err}); not saving over it", path.display());
                            (Settings::default(), false)
                        }
                    }
                }
            },
            Err(_) => (Settings::default(), true),
        }
    }

    fn migrate(mut self) -> Self {
        if self.settings_version < 2 {
            // v2: Ghostty-like defaults. Line height became a multiple of the font's natural height.
            if self.theme == LEGACY_DEFAULT_THEME {
                self.theme = DEFAULT_THEME.into();
            }
            self.line_height = 1.0;
        }
        if self.settings_version < 3 {
            // v3: the cursor is a bar. A settings file always carries every field, so a block here
            // is the old default rather than a choice — anyone who picked a shape picked one of the
            // other two, and keeps it.
            if self.cursor_shape == CursorShapeSetting::Block {
                self.cursor_shape = CursorShapeSetting::Beam;
            }
        }
        if self.settings_version < 4 {
            // v4: the font is empty until the user picks one, so the default can follow the
            // language (D2Coding in Korean, when installed). The bundled font was the one default
            // there was, so still holding it means it was never changed.
            if self.font_family == BUNDLED_FONT {
                self.font_family.clear();
            }
        }
        if self.settings_version < 5 {
            // v5: the status bar shows local server ports by default. They were hidden until turned
            // on, so a saved "hidden" was almost always the old default rather than a choice.
            for entry in self.hud.iter_mut().filter(|e| e.item == crate::hud::HudItem::Ports) {
                entry.visible = true;
            }
        }
        if self.settings_version < 6 {
            // v6: Option is Meta by default on the Mac, so the terminal's and the agents' Option
            // shortcuts (word moves, Claude Code's model and thinking keys) work. It was off
            // unless turned on, so "off" was the old default rather than a choice.
            self.option_as_meta = true;
        }
        if self.settings_version < 7 && self.pinned_plugins.is_empty() {
            // v7: from three sidebar plugins on, the unpinned ones share one activity-bar item.
            // Whoever had them before kept an icon for each: those are pinned (see
            // `workbench::pin_installed_sidebar_plugins`).
            self.pin_sidebar_plugins = true;
        }
        self.settings_version = SETTINGS_VERSION;
        self
    }

    pub fn remember_dir(&mut self, dir: PathBuf) {
        self.recent_dirs.retain(|d| d != &dir);
        self.recent_dirs.insert(0, dir);
        self.recent_dirs.truncate(10);
    }
}

/// Keeps a copy of a settings file that doesn't parse as `settings.json.bak-<stamp>` (`0600`) next
/// to it, before the defaults are saved over it: a hand edit with a typo shouldn't cost the user
/// every setting.
fn set_aside_unreadable(path: &std::path::Path, bytes: &[u8], stamp: &str) -> std::io::Result<PathBuf> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".bak-{stamp}"));
    let backup = path.with_file_name(name);
    agentty_bridge::fsutil::write_private(&backup, bytes)?;
    Ok(backup)
}

pub struct SettingsStore {
    pub settings: Settings,
    /// Bumped on every change, so views can react to "settings were updated".
    pub revision: u64,
    pub themes: Vec<TerminalTheme>,
    /// The chosen theme with the user's own colour replacements applied. Everything draws from
    /// this, so a replaced colour reaches the terminals, the preview and the panels alike.
    composed: TerminalTheme,
    /// Windows that changed some of [`WINDOW_KEYS`] for themselves, by slot.
    windows: std::collections::HashMap<usize, WindowLayer>,
}

/// The narrowest the sidebar is dragged, and the width the mini layout sets it to.
pub const SIDEBAR_MIN_WIDTH: f32 = 180.;
/// The widest the sidebar is dragged.
pub const SIDEBAR_MAX_WIDTH: f32 = 640.;
/// A sidebar narrower than this lists its workspaces in the mini layout: the cards' lines no
/// longer fit, so each card says less and says it whole.
pub const SIDEBAR_MINI_BELOW: f32 = 270.;

/// How the workspace list draws its cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardLayout {
    /// Every line: branch, folder, pull request, agents, ports.
    Cards,
    /// The name alone, for a list of many.
    Compact,
    /// Two short lines made for a narrow sidebar.
    Mini,
}

impl Settings {
    /// Whether the sidebar is narrow enough for the mini layout.
    pub fn sidebar_mini(&self) -> bool {
        self.sidebar_width < SIDEBAR_MINI_BELOW
    }

    /// The layout the cards are drawn in: mini follows the sidebar's width, whichever of the other
    /// two was picked.
    pub fn card_layout(&self) -> CardLayout {
        match (self.sidebar_mini(), self.compact_workspaces) {
            (true, _) => CardLayout::Mini,
            (false, true) => CardLayout::Compact,
            (false, false) => CardLayout::Cards,
        }
    }

    /// Picks a layout from the list's options. Mini is a width: picking it narrows the sidebar,
    /// and picking another one from there widens it back to where it was. Dragging the sidebar's
    /// edge does the same without coming through here.
    pub fn set_card_layout(&mut self, layout: CardLayout) {
        let mini = self.sidebar_mini();
        match layout {
            CardLayout::Mini => {
                if !mini {
                    self.sidebar_width_wide = self.sidebar_width;
                    self.sidebar_width = SIDEBAR_MIN_WIDTH;
                }
            }
            CardLayout::Cards | CardLayout::Compact => {
                self.compact_workspaces = layout == CardLayout::Compact;
                if mini {
                    self.sidebar_width = self.sidebar_width_wide.clamp(SIDEBAR_MINI_BELOW, SIDEBAR_MAX_WIDTH);
                }
            }
        }
    }
}

/// Settings each window may keep for itself: how its own sidebar, list and panels look. Window 0
/// (the main window) sets them for every window; another window that changes one keeps its value,
/// and follows the main window in the rest. What the terminals draw (font, theme) is the same in
/// every window: a terminal can move from one window to another.
pub const WINDOW_KEYS: &[&str] = &[
    "workspaceList",
    "compactWorkspaces",
    "cardSubagents",
    "cardActivity",
    "sortFinishedToTop",
    "workspaceSearchBar",
    "unifiedHeader",
    "sidebarWidth",
    "sidebarWidthWide",
    "filesPanelWidth",
    "filesPanelTreesHeight",
    "pluginPanelWidth",
    "dockerPanelWidth",
    "dbPanelWidth",
    "runLogHeight",
    "editorSessionWidth",
];

/// A window's own values of [`WINDOW_KEYS`] (as stored, by key), and the settings it reads: the
/// common ones with those put in.
struct WindowLayer {
    overrides: serde_json::Map<String, serde_json::Value>,
    effective: Settings,
}

/// `common` with a window's own values put in. A setting made of several (the workspace list's
/// grouping, sort and filters) is kept field by field: the window keeps the fields it changed and
/// follows the main window in the others.
fn layered(common: &Settings, overrides: &serde_json::Map<String, serde_json::Value>) -> Settings {
    if overrides.is_empty() {
        return common.clone();
    }
    let mut json = serde_json::to_value(common).unwrap_or_default();
    if let Some(map) = json.as_object_mut() {
        for (key, value) in overrides {
            match (map.get_mut(key), value) {
                (Some(serde_json::Value::Object(fields)), serde_json::Value::Object(own)) => {
                    fields.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                _ => {
                    map.insert(key.clone(), value.clone());
                }
            }
        }
    }
    let mut layered: Settings = serde_json::from_value(json).unwrap_or_else(|_| common.clone());
    // Not in the file, so not in the JSON either.
    layered.pin_sidebar_plugins = common.pin_sidebar_plugins;
    layered
}

/// A change a window other than the main one made, from `before` to `after` (both as that window
/// reads them): its window settings go into `overrides` (field by field for a setting made of
/// several), and what is left, everyone's settings, is returned.
fn split_window_change(
    overrides: &mut serde_json::Map<String, serde_json::Value>,
    before: &Settings,
    after: &Settings,
) -> Vec<(String, serde_json::Value)> {
    let before_json = serde_json::to_value(before).unwrap_or_default();
    let mut common = Vec::new();
    for (key, value) in changed_keys(before, after) {
        if !WINDOW_KEYS.contains(&key.as_str()) {
            common.push((key, value));
            continue;
        }
        match (before_json.get(&key), &value) {
            (Some(serde_json::Value::Object(old)), serde_json::Value::Object(new)) => {
                let entry = overrides.entry(key).or_insert_with(|| serde_json::Value::Object(Default::default()));
                if !entry.is_object() {
                    *entry = serde_json::Value::Object(Default::default());
                }
                if let Some(own) = entry.as_object_mut() {
                    own.extend(new.iter().filter(|(k, v)| old.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())));
                }
            }
            _ => {
                overrides.insert(key, value);
            }
        }
    }
    common
}

/// How many settings `overrides` holds, a setting made of several counting each field.
fn override_count(overrides: &serde_json::Map<String, serde_json::Value>) -> usize {
    overrides.values().map(|v| v.as_object().map_or(1, |fields| fields.len().max(1))).sum()
}

/// The top-level keys whose values differ between `before` and `after`, with the new values.
fn changed_keys(before: &Settings, after: &Settings) -> Vec<(String, serde_json::Value)> {
    let (serde_json::Value::Object(before), serde_json::Value::Object(after)) =
        (serde_json::to_value(before).unwrap_or_default(), serde_json::to_value(after).unwrap_or_default())
    else {
        return Vec::new();
    };
    after.into_iter().filter(|(key, value)| before.get(key) != Some(value)).collect()
}

impl Global for SettingsStore {}

impl SettingsStore {
    pub fn init(cx: &mut App) {
        let (settings, may_save) = Settings::load();
        let themes = load_themes();
        let composed = SettingsStore::compose(&settings, &themes);
        let store = SettingsStore { settings, revision: 0, themes, composed, windows: Default::default() };
        if may_save {
            let _ = store.save();
        }
        if let Err(err) = crate::shell_integration::write_files(&store.settings.aliases, store.settings.always_bypass) {
            eprintln!("agentty: shell integration unavailable: {err:#}");
        }
        if let Err(err) = crate::agent_guide::write_files() {
            eprintln!("agentty: agent guide unavailable: {err:#}");
        }
        apply_wakelock(&store.settings);
        cx.set_global(store);
    }

    fn save(&self) -> anyhow::Result<()> {
        // Private (0600) from creation and replaced atomically: it names projects, folders and
        // connected services.
        agentty_bridge::fsutil::write_private(&Settings::path(), &serde_json::to_vec_pretty(&self.settings)?)?;
        Ok(())
    }

    /// The chosen theme, with every colour the user replaced put in.
    fn compose(settings: &Settings, themes: &[TerminalTheme]) -> TerminalTheme {
        let mut theme = themes.iter().find(|t| t.name == settings.theme).unwrap_or(&themes[0]).clone();
        for (slot, replacement) in [
            (&mut theme.background, settings.color_background),
            (&mut theme.foreground, settings.color_foreground),
            (&mut theme.cursor, settings.color_cursor),
            (&mut theme.selection, settings.color_selection),
        ] {
            if let Some(color) = replacement {
                *slot = color;
            }
        }
        theme
    }

    pub fn theme(&self) -> &TerminalTheme {
        &self.composed
    }

    /// Every window's settings again, after the common ones changed.
    fn refresh_windows_layers(&mut self) {
        for layer in self.windows.values_mut() {
            layer.effective = layered(&self.settings, &layer.overrides);
        }
    }
}

/// Read from the settings file (launch specs are built without an `App`).
pub fn browser_tools_enabled() -> bool {
    std::fs::read(Settings::path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .is_none_or(|s| s.browser.agent_tools && s.in_app_browser())
}

/// Plugins whose MCP connection the user turned off, read from the settings file like
/// [`browser_tools_enabled`] (for launching agents, where there is no `App`).
pub fn plugin_mcp_off() -> std::collections::BTreeSet<String> {
    std::fs::read(Settings::path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .map(|s| s.plugin_mcp_off)
        .unwrap_or_default()
}

/// [`Settings::in_app_browser`], read from the settings file like [`browser_tools_enabled`].
pub fn in_app_browser_enabled() -> bool {
    std::fs::read(Settings::path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).is_none_or(|s| s.in_app_browser())
}

/// The language shown (`en`, `ko`, …), read from the settings file like [`browser_tools_enabled`].
pub fn language_code() -> &'static str {
    std::fs::read(Settings::path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).map_or("en", |s| s.language.code())
}

/// Whether agents get Agentty's guide, read from the settings file like [`browser_tools_enabled`].
pub fn agent_guide_enabled() -> bool {
    std::fs::read(Settings::path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).is_none_or(|s| s.agent_guide)
}

/// Whether new Claude Code / Codex tabs skip permission prompts, read from the settings file like
/// [`browser_tools_enabled`]. Unreadable settings mean off: asking is the safe side.
pub fn always_bypass() -> bool {
    std::fs::read(Settings::path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).is_some_and(|s| s.always_bypass)
}

/// The advisor for new Claude tabs, read from the settings file like [`browser_tools_enabled`].
pub fn advisor_default() -> AdvisorChoice {
    std::fs::read(Settings::path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .map_or_else(AdvisorChoice::default, |s| s.advisor)
}

impl Settings {
    /// Whether the in-app browser is on for the user and the agents. With links set to open in the
    /// external browser it is off altogether: no panel, no terminal tabs, no agent tools. Plugins'
    /// own pages (`plugin_browser`) are theirs and keep working.
    pub fn in_app_browser(&self) -> bool {
        self.link_opener == LinkOpener::InApp
    }
}

pub fn settings(cx: &App) -> &Settings {
    &cx.global::<SettingsStore>().settings
}

/// The settings window `slot` reads: the common ones, with what that window changed for itself.
pub fn window_settings(cx: &App, slot: usize) -> &Settings {
    let store = cx.global::<SettingsStore>();
    store.windows.get(&slot).map_or(&store.settings, |layer| &layer.effective)
}

/// What window `slot` changed for itself, as its layout file keeps it.
pub fn window_overrides(cx: &App, slot: usize) -> serde_json::Map<String, serde_json::Value> {
    cx.global::<SettingsStore>().windows.get(&slot).map(|layer| layer.overrides.clone()).unwrap_or_default()
}

/// How many settings window `slot` keeps for itself.
pub fn window_override_count(cx: &App, slot: usize) -> usize {
    cx.global::<SettingsStore>().windows.get(&slot).map_or(0, |layer| override_count(&layer.overrides))
}

/// Puts back what window `slot` had changed for itself (read from its layout file). Keys that are
/// not window settings (a file edited by hand, a later version) are left out; the main window has
/// none, its changes being everyone's.
pub fn set_window_overrides(cx: &mut App, slot: usize, overrides: serde_json::Map<String, serde_json::Value>) {
    let overrides: serde_json::Map<_, _> = overrides.into_iter().filter(|(key, _)| WINDOW_KEYS.contains(&key.as_str())).collect();
    cx.update_global::<SettingsStore, _>(|store, _| {
        if slot == 0 || overrides.is_empty() {
            store.windows.remove(&slot);
        } else {
            let effective = layered(&store.settings, &overrides);
            store.windows.insert(slot, WindowLayer { overrides, effective });
        }
        store.revision += 1;
    });
    cx.refresh_windows();
}

/// Window `slot` follows the common settings again in everything.
pub fn reset_window_settings(cx: &mut App, slot: usize) {
    set_window_overrides(cx, slot, serde_json::Map::new());
}

/// A change made in window `slot`. In the main window it is everyone's, as [`update_settings`];
/// in another one, a window setting ([`WINDOW_KEYS`]) changes for that window only, and anything
/// else for every window. `save` false is a drag in progress: nothing is written until it ends
/// (with `update_settings(cx, |_| {})` and the window's layout saved).
pub fn update_window_settings(cx: &mut App, slot: usize, save: bool, change: impl FnOnce(&mut Settings)) {
    if slot == 0 {
        if save {
            return update_settings(cx, change);
        }
        cx.update_global::<SettingsStore, _>(|store, _| {
            change(&mut store.settings);
            store.refresh_windows_layers();
        });
        return;
    }
    let before = window_settings(cx, slot).clone();
    let mut after = before.clone();
    change(&mut after);
    let mut overrides = window_overrides(cx, slot);
    let previous = overrides.clone();
    let common = split_window_change(&mut overrides, &before, &after);
    if overrides != previous {
        cx.update_global::<SettingsStore, _>(|store, _| {
            let effective = layered(&store.settings, &overrides);
            store.windows.insert(slot, WindowLayer { overrides, effective });
            store.revision += 1;
        });
    }
    if common.is_empty() {
        if save {
            cx.refresh_windows();
        }
        return;
    }
    let patch = move |settings: &mut Settings| {
        let mut json = serde_json::to_value(&*settings).unwrap_or_default();
        if let Some(map) = json.as_object_mut() {
            map.extend(common);
        }
        if let Ok(mut patched) = serde_json::from_value::<Settings>(json) {
            patched.pin_sidebar_plugins = settings.pin_sidebar_plugins;
            *settings = patched;
        }
    };
    if save {
        update_settings(cx, patch);
    } else {
        cx.update_global::<SettingsStore, _>(|store, _| {
            patch(&mut store.settings);
            store.refresh_windows_layers();
        });
    }
}

pub fn terminal_theme(cx: &App) -> &TerminalTheme {
    cx.global::<SettingsStore>().theme()
}

/// Applies a change, persists it and repaints every window.
/// Seconds since the Unix epoch, for settings that remember a moment.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether an agent is working in any window, as last counted ([`set_agents_working`]).
static AGENTS_WORKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Takes or lets go of the sleep lock as the settings and the agents' work call for.
pub fn apply_wakelock(settings: &Settings) {
    crate::platform::wakelock::set(settings.keep_awake(AGENTS_WORKING.load(std::sync::atomic::Ordering::Relaxed)));
}

/// Called with the count of working agents across windows; holds the lock while one works when
/// "Prevent sleep" is set to agents.
pub fn set_agents_working(working: bool, cx: &App) {
    if AGENTS_WORKING.swap(working, std::sync::atomic::Ordering::Relaxed) != working {
        apply_wakelock(settings(cx));
    }
}

/// Turns a timed "Prevent sleep" off once its time is up — also when that happened while Agentty
/// was closed — and keeps the time left on screen fresh. Checked every 30 seconds.
pub fn start_prevent_sleep_timer(cx: &mut App) {
    cx.spawn(async move |cx| loop {
        cx.update(|cx| {
            let now = unix_now();
            match settings(cx).prevent_sleep_left(now) {
                Some(0) => update_settings(cx, move |s| s.set_prevent_sleep(false, now)),
                Some(_) => cx.refresh_windows(),
                None => {}
            }
        });
        cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
    })
    .detach();
}

pub fn update_settings(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    cx.update_global::<SettingsStore, _>(|store, _| {
        let wrappers_before = (store.settings.aliases.clone(), store.settings.always_bypass);
        change(&mut store.settings);
        store.composed = SettingsStore::compose(&store.settings, &store.themes);
        store.refresh_windows_layers();
        store.revision += 1;
        let _ = store.save();
        if (&store.settings.aliases, store.settings.always_bypass) != (&wrappers_before.0, wrappers_before.1) {
            let _ = crate::shell_integration::write_files(&store.settings.aliases, store.settings.always_bypass);
        }
        apply_wakelock(&store.settings);
    });
    apply_appearance(cx);
    cx.refresh_windows();
}

/// Draws the chrome as the appearance setting says: the colours (`theme::set_light`) and AppKit's
/// own parts. Called at start, after every settings change, and when the system switches between
/// light and dark (which only matters while the setting follows the system).
pub fn apply_appearance(cx: &mut App) {
    let system = cx.window_appearance();
    apply_appearance_with(system, cx);
}

/// `apply_appearance` with the system's appearance already known. A window's appearance observer
/// passes the window's own: on Wayland it runs while gpui still holds the platform client, and
/// asking the app (`cx.window_appearance()`) from there panics with "RefCell already borrowed".
pub fn apply_appearance_with(system: gpui::WindowAppearance, cx: &mut App) {
    let appearance = settings(cx).appearance;
    crate::native::set_app_appearance(match appearance {
        Appearance::System => None,
        Appearance::Dark => Some(false),
        Appearance::Light => Some(true),
    });
    let light = match appearance {
        Appearance::Light => true,
        Appearance::Dark => false,
        Appearance::System => matches!(system, gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight),
    };
    if crate::theme::set_light(light) {
        cx.refresh_windows();
    }
}

/// Puts settings from elsewhere in place of the ones in use (an imported configuration, or another
/// computer's through sync): migrated like a file read at start, saved, and every window repainted.
/// Imported themes are read again first, so a theme that came with them can be the chosen one.
pub fn replace_settings(cx: &mut App, value: serde_json::Value) -> anyhow::Result<()> {
    let settings = serde_json::from_value::<Settings>(value)?.migrate();
    cx.update_global::<SettingsStore, _>(|store, _| {
        let wrappers_before = (store.settings.aliases.clone(), store.settings.always_bypass);
        store.settings = settings;
        store.themes = load_themes();
        store.composed = SettingsStore::compose(&store.settings, &store.themes);
        store.refresh_windows_layers();
        store.revision += 1;
        let _ = store.save();
        if (&store.settings.aliases, store.settings.always_bypass) != (&wrappers_before.0, wrappers_before.1) {
            let _ = crate::shell_integration::write_files(&store.settings.aliases, store.settings.always_bypass);
        }
        apply_wakelock(&store.settings);
        agentty_bridge::voice::set_preferred_model(store.settings.voice.model.as_deref());
    });
    crate::remote::refresh_voice(cx);
    apply_appearance(cx);
    cx.refresh_windows();
    Ok(())
}

pub fn reload_themes(cx: &mut App) {
    cx.update_global::<SettingsStore, _>(|store, _| {
        store.themes = load_themes();
        store.composed = SettingsStore::compose(&store.settings, &store.themes);
    });
    cx.refresh_windows();
}

#[cfg(test)]
mod browser_settings_tests {
    use super::*;

    #[test]
    fn an_unreadable_settings_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("agentty-settings-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{ \"theme\": ").unwrap();
        let backup = set_aside_unreadable(&path, b"{ \"theme\": ", "20261010-120000").unwrap();
        assert_eq!(backup, dir.join("settings.json.bak-20261010-120000"));
        assert_eq!(std::fs::read(&backup).unwrap(), b"{ \"theme\": ");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_font_is_only_chosen_for_someone_who_did_not_pick_one() {
        // macOS in Korean with D2Coding installed gets it; anyone else, or without it, the bundled font.
        assert_eq!(default_font_for(true, Language::Ko, true), KOREAN_FONT);
        assert_eq!(default_font_for(true, Language::Ko, false), BUNDLED_FONT);
        assert_eq!(default_font_for(true, Language::En, true), BUNDLED_FONT);
        assert_eq!(default_font_for(true, Language::Ja, true), BUNDLED_FONT);
        // Windows and Linux always get the bundled font: D2Coding breaks PowerShell's glyphs.
        assert_eq!(default_font_for(false, Language::Ko, true), BUNDLED_FONT);

        // A fresh install has picked nothing.
        assert!(Settings::default().font_family.is_empty());
        // The old default was the only value there was: holding it means it was never changed.
        let old = |font: &str| Settings { settings_version: 3, font_family: font.into(), ..Settings::default() }.migrate();
        assert_eq!(old(BUNDLED_FONT).font_family, "");
        // A font someone picked stays theirs, D2Coding included.
        assert_eq!(old("D2Coding").font_family, "D2Coding");
        assert_eq!(old("Menlo").font_family, "Menlo");
        // Once migrated, picking the bundled font again is a choice, and it is kept.
        let current = Settings { font_family: BUNDLED_FONT.into(), ..Settings::default() }.migrate();
        assert_eq!(current.font_family, BUNDLED_FONT);
    }

    #[test]
    fn server_ports_show_in_the_status_bar_by_default() {
        let ports = |s: &Settings| s.hud.iter().find(|e| e.item == crate::hud::HudItem::Ports).map(|e| e.visible);
        assert_eq!(ports(&Settings::default()), Some(true));
        // Saved hidden by an older version: shown after the upgrade.
        let mut old = Settings { settings_version: 4, ..Settings::default() };
        old.hud.iter_mut().for_each(|e| e.visible = e.item != crate::hud::HudItem::Ports || e.item.required());
        assert_eq!(ports(&old.migrate()), Some(true));
        // Hidden once this version is in use: a choice, kept.
        let mut current = Settings::default().migrate();
        current.hud.iter_mut().filter(|e| e.item == crate::hud::HudItem::Ports).for_each(|e| e.visible = false);
        assert_eq!(ports(&current.migrate()), Some(false));
    }

    #[test]
    fn option_is_meta_by_default() {
        assert!(Settings::default().option_as_meta);
        let old = Settings { settings_version: 5, option_as_meta: false, ..Settings::default() };
        assert!(old.migrate().option_as_meta);
        // Turned off once this version is in use: a choice, kept.
        let current = Settings { option_as_meta: false, ..Settings::default().migrate() };
        assert!(!current.migrate().option_as_meta);
    }

    #[test]
    fn an_upgrade_pins_the_sidebar_plugins_it_had() {
        assert!(!Settings::default().migrate().pin_sidebar_plugins, "a new installation groups from the start");
        assert!(Settings { settings_version: 6, ..Settings::default() }.migrate().pin_sidebar_plugins);
        // A pinned list already saved is a choice, kept.
        let chosen = Settings { settings_version: 6, pinned_plugins: vec!["example".into()], ..Settings::default() };
        assert!(!chosen.migrate().pin_sidebar_plugins);
    }

    #[test]
    fn sleep_modes_are_one_of_three() {
        let mut s = Settings::default();
        assert_eq!(s.sleep_mode(), SleepMode::Off);
        assert!(!s.keep_awake(true));
        s.set_sleep_mode(SleepMode::Agents, 100);
        assert_eq!(s.sleep_mode(), SleepMode::Agents);
        // Only while an agent works.
        assert!(s.keep_awake(true) && !s.keep_awake(false));
        s.set_sleep_mode(SleepMode::On, 100);
        assert_eq!((s.sleep_mode(), s.prevent_sleep_agents), (SleepMode::On, false));
        assert!(s.keep_awake(false));
        // A timed "On" running out turns it off, not back to agents.
        s.set_prevent_sleep(false, 200);
        assert_eq!(s.sleep_mode(), SleepMode::Off);
    }

    #[test]
    fn agents_turned_off_are_remembered_once() {
        let mut s = Settings::default();
        assert!(s.agent_enabled("codex"));
        s.set_agent_enabled("codex", false);
        s.set_agent_enabled("codex", false);
        assert_eq!(s.hidden_agents, ["codex"]);
        assert!(!s.agent_enabled("codex") && s.agent_enabled("claude"));
        s.set_agent_enabled("codex", true);
        assert!(s.hidden_agents.is_empty());
        // Missing from an older settings file: every agent shows, the advisor chip and agent-only sleep are off.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.hidden_agents.is_empty() && !old.advisor_status && !old.prevent_sleep_agents);
    }

    #[test]
    fn timed_prevent_sleep_counts_from_when_it_is_turned_on() {
        let mut s = Settings::default();
        // Always by default.
        assert_eq!(s.prevent_sleep_hours, 0);
        s.set_prevent_sleep(true, 1_000);
        assert_eq!((s.prevent_sleep_until, s.prevent_sleep_left(1_000)), (0, None));
        // Two hours, while on: counts from now.
        s.set_prevent_sleep_hours(2, 5_000);
        assert_eq!(s.prevent_sleep_until, 5_000 + 7_200);
        assert_eq!(s.prevent_sleep_left(6_000), Some(6_200));
        assert_eq!(s.prevent_sleep_left(20_000), Some(0));
        // Off and on again: a fresh two hours.
        s.set_prevent_sleep(false, 7_000);
        assert_eq!((s.prevent_sleep_until, s.prevent_sleep_left(7_000)), (0, None));
        s.set_prevent_sleep(true, 9_000);
        assert_eq!(s.prevent_sleep_until, 9_000 + 7_200);
        // Back to always.
        s.set_prevent_sleep_hours(0, 9_500);
        assert_eq!(s.prevent_sleep_until, 0);
        // Hours are capped.
        s.set_prevent_sleep_hours(500, 0);
        assert_eq!(s.prevent_sleep_hours, Settings::PREVENT_SLEEP_MAX_HOURS);
    }

    #[test]
    fn system_language_codes() {
        assert_eq!(Language::from_code("ko-KR"), Language::Ko);
        assert_eq!(Language::from_code("ja"), Language::Ja);
        assert_eq!(Language::from_code("zh-Hans-CN"), Language::Zh);
        assert_eq!(Language::from_code("de-CH"), Language::De);
        assert_eq!(Language::from_code("fr-FR"), Language::En);
        assert_eq!(Language::from_code(""), Language::En);
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.language, Language::System);
    }

    #[test]
    fn removed_search_engine_falls_back() {
        let parsed: BrowserSettings = serde_json::from_str(r#"{"searchEngine":"naver","zoom":1.2}"#).unwrap();
        assert_eq!((parsed.search_engine, parsed.zoom), (SearchEngine::Google, 1.2));
        let parsed: BrowserSettings = serde_json::from_str(r#"{"searchEngine":"bing"}"#).unwrap();
        assert_eq!(parsed.search_engine, SearchEngine::Bing);
    }

    /// Every key the configuration export treats as this computer's own is a real settings key,
    /// so renaming a field cannot quietly start exporting (or overwriting) it.
    #[test]
    fn device_settings_name_real_fields() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        let map = value.as_object().unwrap();
        for key in agentty_bridge::backup::DEVICE_SETTINGS {
            assert!(map.contains_key(*key), "{key} is not a settings field");
        }
    }
}

#[cfg(test)]
mod window_settings_tests {
    use super::*;

    #[test]
    fn a_window_reads_its_own_values_over_the_common_ones() {
        let common = Settings { compact_workspaces: false, sidebar_width: 260., font_size: 13., ..Settings::default() };
        let mut overrides = serde_json::Map::new();
        overrides.insert("compactWorkspaces".into(), serde_json::json!(true));
        let window = layered(&common, &overrides);
        assert!(window.compact_workspaces);
        // Everything it did not change is the common value.
        assert_eq!(window.sidebar_width, 260.);
        assert_eq!(window.font_size, 13.);
        assert!(!layered(&common, &serde_json::Map::new()).compact_workspaces);
    }

    #[test]
    fn only_the_keys_a_change_touched_are_reported() {
        let before = Settings::default();
        let mut after = before.clone();
        after.workspace_list.grouping = WorkspaceGrouping::Project;
        after.font_size = before.font_size + 1.;
        let mut keys: Vec<String> = changed_keys(&before, &after).into_iter().map(|(key, _)| key).collect();
        keys.sort();
        assert_eq!(keys, ["fontSize", "workspaceList"]);
        assert!(changed_keys(&before, &before).is_empty());
    }

    #[test]
    fn a_window_change_keeps_window_settings_and_passes_the_rest_on() {
        let before = Settings::default();
        let mut after = before.clone();
        after.compact_workspaces = !before.compact_workspaces;
        after.sidebar_width = 333.;
        after.font_size = before.font_size + 2.;
        let mut overrides = serde_json::Map::new();
        let common = split_window_change(&mut overrides, &before, &after);
        let common_keys: Vec<&str> = common.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(common_keys, ["fontSize"]);
        assert_eq!(overrides.get("compactWorkspaces"), Some(&serde_json::json!(after.compact_workspaces)));
        assert_eq!(overrides.get("sidebarWidth"), Some(&serde_json::json!(333.0)));
        assert_eq!(override_count(&overrides), 2);
        // Read back, the window has its two values and the common font.
        let window = layered(&before, &overrides);
        assert_eq!(window.compact_workspaces, after.compact_workspaces);
        assert_eq!(window.sidebar_width, 333.);
        assert_eq!(window.font_size, before.font_size);
    }

    #[test]
    fn a_window_keeps_only_the_list_fields_it_changed() {
        let main = Settings::default();
        let mut mine = main.clone();
        mine.workspace_list.grouping = WorkspaceGrouping::Project;
        let mut overrides = serde_json::Map::new();
        assert!(split_window_change(&mut overrides, &main, &mine).is_empty());
        assert_eq!(overrides.get("workspaceList"), Some(&serde_json::json!({ "grouping": "project" })));
        assert_eq!(override_count(&overrides), 1);

        // The main window changes the sort and a filter: this window follows both and keeps its grouping.
        let mut main_later = main.clone();
        main_later.workspace_list.sort = WorkspaceSort::Name;
        main_later.workspace_list.hide_sleeping = true;
        main_later.workspace_list.grouping = WorkspaceGrouping::None;
        let window = layered(&main_later, &overrides);
        assert_eq!(window.workspace_list.grouping, WorkspaceGrouping::Project);
        assert_eq!(window.workspace_list.sort, WorkspaceSort::Name);
        assert!(window.workspace_list.hide_sleeping);

        // A second field changed in this window joins the first.
        let before = layered(&main_later, &overrides);
        let mut after = before.clone();
        after.workspace_list.hide_plugin_workspaces = true;
        assert!(split_window_change(&mut overrides, &before, &after).is_empty());
        assert_eq!(override_count(&overrides), 2);
        let window = layered(&main_later, &overrides);
        assert!(window.workspace_list.hide_plugin_workspaces);
        assert_eq!(window.workspace_list.grouping, WorkspaceGrouping::Project);
    }

    #[test]
    fn a_whole_list_stored_by_an_earlier_build_still_reads() {
        let common = Settings::default();
        let mut whole = common.workspace_list.clone();
        whole.grouping = WorkspaceGrouping::Project;
        let mut overrides = serde_json::Map::new();
        overrides.insert("workspaceList".into(), serde_json::to_value(&whole).unwrap());
        assert_eq!(layered(&common, &overrides).workspace_list, whole);
    }

    #[test]
    fn a_broken_override_falls_back_to_the_common_settings() {
        let common = Settings { sidebar_width: 280., ..Settings::default() };
        let mut overrides = serde_json::Map::new();
        overrides.insert("sidebarWidth".into(), serde_json::json!("wide"));
        assert_eq!(layered(&common, &overrides).sidebar_width, 280.);
    }

    #[test]
    fn the_mini_layout_is_a_narrow_sidebar() {
        let mut s = Settings { sidebar_width: 320., compact_workspaces: true, ..Settings::default() };
        assert_eq!(s.card_layout(), CardLayout::Compact);
        s.set_card_layout(CardLayout::Mini);
        assert_eq!((s.card_layout(), s.sidebar_width), (CardLayout::Mini, SIDEBAR_MIN_WIDTH));
        // Dragged wider by hand: back to the layout picked before, with nothing else to undo.
        s.sidebar_width = SIDEBAR_MINI_BELOW;
        assert_eq!(s.card_layout(), CardLayout::Compact);
        // Picked from the options instead: the sidebar goes back to the width it had.
        s.sidebar_width = 200.;
        s.set_card_layout(CardLayout::Cards);
        assert_eq!((s.card_layout(), s.sidebar_width), (CardLayout::Cards, 320.));
        // Narrowed by hand and never wide before: still wide enough to leave mini.
        let mut s = Settings { sidebar_width: 190., sidebar_width_wide: 190., ..Settings::default() };
        s.set_card_layout(CardLayout::Compact);
        assert_eq!((s.card_layout(), s.sidebar_width), (CardLayout::Compact, SIDEBAR_MINI_BELOW));
    }

    #[test]
    fn every_window_key_is_a_setting() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        for key in WINDOW_KEYS {
            assert!(json.get(key).is_some(), "{key} is not a settings key");
        }
    }
}
