# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.4.17] - 2026-12-31

### Added
- `agentty run --prompt "…"` starts an agent from a script or a terminal outside Agentty, in the current folder or
  a new worktree (`--worktree`), with the agent of your choice (`--agent`). Agentty shows the prompt and asks first;
  **Always allow** lets later requests start without asking (#321).

### Fixed
- Sign-ins that wait for the browser on a local port (`gcloud auth login`, `az login`, `aws sso login`,
  `firebase login`, …) sometimes failed in an Agentty terminal with "Missing code parameter": Agentty's check for
  dev servers reached the port first. A sign-in command's port is no longer checked, and any new port is left alone
  for a few seconds before it is (#323).
- Windows: the main thread has the same stack size as on macOS and Linux. A development build closed with a stack
  overflow once a workspace had two tabs.

## [0.4.16] - 2026-12-15

### Added
- A workspace card says when another open pull request changes the same files as its own: **Same files as #12**
  under the pull request line, with the files both change on hover and the other pull request a ⌘-click away.
  Pull requests stacked on each other are left out.
- A note on each workspace: **Note** in the card's menu keeps a few lines of your own with it (what to do at the
  end, who asked, which pull request lands first). The card shows the first line, a click opens the rest, and the
  note stays through sleep and a restart. The remote page and remote mode show and edit it too (remote mode by a
  right click on a workspace; it needs this version on the other computer).

### Changed
- After Agentty restarts (quit and opened again, or an update), the workspaces that were running and were worked
  in during the last 72 hours start again by themselves, one after another. Before, only the workspace in front
  did, and the others had to be found and opened. A workspace put to sleep by hand, or left on its closed tab,
  still waits to be opened.

### Fixed
- The approval dialog for a database statement called a `SELECT` a "data change" when it asked about one. It now
  says why a read asks: the function it calls, the word it holds (`INTO`, `FOR UPDATE`, …), or that it could not
  be confirmed as a plain read.
- A workspace opened shortly before Agentty was killed (an update's restart, a crash) is remembered as open, and
  as the one in front.

## [0.4.15] - 2026-12-07

### Added
- Remote mode splits tabs and shows them as they are split: **+** opens a terminal, Claude Code or Codex in a new
  tab, to the right of the focused pane or below it, two buttons beside it split with a terminal in one click,
  and dragging the line between two panes resizes them here. Up to six panes of a tab show at once. Splitting
  needs this version on the other computer too.
- Remote mode shows a terminal's branch in its bar, with a branch menu like the local one: pull, push, the
  repository's branches to search and switch to, and a new branch by name. It needs this version on the other
  computer too.
- Remote mode sends files to the other computer: drop them on a pane, or paste a copied file or image, and the
  path they were saved at there is typed into the terminal or added to the chat message.
- Remote mode's workspace list can be resized by its edge, folds its groups, and has options for sorting by
  name, awake workspaces first, and hiding sleeping workspaces or those on `main` / `master`.

### Changed
- Remote mode is available whether or not this computer's own Remote access feature is in use. When Tailscale
  isn't installed, signed in or connected, the connect page says what is missing and how to fix it.

### Fixed
- Typing over remote access (remote mode, the web page and the mobile apps) echoes sooner, and a terminal that
  prints keeps up more closely.
- Resizing a remote mode window or pane no longer flashes through every size on the way.
- A computer whose terminals are being watched remotely spends far less work on it.

## [0.4.13] - 2026-12-06

### Added
- Remote mode: work in another Agentty from this app. It connects to a computer on the same Tailscale account
  that has Remote access on and shows its groups, workspaces, tabs, split panes, live terminals and chats, in
  this window (switching with local mode) or in a window of its own. Connect to an Agentty found on the account,
  by address, or with a picture of the QR code on that computer's Remote access page. **Settings → Remote mode
  opens** chooses the window.
- An open pull request on a workspace card says what it waits for: failing or running checks, conflicts, changes
  requested, a review, or that it is ready to merge.

### Fixed
- A pane follows its agent to another folder inside the session (a `cd` into a working tree, for example): the
  folder, the branch, the card's pull request and the files panel showed the folder the agent was started in.
- Menus opened near an edge of the window stay inside it: a group's menu at the bottom of the sidebar, a text
  field's right-click menu, the status bar's menus, the account menu, the new-tab menu, the sync and notification
  panels, the Git page's repository and branch menus, and the browser's device list.

## [0.4.12] - 2026-11-26

### Added
- A narrow sidebar lists workspaces in a mini layout: two-line cards (name; state, running subagents, branch or
  folder, last activity) with the rest in a tooltip. **Mini** in the card layout options narrows the sidebar;
  dragging it wider or picking another layout goes back.
- The right-click menu of a plugin's button in the activity bar turns the plugin off (**Disable**) or uninstalls
  it (**Uninstall this plugin**, which asks for a second click), without a trip to the Plugins page.
- Remote access can turn a plugin on or off, for phone apps that offer the switch. Turning one on grants nothing:
  a plugin that asks for permissions still waits for the answer at the Mac.

### Changed
- Workspace search: a workspace whose name or folder name is exactly what was typed comes first, then those whose
  name contains it; those found only in a conversation come last.

### Fixed
- The workspace menu no longer runs off the window's left edge beside a narrow sidebar.

## [0.4.11] - 2026-11-26

### Fixed
- macOS: an update no longer fails with "rejected" on a network that blocks Apple's notarization servers (some
  company networks). The app inside the disk image now carries its own notarization ticket.

## [0.4.10] - 2026-11-25

### Added
- A tab can be given a name of its own: **Rename** in its right-click menu, or a double-click on the tab. The name
  is kept with the layout, in the recently closed tabs and in TODO, and remote access shows it. An empty name goes
  back to the automatic one.
- Keyboard shortcuts can be changed. In **Settings → Keyboard shortcuts**, click a shortcut and press the keys for it;
  if another command has them, the dialog says which one loses them. A shortcut can also be left with no keys, and
  each change can be undone on its own. A **VS Code** preset moves new terminal, splits, pane focus, files and Git
  to the keys Visual Studio Code uses. The menu bar, tooltips, the command palette and the tour show the keys as
  they are now. Text editing keys, ⌘1…⌘9 and the file editor's shortcuts stay as they are.

### Fixed
- Session Flow: a line between two linked sessions leaves the side of its card that faces the other one, instead of
  running round both cards. The two lines of a two-way link run beside each other without crossing, and each has
  its own buttons on it, so it is clear which direction a button acts on.
- Linux, X11: Agentty's windows set `_NET_WM_ICON`, so the window switcher (Alt+Tab) and title bar show Agentty's icon
  instead of a generic one.

## [0.4.9] - 2026-11-23

### Added
- Crash records say more, and more kinds of endings leave one (`crash.log` in the data folder; nothing is sent).
  Linux and macOS: a fault outside Rust's own errors (in a graphics driver, for one) is recorded with its address and
  stack, and so is a signal that ended the app from outside. Every system: a run that was killed, ran out of memory
  or went down with the computer is noticed at the next start and recorded then. Each record says how long the app
  had run, its memory, open files and threads, the system, the session and the graphics device.
- Linux: each pane's program runs in a control group of its own (a systemd scope), so when memory runs short the
  system's low-memory daemon ends the heaviest agent instead of Agentty with every pane.
- What the app's libraries print before giving up (a display server's or graphics layer's error) is kept in
  `stderr.log`, with the run before's in `stderr.prev.log`. The troubleshooting page says where these files are.
- A right-click on a terminal, the file editor's text or a diff gives Copy, Paste and Select All (what applies
  there).
- Text that cannot be selected is copied with a right-click → Copy: errors and notices, run log lines, the in-app
  browser's network details, commit messages and Git errors, a past session's messages, subagent output, database
  results, plugin logs, paths and command lines across the pages.
- ⌘A / Ctrl+A in a chat's text selects all of it that has been shown, and a Word document's paragraphs and tables
  have Copy in their right-click menu (a file that cannot be edited too).
- A program that reads the mouse itself (vim, tmux) gets the right and middle buttons in a terminal; Shift keeps
  them for Agentty's menu and paste.
- A copied file or image pasted into a chat's message box, the idea chat or the orchestrator's goal is attached.
- Windows and Linux: Ctrl+Insert copies and Shift+Insert pastes everywhere, and text fields also take the terminal's
  Ctrl+Shift+C / Ctrl+Shift+V.
- Linux: text selected with the pointer is pasted with a middle click (terminal, text fields, file editor), and a
  copied image pastes into a terminal as a file.

### Fixed
- Linux, X11 (agentty-gpui 0.1.2): typing a Cyrillic, Greek or accented letter through an input method (IBus, Fcitx)
  no longer closes the app. Text an input method sends in a character set of its own (ISO 8859, KS C 5601,
  GB 2312, JIS) is read, and text that cannot be read never ends the app.
- Linux (agentty-gpui 0.1.1): a paste no longer ends the app when it runs out of file descriptors or the display
  server does not take the request, nor does a keymap that cannot be read; on X11, text copied together with a
  picture of it (a spreadsheet's cells) pastes as the text, as on Wayland.
- Orchestration: a plan could stay at "Planning" after the orchestrator had finished it (the spinner still on screen
  when its turn ended was read as new work), and a run could say "Done" while the orchestrator only rested between
  waves. An orchestrator that waits for you (a folder to trust, an approval, a question) is shown as waiting, not as
  planning. An agent of another CLI (Codex, Gemini) run by a Claude Code orchestrator is counted when it starts and
  finishes.
- Linux: Agentty's windows show its icon in the dock and the window switcher instead of a generic one.
- Windows and Linux: Ctrl+C copies a selection in a chat, a diff and the file editor's table view (it took
  Ctrl+Shift+C), and the table view's cut, paste and select all use plain Ctrl as well.
- The Edit menu's Cut, Copy, Paste and Select All work in text fields, the file editor, tables, chats and diffs when
  chosen with the pointer, and Cut cuts in an in-app browser page.
- Linux: a copied image pasted into a terminal, and a file dropped with an odd name, are written to a folder of your
  own that only you can open (`/tmp/agentty-drops-<your user id>`), not to one shared by every user of the computer.
- macOS and Linux: with Agentty started from a terminal, a project's run command no longer hangs before it starts, and
  reading the login shell's PATH no longer stops Agentty.

## [0.4.8] - 2026-11-18

### Added
- The local sessions panel lists sessions by project. A session started in a worktree or a subfolder is listed with
  its repository; runs a plugin started and sessions from temporary folders are groups of their own, after your
  projects. Projects start folded, a button folds or unfolds them all, another switches back to one list by time, and
  a search shows only the projects with a result.
- Sessions that hold the very same conversation show as one row with a count; a click on the count lists them.
- Auto control (macOS): while a Claude Code session is in front, a monitor button in the status bar turns Claude
  Code's built-in computer use on or off for it, so Claude can operate desktop apps such as a messenger or iPhone
  Mirroring. Claude Code still asks you for each app first.
- Settings → Agents → Claude Code has a switch for Claude Code's experimental Code Mode.
- Text fields (a chat's composer, the orchestrator's goal, forms) move, select and delete by word and by line with
  the usual keys of each system (⌥ / ⌘ with the arrows and Backspace on macOS, Ctrl on Windows and Linux), and a
  double or triple click selects the word or the line.

### Fixed
- A line longer than the view can be read to its end: a changed file's diff scrolls sideways (trackpad, Shift+wheel,
  a bar along the bottom, or dragging a selection to the edge), and the file editor shows a bar along the bottom
  while a line is wider than the view.

## [0.4.7] - 2026-11-15

v0.4.5 and v0.4.6 were withdrawn; this release brings their changes (below) together with these fixes.

### Fixed
- macOS: menu-bar menus no longer close right after they are clicked while a Korean, Japanese, Chinese or other
  input-method input source is on.
- Agentty uses much less CPU while idle or in the background: an idle window no longer keeps redrawing, spinners and
  the tour's highlight slow down in an inactive window and stop out of sight, the cursor stops blinking in a window
  in the background, and busy terminals repaint at most 30 times a second (10 in an inactive window) while keys
  you type still show at once.
- With windows on several logins, the History menu keeps the main window's recent sessions instead of switching
  between the windows' lists every few minutes.

## [0.4.6] - 2026-11-15 [YANKED]

### Changed
- The run panel lists only the servers you can open: processes of the project that answer on a port over HTTP (or
  HTTPS). Agent CLIs, which keep a local port of their own, and other sockets such as databases and debuggers are
  left out, also from the status bar's running count and the workspace list's ports.
- Running servers are listed at the top of the run panel, above the run configurations.

### Fixed
- The in-app browser no longer covers the run menu, the run panel or its add dialog.

## [0.4.5] - 2026-11-15 [YANKED]

### Added
- Settings → About → Open source lists what Agentty is built with: the fonts, icons and scripts it bundles and every
  library it links on macOS, Windows and Linux, with versions, licenses and links, plus the full license texts.
- The account icon carries a warning sign while a login is signed out or ends within two days; logins are read again
  every hour, so the sign appears while the app stays open.
- Question dialogs (new worktree or the same one, resume, ...) take the keyboard: Enter picks the blue answer and Esc
  closes the dialog. A red answer is never picked by Enter.
- Esc closes an open right-click menu (workspace, tab, file tab, pane, plugin tab).
- A team workspace's chat messages can be selected and copied like a plain chat's, with the selection bar and menu:
  Reply quotes over the team composer, and Copy as Markdown copies a lead's reply or a worker's report.

### Changed
- The feature tour now shows team orchestration, with an example orchestration to look at, and switching between AIs
  and accounts, in place of Session Flow and the in-app browser.
- The orchestration list has headings with counts, dashed boxes for empty groups, the interface font, and an empty
  page with buttons to start an orchestration or a Claude Code session.
- Agentty is built on agentty-gpui, Zed's UI framework kept in step with Zed releases.

### Fixed
- Windows: agent panes whose command is longer than Windows accepts (orchestration leads, tasks with long briefs) start
  instead of failing with "The filename or extension is too long".
- After a page (Monitoring, Git, Settings, ...) is opened with its shortcut, other shortcuts and menu items work again
  without a click first.
- A chat's selection bar, menu and side-chat box go away when their pane leaves the screen, and the bar sits above the
  selection's top line instead of covering it.
