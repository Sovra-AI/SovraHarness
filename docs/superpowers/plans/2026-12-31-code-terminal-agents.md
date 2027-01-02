# Code terminal agents (Phase 0 and Phase 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** A coding program's own terminal interface (Claude Code, Codex, Grok, OpenCode, Antigravity) runs inside Sovra as a numbered, tracked session that gets every key and shows whether it is working or waiting for the person.

**Architecture:** A session gains a `Surface` (`Transcript` or `Terminal`). A terminal session owns one reserved console that runs the program instead of a shell, through the existing `Console::run`. The runtime folds what the terminal already reports (title, bell, output activity, exit) into a `TerminalState`, which feeds the existing attention board so counts, "next that needs you" and paired phones need no special case.

**Tech stack:** Rust; `sovra-core` (pure rules), `sovra-runtime` (portable-pty, vt100), `sovra-ui` (GPUI via gpui-kit).

Master plan and owner decisions: `/Users/shaunbarney/Developer/research/CodeWorkspace/07-plan.md`.

---

## Phase 0 result (live, 31 Dec 2026, SovraHarness 0.83.0, second development slot, through Development MCP)

A terminal was opened in a project and given the keyboard. Keys were sent with `sovra_key`.

| Key | What happened | Did the program get it |
|---|---|---|
| Esc | The docked terminal was hidden (`ClosePanel`) | No |
| Shift+Tab | The session's permission mode changed, Ask first to Edits allowed to Plan only (`CycleMode`) | No |
| Tab | Focus left the terminal; later typing did not arrive | No |
| Shift+Enter | Not measurable: focus was already lost | Unknown |

Cause: GPUI dispatches bound actions before key-down listeners. `escape` and `shift-tab` are bound for the whole `CodeWorkspace` context (`crates/sovra-ui/src/code_view.rs`), Tab is the window's focus-next, and `key_bytes` (`crates/sovra-core/src/code/console.rs`) has no Shift input.

## Engine commands (read from each installed program's `--help`, 31 Dec 2026)

| Engine | Start with a request | Model | Resume | Versions seen |
|---|---|---|---|---|
| Claude Code | `claude [prompt]` | `--model <model>` | `claude --resume <id>` | 2.1.358 |
| Codex | `codex [prompt]` | `-m <model>` | `codex resume <id>` | 0.178.0 |
| Grok | `grok [prompt]` | `-m <model>` | `grok -r <id>` | installed |
| OpenCode | `opencode --prompt <prompt>` | `--model <model>` | `opencode --session <id>` | 2.4.3 |
| Antigravity | `agy -i <prompt>` | `--model <model>` | `agy --conversation <id>` | installed |

Not yet confirmed, so not relied on in Phase 1: a per-process hook or notify option for Codex, Grok, OpenCode and Antigravity. Phase 1 uses only what every terminal program gives: title, bell, output activity and exit.

## File structure

| File | Responsibility |
|---|---|
| `crates/sovra-core/src/code/console.rs` | `shifted_key_bytes`; reserved console number `AGENT` |
| `crates/sovra-core/src/code/engine.rs` | `tui_command`: the argv for each engine's terminal interface |
| `crates/sovra-core/src/code/terminal_state.rs` (new) | `TerminalState`, `Signals`, the pure fold and its wording |
| `crates/sovra-core/src/code/mod.rs` | `Surface`; `surface` on `CodeSessionSummary` and `AgentStart`; `engine_model` on `AgentStart`; `CodeEvent::TerminalAgent` |
| `crates/sovra-core/src/code/board.rs` | cards take `TerminalState` |
| `crates/sovra-runtime/src/code/console.rs` | bell counting and last-output time in `ScreenInfo` |
| `crates/sovra-runtime/src/code.rs` | start, watch, resume and end a terminal session |
| `crates/sovra-ui/src/code_view/console.rs` | keys bound in the terminal's own context |
| `crates/sovra-ui/src/code_view/terminal_agent.rs` (new) | the session page and pane for a terminal session |
| `crates/sovra-ui/src/code_view/new_agent.rs` | choice between the program's own screen and Sovra's conversation; engine model |

## Task 1: Every key reaches the program in a terminal

**Files:** `crates/sovra-core/src/code/console.rs`, `crates/sovra-ui/src/code_view.rs`, `crates/sovra-ui/src/code_view/console.rs`, test `crates/sovra-ui/tests/styling/code_console.rs`.

