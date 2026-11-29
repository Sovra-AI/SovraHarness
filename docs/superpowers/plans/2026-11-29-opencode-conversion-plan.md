# OpenCode → Sovra Code tab: conversion plan

> **For agentic workers:** this supersedes the ordering of the
> [14-sub-plan roadmap](2026-11-27-code-tab-roadmap.md) (its sub-plans stay valid as
> building blocks). The feature source of truth is the
> [OpenCode 2.4.1 inventory](2026-11-29-opencode-inventory.md). Steps use `- [ ]`.

**Goal (user, 2026-11-29):** the full OpenCode repo converted into Rust, inside the
**Code** tab; every feature; real file-system interaction; a very nice, "clear as day"
UI/UX that anyone can use; the Pi/board material removed from the Code tab (boards
come through the plugin later). OpenCode first, working flawlessly.

**Principles**
- Port *behaviour*, not architecture. OpenCode is an Effect server + thin clients over
  HTTP/SSE; Sovra already has the equivalent spine (`Command`/`Event` over `Client`,
  pure rules in `sovra-core`, IO in `sovra-runtime`, GPUI in `sovra-ui`). Every
  OpenCode feature maps onto that spine; no HTTP server, no plugin VM, no Bun.
- Keep OpenCode's numbers and rules exactly (bounds, defaults, matching order), so
  the port behaves identically where a user would notice.
- One simple surface. Where OpenCode has two or three ways to do a thing (tabs vs
  inbox, steer vs queue, leader keys), the Code tab gets one, with a plain label.
- Developer words are allowed on the Code tab only; everywhere else plain words.

**Explicitly not ported** (absent or dead in OpenCode 2.4.1): session sharing, LSP
runtime, v1 plugin hooks, `.opencode/tool/*.ts`, Go/Console upsells, sound packs,
33 themes, 60 locales, brick-breaker, the HTTP server/ACP/pairing (Sovra's Development
MCP and groups cover remote access), Code Mode's JS VM (MCP tools are exposed directly).

## Phase 0 — Clean the slate (peer: `feat/code-native`)
- [ ] Remove board/device UI and commands from the Code tab (`DeviceTarget`,
  `SetDevice`, `Deploy`, `NewBoardProject`, `DeviceChanged`, board chips/buttons,
  "Raspberry Pi" examples and helper guidance). Keep the plugin path for boards.
- [ ] Rename `code_session.rs` helper copy so it describes "any project", not boards.

## Phase 1 — Engine parity (this session: `feat/code-git` → `feat/opencode-core`)
Pure rules in `sovra-core/src/code/`, IO in `sovra-runtime/src/code/`, tools in
`sovra-adk/src/code_session.rs` (peer owns the agent loop; I supply the rules and
the runtime services it calls).

1. **Permission rules engine** (`permissions.rs` grows into OpenCode's model)
   - [x] `{action, resource, effect}` rules; `*`/`?` wildcards, trailing ` *` also
     matches the bare command; **last match wins**; no match ⇒ ask; multi-resource
     combine deny > ask > allow; macOS path actions case-insensitive.
   - [x] Actions: read, edit, glob, grep, shell, subagent, skill, question, webfetch,
     websearch, external_directory, `<server>_<tool>`.
   - [x] Default rules (`*:* allow`, `.env` ask) + per-agent rules (build, plan,
     general, explore) in `code/agents.rs` (`CodeAgent`, `session_rules`). Sovra's
     modes stand in for `*:* allow`: a blanket allow (`RuleTarget::Any`/`AnyCommand`)
     defers to the mode, a blanket deny/ask is literal. Plan mode = plan agent;
     `default_agent` picks build/plan. Still open: wiring general/explore to the
     `subagent` tool (§4).
   - [x] Shell scanner: sub-commands via the terminal analyser; "always" prefixes from
     `suggested_rule`; `cd`/`pushd` targets resolved and checked against the outside-
     folder rules; unclear commands ask with no "always". (ARITY table: Sovra's
     `suggested_rule` decides per program.)
     subshells, `$(...)`); ARITY table for "always" patterns; `cd`/`pushd` and path
     arguments checked against `external_directory`; unanalysable commands (eval)
     ask the whole command with no "always".
   - [x] Saved "always" approvals per project (JSON under `data_dir/code/`), proposed
     patterns (shell prefix, webfetch site, skill/subagent id); never override deny.
   - [x] Reject with feedback: "Tell the helper what to do differently" ⇒ the model
     continues with that message; reject without message stops the turn.