- A team-chat message that starts like a worker's report shows as a report instead of staying as a bubble.
- On keyboard layouts that type characters with Option (macOS), the terminal no longer turns those keys into Meta
  while **Use Option as Meta key** is on: ⌥8 / ⌥9 type `[` / `]` on Portuguese, ⌥L types `@` on German, and the
  same goes for `{ } | \ ~` on French, Spanish, Italian, the Nordic and Swiss layouts and others, and for a layout's
  own letters (`ą ę ł` on Polish Pro, `ş ğ ı` on Turkish Q). Option stays Meta on every other key, and on a US
  layout nothing changes (#272).
- ⌘ shortcuts on keys a layout types only with Option (⌘[ / ⌘], ⇧⌘[ / ⇧⌘], ⌘= on German, French and others) move
  where macOS's own menus move them (⌘Ö / ⌘Ä on German), so they can be pressed; the menus and Settings → Keyboard
  shortcuts show them that way, and they follow a switch of layout.
- Shortcuts written with Shift and a symbol work again in the file editor on macOS: ⌥⇧⌘[ / ⌥⇧⌘] (fold / unfold
  every region), ⇧⌘\ (matching bracket) and ⌃⇧- (navigate forward).
- ⇧⌘G in the file editor's find bar goes to the previous match instead of opening Git.
- Windows: a Ctrl+Alt shortcut no longer takes a character typed with AltGr on a layout Windows reports AltGr on as
  Ctrl+Alt (AltGr+B is `{` on Croatian, which toggled the files panel).

## [0.4.3] - 2026-11-12

### Fixed
- Pull, Push and Fetch (on the Git page and in a pane's branch menu) no longer fail on a GitHub repository when git
  can't sign in on its own (no SSH key registered on GitHub, or no saved credentials for an `https://github.com/`
  remote) while the GitHub CLI is signed in: they try once more over HTTPS, signed in by `gh`. The remote and the git
  configuration are left as they are.

## [0.4.2] - 2026-11-11

### Added
- Typing `claude` or `codex` into a terminal (a split pane included) asks which account to run it on when that agent
  has more than one, the same question a new tab asks; Esc closes it without starting the agent. The pane is then
  marked when the account is not its window's.
- With the status bar off, a pane shown as a chat carries the account mark under its composer.

### Fixed
- In a split tab, the Chat button over an agent's terminal (and the buttons of a pane shown as a chat) could do
  nothing when another pane of the tab drew the same button, e.g. after a tab was dropped into the split.
- A Claude Code pane shown as a chat no longer reads "Ask" under its composer when the pane is too short for Claude
  Code to show its mode; it keeps the mode it showed last.
- With links set to open in the default browser, the in-app browser is now off everywhere: the globe button is hidden, ⇧⌘B
  and file previews open pages in the default browser, agents get no browser tools, and the browser settings show
  only the link choice. Plugins' own pages, and the sign-in windows they open, still open inside Agentty.

## [0.4.1] - 2026-11-10

### Added
- Move to Window in a workspace's menu, and Move group to window in a group's menu, move workspaces between open
  windows (another account's window included). Terminals keep running and agents stay in their sessions, on the
  account they started with.
- Workspace Options, the sidebar's width and the side panels' widths can differ per window: the main window sets them
  for every window, and a window that changes one keeps its own value until Use the main window's puts it back.
- Starting Claude Code or Codex asks which account to start on when that agent has more than one, every time.
- A pane running on another account than its window's shows that account's initial in a blue circle on its bar, with a
  blue line under the bar. Clicking it shows the account's plan, its 5-hour and weekly limits with their resets, and
  its usage over the last 7 days.
- Awake workspaces first, under the order in Workspace Options, lifts the workspaces with something running above the
  sleeping ones in each group, each in its order; off, the list is as it was. A moon at the right end of the workspace
  search box shows or hides the sleeping workspaces in one click.

### Changed
- The split buttons are two icons again, Split Right and Split Down, instead of a menu that opened on hover.
- Every agent pane that can show its chat has a Chat button at its top right, and the chat a Terminal button in the
  same place; the speech bubble in the title bar is gone. ⇧⌘J still switches.
- The chat is narrower in a wide pane.

## [0.4.0] - 2026-11-09

### Added
- Several Claude Code and Codex accounts, side by side. Sign in to another account from the account icon above
  Settings; each account runs in a window of its own, with its own sessions, usage and plan limits, and accounts can
  run at the same time. Settings, skills, rules, hooks and MCP servers are shared with every account. The login in
  `~/.claude` and `~/.codex` stays as it was and is listed as the base account.
- Settings → Accounts lists every login grouped by agent. A login opens to show its folder (Open, Copy), the
  environment variable that points the agent there and where its sign-in is kept, with Sign in again and Remove.
- An account that is signed out, or whose login ends within two days, says so, with Sign in again next to it.
- Plans show as Pro, Max or Ultra in the account menu, Settings, the Usage page and the menu bar.
- Sync is per account: a window syncs for its account into a repository of its own, and two accounts can't share one.
- The remote page shows each workspace's account, and a new workspace can choose among the open windows.
- Workspace options end with All settings.

### Changed
- A `claude` typed into a shell tab now records its plan limits, like a Claude Code tab.

### Fixed
- Windows: `agentty` commands in PowerShell and cmd now wait until they finish and report their exit code. Before,
  the next command ran ahead of them, `wait-load` waited for nothing, and their output could not be captured.
- Windows: the AI processes page lists running agents with their CPU, memory and disk use. It was always empty.
- The chat's Stop button did nothing in the first seconds of a turn.
- Windows: a shell in an Agentty started as administrator is named after its folder, not `Administrator: C:\…\pwsh.exe`.
- File editor: table headers are no longer cut off (`name` read `nam`).

## [0.3.13] - 2026-11-05

### Fixed
- Chat view and team chat: a message with an attached file whose name isn't plain ASCII (a Korean macOS screenshot, say)
  stayed at the bottom of the conversation a second time. It was only shown twice, and sent once.
- A background task the agent's tool refused to start could show as running for the rest of the session.

## [0.3.12] - 2026-11-04

### Added
- Diffs (a changed file's, and AgentGit's): drag over the code to select it, without the line numbers or the `+` and
  `-`. Copy and Ask AI come up where the selection ends, as in the file editor (⌘C, ⌘K, ⌘A). Asked from a changed
  file's diff, the session comes into view beside it, and the diff follows what the agent changes.
- The orchestration strip on a terminal can be closed with its X. It stays closed across restarts and comes back when an
  agent is added, or when the orchestration needs you (a plan to approve, work to resume).

### Changed
- Remote access says what is actually wrong with Tailscale (switched off, signed out, waiting for approval, its service
  not answering, an extension macOS hasn't been allowed to run, a Mac account without administrator rights, another VPN
  in the way, an account Tailscale refuses), with a button for what fixes it, a progress line, a copyable diagnosis and
  a way to hand it to an agent. The page checks again by itself while it is open.
- Chat view uses more of a wide window: the conversation runs up to 1400 points wide instead of 920.

### Fixed
- Remote access could say Tailscale wasn't running while it was: only the first `tailscale` tool found was asked (a
  Homebrew one beside the app, say), a tool that hung stopped every later check, and an app outside `/Applications`
  counted as not installed.
- Chat view and team chat: after a click in the conversation or on the pane's bar, typing went nowhere until the input
  box was clicked. The keyboard now stays with the input box, and typing with text selected goes there too. A click on
  a terminal pane's bar no longer takes the keyboard from the terminal either.
- Chat: the summary Claude Code writes when it compacts a conversation showed as a message from you. It now shows as a
  closed row labelled Summary, on the remote page too, and no longer counts as your last prompt.
- An instruction from the file editor sent with no session linked was lost. It now waits for the session you pick.

## [0.3.11] - 2026-11-03

### Added
- In-app browser (macOS): when a page asks to sign in, a bar offers the sign-in you have in Chrome, once or always.
  If Chrome has none that works, the page is blurred until you sign in in Chrome, which carries over by itself, or
  choose to sign in right there. Settings →
  Browser → Sign-ins sets Ask, Always or Off and the Chrome profile. Agents see where it stands in `browser_status`.
- Delete Workspace moves a workspace to a trash, where it can be restored until it goes for good after a retention
  period (7 days by default). Open it from the Monitoring tabs or a workspace's menu; set the period there or in
  Settings → General. Restored workspaces resume their sessions, orchestrations and board tickets.

- Chat view and team chats: typing `/` in the composer lists the agent's skills and commands. Picking one puts it in
  the composer, with room for more words, without sending it.
- Chat view and team chats: a line over the composer names what the agent is running in the background until it
  finishes. The remote page shows both for chat workspaces, and the remote API serves them to the apps (`/api/skills`,
  `background` in `/api/chat`). Meanwhile the status reads Running in background instead of Done.
- Remote access: the phone apps can put a workspace to sleep, close a tab and move a workspace to the trash. Nothing
  from a phone deletes for good.

### Fixed
- A prompt of more than about 1 KB sent while an agent was still starting was cut off and left unsent, and the rest of
  it was lost. A prompt now waits until the agent can take it.
- In a chat pane too low for everything, the input is what stays in sight. In a wide pane the conversation now runs a
  little wider.
- The trash keeps the end of a long path, which is what tells two workspaces apart, and the button that deletes a
  workspace now says Delete. English text no longer reads `1 day(s)`.
- A skill sent from the chat stayed at the bottom of the conversation after its answer. It now stays where it was
  sent, and shows when the conversation is opened again.
- Right after switching a pane to chat view, typing went to its hidden terminal instead of the composer.
- In a narrow window, the Monitoring tab in front could be past the end of the tab strip.
- Typing in a pane could stop reaching it when an agent, or the page itself, moved focus inside an in-app browser
  page. A page now takes the keyboard only when you click in it.
- The team board could show a background task's notification as a session's goal, in place of what you asked.
- A prompt sent from the chat could stay typed in Claude Code's input without being sent. Enter is now pressed again
  while exactly what was sent is still there.
- A plugin's page could stay on screen over everything after the in-app browser was closed, with no way to close it
  short of restarting the app.

## [0.3.10] - 2026-11-02

### Added
- Remote access: the phone apps can read a pane's conversation as a chat and follow, start, approve, stop and
  resume orchestrations (`/api/chat`, `/api/board`, `/api/orchestration`).
- Chat view: messages from other sessions show as a card saying who sent them. One Claude Code holds for your
  approval is a card in the chat with what it says, to deliver or deny.
- Chat view: tables are drawn as tables, and links to files open in the editor at their line.

### Fixed
- Chat view stopped updating when a session entered a worktree, so everything after that point was missing from
  the chat. The phone apps had the same problem.
- A prompt sent during a reply with a picture attached did not show in the chat.
- Text sent from the chat while a message from another session waited for approval was lost, and that message was
  declined without you doing so. What you send now waits until you have answered.
- The loading row and the stop button went away and came back every two seconds during a turn, moving the
  conversation with them.
- Named links showed as raw markdown, and a link ran on through a closing bracket or a Korean particle right after
  it. A Korean word in an address stays in the link.
- Wide characters such as Korean showed with gaps in approval cards, and a prompt near the top of a tall pane was
  cut off in the chat.
- A command run with `!` showed with its tags.

## [0.3.9] - 2026-11-01

Everything from 0.3.8, which was withdrawn shortly after release, ships in this version.

### Added
- Chat view: a Claude Code, Codex, Antigravity or Gemini CLI pane can be shown as a desktop-style chat while the
  CLI keeps running underneath. Switch the pane in front with the title bar's speech bubble, **View → Chat View**
  or ⇧⌘J; the mode new agents open in is a setting (**AI settings → How agents open**), also offered in
  onboarding. Each pane keeps its view, chat or terminal, across a restart.
- In the chat: formatted replies with syntax-colored code, tool steps folded into cards, to-do lists, approvals
  and numbered questions answered in place, attachments by + or drag and drop, a start screen with the agent's
  earlier sessions in the folder, and text selection across messages with ⌘C, quoted replies and side chats.
- Stop interrupts the running turn and puts a message the agent handed back into the composer.
- After updating, a card mentions chat view once, with a button to its setting.

### Changed
- The split buttons are one dropdown, mini mode sits by the sidebar button, and the lead-and-workers workspace is
  called a team workspace.

### Fixed
- Split panes draw much faster: clicking or dragging in a tab with several panes, chats especially, no longer
  stutters.
- In a split pane the chat's message box is as wide as the pane instead of a narrow column, and in very narrow
  panes it keeps the send button in view.
- Pane dividers and panel edges can be dragged over a pane shown as a chat, and stop where they are let go.
- A pane that runs another agent than the one it was launched with (quit, then start another) now shows that
  agent's model, context and conversation instead of the previous one's.
- An agent started again by hand in a pane no longer stays on "Thinking" after its turn.

## [0.3.8] - 2026-11-01 [WITHDRAWN]

Withdrawn shortly after release; everything in it ships in 0.3.9.

## [0.3.7] - 2026-10-31

### Added
- Remote access takes workspaces sent from a phone: they open under their own name in a group of their own, and
  files sent with them are saved in the workspace's folder (kept out of git). The device list names the Agentty
  Remote app instead of "Browser".

### Changed
- A new web password for remote access needs at least 12 characters. Passwords already set keep working.

### Fixed
- The context meter showed the wrong window for some models (Claude Haiku 5.5 read as 200K, so it passed 100%).
  The window now comes from the agent itself — Claude Code reports it to its status line — instead of being
  guessed from the model's name; until it is known, the meter shows tokens without a percentage.

### Security
- Remote access holds at most a few uploads in memory at once, ignores a workspace group named like a built-in
  one, keeps a dev server behind the dev proxy from setting the page's sign-in cookie, and no longer lets an open
  live-reload connection keep a session alive.

## [0.3.6] - 2026-10-30

### Added
- Orchestrations start from more than a sentence. Links in the goal are read before planning: Jira issues and
  Confluence pages through the Jira connection in the settings (or without it on a site anyone may read), GitHub files, issues, pull requests and repositories
  through `gh`, and any other web page. Public Google Docs, Sheets and Slides are read through their export, and a web page comes with its original HTML and a screenshot. Files can be attached or dropped on the dialog: PDFs and pictures as they are, Word, Excel, PowerPoint, OpenDocument and RTF files with a text copy. The orchestrator reads all of
  it first, refines it into work items and plans from them. Each link shows under the goal as it will be read.

### Changed
- The orchestration dialog no longer lists example goals. Every installed agent, Claude Code included, can be
  switched off for a team: Claude Code leads when it is on, else Codex. The model choice applies to every agent on
  the team and shows what it means for each one switched on. A new orchestration starts in the project in
  front, else the folder the last one used, else `~/AgenttyWorkspace/orchestration`.

### Fixed
- The step feed under the orchestration graph could not be scrolled, so earlier steps were out of reach. It scrolls
  back now, stays put while new steps arrive, and an arrow returns to the newest.

## [0.3.5] - 2026-10-29

### Changed
- Orchestration page: large workflows no longer stutter while their agents run. The graph draws only what is in view
  and redraws only while a moving line is on screen; the animation looks the same.
- Orchestration page: the list on the left and the step feed under the graph can be resized by dragging their edge,
  and keep their size.
- Deleting an orchestration closes its terminal too, with its workspace when that holds nothing else, and deleting
  that workspace deletes the orchestration. Before, one of the two was left behind.

### Fixed
- The **New orchestration** button in the middle of an empty Orchestration page did nothing. It is gone; the one at
  the top right stays.

## [0.3.4] - 2026-10-28

### Added
- Build my idea: an agent team can build the idea. With **How → Agent team** (the default when Claude Code or Codex
  builds it), the agent leads an orchestration that goes from the idea to the code one stage at a time: idea
  analysis, idea derivation, a PRD, a high-level and a low-level design (each a document in `docs/design/`), then the
  team composed from the design's build units, and development in waves (foundation, build units side by side, a
  quality check in the browser and a review against the PRD). Inside each stage several agents work side by side.
  The stages show on the Orchestration page; the live preview and the 🚀 Launch button stay as they were. **One agent** builds it alone as before.

### Fixed
- The GitHub CLI installed with Homebrew showed as not installed in Settings → Integrations when Agentty was opened
  from the Finder or the Dock, and cloning from GitHub and the pull requests of branches did not work. `gh` is now
  found where the login shell and Homebrew put it.
- On a page (Orchestration, Settings, Git, Plugins, …) the workspace's tabs disappeared from the top bar, so a tab
  could not be clicked to go back to it. They now stay on every screen, with the page as one more tab after them.

### Changed
- Orchestration page: waves that do not fit across the page go on in rows below, in an S (every other row runs back),
  so a long plan fills the page instead of running off it to the right. Zooming out fits more waves in a row.
- Claude Code is one of the agents, not a requirement. Features that start an agent use the one asked for when it is
  installed and turned on, and otherwise the first that is of Claude Code, Codex and the other agent CLIs:
  - Orchestration: Codex leads when Claude Code is not installed. It runs the plan's agents as processes of agent CLIs
    and reports each with `agentty plan --start` / `--done`, so the page follows them as it does Claude Code's
    subagents. The model profiles show only when Claude Code leads.
  - Chat workspaces: Codex can be the lead; workers and reviewers offer only the agents installed.
  - `agentty tasks`: a task without `--agent` runs as the asking agent does, and one naming an agent that is not
    installed runs as the other; with neither installed, as another agent CLI.
  - Board tickets, plugin prompts, "Make with AI" and "Develop with AI" on the Plugins page, the harness, idea
    projects, the remote page's new tabs, "Resolve with AI" on the Git page and ⌥⌘C / ⌥⌘X start an agent that is
    installed instead of one that is not. The "Send to…" dialog for prompts from plugins and links offers every
    installed agent, and the Plugins page names the agent that will build the plugin.
  - Another agent CLI gets its first message typed in once it is ready for input, and never while it is still asking
    whether to trust the folder.