- [x] Unit test `shift_changes_the_keys_coding_programs_listen_for` and `shifted_key_bytes` (Shift+Tab `ESC [ Z`, Shift+Enter `ESC CR`, shifted arrows, Home, End).
- [x] UI test `escape_tab_and_shifted_keys_reach_the_program_in_the_terminal`: each key produces `ConsoleInput` with the right bytes and no `SetMode`.
- [x] Terminal element gets key context `CodeTerminal`; `escape`, `tab`, `shift-tab`, `shift-enter` are bound there to `TerminalEscape`, `TerminalTab`, `TerminalBackTab`, `TerminalNewLine`, which send the key to the program.
- [x] Run: `cargo nextest run -p sovra-core -p sovra-ui -E 'test(shift_changes_the_keys) | test(/code_console/)'`. Result: 18 passed.
- [x] Live: repeated the Phase 0 table with `/bin/cat -v` (Tab, `ESC [ Z`, `ESC`, `ESC CR`, `ESC [ 1;2 D` all arrived; terminal stayed open; mode unchanged) and with `claude --model haiku` (Shift+Tab cycled Claude's own mode; Esc cleared its input).
- [x] Docs: `docs/code-tab.md` says that Esc, Tab and Shift+Tab go to the program while the terminal has the keyboard, and that the Hide button closes a docked terminal. `changelog.d/terminal-keys.md`.
- [x] Commit `🐛 fix(code): give the program in a terminal Esc, Tab and Shift+Tab`.

## Task 2: Engine terminal commands (core)

**Files:** `crates/sovra-core/src/code/engine.rs`, tests beside it.

- [x] Test `every_engine_has_a_terminal_command`: for each of `claude`, `codex`, `grok`, `opencode`, `antigravity`, `tui_command(id, Some("fix it"), Some("m"), None)` equals the row in the table above, and `tui_command(id, None, None, Some("abc"))` equals the resume form. An unknown id gives `None`.
- [x] Implement `pub fn tui_command(engine: &str, prompt: Option<&str>, model: Option<&str>, resume: Option<&str>) -> Option<Vec<String>>` as one data row per engine.
- [x] Commit `✨ feat(code): the terminal command for each coding program`.

## Task 3: Surface and terminal state (core)

**Files:** `crates/sovra-core/src/code/mod.rs`, new `terminal_state.rs`, `board.rs`, `console.rs`.

- [x] `pub enum Surface { Transcript, Terminal }`, serde default `Transcript`, on `CodeSessionSummary` and `AgentStart`. Test: a session file saved without the field reads as `Transcript`.
- [x] `AgentStart.engine_model: Option<String>` (the program's own model name, for example `haiku`).
- [x] `console::AGENT: u32 = 0`, never handed out by `next_number`. Test.
- [x] `terminal_state.rs`: `pub enum TerminalState { Starting, Working, Waiting { rang: bool }, Ended { ok: bool } }` and `pub fn fold(signals: &Signals, now_ms: u64) -> TerminalState` where `Signals { last_output_ms, bells_seen, bells_answered, ended: Option<bool>, started_ms }`. Rules, each with a test: output within 2,000 ms is `Working`; quiet for 2,000 ms or more is `Waiting`; a bell since the person last typed sets `rang`; an exit wins over everything; before any output it is `Starting`.
- [x] `pub fn working_on(title: &str, request: &str) -> String`: the program's window title when it set one, else the first line of the request, at most 80 characters. Tests.
- [x] `CodeEvent::TerminalAgent { session_id, state, working_on }`; `board.rs` maps `Waiting` to the card's needs-you state and `Working` to working. Tests in `board_tests.rs`.
- [x] Commit `✨ feat(code): a session can be a program's own terminal`.

## Task 4: Run and watch the program (runtime)

**Files:** `crates/sovra-runtime/src/code/console.rs`, `crates/sovra-runtime/src/code.rs`, tests in `crates/sovra-runtime/src/code/tests.rs`.

- [x] `ScreenInfo` counts bells (`vt100::Callbacks::audible_bell`) and records the time of the last output. Test with a parser fed `\x07`.
- [x] `StartAgent` with `Surface::Terminal`: create the session and worktree as today, then open console `AGENT` with `Console::run`. The program is started through the person's login shell (`$SHELL -l -i -c 'exec …'`) so it has the same `PATH` as their own terminal; every argument is shell-quoted by one tested function.
- [x] A watcher per terminal session folds signals every 500 ms and sends `CodeEvent::TerminalAgent` only when the state or the line changes.
- [x] `Send` to a terminal session types the text followed by Enter into console `AGENT`; `Stop` sends Esc; archive ends the program.
- [x] After the program ends, or after Sovra restarts, the session shows Ended with **Resume**, which runs the resume command in the same folder.
- [x] Discovery: a program started this way is not listed again as an outside session. Test in `live_agents_tests.rs`.
- [x] Commit `✨ feat(code): run a coding program's own terminal as a session`.

## Task 5: The session page and panes (ui)

**Files:** new `crates/sovra-ui/src/code_view/terminal_agent.rs`, `code_view.rs`, `panes.rs`, `new_agent.rs`, tests `crates/sovra-ui/tests/styling/code_terminal_agent.rs` (with its `mod` line).

- [x] A terminal session's page is its terminal, filling the area the conversation and message box take today, with the same top bar.
- [x] Live panes show a terminal session's screen tail and state; its message box types into the program.
- [x] New session: after choosing a program, a choice **Its own screen** (default) or **Sovra's conversation**, and the program's model as free text with the common names offered.
- [x] Layout tests at 640×420, 2560 px and 200% text, both themes.
- [x] Commit `✨ feat(code): open and watch a coding program's own screen`.

## Task 6: Docs, skill, gates

- [x] `docs/coding-agents.md`, `docs/code-tab.md`, `docs/terminal.md`, `docs/remote-control.md` (phones do not see this terminal yet), Skills entry with a `/shortcut`, `changelog.d/terminal-agents.md`.
- [x] `scripts/pr-ci` (the full lean gate) through the queue.
- [x] Live through Development MCP with all six at once: Claude Code on Haiku, Claude Code on Sonnet, Codex, Grok, OpenCode and Antigravity, each in its own worktree of one test repository. Check: each has a number and a state; Esc, Tab and Shift+Tab work in each; the count of those waiting matches what is on screen; "next that needs you" visits each waiting one.
- [x] `cargo xtask pr`.
