# Remote mode (desktop as a client of another Agentty) — 2026-12-06

Worktree: `../Agentty-remotemode`, branch `feat/remote-mode` (from `main` d6fc061).

## Goal (from the maintainer)
- A "remote mode" in the app, switchable with local mode.
- Pick the Agentty server to connect to: auto-discovered peers on the own tailnet, an address typed
  in, or the server's QR code read from an image (pasted / dropped screenshot or photo).
- While connected, the status bar shows remote mode and which server.
- The remote server's groups / workspaces / tabs / split panes / terminals work as if local; chat
  workspaces open as a chat too.

## Design
- The desktop is a client of the existing remote-access API (`remote/server.rs`): `/api/me`,
  `/api/login`, `/api/events?pane=` (SSE: `sessions`, `screen`, `signedout`), `/api/input`,
  `/api/workspace`, `/api/chat`. No admission check is relaxed: the client sends `Origin`,
  `X-Agentty: 1`, JSON and the session cookie, like the page does.
- `agentty-bridge/src/remote_client.rs`: UI-free client (HTTP, SSE reader, screen diff apply, types).
- `agentty-app/src/remote_client/`: the mode's state (global), discovery, QR decode, persistence.
- `workbench/remote_mode.rs` (+ view files): sidebar, tabs, panes, terminal grid, chat, connect screen,
  status-bar badge.
- Split panes: the snapshot has no layout, so panes of a split tab are shown side by side in equal
  columns (up to 3 — the server allows 4 streams per session).
- Safety: the password goes only to an https host that `tailscale status` lists as a device of
  this Mac's own account (or 127.0.0.1 in a debug build). The session cookie is kept in the
  Keychain; the password is never stored.

## Status (2026-12-06)
- [x] bridge client + tests against the real Hub (`remote/server.rs::the_desktop_client_signs_in_follows_and_types`)
- [x] mode switch, status bar (remote + local chip), sidebar, tabs, live terminal (typing, Korean, paste, wheel, resize)
- [x] splits (code; not seen on screen), new tab, close tab, wake, chat view (seen with an empty conversation)
- [x] discovery (found a real peer on the maintainer's tailnet), address, QR image (unit test), saved servers + Keychain sign-in
- [x] i18n x5 (en/ko/ja/zh/de), docs x4, server lists the desktop as "Agentty · Mac"
- [x] fmt, clippy, tests, licenses (rqrr), secrets, perf-check
- [x] release build
- [ ] commit / PR — not asked for yet (run the security-audit skill first)

## Second pass (after review)
- Saved addresses and every password sign-in run `link::check` (own-account device, https) first.
- Inputs retried once on a network error; failures logged (`remote mode: input not sent`).
  A `409 not shown` for a resize sent before its stream opened is harmless (sent again on open).
- Chat poll: 1.5 s / 4 s, 20 s while no Agentty window is in front.
- Close-tab × removed (outside the agreed scope, one click closed a remote tab).
- User agent names the real OS; `keep_orchestrations` runs in remote mode too.
- Address field takes a pasted picture (`take_pasted_files`) → QR.
- Verified: QR read from a snapshot of the Remote access page; ⌘T/⌘W/⌘D in remote mode leave local
  tabs alone; ASCII + Enter executes; over the real tailnet (the maintainer's other Mac) `/api/me` gives the
  password prompt and the hand-written TLS stream answers `SignedOut` without a sign-in
  (`AGENTTY_REMOTE_TEST_URL=… cargo test -p agentty-bridge -- --ignored stream_over_tls`).
- CPU in the debug app (which also served itself): local 1.10 s / 20 s, remote 1.25 s / 20 s.
- Still open: Korean text then Enter through the debug socket lost the Enter once (ASCII fine);
  same input path as the local terminal, needs a hands-on check with the real IME.

## Verified in the debug app
The app serving itself in dev mode (`AGENTTY_REMOTE_DEV=1`, http://127.0.0.1:<port>) and connecting
to itself in remote mode (`debug remote mode`, `remote mode-connect <url>`, `remote mode-password <pw>`).
Bugs found and fixed that way: keys sent as parallel requests arrived out of order (`echo` → `hceo`;
now one ordered queue per session, `link::Inputs`); a typed address was ignored while the start-up
resume was still trying (`attempt` counter, newest wins).

## Third pass (follow-ups)
- Tabs close again: × on the tab in front (others on hover) and ⌘W (the `ClosePane`/`CloseTab`
  actions are handled in remote mode). The server keeps closed tabs reopenable.
- Local waiting banner shows in remote mode, tagged "This computer"; clicking it, a notification
  (`jump_to_pane_id`) or a plugin's notice (`FocusPlugin`) leaves remote mode.
- Remote status bar is filled purple (`REMOTE_BAR`), in both kinds of window.
- `remote.modeWindow` setting (Ask / This window / New window) in Settings → General; the local
  chip asks with a popover when "Ask". A remote window (`remote_mode/window.rs`) has its own
  `RemoteView`, no "Back to local", one at a time; drops reach it through `drop_on_window`.
- Debug: `remote mode-window`, `remote mode-snap <png>` (the remote window), `rawkey 13 cmd` for ⌘W
  (`key cmd-w` arrives as ⌘A: the debug `key` command only maps a few key codes).
- Gotcha: every debug rebuild changes the code signature, and a Keychain item saved by the previous
  build then blocks on a macOS permission dialog (SecurityAgent). Use a fresh data folder per run.

## Fourth pass (verifying what was left)
- Split tab on screen: a 4-pane tab shows 3 side by side and the 4th as a button above; clicking it
  swaps it in. Typing right after the swap lost its first letter: the server answers 409 "not shown"
  until the new pane's stream is counted. Inputs now retry a 409 for up to 2 s.
- Chat with real entries: Claude Code in a scratch folder, switched to Chat, a one-line prompt sent
  from the composer; the user message, the reply and "done" showed, and the tab took its new title.
- Korean then Enter: the same debug input works on a local terminal and, after the 409 retry, on a
  remote one. The Enter lost earlier was the first input after connecting (the same 409).
- The live stream reads at most 32 MiB per line.
- Unrelated flake: `run_log::tests::a_stopped_run_ends_with_its_whole_group` (signals after 0.8 s)
  fails now and then on a busy machine; passes when run again.

## Not verified
- Signing in with the web password over the real tailnet (TLS, Host check, `Tailscale-User-Login`,
  `__Host-` cookie on a signed-in session) — needs the password of another of the maintainer's
  devices. `/api/me` and an unsigned stream over that path are verified.

## Gotchas
- The debug `key` command sends ⌘ shortcuts by key code and knows only a few: `key cmd-w` arrives
  as ⌘A. Use `rawkey <code> cmd` (W = 13, D = 2).
- The dev-mode port changes every start, so the saved "localhost" server fails on the next start
  (shows "no answer"); real servers keep port 8743.