2. **Snapshots and revert** (`checkpoints.rs` + runtime)
   - [x] Shadow git store under `data_dir/code/snapshot/<hash(project)>` (bare repo,
     work tree = project, own index; honours `.gitignore`, excludes `.git`/`.sovra`);
     a tree is taken before every turn; works in any folder, repository or not.
     Untracked files > 2 MiB are skipped (done). Not done: per-step (not per-turn)
     trees, the ten-minute `git gc` pack.
   - [x] `CodeCommand::RevertTo { turn }` restores every file that differs from the
     snapshot before that request (changes made by commands included) and answers
     with `Undone`. Still open (UI/session engine): put the prompt back in the
     composer, "N messages reverted +A −D" marker, redo, dropping reverted messages
     on the next send.
3. **Instructions, agents, commands, skills as files**
   - [x] Instructions: global `~/.config/opencode/AGENTS.md` / `~/.claude/CLAUDE.md`,
     project `AGENTS.md` walking up, `CLAUDE.md` fallback (done); `instructions:[globs|~/|absolute]` from `opencode.json` (done; URLs
     skipped); nested `AGENTS.md`/`CLAUDE.md` join the first read or listing under their
     folder (done). Still open: live "Instructions updated".
   - [ ] Agent files `.opencode/agents/**/*.md` (+ `~/.config/opencode/agents`) with
     OpenCode frontmatter; built-in build/plan/general/explore; `default_agent`.
   - [x] Command files `.opencode/commands/**/*.md`: `$ARGUMENTS`, `$1..$N`,
     `` !`cmd` `` (run only when the session would allow the command unasked),
     `SlashCommandsLoaded` + `RunSlash`. Still open: `agent`/`model`/`subagent`
     fields applied, composer menu (UI), `/init` built in.
   - [ ] Skill files (`.opencode/skills/<id>/SKILL.md`, `.claude/skills`,
     `.agents/skills`, globals) listed as id/name/description, body on demand via the
     `skill` tool; `@skill-id` forces load. Reuse `sovra-skills` parsing.
   - [x] `opencode.json(c)` reader (permissions → session rules, model, snapshots,
     formatter, worktree.directory, instructions kept; `{file:}` filled; `{env:}` left
     empty). Still open: apply model/instructions/formatter/snapshots settings.
   - [ ] (was) `opencode.json(c)` reader for the keys that matter (permissions, agents,
     commands, instructions, skills, mcp.servers, formatter, snapshots, tool_output,
     compaction, worktree.directory, model, default_agent), with `{env:}`/`{file:}`.
