# Code Tab Roadmap

> **For agentic workers:** this is the index for a multi-plan release. Each row links a
> sub-plan written in full before it starts (later sub-plans depend on spike results from
> earlier ones). Execute sub-plans in order with superpowers:subagent-driven-development
> or superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** A fully featured developer coding helper in a new **Code** tab, modelled on the
Code tab of the Claude Code desktop app, run by Sovra's own helper (no external CLIs).

**Architecture:** Decisions (permission modes, ordered allow/ask/deny rules, path
confinement, checkpoints, session state) are pure and unit-tested in
`sovra-core/src/code/`. IO lives in adapters: the agent loop and tools in `sovra-adk`,
sessions, processes, git, LSP and SSH in `sovra-runtime`, the OS sandbox in a new
`sovra-sandbox` crate. GPUI panes (dock, diff, editor, terminal) render in `sovra-ui`.
UI ↔ runtime only via `Command::Code` / `Event::Code`.

**Tech stack:** Rust 1.99.1 (edition 2024), GPUI via `gpui-kit 0.8.0`
(`component::{dock, diff, input::Editor, tab, tree}`), adk 2.3, tokio, rmcp 3.9, russh.

**Confirmed scope (2026-11-27):**

- Developers are the audience. Developer terms (diff, commit, worktree, sandbox,
  subagent) are allowed **on the Code tab only**; everywhere else keeps plain words.
- Works in a real project folder on disk. The existing `/coding` library builder for
  non-programmers stays unchanged and separate.
- Permission modes Manual / Accept edits / Plan / Auto / Bypass, plus ordered
  allow/ask/deny rules. Deny wins in every mode. Bypass only while sandboxed.
- Diff review with line comments, checkpoints and rewind, project instructions
  (`AGENTS.md` / `CLAUDE.md`), subagents, git and worktrees, MCP tools, session resume,
  headless/CI mode, LSP, embedded editor, integrated terminal, a dev-server status pane
  with **Open in browser** (no in-app webview), SSH environments, split view and parallel
  sessions, and a model picker that steers toward tool-capable models.
- An OS sandbox for commands on **macOS, Windows and Linux**, confined to the project
  folder, with network off by default.
- Ships as **one release**: every sub-plan lands on `feat/code-tab`, and nothing merges
  to `main` until all are done and `cargo xtask ci` passes.

