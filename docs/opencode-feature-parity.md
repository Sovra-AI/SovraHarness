# OpenCode feature parity

Historical record of a past comparison (Sovra `main` at `2cd60d4`, 2026-12-08).
It is not a promise of the current build. For the current user workflow, read
[Code](code-tab.md).

A baseline-specific comparison of OpenCode features with Sovra's **Code** tab.
The statuses below are that recorded comparison, not a fresh verification of
every subsequent commit. The
[audit](opencode-implementation-audit.md) records defects with evidence and the
[progress ledger](opencode-implementation-progress.md) tracks their fixes; this page is the
feature checklist the [parity plan](superpowers/plans/2026-12-08-opencode-parity-plan.md)
works through.

- Reference: the local OpenCode checkout, commit `314842df11`, version **2.4.1** (the V2
  TypeScript monorepo: `packages/core`, `tui`, `cli`, `server`, `schema`). The nested Go
  project is archived and not a reference.
- Sovra: `main` at `2cd60d4` (2026-12-08) plus this branch.
- Status: **Done** (works end to end), **Partial** (works with a stated gap), **Missing**,
  **Upstream-only** (exists in OpenCode for its own server/hosting model; Sovra has a
  native equivalent or it is deferred, with the reason given).

OpenCode V2 renamed several tools (`bash` → `shell`, `task` → `subagent`,
`apply_patch` → `patch`) and removed `list`, `multiedit`, `todoread`, `batch`,
`codesearch`, the `lsp` tool and session sharing. It has no LSP runtime and no doom-loop
detection; those are therefore not parity requirements.

## 1. Tools the helper can call