## [0.3.3] - 2026-10-28

### Changed
- Orchestration page: an orchestration's waves come from its plan. The orchestrator hands the plan to Agentty
  (`agentty plan`), and every agent of it is on the graph from the start, each wave a column, those that have not
  started as pending, with lines from the agents each one waits for, so the work is seen passing from wave to wave.
  The counts on the page, the strip and the card include the agents still to come.

### Fixed
- Subagents of one wave that started a few seconds apart showed as waves of their own, in the wrong order. Outside a
  plan, subagents that ran at the same time are one wave.

## [0.3.2] - 2026-10-28

### Added
- Workspace Options → Show agent state, time and usage on cards: the line under a detailed card's path (state,
  agents, time, tokens, cost) can be turned off.

### Changed
- A card's subagent lines open the subagents window on ⌘-click (Ctrl-click on Windows and Linux) only, like its pull
  request: a plain click selects the workspace.
- Workspace cards show the cost in whole dollars, from $1, and their agent lines in the tone of the branch and path
  lines.

### Fixed
- Clicking a card's subagent summary ("11 subagents done") opened the subagents window of another split of that
  workspace, which said it had none. It opens the pane last picked in the workspace when that one has subagents,
  else the one that has them.

## [0.3.1] - 2026-10-28

### Added
- Orchestration: write a goal and an orchestrator agent plans a team of agents for it, shows the plan, runs it in
  waves and has the result reviewed. Start one from the home page, a tab's right-click menu, a new workspace's start
  page or the Orchestration page; pick an example goal, a model profile (balanced, best quality, economical) and a
  folder. New ones go in an Orchestration group (made on first use, movable like any other). The page opens at its
  workflow, a bar offers Start / View plan / Ask for changes once the plan is ready, and a strip across the
  orchestrator's pane shows the same stage as the page, with Open workflow and Start / Resume / Stop all.
- Orchestrations are kept across restarts: one cut off by quitting or a crash shows as interrupted, and Resume has
  the orchestrator run only what is left. Stop all ends the orchestrator's turn and every agent still running; Delete
  takes an orchestration off the list and can close its terminal. Its workspace carries the orchestration mark in the
  sidebar and the menu bar.
- Orchestrations can bring in the other AI agents installed (Codex, Gemini CLI, Antigravity CLI), each switched on or
  off in the start dialog; the plan gives each part to the agent whose strength fits.
- Settings → AI → Orchestration: turn orchestration on or off, and choose what a new one starts with — its models,
  the other AI agents it uses, whether the plan waits for Start, and whether it opens as a workspace or a tab.
- The orchestration graph moves and zooms like the connection map: drag the empty space or use the wheel, zoom with
  ⌘/Ctrl and the wheel or the buttons, and Fit to view.
- Orchestration page (what was Session Flow, **⇧⌘F**): a Workflow tab laid out like omo's. Threads on the left — every
  agent session and every parallel run started with `agentty tasks`; for the one picked, what you last asked it, the
  orchestrator's state, and its subagents as waves (those started together), each card saying running / completed,
  for how long, the kind of agent and its model, and its current step or last word, with moving lines into the wave
  at work and a feed of the latest steps below. Sessions can be opened, sent a message or interrupted from there.
  The connection map is the Session links tab, unchanged.
- Workspace cards say what their agents are doing: the state in the same words and colours as the pane header,
  how long the agent has run and the tokens its session used, the to-do list it keeps (when its version has one,
  "4/9", click to open), and each running subagent with its current step; a click on one opens the subagents window.
  Up to five are listed, the rest as "+N"; Workspace Options → Show subagents on cards turns the list off.
- Side chat: a button in a Claude Code pane's header opens a copy of its conversation beside it, after a short
  explanation, so you can ask something while the original keeps working.
- Claude Code panes show what the session has scheduled for itself: a clock beside the subagents in the pane's
  header counts its cron jobs (`/loop 5m`, reminders) and the next turn of a self-paced `/loop`, and lists when each
  runs next and what it runs. The clock is only there while something is scheduled, and the bin beside a schedule asks
  the session to cancel it. Codex has no schedules in its CLI (they belong to the Codex desktop app), so its panes
  show none.
- Subagents: an office view beside the timeline. Each running subagent works at a desk and says in a speech bubble
  what it is doing ("Reading page.tsx", or what it said itself); finished ones wait in the break room with the first
  line of their report and can be sent home; the session's own agent sits at the console. More subagents than fit on
  a floor go up to more floors. Clicking someone opens their log.
- Subagents: the log reads as plain words. Each step says what was done, with the call itself in small print below,
  and reports, remarks and tasks show their Markdown as formatted text.
- Subagents: a running subagent can be stopped from the subagents view. It ends at its next tool call and reports how
  far it got; the session and its other subagents carry on. A command it is already running finishes first.

### Changed
- Sidebar: a group's colour shows as a bar down its left edge over a faint wash of the colour, instead of a frame
  around the group.

### Fixed
- Subagents that handed their report back to the agent that started them no longer show as running in the
  subagents window, and those cut off when their agent quit show as stopped.
- A subagent whose turn the API ended with an error (a refusal, say) no longer shows as running for good.
- Background subagents counted as finished while they still worked (Claude Code reports them stopped early).
- Windows: `@` and `#` typed with AltGr on Swiss German keyboards now reach Claude Code and Codex in an Agentty tab.
- A server started in a terminal opened in the in-app browser when it only answered with a line of text (an API's
  "Hello World!") or redirected to another site. Only servers that answer with a web page open by themselves now.

## [0.3.0] - 2026-10-26

### Added
- File editor: code navigation for Kotlin, Java, JavaScript, TypeScript, Python, HTML, CSS (Tailwind included), Rust
  and Go. **⌘P** goes to a file (`@` symbols of the file, `#` symbols of the project, `:` a line), **F12** or
  ⌘-click to a definition (an import's path opens that file), **⇧F12** lists the usages, **⌃-** / **⌃⇧-** go back
  and forward. Nothing to install: definitions are found by name in the project's files.
- File editor: when a language server is installed (rust-analyzer, gopls, TypeScript 7's `tsc` or
  typescript-language-server, pyright, jdtls, kotlin-language-server), definitions and usages come from it, so a
  name defined in several places goes straight to the right one, and holding **⌘** over a name also shows its type
  or signature. Without one, or while it is still reading the project, the editor finds names as before. A server
  works from the folder of the file's project (`backend/Cargo.toml` in a larger repository). A missing server can be installed
  from the editor's status bar or **Settings → Project → Language servers** (its official install command runs
  in a new terminal tab).
- File editor: **⇧⌘F** finds text in every file of the project (`%` in the ⌘P box), starting from the selection or
  the name at the cursor, with each place shown beside the list. Case counts once a capital is typed, and files with
  unsaved changes are searched as they are on screen.
- File editor: **⌘F12** goes to the implementations of an interface or method (with a language server).
- File editor: a breadcrumb shows where the cursor is (`ApiClient › save`), lists of definitions and usages show the
  code around the selected place, the name under the cursor is marked wherever it appears, and ⌘P lists recent
  files first.
- File editor: sticky scroll — deep in a long class or function, its first line stays pinned at the top.
- File editor: CSS, SCSS, Less and HTML get VS Code's own language servers when `vscode-langservers-extracted` is
  installed (the status bar and Settings → Project → Language servers offer it): properties, values, tags and
  attributes as you type, unknown properties and other problems underlined, formatting. Choosing a CSS property
  opens the list of its values.
- File editor: JSON files get VS Code's JSON server from `vscode-langservers-extracted` (syntax errors, formatting);
  `tsconfig.json`, `.vscode/*.json` and the other files VS Code reads as JSON with comments may have comments.
- File editor: Kotlin uses JetBrains' own language server, `kotlin-lsp` (`brew install JetBrains/utils/kotlin-lsp`),
  which reads current Kotlin. In a Gradle or Maven project it starts once you click **Read the build** in the status
  bar, as Java's does, since reading the project runs its build.
- File editor: jdtls reads a Maven project's build only after **Read the build** in the status bar is clicked for
  that project, since reading it runs the plugins and extensions its `pom.xml` names; until then it reads the files'
  own text and shows syntax errors. Settings → Project → Language servers forgets the projects allowed.
- File editor: when the project's build file has an error (a `pom.xml` naming a version that does not exist), a row
  above the code says so with the server's message and a button to its line; saving the fixed `pom.xml` makes jdtls
  read the project again.
- File editor: **⇧⌥O** organizes imports through the language server; Settings → Project → File editor turns
  completions while typing and the type under the pointer off, and Settings → Project → Language servers turns each
  installed server off or on.
- File editor: completions as you type (and with **⌃Space**): the language server's, with the import a name from
  another file needs, or the words of the file without one. While a call is typed, its signature shows above the
  line with the parameter being typed highlighted.
- File editor: without a language server, completion also offers the names the project defines (classes,
  functions, fields of other files), not only the words of the open file.
- File editor: completions that fill in a template, as in VS Code: a JSX prop goes in as `onSearch={}` with the
  cursor inside, a Java or Rust call as `reserve(id, quantity)` with its first argument selected, and `foreach` as a
  whole loop; ⇥ goes on to the next placeholder and then past the end, Esc (twice with a list open) stops. A new,
  empty file takes its indentation from `.editorconfig` or from the files of its kind beside it.
- File editor: typing the `>` of an opening tag in HTML, JSX or TSX puts its closing tag after the cursor, and Enter
  between the two tags opens an indented line; a method chosen from the completion list in Java, Kotlin, Rust or Go
  comes with its parentheses, the cursor between them when it takes arguments.
- File editor: Emmet in HTML and in the markup of `.tsx` / `.jsx` files, as VS Code has it built in: an abbreviation
  such as `section.cart>h2+ul>li.item*2` is the first completion and expands to its tags (`className`, `htmlFor` and
  `<img />` in JSX), indented like the file; ⇥ goes through the places left empty.
- File editor: brackets and quotes typed in pairs (typed over at the end, removed together when empty), the matching
  bracket boxed, **⌘/** to comment lines out and back in, **⌥↑** / **⌥↓** to move lines, **⇧⌥↑** / **⇧⌥↓** to duplicate
  them and **⇧⌘K** to delete them.
- File editor: several cursors as in VS Code — **⌘D** adds one at the next match of the selection, **⇧⌘L** at every
  match, **⌥-click** where you click; typing (input methods included), deleting, Enter, Tab and pasting happen at
  each, and **Esc** goes back to one.
- File editor: ⌥⌘↑ / ⌥⌘↓ add a cursor on the line above or below, ⇧⌘\ goes to the matching bracket, and "Format the
  file when saving" (Settings → Editor, off by default) formats before ⌘S saves. Formatting keeps the cursor by the
  character it was next to.
- File editor: **⌘L** selects the line, **⌘↩** / **⇧⌘↩** start a new line below / above, **⌘]** / **⌘[** indent and
  outdent lines, **⌘⌫** deletes to the line's start, **⌥⌦** deletes the next word, and a closing bracket typed on an
  indented line lines up with its opening line. While the editor has focus, ⌘D, ⌘] / ⌘[ and ⇧⌘↩ work on the text
  instead of splitting, switching or zooming panes.
- File editor: code folding. An arrow beside the line number (shown while the pointer is over the gutter, always on a
  folded line) or ⌥⌘[ / ⌥⌘] folds and unfolds a block by its indentation, in every language; a folded line ends with
  `⋯`, which unfolds it on a click, ↑ / ↓ step over the hidden lines, and a jump or a find into them opens them.
- File editor: **⇧⌥⌘[** folds every region of the file, nested ones too, and **⇧⌥⌘]** unfolds them all.
- File editor: replace in the find bar (**⌥⌘F**): one at a time or all as one undo step, with match case (**Aa**)
  and whole word (**ab**).
- File editor: find and replace takes regular expressions (**.\***, ⌥⌘R), with `$1` in the replacement for their
  groups, and ⌘F with nothing selected starts from the name at the cursor, as in VS Code.
- File editor: **⇧⌥F** formats with the language server when the formatter is not installed.
- File editor: the Markdown preview can show beside the text (**⌥⌘V**, or the button next to **Preview**), following
  the text as you scroll and type.
- File editor: problems from the language server as you type — red wavy lines under errors, yellow under warnings,
  the message when the pointer rests on one, colored line numbers and scrollbar ticks, the counts in the status bar,
  and **F8** / **⇧F8** to step through them.
- File editor: errors and warnings write their message at the end of their line (Settings → Project → File editor),
  and a file's tab takes the color of its worst one.
- File editor: quick fixes from the language server (**Add import …** and the like). A light bulb in the gutter
  shows when the cursor's line has one, the problem's message lists them, and **⌘.** lists every fix and refactoring
  at the cursor. A fix is one undo step.
- File editor: a name the language server does not know (`undefined: Totl`) offers **Change to 'Total'** for the
  names of the file and the project spelled closest to it, made at once without AI, next to the server's own fixes.
- File editor: **F2** renames a name everywhere it is used, through the language server (in this file only
  without one). Resting the pointer on a name shows its type or signature, and the status bar's error count lists
  every problem in the open files.
- File editor: lines changed since the last commit are marked in the gutter (added, changed, taken away); a click
  shows the lines as committed, with **Revert**.
- File editor: a right click on a file's tab offers closing it or the other files, copying its path, showing it in the
  file manager and opening it in another editor; that last one left the header, where it took room on every file.
  Closing the file in front goes back to the one shown before it, as in VS Code.
- File editor: **Connect session** shows an agent's terminal beside the code. Select code for **Ask AI** (or **⌘K**)
  to send an instruction about those lines to it, plus Copy, Definition and Usages.
- File editor: agents are seen at work. Changed lines light up with the agent's name (`Claude-3f9a`) at its caret;
  Claude Code shows the spot before it writes. Several sessions at once each get a caret and a chip that jumps to
  where they edit; **Follow** brings the file being changed to the front.
- File editor: agents' changes stay marked in the gutter and on the file's tab until reviewed; a bar steps through
  them with **Undo** (back to the text before the agent, saved) and **Keep**. An agent's write to a file with unsaved
  edits on other lines is merged instead of asking, and the cursor stays on its code when lines are added above.
- File editor: **Compare** shows an agent's change as it was and as it is, **⌥F5** / **⇧⌥F5** step through changes,
  holding **⌘** over a name shows its definition, the session chip says when the agent waits for you, and
  **N changes** lists every change to review across open files.
- File editor: **Fix with AI** under a problem's message and in the **⌘.** list sends the problem, where it is and
  what the language server said, to the connected session; the sparkle beside the status bar's error count sends
  every error of the open files at once.
- ⌘-click on `file:line:column` in a terminal (compiler or agent output) opens the file at that place.
- File editor: CSV and TSV files open as a table — edit cells in place, select and paste ranges as spreadsheets copy
  them, filter rows (**⌘F**), sort and resize columns, insert and delete rows and columns. The delimiter is detected
  and can be changed, and the toolbar switches back to the text. Saving rewrites only the cells you changed.
- File editor: Excel workbooks (`.xlsx`, `.xlsm`) open as tables with their sheets, and cell edits, pasting and new
  rows are saved into the workbook, keeping its formatting; `.xls`, `.xlsb` and `.ods` are shown read-only.
- File editor: Word documents (`.docx`) show as a page with headings, lists and tables. Click a paragraph to edit it;
  only the paragraphs you change are rewritten.
- Agentty can open CSV, TSV, Excel and Word files from Finder, and offers once to become their default app
  (also in **Settings → System**).
- German: the app speaks Deutsch (**Settings → Language**, and it is picked by itself on a German system), and so do
  the remote page and the bundled plugins (Launch, Cosmica, UI Gallery). The documentation stays in English for now.

### Changed
- Tabs look like VS Code's: the active tab is a card joined to its content, and with the tabs in the title bar
  their labels sit on the same line as the window buttons.
- A file name or link in a terminal opens with **⌘-click** (**Ctrl-click** on Windows and Linux) instead of a plain
  click, as everywhere else in the app. A file the editor cannot show offers **Open folder**.
- Clicking the sidebar item of the panel already shown folds the sidebar; the next click brings it back.

### Fixed
- Windows: characters typed with AltGr on a digit key (`@` and `#` on Swiss and German keyboards) now reach Claude Code
  and Codex.
- Windows: **Ctrl+V** in a terminal pastes a copied screenshot or image (saved as a PNG, its path pasted, so Claude
  Code attaches it) and copied files as their paths, as on the Mac.
- Windows: a status line of your own in Claude Code's settings no longer flashes console windows on every refresh
  while Claude Code runs in Agentty.
- Windows: remote access no longer flashes console windows, file paths with `\` and drive letters are links on the
  remote page, and options that do nothing on Windows are no longer shown.
- Windows: a Claude Code that updated itself while running is still recognized, so the "continue a session" bar no
  longer shows over it.
- Windows: the Markdown preview shows the document instead of an empty page.
- Windows: TypeScript's language server is found where npm installs it, and **Install** in Settings and the editor
  works without PowerShell 7 (as do run configurations that start with `npm`, `npx`, `pnpm` or `yarn`).
- Windows: **Ctrl+F** finds in the file in the editor; **F3** / **⇧F3** go to the next and previous match.
- Windows: problems reported by a language server always show, and a worktree whose language server is running can be
  deleted.
- Windows: a `C:\…` path typed in the folder picker is opened, tabs of a shell are named after their folder rather than
  `pwsh.exe`'s path, and paths read `~\…` without mixed separators.
- Windows: worktrees inherit Claude Code's folder trust from their project, and a project's own MCP servers are listed.
- Windows: Codex signed in through Agentty keeps its sessions where Windows refuses to follow a folder link.
- The tooltip on a file name in a terminal and the terminal's retry button showed their raw keys on macOS.
- A double-clicked table cell shows its caret, and an input method's caret no longer lands inside a character.
- File editor: typing no longer makes the code below flicker uncolored for a moment, and problem underlines and
  change marks move with their lines while the server catches up.
- File editor: VS Code's CSS fixes (**Rename to 'color'** for `colr`) now change the text; they did nothing.
- File editor: TypeScript and JavaScript completions now offer a component's props in JSX; a server's snippet (such
  as rust-analyzer's `arc` for `s.ar`) is listed after the names that match as well; ⌘/ on markup in a `.tsx` or
  `.jsx` file comments it as `{/* … */}` (`//` there showed on the page).