4. **Tools** (rules in core, IO in runtime, wiring by peer)
   - [x] read: numbered lines, 2000-line/50 KiB pages with `next`, lines cut at 2000
     chars, tail for offsets past the end, directory listing (paged), "Did you mean"
     and look-alike alternates (`code/output.rs`). Still open: images/PDF ≤ 20 MiB to
     the model, the missing-folder message, lazy nested `AGENTS.md` after a read.
   - [x] edit: exact → normalised quotes/dashes/spaces → trailing-whitespace-
     insensitive; CRLF kept; `replaceAll`; zero-match "closest lines" hint; formatter.
   - [ ] write: parents created, BOM kept. patch: only if a GPT model is chosen.
   - [x] shell: 120 s default, background on timeout, `background: true` jobs with the
     `<background-result>` notice at the next turn (done; jobs bounded to an hour, no
     auto-resume yet); `workdir` (done); the runner already stops politely and kills the
     tree after a 2 s grace; long output is saved whole by truncation. Still open: the
     session id in the command's environment, `!cmd` from the composer, auto-resume.
   - [x] grep/glob: 100 results by default (`limit`), OpenCode output format and
     truncation note. Still open: the 30 s search deadline.
   - [ ] webfetch (5 MB, redirects checked, markdown/text/html), websearch (reuse
     Sovra's search client; first use asks), question (own-answer option),
     subagent (background child session, depth 1, explore/general), todowrite
     (already have; keep behind the same opt-in), skill.
   - [ ] Tool output truncation: Sovra already keeps a bounded head+tail for the model
     (`OutputCapture`); still open: save the full text to a file for 7 days and show
     OpenCode's marker.
5. **Session engine** (peer's `turn.rs`/`code_session.rs`, rules from me)
   - [ ] Queue vs steer inbox (one plain label: "Send now" vs "Send after").
   - [ ] Retries with OpenCode's schedule; "Attempt N – retrying in Ns".
   - [ ] Step limit, `length` continuation, context overflow ⇒ compact and retry.
   - [ ] Compaction: auto at 15 % buffer (≥16k), keep 15k, background 60k early,
     OpenCode's summary sections; "Session compacted" marker; manual action.
   - [ ] Auto title after the first prompt (small model, ≤100 chars); fork from a
     message; archive; cost/tokens per step and session.
6. **Models**: variants (effort/thinking) per session, favorites/recent, "connect a
   model" empty state; cost from the catalogue. (Sovra's Models tab already owns
   providers and keys; the Code tab only picks.)
7. **MCP** (partly done): connected services are offered to the Code helper as
   `<server>_<tool>` tools gated by `ToolAction::Connected` rules. Still open: map
   `mcp.servers` from `opencode.json` to suggested connections (needs the approval
   UI); status Connected/Failed/Sign in required on the Code page.
8. **Formatter** (done): off by default; OpenCode's built-in table with its detection
    rules and `formatter` config overrides in `code/formatter.rs`; runs after edit/write
    and the reported change is the formatted file.
9. **Git** (done on `feat/code-git`): status, commit, branch, worktree sessions,
   remove worktree. Add: review panel scopes (Session / Git / Branch / Last turn
   changes) via `vcs diff` equivalents.
10. **Headless** (done): `--code-headless` prints `opencode run --format json` shapes
    (`text`, `reasoning`, `tool_use`, `step_start`, `step_finish`, `error`, each with
    `timestamp`/`sessionID` and a `part`); `--auto`, `--continue`, `--file` added.
    `retry` follows the session engine's retries (§5).

## Phase 2 — The Code tab, laid out like Cursor (peer: `sovra-ui/src/code_view*`)
**User (2026-11-29): "I want a really nice UI like the Cursor UI when you're in the code
mode."** So the Code tab becomes an editor-centred workspace, not a chat with a
sidebar: a **file tree** on the left (the project folder, git status colours, click to
open), **file tabs and an editor** in the centre (`component::input::Editor`, read-only
until Phase 1 §9 lands, syntax colours, line numbers) where the helper's changes show as
**inline diffs with per-hunk Accept / Reject**, the **helper chat pane** on the right
(what is below), and a **terminal / output panel** at the bottom (command output, later
a real terminal). Keyboard: ⌘P open file, ⌘L focus the chat, ⌘⇧P command menu, ⌘J
toggle the bottom panel, ⌘B toggle the file tree, Esc stops. Panes collapse in the
yield order from `docs/styling.md` at narrow widths (tree → rail, bottom panel → tab,
chat full-width). Every label is still a plain sentence; developer words are allowed
here only.

The chat pane keeps the earlier design:
- **Top**: project chip (folder name; click = Open project / recent projects), branch
  chip (git strip), helper mode as a single segmented control "Ask first · Edit
  freely · Plan only" (= Manual / Accept edits / Plan), model chip.
- **Middle**: the conversation. Live status line ("Reading files…", "Making edits",
  "Running `cargo test`…"). Tool rows fold by default into a one-line summary
  ("Edited 3 files", "Ran 2 commands"); click to expand with the diff / output.
  Approval cards say a sentence ("Sovra wants to edit `src/lib.rs`", "Sovra wants to
  run `npm test`") with a diff or the command, and three buttons: **Allow**,
  **Always allow this**, **Not now** (with an optional "Tell Sovra what to do
  instead" box). Markers: "Reverted 2 changes · Undo", "Older messages were
  summarised to save space".
- **Bottom**: composer. Placeholder "Describe what you want to change… (@ to add a
  file)". `@file` picker, drag-and-drop files/images, paste collapse, Send / Stop,
  "Send after it finishes" while a turn runs. Slash commands appear as a menu with
  plain descriptions; the user never needs to know them.
- **Side (expanded widths)**: sessions list with working badge and branch; "Review
  changes" panel (session / last turn / branch) with unified/split and per-line
  comment → "Ask Sovra to change this".
- **Empty states**: no model ⇒ "Choose an AI model to start" button to Models;
  new session ⇒ three example prompts; not a git repo ⇒ "Turn on undo by starting
  git here" (one click runs `git init`).
- **Keys**: Enter send, Shift+Enter newline, Esc stop (one press), ⌘K command menu,
  ⌘Z undo last request, ⌘⇧O open project. Nothing hidden behind a leader key.
- **Prove it** headless at 640×420, 2560×1440, 200 %, both themes.

## Phase 3 — Release
- [ ] `docs/code-tab.md` user guide written for a beginner; README section; CHANGELOG.
- [ ] Live check through Development-mode MCP: open a project, ask for a change,
  approve, undo, commit, new worktree, headless run.
- [ ] `cargo xtask ci` green; version bump per the release rule.

## Ownership (proposed 2026-11-29)
| Area | Owner | Branch |
|---|---|---|
| Phase 0, Phase 1 §5 session engine, Phase 2 UI | native-code-tab session | `feat/code-native` |
| Phase 1 §1–4, §6–10 (rules, snapshots, files, tools' runtime services, MCP mapping, formatter, git, headless) | this session | `feat/code-git` → `feat/opencode-core` |
| Phase 3 | both | merge to `feat/code-tab` |