| OpenCode tool | Behaviour upstream | Sovra | Status |
| --- | --- | --- | --- |
| `read` | path, offset, limit; text, folders, images, PDFs, `skill://` | `read_file`: text, folders, `skill://<id>` and `skill://<id>/<file>`, 2,000 lines/50 KiB pages, did-you-mean; pictures go to the model as images (described instead to a model whose catalogue says it can't see them); PDFs as their text plus up to 4 page pictures | Done |
| `write` | create/overwrite, parent folders | `write_file`, expected-content check, formatter | Done |
| `edit` | exact replace, `replaceAll`, CRLF aware | `edit_file` with fuzzy fallbacks, BOM/line-ending kept | Done |
| `patch` | multi-file `*** Begin Patch` add/delete/update/move | yes: OpenCode's grammar and matching, one card for every file, all or nothing, undoable | Done (T05) |
| `glob` | pattern, path, hidden, limit | `find_files`: pattern, path, hidden, limit | Done |
| `grep` | pattern, path (file or folder), include, literal, caseSensitive, limit | `search_files`: the same (`case_sensitive`, `caseSensitive` accepted) | Done (T03) |
| `shell` | command, workdir, timeout, background; auto-background at timeout | `run_command` with the same lifecycle | Done |
| `webfetch` | url, format, timeout; redirects re-checked; challenge retry | same, plus DNS-time private-address refusal | Done |
| `websearch` | query via configured search integration | `web_search` (1–6 queries) behind the app switch | Done |
| `question` | options, `multiple`, typed own answer | card with options, typed answer, multi-select, Skip | Done |
| `skill` | load skill body and file list | `skill` | Done |
| `subagent` | background child session, `model`, `sessionID` follow-up, depth limit | synchronous one-level helper with a fresh conversation, the project's instructions and skills, the agent's own model and `steps`; built-in and project subagents | Partial (C09): no background run or follow-up by session id |
| `todowrite` | todo list | `update_todos` | Done |
| `cd` | change the session's working folder | none (`workdir` per command only) | Missing (T05) |
| `opencode_session_rename`, `opencode_worktree_*`, `opencode_models` | session/worktree/model management by the model | worktrees via the Git panel only | Missing as tools |
| MCP tools `<server>_<tool>` | from configured servers | from services connected in Sovra | Done |
| `opencode_list/read_mcp_resource` | MCP resources | `list_service_resources`, `read_service_resource` for services at a web address | Done (E03); programs on this computer offer tools only |
| `opencode_session_search/read` | search past sessions (flagged) | none | Missing |
| `execute` (Code Mode), `generate_image`, `generate_video`, `machine_*`, `automation_*`, `opencode_artifact_*` | flagged/hosted families | Sovra has Schedules, Saved work and chat image tools outside Code | Upstream-only (E04) |
| Output truncation | 2,000 lines / 50 KiB, full text kept 7 days | same, private per session | Done |
| `search_knowledge` | — | Sovra extra: reads Sovra's memory | Sovra-only |

## 2. Agents and modes

| Feature | Sovra | Status |
| --- | --- | --- |
| `build`, `plan` primary agents | build, and plan via **Plan** mode | Done |
| `general`, `explore` subagents | yes, synchronous, plus the project's own | Partial (C09): synchronous |
| Hidden `compaction`, `title`, `summary` agents | title and compaction prompts exist | Done |
| Agent files (`agent/`, `agents/`, `mode/`, `modes/`), V1 migration | resolved into the session's agents: new primary agents and subagents, built-ins changed or disabled | Done (C08) |
| Agent fields `model`, `steps`, `mode`, `hidden`, `disabled`, `color`, `system` | honoured; `steps` switches tools off and asks for a summary, as upstream | Done (C08) |
| `default_agent` | any selectable agent | Done |
| Agent picker, cycle (Shift+Tab), `/agents` | **Helper style** picker under More → Advanced, named on the setup chip; `/agents` opens it; Shift+Tab still cycles permission modes | Done (native) |
| `@agent` mention | `@docs` hands the request to that subagent | Done |
| Child-session browsing | none | Missing (C09) |

## 3. Sessions

| Feature | Sovra | Status |
| --- | --- | --- |
| New / continue / list / archive | Projects rail, resume, archive | Done |
| Saved conversation survives restart | versioned snapshots | Done (S01) |
| Model change keeps conversation | yes | Done (S02) |
| Automatic titles, rename | yes | Done |
| `/rename` with no title regenerates | opens the name field | Native |
| Undo (stage revert to last prompt, put prompt back) / redo | **Undo** restores files; **Go back** reverts files and conversation; **Redo** / `/redo` brings back what Go back took, until the next request | Done (S06) |
| Revert to a chosen message | **Go back** on each request: files, conversation and model history return to before it | Done (S06) |
| Fork at a message | copy button on each request: a new session from before it, the request in its box; `/fork` copies all | Done (S08) |
| Timeline / jump to message | none | Missing (S08) |
| Export Markdown/JSON, copy transcript, import | `/export`, `/export json`, `/copy`, `/import <file>` | Done (S08) |
| Delete session | **Archive** and remove from the list; resumable | Native: Sovra never deletes work outright (AGENTS.md: deletes are soft) |
| Steer / queue a prompt while busy, queued-prompt list | Enter steers, ⌘Enter queues; list with Send now / Remove; Stop holds | Done (S07); waiting messages are not kept across a restart, and there is no setting to make Enter queue |
| Interrupt (Esc twice) | Stop button | Done |
| Compaction auto + manual `/compact` | auto after a turn near the limit, on overflow, and `/compact` | Done (M01) |
| Compaction settings (`auto`, `buffer`, `keep.tokens`, background) | `auto`, `buffer`, `keep.tokens` honoured; `background` accepted (Sovra summarises in the turn) | Done (M01) |
| `/goal` loop | yes, same limits | Done |
| Background command completion continues the session | yes | Done (S03) |
| Usage and cost per session (`/usage`, context %) | tokens in/out/cache/reasoning per turn, cost from catalogue prices, context %; status bar and `/usage` | Done (M03) |

## 4. Slash commands

| Command | Sovra | Status |
| --- | --- | --- |
| `/goal` | yes | Done |
| `/new`, `/clear` | yes | Done |
| `/sessions` (`/resume`, `/continue`) | opens the **Sessions** view for the project | Done |
| `/models`, `/variants` | `/models` opens the More pickers | Done (native) |
| `/agents` | opens the Agent picker | Done |
| `/compact` | yes | Done |
| `/undo`, `/redo` | `/undo` restores files; `/redo` after Go back | Done (S06) |
| `/rename` | yes; no title opens the name field | Done |
| `/timeline`, `/fork` | `/fork`; the conversation itself is the timeline, with Go back and copy on each request | Done (native) |
| `/copy`, `/export` | Markdown to clipboard / new project file | Done |
| `/init` (write AGENTS.md) | OpenCode's template | Done |
| `/review [commit|branch|pr]` | OpenCode's template | Done |
| `/help` | yes | Done |
| `/editor`, `/themes`, `/connect`, `/mcps`, `/status`, `/settings`, `/usage`, `/skills`, `/worktrees`, `/exit` | partly covered by Sovra pages (Models, Connections, Skills, Git panel) | Partial |
| Custom command files (`command/`, `commands/`), `$ARGUMENTS`, `$1…$N`, `` !`cmd` `` | yes | Done |
| Command `agent`, `model`, `subagent` fields | applied to the request the command sends | Done (C10) |
| Commands from config `commands.<name>` | listed under `/` unless a command file has the name | Done (C10) |
| MCP prompts as `/<server>:<prompt>` | `/<service>:<prompt> details` | Done (E03) |

## 5. Prompt box

| Feature | Sovra | Status |
| --- | --- | --- |
| Multi-line, Enter sends, drafts kept | yes | Done |
| `@file` (fuzzy, line ranges), `@folder` | `@` menu of matching files; `@path`, `@path#L10-20` and `@folder` attach as OpenCode's `Attached file:` / `Attached directory:` blocks, within read rules | Done; the menu lists files only (type a folder name yourself) |
| Image paste, file attachments | paste a picture or press **+**; listed above the box; pictures go as images to a model that can see them | Done |
| `!` shell mode | `!command` runs in the project folder; output shown and passed to the helper's next request; deny rules hold | Done |
| History (Up/Down) | per session, while the box is empty or showing a recalled prompt | Done |
| Stash | none | Missing |
| External editor | none (Sovra is itself the editor) | Upstream-only |

## 6. Workspace UI

| Feature | Sovra | Status |
| --- | --- | --- |
| File tree, find a file (⌘P) | yes (fuzzy ranking across path tokens, exact/prefix/substring/boundary weighted) | Done |
| Editor | syntax colours, tabs, edit and Save (⌘S) with conflict check | Done |
| Diff of each change, turn summary | yes | Done |
| Review: split/unified, branch/turn sources, mark reviewed | **Review**: every file against the last commit or a branch, its changes, Mark reviewed | Done (U04): unified only; a turn's own changes are on its cards |
| Approval card: once / always / decline with feedback | Allow, Always allow, Allow all edits, Decline, Tell it what to do instead | Done |
| Terminal pane (PTY) | **Terminal**: your shell in a pseudo-terminal, keys, paste, colours, 2,000 lines of history, sized to its box, up to four per agent | Done (U01) |
| Command palette | none | Missing |
| Token speed, per-turn tokens, retry countdown | retry countdown only | Partial |
| Todos, working status, thinking | yes | Done |
| Themes | Sovra's two themes | Upstream-only (Sovra design system) |
| Notifications when a turn ends or needs you | bell, OS notification and paired phones announce when an agent needs you, finishes or gets stuck | Done |
| Configurable keybinds | fixed shortcuts | Upstream-only |

## 7. Permissions

| Feature | Sovra | Status |
| --- | --- | --- |
| Ordered allow/ask/deny rules, last match wins | yes | Done |
| All tool actions, `external_directory` | yes | Done |
| Once / always / reject with feedback | yes | Done |
| `--auto` | headless `--auto`, Auto mode | Done |
| Per-agent permissions | every agent's own rules, after the project's | Done (C08) |
| `policies` | refused with an error | Missing |
| Approved outside-folder access actually works | capability root blocks it | Partial (P08) |

## 8. Configuration

| Feature | Sovra | Status |
| --- | --- | --- |
| Global + project + `.opencode` layers, JSONC | yes | Done |
| `{env:}`, `{file:}` | yes | Done |
| `permissions`, `instructions`, `model`, `default_agent`, `snapshots`, `formatter`, `worktree.directory` | honoured | Done |
| `agents`, `commands` (and V1 `agent`, `command`) | honoured | Done (C08, C10) |
| `mcp.servers` | listed under More with **Add to Connections**; never started from the file | Done (native; E03) |
| `compaction`, `tool_output` | honoured | Done (M01) |
| `model#variant`, provider variants | the variant sets the thinking level (none, low, medium, high, max) | Done (native) |
| `skills[]`, `references{}` | `skills` folders honoured (web addresses skipped); `references` warning only | Partial |
| `providers`, `plugins`, `share`, `update`, `keybinds`, `lsp`, `experimental` | warning only | Upstream-only |
| V1 `permission` map | turned into rules in the order written, before `permissions` | Done |

## 9. Providers and models

| Feature | Sovra | Status |
| --- | --- | --- |
| Many providers via catalogue | OpenRouter, Anthropic, OpenAI-compatible, Ollama. Gemini is not its own catalogue connection | Partial (M02) |
| Reasoning variants | thinking level per project | Done (native) |
| Retry schedule and countdown | yes | Done |
| Usage/cost accounting | tokens in/out/cache/reasoning per turn, cost from catalogue prices, context %; status bar and `/usage` | Done (M03) |
| OAuth provider sign-in | API keys | Upstream-only |

## 10. Instructions and context

| Feature | Sovra | Status |
| --- | --- | --- |
| AGENTS.md / CLAUDE.md, global and project, nested on read | yes | Done |
| `instructions[]` paths and globs | yes; URLs skipped | Partial |
| Instruction edits re-injected between turns | refreshed at open | Partial |
| Environment block (OS, shell, date, branch) | folder only | Partial |

## 11–21. Other areas

| Area | Sovra | Status |
| --- | --- | --- |
| LSP | none; upstream has config but no runtime | Upstream-only (U05) |
| Formatters (26 built-ins, auto-detected) | same table, opt-in | Done |
| MCP servers from config, resources, prompts, OAuth | config servers offered for Connections; tools, resources and prompts; sign-in through Connections | Done (E03) |
| Snapshots and revert | shadow git per turn | Done/Partial (S06) |
| Git: status, commit, branch, worktrees | Git panel | Done |
| Interactive terminal, process daemon | **Terminal** pane; background commands for the helper | Done (U01) |
| Skills (folders, `SKILL.md`, `@skill`) | yes, plus the Skills page | Done |
| OpenCode npm plugins and hooks | Sovra's own plugin system | Upstream-only (E02) |
| `opencode run` flags (`-m`, `--agent`, `-s`, `--fork`, `--title`, `-f`, `--format json`) | `--code-headless` with all of them (`--file` for `-f`; JSON lines always) | Done (U02) |
| Server API, SSE, SDK, ACP | ACP client for an external coding engine; no Code HTTP server, SSE feed or SDK | Partial (E01, E06): not upstream's server |
| File watcher (live reload of config, agents, commands, skills) | reread before each request | Done (native) |
| Session full-text search | none | Missing |
| `opencode stats` | none | Missing (M03) |
| Hosted services, sharing, auto-update UI | Velopack feed | Upstream-only (E07) |

## Summary

Done or native-equivalent at that baseline: the core edit/read/search/shell/web tools, permissions,
configuration layers, instructions, skills, formatters, snapshots, git, goals and saved
sessions, and typing while the helper works. The largest gaps recorded then were, in order of effect: an interactive terminal, background helpers that report
later, and MCP resources and prompts. The terminal and MCP resources and prompts have
since been added, and the terminal shows colours; what remains is background helpers
that report later.