**Reference behaviour:** [Claude Code desktop](https://code.claude.com/docs/en/desktop.md),
[permission modes](https://code.claude.com/docs/en/permission-modes),
[Codex sandbox and approvals](https://developers.openai.com/codex/agent-approvals-security.md),
[OpenCode permissions](https://opencode.ai/v2/docs/permissions/),
[Grok Build](https://x.ai/news/grok-build-cli).

## Before sub-plan 1

The working tree currently holds uncommitted Raspberry Pi, `/coding` and UI work on
`fix/phone-readable-team-and-nav`. Commit that work where it belongs first, then branch:

```bash
git switch -c feat/code-tab
```

## Status (2026-11-28)

Sub-plans 1–3 are done. Sub-plan 4 works end to end: `CodeCommand::Send` / `Stop` /
`Answer` / `Undo` and the streamed `CodeEvent` turn events. The runtime's
`code/turn.rs` checks permissions, shows approval cards with diffs, writes through
`LocalProjectFiles`, records checkpoints, and runs commands with live output via the
terminal's process runner. The Code view renders the transcript, tool rows, approval
cards, todos and the composer. Sub-plan 5 is partly in: line diffs on change cards
and Undo for the last request. Web search and board guidance (Raspberry Pi,
BeagleBone, ESP32, …) reach the helper. Chat's coding panel offers **Continue in Code**.
Sub-plan 8 is partly in ([git and worktrees](2026-11-27-code-tab-08-git-worktrees.md)):
per-session git status, commit, branch switch and new worktree sessions, with a git
strip in the session header. Worktree removal, a running-session badge and split
view remain. Sub-plan 13 ([headless](2026-11-27-code-tab-13-headless.md)) is in:
`sovra --code-headless` runs one request and prints JSON lines; a live run against a
real model is still to do.

## Sub-plans

| # | Sub-plan | Depends on | Delivers |
|---|----------|------------|----------|
| 1 | [Core domain](2026-11-27-code-tab-01-core-domain.md) | — | `sovra-core/src/code/`: `PermissionMode`, `PathPattern`, `ProjectPath`, `decide`, `CheckpointLog`, `CodeState` |
| 2 | [Protocol and session service](2026-11-27-code-tab-02-session-service.md) | 1 | `Command::Code` / `Event::Code`; `CodeRuntime` in `sovra-runtime`; sessions saved as versioned JSON under `data_dir/code/`; `RuntimeServices.code`; loading `AGENTS.md` / `CLAUDE.md` from the folder up to the git root; runtime tests through `Client` |
| 3 | [Native Code workspace](2026-11-27-code-tab-03-native-workspace.md) | 2 | `NavTab::Code`, `ChromeKey::NavCode*`, sidebar and shell wiring; `code_view.rs` with session sidebar, prompt box, and a row with folder picker, mode menu and model picker; Normal/Thinking/Verbose transcript; keyboard shortcuts; `SkillAction::Code` on the Skills page; headless tests at 640×420, 2560×1440 and 200% |
| 4 | Agent loop and approvals | 1–3 | `sovra-adk/src/code_session.rs`: tools (read, list, glob, grep, edit, write, run_command, todo) over a core `ProjectAccess` port, each gated by `decide`; approval round trip; checkpoint snapshot store; Plan mode with plan approval; tool-calling guidance in the model picker |
| 5 | Diff review | 4 | Changes card (`+N −M`), `component::diff` pane (split/unified), per-line comments sent back as a revision turn, per-file accept/reject in Manual mode, rewind UI |
| 6 | OS sandbox | 4 | **Spike first** (one day per OS, results written into the sub-plan): new `sovra-sandbox` crate owning Linux Landlock + seccomp, macOS Seatbelt profile, Windows restricted token / AppContainer; network off by default with per-host allow rules; a `LAYERS` row with reason; Bypass and Auto unlocked only when the sandbox reports active |
| 7 | Terminal pane | 6 | **Spike first:** interactive PTY (Unix `openpty`, Windows ConPTY) in the runtime, a terminal grid emulator rendered in `sovra-ui`; opens in the session folder with the sandboxed environment |
| 8 | [Git, worktrees and parallel sessions](2026-11-27-code-tab-08-git-worktrees.md) | 2, 4 | `git` CLI through the bounded process runner (no `git2`: its HTTPS transport pulls in banned OpenSSL); status, branch, commit; worktrees under `<project>/.sovra/worktrees/`; parallel runs; split view |
| 9 | Editor and LSP | 3, 4 | File pane on `input::EditorState`; LSP client over stdio (`lsp-types`) in the runtime; diagnostics after each edit fed back to the helper; completion/hover/definition providers bridged through `Command`/`Event` |
| 10 | Subagents, MCP and background tasks | 4 | `spawn_subagent` tool with restricted tool sets; connected MCP services offered through `McpRuntime::offers_for` and gated by `decide`; a Tasks pane listing subagents and background commands with Stop |
| 11 | Dev server, resume and context | 4, 7 | Dev-server status pane (detected URL, logs, **Open in browser**); session resume with persisted helper history; context-usage card and compaction |
| 12 | SSH environments | 4, 6, 8 | Remote `ProjectAccess` and command runner on the existing russh client and host-key trust prompt; remote files are view-only in the editor, as in Claude Code desktop |
| 13 | [Headless / CI](2026-11-27-code-tab-13-headless.md) | 4 | `sovra --code-headless --folder <dir> --mode <mode> --prompt <text>` early-return flag in `sovra-app/src/main.rs`; JSON event lines on stdout through the composition root; non-zero exit on failure |
| 14 | Release hardening | all | `docs/code-tab.md`, `CHANGELOG.md`, `README.md`, an `AGENTS.md` note on the Code tab wording exception, live checks through Development-mode MCP, `cargo xtask ci`, a version bump per the release rule |

## Risks carried into planning

- **Windows sandbox** (6) and **interactive terminal** (7) are the riskiest items. Each
  starts with a spike whose findings are written into that sub-plan before any task runs.
- Rewind restores what Sovra's file tools changed. Changes made by shell commands are
  only restorable once sub-plan 6 snapshots the project before commands run, the same
  limit Claude Code documents.
- `rmcp =3.9.0` must be checked against MCP spec `2026-07-28` before sub-plan 10 relies
  on remote transports.
