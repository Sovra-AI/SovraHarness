# OpenCode parity plan

Date: 2026-12-08. Feature checklist: [OpenCode feature parity](../../opencode-feature-parity.md).
Defect ledger: [progress](../../opencode-implementation-progress.md). Branch:
`feat/opencode-parity`.

Order: what a person coding in Sovra feels first, then depth. Each phase lands as its own
commit with tests, `CHANGELOG.md`, the Skills page entry for any new capability, and a
passing `cargo xtask ci`. Plain words in the UI; developer words only on the Code tab.

## Phase 1 — Finish the conversation controls (runtime already supports them)

- [x] Approval card: **Always allow** (saved per project) and **Tell it what to do
      instead** (feedback goes back to the model), next to Allow and Decline.
- [x] Question card: **Type your own answer**, and multi-select when `multiple` is set.
- [x] Editor: editable with **Save** (⌘S) through the existing conflict-checked
      `SaveFile`; unsaved marker on the tab; conflict message when the file changed.
- Acceptance: UI tests drive each button through `Client::loopback()` and assert the
  `CodeCommand` sent; runtime tests already cover the answers.

## Phase 2 — Built-in slash commands

- [x] `/undo` (files; redo moves to Phase 8 with staged revert), ~~`/redo`~~, `/compact`, `/new`,
      `/rename [title]` (no title = regenerate), `/models`, `/agents`, `/help`,
      `/copy` (transcript to clipboard), `/export` (Markdown file in the project),
      `/init` (OpenCode's AGENTS.md prompt), `/review [commit|branch|pr]`
      (OpenCode's review prompt; default uncommitted changes).
- [x] The `/` menu lists them with one-line plain descriptions.
- Acceptance: pure parser tests in core; UI/runtime test per command.

## Phase 3 — Steering while the helper works (S07)

- [x] Sending while busy queues the message instead of refusing it; the queued message
      shows above the box with **Remove**; it is delivered when the turn's current step
      ends (steer) or when the turn ends (queue); Stop keeps queued messages.
- Acceptance: runtime tests for input while a step is held open and for Stop
  (`code/inbox_tests.rs`), adapter tests for a message during a tool call and during
  the last step, UI test at three sizes. Still open: a dedicated approval-wait test
  (same delivery path: the steer rides on the approved call's result), keeping waiting
  messages across a restart, and an Enter-queues setting.

## Phase 4 — Tools parity

- [x] `patch` tool (OpenCode's `*** Begin Patch` grammar: add, delete, update, move),
      all-or-nothing with checkpoints and permission per file.
- [x] `search_files`: `literal`, `case_sensitive`, file path target.
- [x] `find_files`: `path`, `hidden`.
- [x] `read_file`: images (sent to the model as attachments) and PDFs (text).
- Acceptance: core parser tests; adapter tests for rollback; runtime permission tests.

## Phase 5 — Prompt box

- [x] `@` menu with fuzzy file and folder matches; `@file` and `@file#L10-20` attach
      the content as OpenCode does.
- [x] Attach files and pasted images (image models only).
- [x] Up/Down history of sent prompts (per session).
- [x] `!command` runs a command directly and shows its output in the conversation.

## Phase 6 — Usage and cost (M03)

- [x] Per-turn input/output/cache tokens and cost from provider usage and catalogue
      prices; session totals and context-use % in the status line; `/usage`.

## Phase 7 — Agents (C08, C09, C10)

- [x] Resolved agent registry: custom primary and subagents from files and
      `agents` config, `model`, `steps`, `mode`, `hidden`, `disabled`, `system`.
- [x] Agent picker (More, named on the setup chip); `@agent` mentions; `/agents`.
- [x] Helpers receive project instructions and skills; optional `model`; command
      `agent`/`model`/`subagent` fields applied; `commands` config.

## Phase 8 — Sessions (S06, S08)

- [x] Revert to any of your messages from the conversation (button on the message),
      with redo; fork from a message into a new session; JSON export and import.
      Delete stays Sovra's soft **Archive** (work is never deleted outright).

## Phase 9 — Configuration completeness

- [x] Accept `agents`, `commands`, `compaction`, `tool_output`, `model#variant`, V1
      `permission` maps, `skills[]`. `mcp.servers` moves to Phase 10 with E03.

## Phase 10 — Terminal, compaction, review, headless

- [x] Compaction keeps recent messages and honours settings (M01).
- [x] Review view of all changes against the last commit or a branch, file by file,
      with Mark reviewed (U04).
- [x] Headless `-m`, `--agent`, `-s`, `--fork`, `--title` (U02).

## Deferred, with reasons

- **Interactive terminal pane (U01).** A real PTY needs a new platform dependency, a
  terminal emulator and a GPUI grid with keyboard input on macOS, Windows and Linux: a
  project of its own. Meanwhile the helper's commands stream their output in the
  conversation and `!command` runs one yourself.
- **MCP resources, prompts and `mcp.servers` (E03).** Sovra's MCP client serves
  tools only, through local programs and HTTP sessions with sign-in and retries;
  resources and prompts need a second request path through both, and `mcp.servers`
  would start programs from a project file, which needs the same trust review as
  Connections. Services connected in Sovra keep working as Code tools.

OpenCode's HTTP server/SDK/ACP (E01, E06), npm plugin hooks (E02), hosted services and
sharing (E07; sharing is removed upstream), media generation, machines and automations
(Sovra has its own Schedules and chat tools), LSP (no upstream runtime), configurable
keybinds and terminal themes (Sovra's design system). They stay in the parity page and
are revisited after Phase 10.