- File editor: the first file opened with ⌘P in a new window gets its language server too; a list that would stay
  empty after `.` in a file without a server no longer blocks the next ones; go-to-definition without a server
  prefers the file's own language family (a Kotlin `Order` over a TypeScript one in the same repository); Java shows
  "indexing" while jdtls still imports the project; a quick fix offered twice is listed once.
- File editor: a problem's or a type's message stays open while the pointer moves onto it, so its fixes can be
  clicked.

## [0.2.25] - 2026-10-22

### Added
- Settings → **Agents**: every agent CLI on this computer with its version, an on/off switch that takes it out of the
  launcher, the start page and the command palette, a **Refresh** button, and the agents available to install. Open
  Claude Code for its own features — **Agent teams**, **Always think** and **Automatic updates** — saved in its user
  settings (only that key is written; a file that is not valid JSON is left alone).
- Settings → **Integrations**: GitHub (through `gh`), Slack, Discord, Telegram and Jira as cards that say whether each
  is connected and open to its setup.
- A search box above the settings menu finds any setting by its name or description, inside closed cards too, and
  goes to it with the row marked.
- The status bar has **Prevent sleep** with three modes: **On**, **Agents** (only while an agent works) and **Off**.
- Settings → Agents → **Available to install**: an **Install** button runs the agent's official install command in
  a new terminal tab, and a link opens its official page.

### Changed
- Settings are grouped in the menu (General, AI, Work, Connections & data, System), each page says what it is for, and
  its settings sit in cards. The AI options moved from General to their own **AI settings** page.
- The advisor's chip in the status bar is off by default; **Show the advisor in the status bar** in AI settings turns
  it on.
- The status bar lines up in two groups: where you are on the left, tools and menus on the right.
- A pane's own bar no longer shows its folder: the status bar under the panes already has the path.
- Unread notifications show as a small count on the bell's corner instead of a tinted box around the bell and number.
- The option to always start Claude Code and Codex without permission prompts is now called **YOLO (Bypass) mode**.

## [0.2.24] - 2026-10-22

### Added
- Right-click a group's header for **Put all to sleep**: every workspace in it stops and keeps its tabs, as Sleep does
  for one.
- With the workspace list grouped by project, a project's header folds and unfolds it like a group's does.

### Fixed
- macOS, with the tabs in the title bar: dragging a tab moves the tab (to another place, a split or another
  workspace) instead of the window; dragging the bar's empty space still moves the window.

### Changed
- The run button's list puts the configurations you ran lately first, and picking one there only selects it for the
  button; **Run** starts it.
- A workspace not opened since Agentty started is drawn asleep (faded, with a moon) like one put to sleep: neither has
  anything running.

## [0.2.23] - 2026-10-22

### Added
- macOS: the tabs sit in the title bar next to the window buttons, with the sidebar button beside them, so the
  terminals get the row the tab strip took. The notification bell moves to the sidebar's header while the sidebar
  shows. **Tabs in the title bar** in Workspace Options turns it off.
- Workspace Options (the **⚙** in the workspace list's header): card layout, grouping (none, your groups, or by
  project with a repository's worktrees together), order (manual, recent activity, name) and filters for sleeping
  workspaces, workspaces on `main` / `master` and plugin workspaces.
- Remote access: file paths in a terminal's output or a chat are links; tapping one opens the file in a viewer over
  the page, one tab per file — pictures, Markdown (rendered), text and code, PDFs in a tab of their own. Only files in
  that terminal's project folder open, nothing hidden and no key files.
- The workspace menu (right-click a workspace, or its **⋯**) is reorganised with icons and gains: **Open In ›** an
  editor or IDE found on the computer (VS Code, Cursor, Zed, the JetBrains IDEs, Xcode …) or Finder, **Copy Path**,
  **Copy Worktree Name** / **Copy Branch Name**, **Pin** (kept at the top of its group, whatever is dragged above it),
  **Mark as Unread**, **Move to Group ›** as a submenu, **Set Parent Worktree…** (the workspace is listed indented
  under the one you pick, with a search over the others), **Sleep** (ends its programs and keeps the workspace as it
  was, its card faded with a moon; opening it starts its tabs and continues their agent sessions) and **Delete
  Worktree**.
- The tab menu (right-click a tab) gets the same look: icons, and **Move to Workspace ›** as a submenu with a new
  workspace first and the others under their groups' names.
- Remote access shows the dev servers a workspace's terminals run (`npm run dev` and the like) under its tabs. Tapping
  one opens it in a new tab at the Mac's tailnet address with the server's port, for you only: Agentty passes requests
  on only from your Tailscale account and a device signed in with the web password, hot reload included.

### Changed
- A tab set aside with **Work on Later** now stops, like a sleeping workspace: what ran in it ends and only
  its layout is kept. Bringing it back from the TODO list starts it again, its agents continuing their sessions. TODO
  tabs saved by earlier versions come back the same way.
- The subagent window lists running subagents first, then the most recently active, in the timeline and in the list
  alike.

### Fixed
- Linking two Claude Code sessions is reliable: a restored, resumed or `/clear`ed tab is found under the session it is
  in now (it used to drop to a one-way handover without a word), a line drawn in Session Flow makes the same direct
  link as a terminal's link button, a session that has just started is waited for a few seconds, and the first
  session is told plainly to hand the other session's work over to it instead of doing it itself. A message for a
  session showing a permission prompt or a question waits instead of answering it.

## [0.2.22] - 2026-10-19

### Added
- Session Flow: move and zoom the chart, so every session can be reached however many there are. Scroll or drag the
  empty space to move the view, ⌘ + scroll to zoom around the pointer, and the buttons at the bottom right to zoom out,
  zoom in, go back to 100% or fit every session in view.
- Session sync can keep sessions in a SQLite file on this computer (Settings → Sync → **This computer (SQLite)**),
  with no repository or account. A session lost from the agent's own folder comes back with Continue, and the file
  can be copied to another computer to bring the sessions there.
- A git sync can also keep a SQLite copy of every computer's sessions after each sync, as a backup that works without
  the repository.
- The file editor shows PNG, JPEG, GIF and WebP pictures as a preview instead of "not text".

### Changed
- Linux packages now depend on the system's SQLite library (`libsqlite3-0` / `sqlite-libs`).

### Fixed
- A name typed on the new-workspace page is kept when the workspace starts in a working tree of its own, or when you
  pick a recent session there; before, the tree's or the session's name replaced it.
- Remote access on a new computer: the Remote access page lists each step turning it on takes, with a button for each,
  including issuing this computer's HTTPS certificate. Before, the first start could fail with "Tailscale can't reach
  Agentty's page".
- A collapsed coloured workspace group no longer has more space above its title than below.

## [0.2.21] - 2026-10-17

### Fixed
- The start page's cards stay inside the page on wide windows; before, they could all line up in one row and run
  past its right edge.

## [0.2.20] - 2026-10-15

### Added
- Run configurations: a **Run** button in the pane header starts the project's `package.json` scripts (npm, pnpm,
  yarn or bun) and Spring Boot applications (Gradle or Maven), or commands you add yourself. Output goes to a run log
  under the terminals, with search, level filter, wrap and follow. The status bar lists the runs and every process of
  the project listening on a port, and a run that fails on a taken port offers to stop the project's process holding
  it and run again. Runs stop when Agentty quits.

### Fixed
- Linux (Wayland, e.g. Ubuntu on GNOME): the window can be moved and resized again. Agentty now draws its own title
  bar there (drag to move, double-click to maximise, right-click for the window menu) and its edges resize the
  window. Plugin panels opened in their own window get the same frame, and their close button closes them.
- Linux: Agentty no longer crashes when the desktop switches between light and dark with the appearance set to
  System, which also kept it from starting again afterwards.
- Linux: shortcuts with Shift and a punctuation key (next / previous pane and tab, settings) work.

## [0.2.19] - 2026-10-14

### Added
- Remote access: open a new workspace from the page. **+ New workspace** browses the folders in `~/AgenttyRemote` on
  the Mac, makes new ones there, and starts a terminal, Claude Code or Codex in the one you pick. The page can't
  reach any folder outside it.
- Plugins can clean up before they are uninstalled: a plugin that lists `onUninstall` in `activationEvents` gets
  `plugin/uninstall` and up to 5 seconds to remove what it installed outside its data folder.

### Changed
- Board: Jira issues are added one at a time from **Add from Jira**: paste the issue's address or type its key
  (`AB-12`). The JQL search in Settings → Development board is gone; **Test the connection** there checks the site,
  e-mail and API token.
- Board: the Jira site, e-mail and API token are kept when you press **Save** (or Enter in a field), not with every
  key typed.

### Fixed
- Text longer than a one-line field (a pasted API token, a long address) no longer spills past the field: it slides
  to keep the caret in view.
- The right-click menu of a tab, and the TODO list, scroll on a short window instead of running off the screen.
- Text selected in Codex's prompt (and in other programs that keep redrawing the same lines) stays selected and can
  be copied; before, the redraw cleared the selection right away.
- Remote access recovers by itself when its page stops answering while Tailscale stays connected (after sleep or a
  network change, for example): it checks the page every half minute and when the Mac wakes, and restarts when it
  doesn't answer twice in a row. A start that fails for a passing reason is retried, waiting longer each time.

## [0.2.18] - 2026-10-13

### Added
- Light mode: Settings → General → Appearance offers System, Dark or Light as preview cards; System follows macOS as
  it switches. Code in the editor uses a light palette made for reading on white. Terminals keep their own theme, and
  the menu bar popover and mini window stay dark. Dark remains the default.
- Allow or deny a permission request from Claude Code or Codex right in its notification (and in the mini window):
  the notification shows what is asked, and the answer is typed only while that same request still waits.
- A new first-run onboarding: light or dark, the agents found on this Mac, the terminal theme, how you work and
  notifications, each on its own step; Get started then opens the follow-along tour.
- Attach images from the remote page: a paperclip button beside the prompt box (or paste / drop) sends pictures with
  the next prompt, and Claude Code / Codex receive them as images. Large photos are shrunk on the phone first.
- Find in the file editor: ⌘F opens a find bar with all matches highlighted and a match count; ↩ / ⇧↩ step through
  them.
- Password boxes on the remote page and in the remote access settings show the character just typed for a moment,
  and an eye button shows or hides the whole password. They point out when Caps Lock is on.

### Changed
- Remote page: Enter is the first and larger key in the key row and stays at the left; prompt buttons line up with
  the text box.
- Remote access passwords use English letters only: Korean input is refused with a message instead of being saved
  as a password a phone keyboard could not type.

### Fixed
- Remote page on phones: the terminal keeps its history and no longer jumps to the bottom while you read; a swipe
  scrolls full-screen programs such as Claude Code; tapping the terminal opens the prompt box's keyboard; the voice
  input popup fits the screen.
- A notification's "open" link goes to its terminal, also when the remote page is already open and for plain
  terminals.

## [0.2.17] - 2026-10-12

### Added
- In-app browser on Windows, built on Microsoft Edge WebView2: the browser panel, one browser per terminal,
  agents' `agentty browser` / MCP tools and plugins' browser calls work as on macOS. Where the WebView2 Runtime is
  missing, Agentty offers to download and install Microsoft's signed installer. Local HTML files open in it too.
- Relationship diagram in the Databases panel (MySQL, MariaDB, PostgreSQL, Oracle, MongoDB): tables as cards with
  their column comments, declared foreign keys drawn as solid lines, and references inferred from column names
  (`user_settings.user_id` → `users`) as dashed lines that can be hidden. Drag cards, pan and zoom; the board opens
  centered and fitted.
- The agents panel shows subagents in detail: a timeline across subagents colored by tool kind, each one's current
  step, plan progress, files changed and errors, and a step list whose output or diff opens on click. The view can
  be moved, resized or opened in its own window.

### Changed
- The Korean interface and user guide read more naturally and more briefly.

### Fixed
- Dialogs (such as "an AI is already working here") no longer open behind the in-app browser.
- Korean input on Windows with IMEs that need it: the 한/영 and 한자 keys work, and a syllable typed right after
  another is no longer dropped.
- On Windows, turning on "always Bypass" (or changing reserved words) reaches agents started in PowerShell panes
  that were already open.
- Windows browser stability fixes.
- On Windows, a crash or a UI thread that stops responding leaves its cause in Agentty's local crash log, to help
  diagnose it. Nothing is sent anywhere.

## [0.2.16] - 2026-10-11

### Added
- Plugin permission `terminal.proxy` and plugin API version 6 with `terminal/setProxy`: a plugin can route the terminals and AI sessions opened from then on through a proxy it runs on 127.0.0.1. The Node SDK adds `setTerminalProxy`.

### Changed
- Proxy monitoring moved out of Agentty into the [Proxy Capture](https://github.com/empty-user77/agentty-proxy-capture) plugin, installed from Plugins → Install from Git. The Monitoring → Proxy tab is removed.
- In a plugin's panel, ticking a checkbox or flipping a toggle counts as using the plugin, like a click, so the plugin
  can act on it in your terminals right away. Typing in a field still does not.
- The Korean user guide reads more naturally.

## [0.2.15] - 2026-10-10

### Added
- Voice input in the Mac app: a microphone in the status bar of agent tabs (Claude Code, Codex, …)
  and chats shows whether it is recording. Click it or press ⇧⌘M, speak, and the words go into the
  prompt; Enter sends them straight away, Esc cancels. Speech is transcribed on your Mac by a local
  model and no audio leaves the computer.
- Settings → Voice input: install the Small or Large-v3 Turbo model (Turbo is recommended and the
  default), pick the one in use, delete a model, and set the language (automatic, Korean or
  English). Transcription uses the GPU and a vocabulary of developer terms, and ignores silence
  instead of inventing sentences. The same controls stay on the remote access page.
- Development board (Settings → Development board, off by default): a kanban board of tickets that
  agents work on. Moving a ticket to "instructed" creates a worktree and starts its agent with the
  ticket, and the ticket follows the agent through development, review and QA.
- Work on later (TODO): right-click a tab or a split pane to set it aside while its terminals keep
  running; a TODO button beside the start page lists them per workspace and brings them back.
- From three sidebar plugins on, the unpinned ones fold into one activity-bar item; pin the plugins
  you use most to keep their own icon.
- Settings → About shows build information (version, commit, build date, target) and the plugin
  and marketplace API versions.
- The synced sessions list scrolls, shows up to 50 sessions and links to the sync repository.

### Changed
- Build my idea is a card in the start page's "Get started" grid, and Chat · team has its own icon.
- The text caret blinks in text fields.
- A plugin panel with no open tab shows a clearer, plugin-neutral message.

### Fixed
- Messages written in a chat while the lead agent starts, works or waits on you are delivered once,
  in order, and their bubbles clear.
- The close pane / tab dialog takes the keyboard: Enter confirms, Esc cancels.
- A tab started with a command chain (`cd <folder> && claude`) is titled after the program.
- A floating plugin panel stays inside the window and docks again when dragged narrower.
- Voice uploads from the remote page are smaller and limited in size and number.

### Security
- Plugin network requests check every address a name resolves to, and conversation and app-state
  files are created private from the start.
- Development board tickets are passed to agents as data, and a damaged board file is kept aside
  instead of overwritten.

## [0.2.14] - 2026-10-08

### Added
- Chat workspaces: chat with one lead agent that plans the work and starts up to four workers, each
  in its own terminal and git worktree, reporting back as they finish a turn. In a git repository
  the chat gets its own branch — workers start from it and are merged back, and your project folder
  is left alone until you ask for the result. Optional reviewers read and run the workers' changes
  without editing; pick the worker and reviewer agents (Claude Code or Codex) from the chat's bar.
  Start one from the start page or the + menu, and drive it from the remote page too, voice included.
- A chat workspace watches the plan usage of the agents it runs and shows the window closest to
  running out in its bar — amber from 70%, red from 85% — with how full it is and when it resets.
- Plugins can offer tools to the AI agents you run: a plugin that asks for the new `mcp.tools`
  permission exposes its tools to Claude Code and Codex in Agentty over MCP, with an "Allow MCP
  connection" switch on its Permissions tab (on by default) and every call checked and logged on
  the host side.
- Plugin panels can show pictures and node graphs (plugin API 5): `image` draws a picture from the
  plugin's own folder and can take pictures dropped from the Finder, and `graph` lays out node cards
  on a canvas joined by wires, with ports, states and nodes the user can drag — the way an image
  pipeline is drawn. A graph can take the panel's height, and the user zooms it (buttons, or ⌘ /
  Ctrl with the scroll wheel) and scrolls inside it.
- Voice prompts from the remote page: tap the microphone, speak, and the words appear in the
  prompt box to check and send. The clip is transcribed on your Mac by a local model you install
  from Settings → Remote access (a one-time download, verified and kept on the machine); no audio
  ever leaves your computer.
- Plugin panels for real tools, continued: text fields suggest as you type (`completions` — the
  variables of an API client from `{{` or a few letters), a grid's sidebar column can be dragged
  wider or narrower (`resizable`, the width sent back to keep), and a plugin can open itself in an
  Agentty window of its own (`workspace/openWindow`, or the link `agentty://open/<id>?window=new`).
  A grid can take the panel's height with each column scrolling on its own (`fill`), tabs keep
  their strip while their content scrolls, scroll sideways when they do not fit and can carry a
  `+` menu (`addMenu`), list rows can be marked `selected`, and a button with only an icon is a
  square.
- Plugin panels have eleven new elements (plugin API 4): cards, grids, tabs, tables, label/value
  lists, stats, progress bars, callouts, drop-downs, checkboxes and code blocks with syntax colors
  and a copy button.
- A plugin workspace without pages (a plugin that does not drive the browser) is the plugin's
  panel across the whole area, with the tab's terminals under it only while a job runs; a
  drop-down beside a field takes the width of its options instead of half the row.
- Layout for real tools: a grid's columns can be given widths (`["240px", "1"]` is a sidebar
  beside a page), list rows can be indented as a tree and carry a colored tag (an HTTP method),
  tabs can have a close button, and text fields can use the monospace font for code and JSON.
- UI Gallery, a plugin that comes with Agentty: every panel element live with the code that draws
  it, and whole example screens to start a plugin from. A new guide, "Designing a panel", says
  which element to use for what.

### Changed
- Plugin panels look more like the rest of Agentty: buttons and fields share one height, list rows
  show their icon in a tinted tile, and titles, badges, switches and empty lists were redrawn.

### Fixed
- Voice dictation in an agent that records from the microphone (for example Claude Code or Codex
  `/voice`) now works inside Agentty's terminals: the app carries the microphone entitlement and
  usage description, so macOS asks for microphone access the first time instead of silently
  denying it.
- A program plugin's Permissions tab no longer fails to draw its warning icon when opened.

## [0.2.13] - 2026-10-03

### Added
- Remote access opens on a home page: what waits for you, what is working, every workspace and
  your plugins with their state and what each automation is doing.
- Remote access can open a new tab (terminal, Claude Code or Codex) in a workspace and wake a
  sleeping workspace, without changing what the Mac's screen shows.

## [0.2.12] - 2026-10-02

### Fixed
- Remote access no longer refuses to start with "Tailscale is already sharing something else on
  port 8743" when what is left on that port is an earlier Agentty's own, now-closed page. Agentty
  takes it over; anything else on the port is still left alone.

## [0.2.11] - 2026-10-02

### Added
- Remote access: open your workspaces from a browser on your phone, tablet or another computer
  over your own Tailscale network. See every workspace, tab and split pane with its status, watch
  a terminal live and type into it, answer an agent's question with quick buttons, send prompts,
  and get browser notifications. Open it from the globe-and-monitor icon in the side menu.
  - Reachable only through Tailscale, only by the Tailscale account that owns the Mac, and only
    with a web password; it stops within seconds whenever Tailscale disconnects and comes back
    when it reconnects.
  - A green dot on its icon shows when it is on; Unlock on its page lifts a sign-in lock.
  - Hide it entirely in Settings → General, or one workspace from that workspace's menu.
- Slack, Discord and Telegram notices arrive as formatted cards; Telegram folds the agent's reply
  into an expandable quote. With remote access on and details included, they link straight to the
  terminal.
- Notifications can also be sent while the session is on screen, for when Agentty is open but
  used from elsewhere.
- An HTML file open in the editor can be shown as a page in the in-app browser.

### Fixed
- Mini mode, the menu bar list, notifications and chat messages name a workspace exactly as its
  sidebar card does.
- A chat notice that fails to send shows in the notification list with the reason.
- Slack channel names in Korean and other scripts are accepted.

## [0.2.10] - 2026-10-01

Replaces 0.2.9, which was withdrawn shortly after release.

### Changed
- Diagnose problems moved from the wrench on each pane's bar to its own section in
  Settings → System check; Help → Diagnose problems stays.

## [0.2.9] - 2026-10-01

### Added
- Help → Diagnose problems, also the wrench on a pane's bar: checks the agent CLIs, their settings
  and the terminal setup — an agent installed but not found by new terminals, several copies of one
  CLI, Claude Code's fullscreen screen turned off, settings files with a syntax error, variables
  that confuse Claude Code set in shell startup files, missing terminal integration files. Fix or
  Fix all puts them right and keeps a copy of every file it changes.
- With several copies of Claude Code or Codex installed, Agentty starts the newest one, in tabs and
  when typed into a terminal; the status bar and System check show that version.
- Tab strip: a Git button to clone a repository into the terminal's folder, searching GitHub when
  the `gh` CLI is signed in. It shows in a plain terminal whose folder is empty or holds only
  folders.
- Settings → Windows lists every Agentty window with its workspaces: bring forward, reopen or
  delete.
- Settings: an option to start Claude Code and Codex in their own no-approval mode, for
  tabs and for agents typed into a terminal (off by default).
- Workspace search says where each result matched and marks the words in the conversation line.

### Changed
- Claude Code keeps its fullscreen screen in Agentty when it was chosen with `/tui fullscreen`.
- When another agent already works in the folder, the question where a typed `claude` or `codex`
  starts no longer prints a line in the terminal; unanswered for 30 seconds, the agent starts where
  it was typed.
- The Files button keeps its tree icon and turns purple when worktrees are around.
- Faster conversation search while typing; search boxes have a clear button and Escape clears them.
- Notifications are silent.
- Narrow panes show a short status instead of a cut-off one.
- Cosmica plugin 1.2.0: save on top, save into Cosmica folders, one-click continue of a note.

### Fixed
- Each pane's AI status bar follows its own session: several Codex panes in one folder no longer
  show each other's model and context.
- The bot token and channel fields in Settings → Notifications take the keyboard again.
- A workspace linked into a session no longer disappears when its parent sits in a collapsed group.
- Settings → Terminal style scrolls smoothly.

## [0.2.8] - 2026-09-30

### Added
- Worktrees in the Files panel: the worktrees of the repository a pane is in, or — in a folder of
  projects such as your home folder — of every project under it, grouped and foldable, the project
  worked on last first, each with when it was last worked on. The Files button turns purple with
  their count. Double-click a worktree (or right-click → Open in this terminal) to carry on there;
  "Clean up and go back to the project folder" removes a merged, clean tree at once and otherwise
  says first what would be lost. It is never offered while an agent or another pane works there.
- Branch picker right-click menu: switch, rename, new branch from here, copy name, delete
  (optionally also on the server) and delete on the server. A switch refused because another
  folder has the branch checked out offers to open that folder.
- "Resolve with AI" for merge conflicts and diverged pulls opens Claude Code (or Codex, or another
  installed agent) in the repository with instructions.
- The menu bar popover shows the computer's CPU and RAM load.

### Changed
- Lower CPU use while idle and in the background: spinners and the cursor redraw only what they
  need, pane checks run off the UI thread, panes in the same folder share `git status`, and the
  Files and Docker panels pause while the window is out of sight.
- A pane's header shows only its folder name; the status bar has the full path.
- One question from an agent gives one notification instead of up to three.
- `agentty tasks` sent from a folder outside git uses the asking pane's project.

### Fixed
- Notifications followed what the window last drew: with the window hidden or the screen locked,
  a finished turn could go unannounced. They now go by whether Agentty is the active app.
- A shell whose worktree folder was removed (an agent cleaning up) lands in the project folder, and
  is shown there, instead of in a folder that no longer exists.
- Removing a worktree with its branch keeps a branch whose commits are not in the default branch,
  also when it was pushed; before, a pushed branch could be deleted locally and on the server.
- Cleaning up a worktree asks first when an ignored `build/`, `out/`, `dist/`, `.cache/` or
  `coverage/` folder holds files.
- The Files panel's refresh button also looks for new worktrees.
- Usage totals stay right when a transcript file is replaced.

### Security
- A connector's API key is only sent to the host it was entered for; changing the host needs the
  key again. Importing a configuration file follows the same rule.

## [0.2.7] - 2026-09-29

### Changed
- The sync repository's name in the sync popover and in Settings → Sync opens its page on GitHub
  (or its web address for another https remote).

### Fixed
- Settings → Sync showed "Custom, 1 day" for removing old sessions before the repository's own
  period was read; it now shows the default, 365 days.
- Typing in a plugin panel's field is no longer undone when the plugin redraws its panel (a status
  line, a countdown): deleting a digit or retyping a name stays as typed.

## [0.2.6] - 2026-09-28

### Fixed
- Settings → Sync found the GitHub CLI only when Agentty was started from a terminal: opened from
  the Dock or Finder, it said `gh` was missing or signed out. Sync now looks where your shell and
  the usual installers put `gh` and `git`.
- A long repository URL in Settings → Sync stays inside its field instead of running over the
  Connect button.

## [0.2.5] - 2026-09-28

### Added
- Session sync: workspaces and their agent sessions follow you between computers through a private
  git repository you own, connected with the GitHub CLI or plain git (Settings → Sync, which offers
  your empty private repositories and the ones already used for sync). A workspace syncs when its
  agents are idle — after a turn, when a tab closes, every five minutes when nothing happens, or on
  demand — and a sync that fails is tried again by itself. The sync icon next to the notifications
  shows the sessions of the workspace in front from every computer: continue one here, bring back
  sessions this computer does not have (Session history → Synced), see branches when two computers
  went on separately, and hand a session's context to the agent in front. Tokens and keys in
  conversations are masked before they are uploaded, and sync stops if the repository becomes public.
- Old sessions: sessions unchanged for 30, 90, 180 or 365 days (or a number you choose) are no longer
  synced, and the sync popover asks before deleting them from the repository. The period is saved
  with the repository, so every computer uses the same one.
- Settings → Sync shows this computer's id and what it keeps in the repository. Every Agentty on a
  computer counts as one computer; deleting a workspace with "Also delete sync data" removes it for
  every computer.
- Sync settings (Settings → Sync): your settings, custom commands, connectors, imported themes and
  plugins' settings follow you between computers through the sync repository; the newest change
  wins. Secrets are never synced, and a part of the settings that looks like it holds one stays on
  its computer, with a note saying which.
- Settings → Backup: export your whole configuration — settings, custom commands, connectors,
  database connections, agent sign-in methods, imported themes, installed plugins and their
  settings — to one file, and import it on another computer or after a reinstall. Secrets can go
  along, encrypted with a password you choose. Each import keeps the configuration from before it.
- Plugins can say which AI agents they work with (`agents` in `agentty-plugin.json` or their
  marketplace entry); the Plugins page lists them under "Available AI".

### Fixed
- After a restart, a session that was open in two tabs resumes in one of them only, so two agents
  never write the same conversation.

## [0.2.4] - 2026-09-28

### Changed
- Every terminal has an in-app browser of its own. Selecting a terminal shows its browser as it
  left it (or none, if it never opened one), and pages of the terminals out of sight keep running.
  Links clicked in a terminal, its servers' port chips and servers that open by themselves go to
  that terminal's browser. An agent's `agentty browser` commands and browser tools work in a tab of
  its own there and never reach another terminal's page, a page you opened, or a plugin's page, so
  agents in several terminals can test at the same time; its page keeps one layout width on screen
  and off (scaled to fit the panel). Closing the panel hides the terminal's browser until it is
  opened again; closing the terminal closes it. Cookies stay shared; Settings → Browser can give
  each agent's tab its own (macOS 14 or later).
- The in-app browser stays within limits: at most 6 terminals' browsers run out of sight, and
  its pages together use at most 30% of the computer's memory (Settings → Browser). Beyond either,
  the browsers out of sight are unloaded, the one seen longest ago first (never one whose agent
  sent a command in the last two minutes); an unloaded page loads again when its terminal is
  selected or its agent sends a command.

### Added
- Monitoring → In-app browsers (the first tab, where Monitoring opens): every in-app browser open, with its workspace and
  terminal (or plugin), a small picture of its page, its state and memory, and buttons to go to its
  terminal or close it at once.

### Fixed
- The in-app browser can always be closed. While an agent had sent it a command in the last two
  minutes, the panel's close button, the X of its last tab and the toolbar's browser button did
  nothing; now they close it, and the agent's tab goes on working out of sight.
- Opening a page from one terminal no longer replaces the page another terminal or a plugin was
  working in.
- A page opened over the window (Settings and the like) or a plugin's workspace no longer discards
  browser tabs that were still at work.
- An empty text field of several lines shows its caret, as a one-line field does.

## [0.2.3] - 2026-09-27

### Added
- Plugins can lay out their browser pages the way a site needs: a set width, a minimum width, or a
  phone's page instead of a squeezed desktop one (macOS).

### Changed
- Picking a phone in the in-app browser's responsive mode now also asks sites for their phone
  pages, as a phone would (the page reloads when that changes). Tablets and typed-in sizes keep
  the desktop page, as iPad Safari does.

## [0.2.2] - 2026-09-27

### Added
- Plugin automations say what they are doing: their tab and sidebar card spin with a status line,
  and the menu bar list shows them under Plugins, with how long they have been running.
- Plugins can make videos (from SVG scenes or HTML animations; macOS), turn SVG into PNG, let you
  pick files, choose which agent and model does a job, and show their steps as a flow with a
  settings popover beside the panel.
- While an AI works a page in the in-app browser, the page is locked against stray clicks, with an
  Unlock button.
- An AI job a plugin opens beside an automation's terminal takes the tab's focus view while it runs.

### Changed
- Plugin automations keep running unattended: App Nap and idle sleep are held off while they work,
  their pages keep loading behind a locked screen, and closing the window while a plugin runs keeps
  its pages working.
- Agents a plugin started for a single, finished job are no longer reopened when Agentty starts.

### Fixed
- Typing in a plugin panel's field and pressing a button right away no longer loses the text.
- Longer translations and narrow windows no longer push buttons, labels and links past the edge of
  their panel or over the one beside it: the plugin list, the Monitoring, Usage and Plugins headers,
  Settings rows and links, the session list, dialogs, the start page footer and more. Wide windows
  look as before.

## [0.2.1] - 2026-09-25

### Added
- The file editor shows Markdown rendered the way VS Code's preview does (Preview button, ⇧⌘V;
  macOS).
- `agentty --help` and `agentty --version`.

### Fixed
- macOS: running `agentty` with a command it doesn't know (for example an agent trying
  `agentty --help`) started a second Agentty, with another menu bar icon. Agentty now runs once per
  user: a second launch brings the running one forward, and extra copies already running are
  closed when Agentty starts.
- Plugin workspaces are easier to use: they sit in a "Plugins" group with the plugin's logo, and
  the workspace list, sessions, the home tab and the panel's close button always lead back out of
  them while the plugin keeps running. With every automation closed, the panel offers a new one.
- Plugins receive the language Agentty resolved, so "System" no longer reaches them as English.
- Plugins installed from a folder, Git or a dev link are labelled "Installed manually".

## [0.2.0] - 2026-09-25

### Added
- Agentty is open source under the Apache License 2.0. The source, the documentation and the
  releases now live at [github.com/empty-user77/Agentty](https://github.com/empty-user77/Agentty);
  updates come from there from this version on.
- In-app notifications have an X that closes them right away.
- macOS: install with Homebrew — `brew install --cask empty-user77/agentty/agentty`.
- Plugins can work on websites for you in the in-app browser, on the sites they name, while you
  stay signed in there yourself: read pages, click, type and post. Several sign-ins of one site can
  be used side by side.
- Plugin workspaces: a plugin can have a workspace of its own, where every tab is one automation
  with its own panel, browser page and terminals.
- Plugins can keep files (pictures, videos, drafts) in a folder of their own, and hand work to an
  agent that only reads and writes files there.
- A plugin installed from outside Agentty shows what it can do and waits for your OK the first time
  it would start.
- X Feed, the first plugin built on this, is available separately
  ([agentty-social-manager](https://github.com/empty-user77/agentty-social-manager)).

### Changed
- The Plugins page reads the marketplace again when you open it and the last read is more than an
  hour old.
- The dialog that asks before an agent starts parallel sessions shows each session's whole prompt.
- The Plugins page says plainly that a plugin running as a program has your own access outside
  Agentty; its permissions limit what it can ask Agentty to do.
- About and Help link to the documentation at agentty.run/docs.
- Agentty opens as you left it: the window's size and place (on a screen that is still connected),
  the sidebar hidden or shown, the files panel, the in-app browser with its tabs, a plugin panel,
  the Docker and database panels, and a pane in focus view.
- The recent sessions list shows each agent's logo in its own colours.
- Quitting while terminals are running asks first ("Every session running in Agentty ends when it
  quits"): ⌘Q, the menu, the menu bar popover's Quit and, on Windows and Linux, closing the main
  window. A restart to install an update does not ask.

### Fixed
- A tab opened in a workspace right after its last tab closed was not saved, and opening that
  workspace again from the list closed it.
- A layout file that could not be read in full (written by a newer version, or damaged) no longer
  empties every workspace: what can be read is kept, and the file is copied aside first. The layout
  is flushed to disk before it replaces the old file.
- Panes that end together (a logout or shutdown ending their shells) no longer vanish from the
  saved layout before Agentty quits.
- A pane whose folder is missing at startup (an unplugged drive) keeps that folder in the layout
  instead of switching to the home folder for good.
- Dragging a divider between two very narrow panes no longer crashes Agentty.

## [0.1.21] - 2026-09-23

### Changed
- A new version no longer opens the update popup while a terminal is running, since installing
  restarts Agentty and ends its sessions. The status bar says an update is available; click it to
  install when you are ready. The click checks again first, so the popup offers the newest version.
- macOS: Option is used as Meta by default (Settings → Terminal), so Option shortcuts work in
  shells and agents — word moves and deletes, Claude Code's Option+P / Option+T. Turn it off to
  type characters such as é with Option.

### Fixed
- Windows: panes now remember where you are. A `cd` in PowerShell is followed, so after a restart
  every tab and split reopens in its own folder, and new tabs and splits open where the current
  pane is, instead of all falling back to the workspace folder.
- Windows: Claude Code and Codex running in a pane are now recognised (status, session, model),
  including when installed through npm.
- Claude Code or Codex started by hand in a terminal comes back after a restart, resuming its
  conversation, like an agent tab Agentty started. An agent that moved to another conversation
  (`/clear`, `/resume`) resumes the one it was in last, not the one it started with.
- macOS: ⌘⌫ / ⌘⌦ delete to the start / end of the line and ⌘← / ⌘→ jump to its start and end in
  terminals, Claude Code and Codex, as in iTerm2 and Ghostty. ⌥⌦ deletes the next word.
- Windows and Linux: Alt shortcuts reach the terminal (Alt+B / F / D in shells, Claude Code's Alt+P,
  Alt+T, Alt+V); they did nothing before.
- Windows: Ctrl+V pastes and Ctrl+C copies selected text (and still interrupts without a
  selection), as in Windows Terminal.
- Ctrl+Backspace deletes a word in Claude Code and Codex, and Ctrl+/ is undo.

## [0.1.20] - 2026-09-23

### Added
- The in-app browser has a responsive mode, like Chrome's device toolbar: the phone button next to
  the address bar lays the page out at a device's size (iPhone, Pixel, Galaxy, iPad, laptop,
  desktop) or any width × height, centred and scaled to fit the panel. The size can be typed,
  rotated, or dragged from the right and bottom edges. Agents set it with
  `agentty browser viewport <WxH|device|off>` (MCP: `browser_viewport`) and are told to check
  their pages at phone and tablet sizes.
- Settings → General → Prevent sleep can stay on for a set number of hours (1–72) instead of
  always; it then turns itself off, also when the time ran out while Agentty was closed. The time
  left is shown under the switch. "Always" stays the default.

### Changed
- The AI CLI status bar shows the ports of local servers started in a pane by default (it was
  off until turned on in Settings → Appearance → Status bar).
- "Later" in the update popup keeps it away for 24 hours, across restarts; a newer version is
  announced right away. Meanwhile the update shows in the status bar in place of the version
  ("Update available v0.1.20"), and a click there opens the popup again. The floating update
  button over the workspaces is gone.
- Moving a tab to another workspace shows each workspace's colour as a dot before its name.

### Fixed
- On Windows, the Codex session folders are linked again when Agentty or what starts it runs
  inside a terminal pane: the link is now made directly instead of through PowerShell.
- A Codex session link that an earlier attempt left broken or empty is made again, instead of
  staying broken for good.
- On Windows, terminals use the regular PowerShell 7 install over the Microsoft Store copy when both
  are installed: under the Store copy, what programs write to AppData is redirected into its
  package, where other programs can't find it.

## [0.1.19] - 2026-09-23

### Changed
- On Windows and Linux, terminals keep the bundled JetBrains Mono when no font was picked, and
  D2Coding is no longer recommended there: PowerShell's glyphs break in it. macOS is unchanged.

### Fixed
- Database query results scroll sideways: columns past the right edge of the page can be reached.
- On Windows, linking the Codex session folders and showing notifications no longer fail when
  Agentty (or what starts it) runs below PowerShell 7.

## [0.1.18] - 2026-09-23

### Added
- For someone using Agentty in Korean, terminals use D2Coding — whose Hangul is exactly two columns
  wide — when it is installed and no other font was picked. When it is not installed, the first-run
  setup and Settings → Terminal Style recommend it, with a link to get it.
- Settings → Terminal Style → Font has a "Default" choice, which follows the language.
- Launch opens on a dashboard of the Vercel account when the focused folder is not a web project:
  which command-line tools are installed, which of GitHub and Vercel are signed in, and every
  project on the account with the repository it deploys from drawn as a code → build → live
  diagram. Both logins can be done from there, before there is anything to publish. A folder that
  can be published still opens on the publishing steps, and the two are a tab apart.
- Monitoring → Worktrees lists every git worktree on this computer, grouped by project: when it was
  last worked on, uncommitted changes, commits not merged yet, its pull request and its size.
  Several can be removed at once, with their branches when nothing on them would be lost; the
  project folder itself and worktrees open in a pane are never removed.
- Monitoring → Disk shows how full the disk is, which folders take the room, and what can be
  cleared without anything noticing: each project's build output ("Remove build junk") and caches
  ("Clear cache"), the development tools' caches, the trash and logs. Dependencies and anything a
  project needs to run are never offered.

### Changed
- The first-run setup is shorter, and now includes the terminal font.
- A new AI session opened where another is already at work asks where it goes — "Create a new
  worktree" or "Open the existing worktree" — instead of always getting a worktree of its own: two
  sessions on one branch, to look at it or work on it together, is often what is wanted. The same
  question comes up for `claude` or `codex` typed into a terminal, which waits for the answer.
- Launch no longer asks for a GitHub login it does not need: a signed-in GitHub CLI is used as it
  stands, and so is an SSH key this computer already has — enough to push to a repository that
  exists. A login is asked for only when a repository has to be created.

### Fixed
- The menu behind a plugin panel's layout button drew under the panel's contents; it is on top now.
- Scrollbars can be dragged, and a click on the track jumps there.
- A split pane's bar no longer cuts the model's name: "Opus 5.5 (1M context)" came out as "Opus 5"
  once the pane was narrow. The full name and version always show; short of room the window reads
  "(1M)" and the context meter keeps only its figure, while the folder and branch give way — and the
  pane's own zoom and close buttons stay put.
- A new Claude Code session is named by its own welcome banner until it answers, instead of a guess
  from other sessions: one started with `--model sonnet` shows Sonnet straight away.
- A model picked with `/model` shows on the pane's bar right away, not a few prompts later, and a
  new Claude pane names the model it really runs on.
- Underlined text in the terminal (links, for one) is underlined to its last letter.
- Launch follows the terminal you are looking at: it shows that terminal's folder, opens on the
  publishing steps for a web project and on the dashboard otherwise, and shows a spinner at once
  while a new folder loads. Connections that are all set, and a checklist that is all done, take a
  single line.

## [0.1.17] - 2026-09-22

### Added
- The context panel carries a compact button beside the figure it is about: it runs the agent's
  own compaction command (Claude Code and Codex), whatever the number says. The bar's own compact
  button now appears from 70% — where the meter already turns orange — instead of 80%.
- Double-clicking a split pane's bar — its status, or the icon it is dragged by — enlarges that
  pane, and puts it back on the next double click.
- Clicking a working tree in the files panel goes to the terminal already working in it, on top of
  showing its files. The right-click menu offers the same as its own item, beside "Open a new
  terminal here".
- Removing a working tree whose branch was pushed can delete that branch on the remote as well. The
  tick is off by default, appears only for a branch the repository already knows a remote one for,
  and the remote branch only goes once the local one really went — a branch git kept holds commits
  the remote is the last copy of.

### Changed
- Removing a working tree asks in a dialog that names the branch and says what goes with it. Both
  ways of removing one — the bin on the row and the two menu items — used to want a second click on
  the same red item, which says nothing about what is about to happen and is easy to hit twice.
- The dialog stays on screen with a spinner while git works, instead of closing and leaving the
  panel looking frozen.

### Fixed
- The files panel no longer walks every terminal's folder up to its working tree on every frame and
  every row of the list, which is what made it stutter while a working tree was being deleted.

## [0.1.16] - 2026-09-22

### Changed
- The terminal cursor is a bar. A settings file carries every field, so a block in an old one is
  the previous default rather than a choice: anyone who picked a shape picked one of the other two
  and keeps it.
- A workspace card answers a right click with the menu its `…` opens.

### Fixed
- What is being composed with an input method is back on the line, where the text will land.
  v0.1.15 moved it into a chip below the cursor so it could never cover the program's own text; it
  cannot, but it also flashes a box under every syllable, which is most of what typing Korean,
  Japanese or Chinese looks like. Where it goes is decided by whether the terminal cursor means
  anything: a shell leaves it where the text will land, and a program that draws its own input box
  hides it, so there the composition follows the last thing written on that line instead.
- The context memory panel belongs to the pane whose meter opened it. In a split it opened in every
  pane at once, and then — once that was fixed — in the right pane with another pane's reading.

## [0.1.15] - 2026-09-22

### Added
- The plugin protocol is at version 2. A plugin says which one it was built against, and an
  Agentty that speaks less than that lists it and says to update rather than installing a module
  it cannot run.
- A plugin can wait (`host/timer`) and can hear how the agents it started are getting on
  (`pane/status`, with `workspace.read`, whether or not the window is being drawn) — what a plugin needs to walk a piece of work through
  several agent sessions. `docs/plugins/agentos.md` describes that shape, and Blogger AgentOS in
  the marketplace is a skeleton of it: outline, draft and edit, each one asked of an agent you can
  watch and checked before the next one is offered.
- Plugins can be written as compiled programs: a Rust crate built for WebAssembly, shipped as one
  `.wasm` file that works on macOS, Windows and Linux. Agentty runs the module itself and hands it
  three functions — send a message, write a log line, read the clock — so such a plugin has no
  files, no processes and no network of its own, whatever its code says, and everything it asks for
  goes through the permissions in its manifest. The Rust SDK and two worked examples live in the
  [marketplace repository](https://github.com/empty-user77/Agentty-Marketplace), which is where
  plugins are published.
- A plugin panel opens the way it suits: docked beside the terminals (as before), floating over the
  window, in a window of its own that can be moved and resized, or filling the whole area. The
  plugin says which it prefers; the layout button in the panel's header changes it and remembers.
  A docked panel can no longer be dragged so wide that the rest of the window is squeezed — past
  what fits, it becomes an overlay.
- Plugins choose where their panel is reached from: the activity bar on the left (`sidebar`), the
  tab strip above the terminals (`pane`, where they have always been) or the status bar at the
  bottom (`status`). The activity bar scrolls once there are more items than fit.
- `net.request`: a plugin may make HTTP requests to addresses it chooses. Agentty bounds the
  method, the headers, the body and response sizes, the redirects and the time, sends nothing of
  yours with the request, and writes each call to the plugin's log with the URL redacted. A request
  can go through an HTTP proxy the plugin names. Every address a redirect names is checked like the
  first one, and what was given for one host is not carried to another.
- Agentty bundles no plugin modules: the ones it used to carry are published like everyone else's,
  with their source and their checksum where anyone can read them.
- The marketplace list is kept between runs, so the Plugins page has something to show before the
  network answers — and still does when it cannot reach it, saying how old what it shows is.
  Plugins with a newer version in the marketplace say so in the list, and **Update all** takes
  them one after another.
- A plugin can put text on the clipboard (`host/copy`) — what a panel's "copy this" button needs.
  Agent Rest Client uses it for **Copy as cURL**: the request as it would actually be sent, with
  the environment's values filled in and every value quoted so a shell reads it back as one.
- A marketplace: **Plugins → Marketplace** lists what
  [Agentty-Marketplace](https://github.com/empty-user77/Agentty-Marketplace) offers, and installing
  one downloads its module and checks it against the checksum in the listing — a module that does
  not match is refused before anything is written. Only WebAssembly plugins are offered there, so
  what you install from a list reaches nothing but the permissions you saw before installing it.
  Plugins you keep to yourself are still installed from a folder or a Git repository.
- Agent Rest Client, installed from the marketplace in one click. An HTTP client as a plugin: requests with headers, a body and authorization;
  environments whose values fill in `{{placeholders}}` everywhere in a request; a collection of
  saved requests; a proxy and a timeout; and the response with its status, time, size, headers and
  pretty-printed JSON.
- Plugins can keep things between runs (`storage/get`, `storage/set`, `storage/keys`): one
  document in the plugin's own folder, up to 64 keys and a megabyte, in a file only you can read.
  A plugin needs no permission for its own folder, and what it kept goes when it is uninstalled.
- A panel's text field can be a text area (`"rows": 10`): Enter adds a line, a paste keeps its line
  breaks, and Up and Down walk through the lines. For request bodies and anything else that is
  longer than a line.
- The Plugins page is a list beside details: search, then the plugin's description, what it adds
  and where, its permissions in full sentences, where it came from, how it runs and its log.
- A plugin can ship its own logo: a file in its folder (`logo` in the manifest), or — for a plugin
  that is one module and has no folder — the picture carried inside the module itself, in a
  WebAssembly custom section called `agentty.logo`. It is preferred over the icon name everywhere
  the plugin is shown: the tab strip, the activity bar, the status bar, the panel header, and both
  the list and the card on the Plugins page. A logo is never fetched from an address, so installing
  a plugin tells its author nothing, and the picture drawn is the one the checksum covered.
- Terminal style in detail: letter spacing, bold text, and the background, text, cursor and
  selection colours of the chosen theme, each replaceable and each undoable back to the theme's
  own. A real terminal sits under the controls and shows every change at once — the actual
  terminal, with real colours, bold, underline, CJK and Powerline glyphs, not a mock-up.
- The workspace list has a search box: it matches a workspace's name and the conversations held in
  it, so a workspace can be found by something an agent said in it. It can be turned off
  (Settings → General → Workspaces).
- Slack and Discord notifications take a bot token and a channel, as well as a webhook URL. The two
  ways have separate credentials, so switching one does not send with the other's, and each is only
  accepted in its own shape. Slack takes `#general`, a name or an id; Discord takes a channel id.
- Reserved words have a settings page of their own, above Shortcuts.
- Settings → General is grouped — Basics, AI sessions, Workspaces, System — and every explanation
  is one line.

### Changed

- A workspace card's title, path and marks are drawn in whichever of black or white can be read on
  the colour the card carries, measured against the fill rather than assumed. A pale yellow card no
  longer has white letters on it.
- The list view of the workspace list shows the branch beside the name.
- Context memory opens from the Context meter in the pane's own bar, where the figure it explains
  is, instead of from an icon in the status bar along the bottom.
- Switching into and out of mini mode is a fade rather than a resize. Animating the real window's
  frame down to a sliver made everything in it — every terminal, every pane — lay out again at each
  step of the animation, which is what made the switch feel slow.
- A workspace whose agent finishes stays where it is. It jumping to the top of its group is now a
  setting, off by default.
- Plugin commands are reached from the command palette. `paneBar` and `when` are gone from the
  manifest: the bar above a pane had no room to spare. A manifest that still has them loads and
  installs as before, and simply gets no button there.
- Cosmica and Launch are both reached from the tab strip.

### Fixed

- A terminal moved with `cd` comes back in that folder. Where a pane works is saved when it changes,
  so it survives a window closed, a force quit or a crash — not only a clean quit.
- Session Flow no longer draws two sessions on top of each other. A pane that drops out of the chart
  for a moment (a session reconnecting) and comes straight back took the cell a neighbour was
  already in.
- The search box in the sidebar takes the caret when clicked. The click reached the field and then
  carried on to the sidebar, which handed focus to the list, so nothing typed went anywhere. The
  sessions search box had the same fault.
- Typing and scrolling no longer wait on anything. Drawing a workspace card asked git which
  repository its folder belonged to, and asking that means starting a process and waiting for it, on
  the thread that draws. Every keystroke repaints, so every keystroke started one per card and
  waited for all of them — worse in Korean, Japanese and Chinese, where an input method sends
  several events per character. That answer is worked out once in the background now, and three
  smaller things the repaint did for nothing went with it.
- What is being composed with an input method is drawn beside the grid rather than on it. In an
  agent's prompt a syllable being composed landed on top of the text already on screen until it was
  finished: it was placed in the terminal's cursor cell, and a program that draws its own input box
  leaves that cursor somewhere else entirely.
- A tab that has just opened says which model it is on and that it has read nothing, instead of the
  agent's name and a dash until the first answer arrives.

## [0.1.14] - 2026-09-22

### Added
- Workspace cards redesigned: name, branch and path, pull request and open ports, with a bar marking a pane that is
  waiting for you. A workspace that is closed goes dormant instead of disappearing, and its card reads the same
  before and after it is opened again. Workspaces and groups can be given colours, renamed in place, and dragged
  with the list scrolling under the pointer.
- Closing the last tab of a workspace no longer removes the workspace. Each workspace keeps its recently closed tabs,
  and reopening one restores its splits.
- Session links: pick any pane in the window to link to, and the workspaces a link connects are gathered under the
  one it started from. Unlinking puts the list straight back.
- A database panel beside the terminals, with a SQL editor and a result grid — row numbers, NULLs, row detail, and
  columns dragged to a width that is kept per column name.
- A capture proxy that records the requests and responses of a terminal, with credentials in them redacted. It applies
  to terminals that are already open, and it can point this machine's proxy settings at it while it runs and put them
  back afterwards.
- The start page is a tab of its own, wherever you are. The workspace list's header now switches between the thin
  list and the roomy cards, and what was last picked is what comes back.
- Skills, agents and MCP servers are tabs of the monitoring page, beside usage, processes and the capture proxy.
- Picking a file in the files panel's changes tab opens it as a diff — hunk headers, both line numbers, added and
  removed lines — with the file itself one click away.
- Resume offers to compact a session whose context is nearly full, and jumps to the pane a session is already running
  in. Sessions can be deleted.
- The status bar carries the path of the active terminal, and the AI bar carries the context meter, with a compact
  action past 80%.
- Agentty keeps the machine awake while an agent is working.

### Changed
- Korean calls a workspace 작업공간.
- Pull reports what arrived instead of printing raw git output, and branches and pull requests are read for
  workspaces that are folded away.
- Usage keeps an account that has tokens but no price, refreshes faster, and can be refreshed by hand; the plan meter
  appears from 50% up.
- Floating scrollbars stay out of the way until the pointer is inside the area they belong to.
- Links: text that follows a URL is no longer swallowed by it, file paths open in the editor, and pull requests open
  in the external browser.

### Fixed
- MySQL connects with utf8mb4, and a missing password no longer stops the table list from loading.
- Files and images pasted from the clipboard reach the terminal.

## [0.1.13] - 2026-09-20

### Added
- The in-app browser keeps several pages at once. Each tab has its own view, so background tabs keep loading, and a
  page that opens a new window (`window.open`, `target="_blank"`) becomes a tab instead of being dropped. Browser
  shortcuts — reload, hard reload, new and close tab, address bar, back and forward — now work while the page has the
  keyboard, and a hard reload drops the caches before fetching the page again.
- A network panel under the page: how much the page pulled over the network, the requests it made with status, size
  and time, and, for one of them, its headers and bodies. Its height is dragged from the top edge and kept.
- Plugins are listed as small tiles side by side; opening one takes the whole row and shows its links, permissions,
  folder and logs.
- The status bar shows the branch the active terminal is on, and opens the Git page when clicked.

### Fixed
- Copy, paste and select all reach the page in the in-app browser instead of the terminal behind it.

## [0.1.12] - 2026-09-20

### Added
- Notifications: when an agent asks for permission or an answer, Agentty notifies you even while it is in front (unless
  you are looking at that pane). Settings → Notifications can also send these to Slack or Discord (webhook) and
  Telegram (bot), optionally also when an agent finishes; the command or question is included only if you turn that
  on. Webhook URLs and bot tokens are kept in the Keychain.
- Windows and Linux support. Terminals, agents, sessions, usage, Git, plugins and connectors work on both; panes use
  PowerShell on Windows. Shortcuts use Ctrl+Shift (⌘), Ctrl+Alt+Shift (⇧⌘), Ctrl+Alt (⌥⌘) and Alt+1…9 (⌘1…9) there,
  so Ctrl+letter stays with the shell. The in-app browser, menu bar item and mini mode remain macOS-only. See
  `docs/platforms.md`.
- Windows: per-user installer (Start menu, `agentty://` links, "Open in Agentty" on folders, PATH, uninstall from
  Settings → Apps), app icon and version information, single instance, and Settings → System check, which finds
  missing tools (Git for Windows, Node.js, Claude Code, Codex, PowerShell 7) and installs them with one click via
  winget. Newly installed tools are found without restarting Agentty. Linux gets the same System check.
- System check on macOS (Claude Code, Node.js, Codex, Git). While something important is missing, the start page
  shows a bar that leads to it.
- `claude` or `codex` typed into a terminal in a project where another agent is at work starts in a working tree of
  its own, like sessions opened from the + menu.
- Pages (Settings, Monitoring, …) have a home tab first that goes back to the start page.
- File editor: click a file in the files panel to view and edit it in a tab next to the terminals. Syntax colors for
  Java, Kotlin, JavaScript, TypeScript / TSX, JSON, YAML, TOML, Markdown, Rust, Python, Go, shell, HTML, CSS, SQL and
  more; undo / redo, IME input, atomic saves that keep file permissions, and a Format button that uses the installed
  formatter (Prettier, google-java-format, ktlint, rustfmt, gofmt, Black) and says what to install when it is missing.
  Files changed on disk (by an agent, git or another editor) reload, or ask when there are unsaved changes. "Open in
  editor" hands the file to VS Code, Cursor or the system's text editor (Settings → Project → File editor). Large,
  binary and non-UTF-8 files, and links to files outside the project, open read-only or with a notice. Project files
  are never run: formatter settings that are code are refused.
- The Docker and plugin panels can be made wider or narrower by dragging their left edge; the width is kept.
- Closing a tab or pane that worked in a working tree of its own offers "Also remove the working tree and its branch"
  (off by default). Uncommitted changes keep the tree, and a branch with unmerged commits is kept. "Don't ask again"
  in that dialog stops the question without changing "Ask before closing".
- "Send to…" (prompts from links and plugins) can add the session as a split pane in the current tab, and says what
  an open workspace does with the prompt (typed into its waiting agent, or a new tab).
- Agent sessions opened from links and plugins in a project where another agent works get a working tree of their own,
  like sessions from the + menu.
- Right-click a working tree in the files panel: show its files, open a terminal there, show it in the file manager,
  copy its path, remove it (with its branch when that is merged) or clean up a tree whose folder is gone.
- Releases include a Windows installer (`Agentty-X.Y.Z-windows-x64-setup.exe`, also as a `.zip`) for Windows 10 1809
  and later, and Linux packages for x86_64: `.deb` (Debian 12+, Ubuntu 22.04+) and `.rpm` (RHEL 9+, Fedora). The
  installer is per user and needs no administrator rights.
- Windows: updates install in place — Agentty downloads the new installer, checks it against the release checksums,
  runs it silently and restarts. On Linux, Agentty announces new versions and links to the packages.
- Docker panel. In a project with a compose file, a Dockerfile or containers of its own, the status bar shows how many
  of its containers are running; clicking it opens a panel with each compose service's image, state and ports, start,
  stop, restart, `compose up -d`, `compose down` (confirmed first; volumes are kept) and logs in a new terminal tab.
  Without compose it lists the project's containers. Environment values are never shown.
- Databases. In a project whose configuration names a database (`.env`, Spring `application.yml` / `.properties`,
  Prisma, compose services), the status bar shows DB n and the database page lists its connections, tables and rows
  and runs read queries. MySQL, MariaDB, PostgreSQL, Oracle, MongoDB and Amazon RDS. Hidden passwords are entered once
  and kept in the Keychain; connections can also be added by hand. Agents read the same databases with `agentty db`;
  a statement that writes or changes the schema runs only after the user approves the exact statement in a dialog.
- Parallel tasks: an agent can split work into several sessions (`agentty tasks`). Agentty asks once ("Start N tasks
  at the same time?"); each task then starts right away in a split pane of the current tab, in its own worktree from
  the project's default branch, with its prompt already sent.
- Claude Code and Codex started in Agentty get a short guide to what Agentty offers them, and Claude Code an Agentty
  skill for parallel tasks, passed on the command line (Settings → General can turn it off).
- Session worktrees of a project you trust in Claude Code are trusted too, so their sessions start without the folder
  question.
- Prompts from links and plugins that arrive while one is being shown wait for their turn instead of replacing it.
- Help menu: the guide at agentty.run/docs, the quick start, pages for agent status, sessions, Git, databases, Docker
  and plugins, keyboard shortcuts, settings, troubleshooting and the FAQ, and a link for support. Each opens in the
  language Agentty is showing (English, Korean, Japanese or Chinese; other languages open the English page).
- Settings → About links to the guide, the privacy policy, the terms and the license.

### Changed
- The menu bar item tells finished agents apart from ones that need you: a spinner while agents work, `● N` for agents
  waiting for a permission or an answer, and `✓ N` for agents that finished and haven't been looked at.
- API connector keys use the platform's credential store on Windows (Credential Manager) and Linux (Secret Service);
  macOS keeps using the Keychain.
- New session working trees start from the project's default branch instead of the branch the project folder has
  checked out.
- The first-run tour waits until the environment is ready (nothing important missing in the System check).
- The first-run tour is five steps instead of six.

### Fixed
- Recheck in the System check finds tools installed while Agentty runs, including ones whose installer didn't add
  them to `PATH` (Claude Code in `~/.local/bin`): Windows reads the registry's `PATH` correctly, and macOS and Linux
  ask a fresh login shell.
- The System check's description wraps instead of pushing the Recheck button off the page.
- Installing a tool from the System check keeps the page open, so the other missing tools can be started right away.
  While an install runs, its button leads to the tab it runs in instead of starting it again.

## [0.1.11] - 2026-09-19

### Fixed
- Status bar messages ("Linked with …" and others) go away after a few seconds instead of staying until the next
  message, so a closed session link no longer looks linked.

## [0.1.10] - 2026-09-19

### Added
- Build my idea (start page banner, + menu): describe an app in a chat-style box, paste a plan or drop files, and
  Agentty creates a project with your idea, a build guide and agent settings, then starts Claude Code or Codex to
  build it while previewing the app live in the in-app browser. New idea workspaces go into an "Agentty Idea" group;
  Settings → General → "Use idea mode" hides the entry points.
- Launch plugin (built in): put a project on the web from Agentty — installs the GitHub and Vercel CLIs when missing,
  signs in through their browser logins, creates the repository, pushes, sets environment variables and deploys to
  production with the public URL. When a step fails, "Ask the agent to fix it" hands the error to the agent. Finished
  steps show a green check.
- Launch can connect Supabase: pick or create a project, keep its URL and public key in `.env.local`, and apply
  pending migrations before each "Update site".
- Launch recognizes a repository Vercel already deploys from GitHub and shows the live site, the latest deploy's
  state and recent deploys instead of the first-launch wizard; "Publish my changes" then only pushes to GitHub.
- New start page: the "Build my idea" banner, launch cards for the terminal, Claude Code, Codex and your other
  installed agents, recent sessions one click from running again, and an Explore list.
- Settings → Accounts: start Claude Code with an API key, a gateway token and base URL, a `claude setup-token` OAuth
  token, Amazon Bedrock or Google Vertex AI, and Codex with an API key or an imported `auth.json`, for machines where
  the CLI login isn't possible. Keys are kept in the Keychain and can be tested before use.
- Files panel docked at the right (⌥⌘B, next to the split buttons): the folder structure and changes of the project
  the active tab works in, with git status colors. A path can be typed into the terminal or shown in Finder.
- A working tree per AI session: a new AI session in a project where another one is already at work starts in its own
  git worktree on a new `agentty/…` branch, so sessions never edit the same files. The files panel lists every working
  tree with the sessions in it and what changed there, the status bar shows a working-tree chip, and trees Agentty
  created can be removed from the panel once no session works in them and they are clean. Settings → General turns
  it off.
- The + menu opens what you pick in a new tab, a split to the right or a split below. An agent opened in a split goes
  through the same path as a tab, so it also gets its own working tree when the project is taken. An agent typed into
  a shell of a taken project is pointed out once, with how to get a tree of its own.
- Monitoring → Proxy: start capture, open a tab or AI session, and every connection it makes is listed — endpoint,
  method, status, bytes and duration — with filters by endpoint, tab or text. HTTPS stays encrypted (no certificate is
  installed); records are kept in memory only.
- Status bar customization (Settings → Appearance): drag the items of the AI CLI status bar into any order and hide the
  ones you don't need; model, context, status and branch can be moved but not hidden. A local server ports item can be
  turned on.
- Status bar position (Settings → General, and asked on first run): the AI CLI status bar and the header of a split
  pane can sit under the terminal, like a status line, instead of above it (still the default); menus opened from the
  bar open away from it.
- A local server started in a tab opens in the in-app browser as soon as it answers with a page (when links open
  in-app), and is stopped when the tab, pane or workspace that started it closes. Both can be turned off.
- First-run onboarding: a welcome, the settings worth choosing on day one, and a follow-along tour of split panes,
  Session Flow, mini mode, the in-app browser, the files panel and Monitoring — numbered steps that light the real
  button, notice when you did them and say what just happened; Session Flow brings two example cards to link, and
  the files panel shows example working trees where the project has none yet — both go away with the tour.
  Settings → About shows it again.
- Branch chip in pane headers: ⌘-click opens the branch on GitHub, GitLab, Bitbucket or Gitea in your browser, and
  the chip turns yellow with uncommitted changes and light blue with commits to push.
- Finished-agent notices show the first line of the agent's last reply instead of just "Done".
- Agent harnesses: a project skill named `harness` or `harness-<something>` (`<project>/.claude/skills/…/SKILL.md`)
  now marks the project as a harness, like `HARNESS.md` does.
- In-app browser: a progress bar under the toolbar while a page loads or reloads, and a page that can't be opened
  (a dev server that isn't up yet) says so with a "Try again" button instead of leaving the previous page.

### Changed
- "AI Usage" is now "Monitoring", with AI Usage, AI Processes and Proxy as its tabs.
- The enlarge and close buttons of split panes are always visible, not only on hover.
- With the in-app browser and the files panel both open, the terminals keep at least 440 pt: the browser gives way
  first, then the files panel.
- The folder in the AI CLI status bar and in split pane headers is cut in the middle when it is long
  (`~/code/…/src/app`); hovering shows the whole path and ⌘-click shows the folder in Finder.
- The session viewer stays fast with long conversations.
- The first-launch website tour in the in-app browser is replaced by the new start page and onboarding.

### Fixed
- Reloading the in-app browser now fetches the page from the server, and retries the address shown when the last load
  failed; before, it could reload the previous page or do nothing.
- The context meter dropped only after the next prompt following `/compact`; it now shows the compacted size right away.
- The context meter could show the usage of another Claude Code session working in the same folder.
- A Claude Code pane started with a prompt while the browser tools were on failed with "Invalid MCP configuration".
- Plugins could lose the login shell's PATH when one of its folders contained a space, so "Install tools" failed.
- Text next to a button in a plugin panel row could collapse to one character per line in Korean, Japanese and
  Chinese.
- The resume bar now hides while any agent CLI runs in the pane, not only Claude Code or Codex.
- The Cursor CLI (`agent` / `cursor-agent`) and xAI's Grok Build (`grok`) are recognized while they run in a pane (tab icon,
  status bar name, AI processes), not only in the + menu: their processes are not called like their commands.
- Icons next to text in the AI CLI status bar and pane headers (folder, branch, working tree) sat slightly above
  their labels.

### Security
- Only processes running inside a pane Agentty started can report that pane's status, post notifications or drive
  the in-app browser.
- MCP server details mask credentials by value as well as by name, and a development build can no longer overwrite
  the installed app's connector keys.
- Launch keeps idea notes, agent settings, key files and migrations out of deploys and public repositories, and asks
  before the first push to a remote it did not create.

## [0.1.9] - 2026-09-18

### Fixed
- Split pane dividers could not be moved in a tab where a pane was in focus view (the maximize button in a split
  pane's header). Dragging a divider now leaves focus view, keeping the current layout, and resizes as expected.

## [0.1.8] - 2026-09-18

### Changed
- Harness detection is narrower: a project counts as a harness only when it has a `.harness`, `harness.json`,
  `harness.yaml`, `harness.yml` or `HARNESS.md` file, a `harness` list in `agentty.json`, or matches one of your own
  patterns. Claude Code or Codex commands, skills and hooks alone no longer show the harness bar; in a harness they
  are still offered as entry points.

## [0.1.7] - 2026-09-18

### Added
- Agent harnesses: when a terminal enters a project with its own Claude Code or Codex commands, skills, hooks or
  workflow files, the bar above it offers **Start with harness**. Pick an entry point (such as `/implement`), paste a
  ticket key, link or prompt, choose the agent and start. Projects can declare entry points in `agentty.json`.
- Settings → Project: session suggestions, folder prompts, harness options and your own harness detection patterns.
- The branch menu in pane headers shows the full branch name with a copy button, and can pull (fast-forward only) or
  push without leaving the terminal. Long branch names show in full on hover.

### Fixed
- Update checks work on networks where the GitHub API is rate-limited, such as shared company connections. If the
  release channel still can't be reached, the update window links to the release page to download it directly.

## [0.1.6] - 2026-09-18

### Changed
- The subagent list shows what each subagent was asked to do, what it is working on and its answer, and no longer
  lists Claude Code's internal background tasks.

### Fixed
- Updates download on networks that inspect HTTPS with their own root certificate (for example some company VPNs),
  when that certificate is trusted by macOS.

## [0.1.5] - 2026-09-18

### Added
- Antigravity CLI has its own logo instead of a letter avatar.
- Plugins: a Plugins page to install, enable, restart and remove plugins, install from a folder or a Git repository,
  and create a new plugin that Claude Code builds for you. Plugins can fill a panel next to the terminals, add buttons
  above agent panes and command palette entries, and send prompts to a new workspace, a new tab or an open workspace
  after you pick where in a "Send to…" dialog.
- Cosmica plugin (built in): search Cosmica notes and use them as prompts, continue a note from Cosmica's
  "Continue in Agentty" menu, and save an AI summary or the conversation log of a session into Cosmica.
- `agentty://` links let other apps hand work to Agentty (plugin links, prompts, the Plugins page).
  A prompt that arrives this way is typed in for you to read and send, and a plugin a link reached
  keeps going through that dialog until it is restarted.
- Plugin SDK for Node.js, developer guide, protocol reference and a prompt for building plugins with AI agents. The
  guide opens inside Agentty.
- Session links from the terminal: the link button above an agent pane connects it to another session without going to
  the Session Flow page, including picking the pane to work with on screen. Two Claude Code sessions are introduced to
  each other and message each other directly; everything else keeps getting the conversation as a document. Links can be
  closed from the same place, one at a time or all at once.
- Tabs and split panes can be rearranged by dragging: a tab dropped into another tab joins its layout where you choose,
  and a split pane moves to another position (or another tab) when dragged by the icon in its header.
- First launch opens what Agentty can do next to the start page.
- The "Ungrouped" section of the sidebar folds away like a group, group names are easier to read, and
  a group's buttons no longer crowd its row or push the workspace count off the edge.
- The start page scrolls in a short window instead of running under its own footer.
- The start page is reachable again once workspaces exist (the house button in the sidebar header), Claude Code and
  Codex are always offered with a link to their install guide when they are missing, and the page has a footer with the
  website, release notes and GitHub.

### Changed
- An agent between tool calls is shown as "Thinking…" instead of "Ready", and the running-turn hint of newer Claude Code
  versions is recognised again, so a working agent is no longer shown as idle. A pane that stays silent for a minute and
  a half goes back to "Ready", so a missing Stop hook cannot leave "Thinking…" up for good.

### Fixed
- Closing a session link from the Session Flow page now also tells both sessions to stop messaging
  each other, as closing it from the terminal already did.
- Reconnecting two sessions that already message each other no longer hands one a copy of the
  other's conversation.
- A pane follows the session its agent is actually running, so two agents in the same folder no
  longer show each other's model, context and subagents.
- An agent that asks a question after a long pause is reported again instead of staying quiet.
- Korean and other composed text is drawn on the terminal's own grid while the input method is still
  composing, so a syllable no longer lands on top of the text that was just committed.
- A workspace where one pane finished while another keeps working now says "Working" in the sidebar
  instead of "Done"; the finished pane still shows its own state and keeps its unread mark.
- The model, context meter and subagent count of a pane keep updating after `/clear` or a resume, which start a new
  transcript; they used to freeze at the numbers from the moment the session was forked.
- Text sent to a terminal by a plugin or a link can no longer end the bracketed paste early, which could run the rest of
  the text as commands.

## [0.1.4] - 2026-09-18

### Fixed
- Reserved words (Settings → Reserved Words) now also work in the shell that opens after Claude Code or Codex exits in
  an agent tab.

## [0.1.3] - 2026-09-18

### Changed
- Settings → General has been simplified.

## [0.1.2] - 2026-09-17

### Added
- Claude advisor (experimental Claude Code feature): choose a default for new Claude tabs in Settings → General, and
  switch it for a running tab from the status bar or the command palette. Switching restarts Claude Code and resumes
  the same conversation; global Claude Code settings are not changed.
- Status bar shows the Agentty version and the installed Claude Code and Codex CLI versions.
- Settings → Font: a "More" list with every font installed on the Mac, each previewed in its own typeface.

### Changed
- The update dialog shows download progress (size and percentage), signature verification and restart steps instead
  of closing without feedback.

### Fixed
- Shift+Enter inserts a new line in agent prompts instead of sending them.

## [0.1.1] - 2026-09-17

First public release.

### Added
- Session context panel (brain icon in the pane status bar): memory files, skills, files in context, compaction summary
  and usage breakdown for Claude Code and Codex sessions.
- AI processes page next to AI usage: CPU, memory and disk I/O of local agent process trees with active / idle /
  stopped status and the pane each one runs in.
- macOS menus (File, Edit, View, History, Window) and a Dock menu; recently closed windows can be reopened, and
  folders opened with Agentty appear in the Dock's recent items.
- Tab drag and drop: reorder tabs, or drop a tab on a sidebar workspace to move it there.
- Workspace groups can be created before any workspace, and new workspaces can be created directly in a group.
- Activity bar tooltips with keyboard shortcuts; a "+" button right after the last tab.
- Anonymous usage statistics in release builds, with a switch in Settings → General (see docs/metrics.md).
- Native GPU-rendered terminal (GPUI + alacritty_terminal) with IME, selection, scrollback and Nerd Font symbols.
- Workspaces → tabs → split panes, workspace groups with drag and drop, renaming and layout restore.
- Live agent status for Claude Code and Codex, attention borders and sidebar badges.
- Folder picker for new tabs and workspaces.
- Local session browser with resume and Claude ⇄ Codex migration.
- Session Flow: connect sessions to share context.
- AI usage dashboard (cost, calls, cache hit rate, tokens, models, projects, tools).
- Settings: language (en/ko/ja/zh), themes with iTerm2 import, font, cursor, padding.
- Git page modeled on GitHub Desktop: repository and branch switchers, fetch/pull/push/publish, changes with
  per-file selection and discard, commit, history with per-file diffs, new branch and merge.
- Extensions page (skills, subagents, commands, plugins, MCP servers) with an official MCP catalog.
- API connectors served as MCP tools with Keychain-backed secrets.
- Pane status bar with model name, context and usage meters.
- Notification center, system notifications, jump to unread and `agentty notify`.
- Command palette with custom commands, reserved words (command aliases), session favorites.
- Signed and notarized DMG packaging (`scripts/build-dmg.sh`).
- Mini mode: floating panel with agent status and speech-bubble alerts; menu bar item with running animation, agent
  list and close-to-menu-bar.
- Native desktop notifications (UserNotifications) that open the pane on click; option to notify while focused.
- Live and two-way Session Flow links that forward new turns, with reply loop prevention and busy-target queueing.
- Launcher detects installed agent CLIs and Ollama models; Claude Code model aliases and recent Codex models.
- Branch switcher dropdown in pane headers, with "New branch".
- Auto-update from the release channel (launch + hourly check, popup, sidebar badge, verified install and relaunch).
- Settings reorganized (General / Terminal Style / Keyboard Shortcuts / About) and "About Agentty" dialog.
- Resume bar for earlier sessions in the current folder; full-text local session search.
- Service status banner for Claude Code, Codex and Amp.
- Tab context menu: close tab / other tabs / all tabs, move to another workspace.
- Extension details with the definition file, Show in Finder.
- Session Flow nodes show workspace and tab.
- Claude Code usage meter via a statusline wrapper that keeps the user's own statusline.
- Launcher: Claude/Codex models from local settings and sessions; Gemini and Amp up front, others under "Other models".
- New app icon, menu bar mark and styled DMG installer window.
- In-app browser (WebKit) with link-opening preference; ⌘-click links and OSC 8 hyperlinks.
- Find in terminal, font zoom, file drop, listening ports per workspace.
- Mouse reporting (SGR/X10) so full-screen TUIs like Claude Code scroll with the wheel.
- Status bar skills / agents / MCP menus.

### Fixed
- Scroll wheel in Claude Code panes cycled prompt history instead of scrolling.
- Terminal count in the status bar counted every workspace.
- Scrolling or dragging inside popovers also moved the terminal behind them.
- Closing a pane now also ends agents (Claude Code, Codex) that ignored the terminal hang-up.
- Missing translations in several placeholders and menus.

### Security
- OSC 8 terminal hyperlinks only open http(s) and mailto targets.
- MCP server details show the redacted command instead of the shared agent configuration file; credential headers in
  MCP arguments are redacted.
