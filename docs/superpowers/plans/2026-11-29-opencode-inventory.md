# OpenCode 2.4.1 feature inventory (for the Rust port in the Code tab)

Source: `/Users/shaunbarney/Developer/opencode` (sst/anomalyco `opencode`, v2.4.1, default
branch `dev`), read on 2026-11-29. v2 is a client-server design: one background Effect
server under `/api/...`; the TUI, web/desktop app, `run` and ACP are thin clients over
the generated client. Every feature (tools, providers, MCP, config) is a server plugin.

**Not in v2 (do not port):** session sharing (removed), LSP runtime (config accepted,
nothing runs), v1 plugin hooks (`chat.message`, `permission.ask`, `auth`, `config`),
`.opencode/tool/*.ts` custom tools, `github`/`export`/`agent` CLI commands.
**Off by default:** formatter, todos (`experimental.todo`), warming.

## 1. What a user can do (docs + UI)

### First run
- No wizard. Free OpenCode models work immediately; the sidebar shows a dismissable
  "Getting started" card with **Connect provider /connect**. Sending with no model
  shows "Connect an integration to send prompts" and opens the connect dialog.
- Connect dialog groups: Popular (opencode, opencode-go, openai, github-copilot,
  anthropic, google) and Services. Methods: API key, OAuth (open link / copy / device
  code), command, external. Ends on the model picker: "Choose a model to start with.
  You can switch models anytime."
- Desktop first launch creates `~/Documents/Default Project` and a new-session draft.
- Project = the folder you launched in; `/cd <dir>`, `/open` (recent sessions and
  projects). Desktop: project chip + worktree/branch chip ("Isolate sessions with
  worktrees – Each gets its own checkout").
- Composer placeholder: "Ask anything, / for commands, @ for context…"; rotating
  example prompts ("Fix a TODO in the codebase", "What is the tech stack of this
  project?", "Fix broken tests").

### Tools (each has a permission action; bounds from docs/tools.mdx)
| Tool | Params | Bounds / notes |
|---|---|---|
| read | path, offset, limit | 2000 lines / 50 KiB per page, lines cut at 2000 chars; PNG/JPEG/GIF/WebP/PDF ≤ 20 MiB passed to the model |
| glob | pattern, path, hidden, limit | 100 results, 30 s |
| grep | pattern (regex unless `literal`), path, include, caseSensitive, limit | 100 lines, 30 s; resource = pattern |
| edit | path, oldString, newString, replaceAll | old text must match exactly once; may run formatter |
| write | path, content | creates parents |
| patch | patchText (`*** Add/Update/Delete File`) | only for supported GPT models |
| shell | command, workdir, timeout ms, background | host user's shell; 2 min default; background returns immediately and notifies when done; big output cut, full text kept in a managed file; a scanner splits into subcommands, each a `shell` resource |
| webfetch | url, format markdown/text/html, timeout ≤ 120 s | text only |
| websearch | query | providers exa/firecrawl/parallel/tavily/tinyfish/claude-agent; first use asks and remembers |
| question | header, prompt, choices, multiple | free-form always allowed; dismiss cancels |
| skill | id | loads SKILL.md body + base dir + up to 10 file paths |
| subagent | agent id, description, prompt | always background; returns sessionID; parent gets `<subagent>` message when child idles; depth 1 |
| execute (Code Mode) | JS script calling `tools.<ns>.<tool>` | no fs/imports/timers; MCP tools live here by default |
| todowrite | items | off unless `experimental.todo` |
| session utilities | `opencode_session_rename`, `opencode_session_move` | |
| worktree utilities | `worktree_create/list/remove(force)` | remove uses `edit` permission |
| MCP tools | `<server>_<tool>` | resource `*` |
| browser (desktop) | tabs, snapshot, click, screenshot, network, Lighthouse | 5 MiB per transfer; page content untrusted |
| `tool_output` | | max_lines 2000, max_bytes 51200 |

### Permissions (docs/permissions.mdx)
- `permissions: [{action, resource, effect: allow|deny|ask}]`; **last matching rule
  wins**; no match ⇒ ask. Wildcards `*` (crosses `/`) and `?`; a shell pattern ending
  in ` *` also matches the bare command. Order: lower-priority config → global →
  agent rules appended. Several resources in one call: any deny ⇒ deny, else any ask ⇒ ask.
- Actions: read, edit, glob, grep, shell, subagent, skill, question, webfetch,
  websearch, generate_image, external_directory, `<server>_<tool>`,
  `opencode_list_mcp_resources`, `opencode_read_mcp_resource`, execute.
- `external_directory` checked before read/edit outside the location/worktree;
  **allowed by default** in v2 (v1 asked). `~` and `$HOME` expand for read/edit/
  external_directory, not shell.
- Default base policy: `*:* allow`; `read *.env` ask; `read *.env.*` ask;
  `read *.env.example` allow. build: allows question. plan: denies edit except under
  `~/.opencode/plan`. general: denies question and subagent. explore: only shell, read,
  glob, grep, webfetch, websearch, external_directory. title/summary: deny all.
- Approval replies: **once**, **always** (saves the tool's proposed pattern as a
  project-scoped allow: shell proposes a command prefix, webfetch the site, skill/
  subagent their id), **reject** (rejects all pending in the session; may carry
  feedback "Tell OpenCode what to do differently"). Saved approvals never override a
  configured deny. Policies (`policies`) only tighten, never prompt; broader scope wins.
- Permission prompt (TUI): "Permission required", title like "→ Edit path" (with diff),
  "# Shell command $ cmd", "← Access external directory", "% WebFetch url", "⟳ Continue
  after repeated failures". Buttons Allow once / Always allow / Reject. The app dock
  shows a plain-language tool description then raw `key: value` input (a pitfall).
- `--auto` / Settings › Permissions `autoaccept` approves anything not denied.

### Agents (docs/agents.mdx)
- Built-in: **build** (default, full access), **plan** (read-only; denies edits; asks
  before shell), subagents **general** and **explore**; hidden compaction, title, summary.
- Files `~/.config/opencode/agents/<name>.md`, `.opencode/agents/<name>.md` (nested
  path = id); body = system prompt. Fields: description, mode (primary|subagent|all),
  model (`provider/model#variant`), system, permissions, steps (last step: tools
  removed, model summarises), hidden, color, disabled. `default_agent`.
- Switch with Shift+Tab (TUI) / mod+. (app) or `/agents`.

### Sessions, undo, compaction
- **Undo/redo** (`/undo` `<leader>u`, `/redo` `<leader>r`, or Revert on a message):
  snapshots before and after each model step in a separate internal git object store
  under the data dir; captures tracked + non-ignored untracked files ≤ 2 MiB in the
  active directory; undo stages the rollback and puts the prompt back in the composer;
  submitting commits it; redo cancels it. Shell side effects not reversed. `snapshots:false`.
- **Compaction**: near the context limit the conversation is summarised and ~15k
  tokens of recent conversation kept verbatim; `compaction.auto` true, `background`
  true (starts ~60k tokens early), `keep.tokens` 15000, `buffer` "15%" (≥16k).
  Manual `/compact`. Summary sections: Objective, Next Move, decisions, files… On a
  provider "too long" error: compact and retry once. Old messages stay in storage.
- Fork from a message, jump to message (timeline), rename (empty title ⇒ generated),
  export (Markdown/JSON, include thinking/tools, copy or save), import, archive,
  pin, delete; `/btw <q>` side question not added to history; `/copy`.
- Queue vs steer while a turn runs (TUI: Enter steers, `<leader>return` queues; app:
  setting "Follow-up behavior"); queue panel with reorder/remove.
- Stop: esc twice (TUI), Stop button / esc / ctrl+g (app); ctrl+b moves running tools
  to background.
- Turn footer "Build · model · 12s · 45.2 tok/s"; live status "Thinking – topic",
  "Exploring", "Searching the codebase", "Making edits", "Running commands",
  "Delegating work"; turn summary "Explored 3 files · 2 searches", "Worked 1m 2s",
  changed-files summary; markers "N messages reverted" (+A −D per file), "Session
  compacted", "Switched agent to X", "Instructions updated"; retries "Attempt N –
  retrying in Ns"; OS notification "Response ready"; badge "N sessions need you".
- Context/cost: sidebar "N tokens, N% used, $X spent"; usage limits dialog.

### Composer
- Multi-line (shift+enter); `@file` and `@file#20-45` attach; `@agent`, `@skill`,
  `@session`; `/` commands; `!` shell mode (TUI) / mod+shift+x (app); paste collapses
  to "[Pasted ~N lines]"; pasted path becomes attachment; images from clipboard;
  drag-and-drop png/jpeg/gif/webp/pdf ≤ 20 MiB (`media.image` auto-resize 2000×2000,
  5 MiB base64); prompt history; stash; external editor (`/editor`); editor
  selection attached automatically (optional).

### Commands and skills as files
- Commands: `.opencode/commands/*.md`, `~/.config/opencode/commands/*.md`; frontmatter
  description, agent, model, subagent; body template with `$ARGUMENTS`, `$1..$N`
  (highest takes the rest), `` !`cmd` `` pre-run shell; no placeholder ⇒ args appended.
  Built-in server commands `/init` (guided AGENTS.md setup) and `/review [commit|branch|pr]`.
  MCP prompts become `/<server>:<prompt>`.
- Skills: `.opencode/skills/<id>/SKILL.md` (or flat `skills/<id>.md`), also
  `.claude/skills`, `.agents/skills`, global equivalents, `skills:[paths|URLs]`;
  frontmatter name, description, `metadata.opencode/autoinvoke`,
  `disable-model-invocation`; only id/name/description in the prompt, body on demand;
  `@skill-id` forces load; permission allow/ask/deny.
- Instructions: `~/.config/opencode/AGENTS.md`, then every `AGENTS.md` from workspace
  up to home (nearest first); `CLAUDE.md` per-directory fallback; nested `AGENTS.md`
  below the workspace loads lazily when files there are read; `instructions:[files,
  globs, URLs]`; ambient edits injected before the next request.

### Models and providers
- `/connect` then `/models` (session only), `--model`, `model` in config; fallback to
  newest available. Selector `provider/model#variant`; variants from
  `capabilities.reasoning` (effort/budget) or `variants[]`; `/variants`, `/speed`;
  F2 cycles recent models; favorites/recent in picker; "Free models" when nothing
  connected. Local discovery: Ollama :11434, LM Studio :1234, vLLM :8000.
- Credentials in SQLite (`opencode.db`); multiple accounts per integration;
  OAuth flows: ChatGPT, OpenAI device, GitHub Copilot, GitLab, OpenCode, xAI, Vertex,
  Bedrock. **No Anthropic OAuth**; `claude-agent` provider drives the local `claude` CLI.
- Retries 3×, timeouts headerTimeout 5 min, chunkTimeout 15 min; prompt-cache ttl.

### MCP
- `mcp.servers.<name>`: local `{command[], cwd, environment}` or remote `{url,
  headers, oauth}`; common `disabled, codemode(true), timeout, protocol, pool`;
  transports stdio and Streamable HTTP only. Timeouts startup 30 s, catalog 30 s,
  execution 12 h. OAuth PKCE with loopback callback; paste redirect URL fallback.
  Tools `<server>_<tool>`; resources via `list_mcp_resources`/`read_mcp_resource`;
  elicitation shown as forms; server instructions in `<mcp_instructions>`.
  `/mcps` dialog: Connected ✓ / Failed ! / Sign in required →; `opencode mcp add|list|auth|logout`.

### Worktrees, git, diff review
- Worktree per session ("Local repository" vs "New worktree", base-branch picker),
  `worktree.directory`, `/worktrees` (new/move/delete), Settings › Worktrees cleanup.
- Review panel: Session changes / Git changes / Branch changes / Last turn changes,
  unified/split, line comments ("Quote and comment", "Steer with quote"); `/diff`
  viewer with file tree, mark reviewed, hunk navigation.
- vcs routes: status, diff, base, branch, init.

### Other screens (TUI/app)
Sessions list (pin, delete, rename, all projects), Open (sessions+projects+worktrees),
model picker, agent picker, MCP servers, themes (33), settings (Preferences,
Appearance, Notifications, Keyboard shortcuts, Projects, Worktrees, Providers,
Models, Extensions: MCPs/Plugins/Skills, Server, Experimental, About), status, usage,
pair (QR), skills, stash, highlights (release notes), update, export, help, diff
viewer, terminal pane (mod+j), file viewer (mod+p), browser pane (desktop), inbox
(Needs attention / Working / Recent / Drafts / Archived), tab groups, voice (experiment),
tips, notifications and sounds, "Open in" VS Code/Cursor/Zed.

### Headless and server
- `opencode run [message]` flags `-c -s --fork -w/--worktree -m --agent --format
  default|json -f/--file (≤100, 10 MB) --title --archived --thinking --auto`; stdin
  merged into the message; without `--auto` permission requests are auto-rejected and
  fed back; questions cancelled with "assume and continue". JSON Lines `{type,
  timestamp, sessionID, ...}` with types text, reasoning, tool_use, step_start,
  step_finish, error, background_wait, retry.
- `serve`/`service`: Basic auth user `opencode` + password; port 49374 (Windows
  28894); pairing links (5 min) ⇒ 30-day cookie; SSE `/api/event` with heartbeat 15 s;
  ~100 event types (session.*, permission.asked/replied, form.*, mcp.*, catalogs,
  pty.*, vcs.branch.updated, worktree.*, filesystem.changed…). Full contract:
  `packages/protocol/openapi.json`.
- ACP (`opencode acp`): JSON-RPC over stdio, protocol v1, session new/load/list/
  delete/resume/close/fork, permissions once/always/reject with diffs, question forms
  via elicitation.

### Plugins (v2 API, `@opencode/plugin`)
`Plugin.define({id, setup})`; context domains app, location, agent, command,
credential, event, integration, mcp, model, permission, provider, reference, rpc,
session, shell, skill, storage KV, tool, vcs, websearch, worktree; hooks
`tool.execute.before/after`, `permission.evaluate`, `session.{fork, prompt, context,
compaction, title, model.request, http.*, retry}`, `shell.create.before`, `aisdk.sdk`;
`event.subscribe`; `rpc.register`. Loaded from `plugins:[npm|git|path|{package,
options}]`, `-id` to disable, `.opencode/plugins/`, hot reload. Built-ins `opencode.*`
(tools, ~35 providers, config loaders, `/init`, `/review`, plan, goal, vcs.git/hg,
websearch.*, models.dev).

### Engine details (packages/core/src)
- **Tool output**: 2000 lines / 50 KiB, cut without splitting a grapheme; full text saved
  to `<data>/tool-output/tool_<id>` for 7 days; marker `[showing lines 1-N of M; full
  output saved to <file>]`.
- **read**: numbered `N: text` lines, `next` cursor; reads directories (one entry per
  line, `/` suffix), images and PDFs; `skill://` URIs; missing file ⇒ "Did you mean"
  (case-insensitive sibling, re-rooted path, nearest folder); after a read, nearby
  `AGENTS.md`/`CLAUDE.md` up to the root are injected as instructions.
- **edit**: match exact, then with typographic quotes/dashes/spaces normalised, then
  ignoring trailing whitespace; keeps CRLF/LF; fails on empty/identical old text, zero
  matches (with a "closest lines" hint, ≤12 lines) or several matches without
  `replaceAll`; per-file lock; returns `Edited X (n replacements)` + diff.
- **write**: keeps an existing BOM. **patch**: `*** Begin Patch` … `*** Add/Delete/
  Update File:` (+ `*** Move to:`), `@@` hunks; all hunks checked first, one approval
  covers every file.
- **shell**: default timeout 120 s (600 s in Code Mode); **on timeout the command moves
  to the background** instead of being killed; background runs return shellID/pid/
  outputPath and later a synthetic `<background-result>` message; env `AGENT=1`,
  `OPENCODE=1`, `AI_AGENT=opencode`, `OPENCODE_SESSION_ID`; stop = SIGTERM then SIGKILL
  after 3 s; full log under `<data>/shell` 7 days.
- **grep/glob**: ripgrep (bundled); grep output `Found N matches` / `path:` /
  `  Line n: text`; glob returns absolute paths.
- **webfetch**: http(s) only, URLs with credentials rejected, redirects followed by
  hand (≤10) each checked against deny rules, body ≤ 5 MB, HTML→markdown/text,
  Cloudflare challenge ⇒ retry with UA `opencode`.
- **question**: a "type your own answer" option is always added; dismissing ends the
  step; dismissing with a message becomes a tool error and the model continues.
- **Permission layers**: agent rules → session rules; a deny stops; saved "always"
  approvals (sqlite `permission` table per project) settle only `ask`; then the plugin
  hook and managed policies; unattended ⇒ `Permission.Unattended` rules else deny.
  macOS path actions ignore case. Shell "always" pattern = first N tokens + ` *` from
  an ARITY table (`git`=2, `npm run`=3, `docker compose`=3, `gh`=3, `rm`=1); `cd`/
  `pushd` args are resolved and checked against `external_directory`. `reject`
  without a message stops the turn; with a message it becomes feedback and the model
  continues. Plan mode edit outside `~/.opencode/plan` ⇒ "Cannot use edit to modify
  files outside the Plan directory".
- **Sessions are event-sourced**: durable events (step.started/ended/failed, text.*,
  reasoning.*, tool.input.*, tool.called/progress/success/failed, retry.scheduled,
  compaction.*, revert.*, inbox.*, forked, renamed) in sqlite `event`, projected to
  `session_v2`, `session_message`, `session_part`, `session_inbox`. Message types:
  User, Synthetic, System, Skill, Shell, Assistant, Compaction, AgentSelected,
  ModelSelected, LocationSwitched, Idle. Assistant holds content[text|reasoning|
  tool{streaming→running→completed|error}], snapshot{start,end,files}, finish, cost,
  tokens, error, retry, timing.
- **Turn loop**: load context → auto-compact if due → build request (system prompt,
  instructions, tools) → stream; each tool call runs in its own fiber as it arrives
  (parallel) → truncate → snapshots + usage → loop while `needsContinuation`.
  `agent.steps` limit ⇒ final request with `toolChoice: none` and a summarise prompt.
  Finish `length` ⇒ inject "Break the remaining work into smaller pieces", fail after
  2 in a row. Retries: exponential from 2 s, ≤10 s gap, 10 retries, jitter, honours
  retry-after ≤15 min; timeouts ≤3; network unreachable up to 1 h. Stop: tools get 5 s
  to cancel, then interrupted ("Tool execution interrupted").
- **Snapshots**: shadow git repo at `<data>/snapshot/<projectID>/<hash(worktree)>`,
  seeded from the project repo and its ignore rules; untracked > 2 MB skipped; packed
  every 10 min; each step stores start tree + changed files. Revert: `stage` restores
  each changed file from its start tree; `clear` puts back; `commit` on next prompt
  drops the reverted messages.
- **Titles**: generated after the first prompt with the `title` agent on the provider's
  small model, ≤100 chars. **Goal mode**: `/goal <objective>|pause|resume|clear`, a
  reviewer model judges done|continue|blocked|paused|wait.
- **System prompts**: `session/runner/prompt/system.txt` + model-family prompts
  (anthropic, gpt, gpt-6.2, gpt-astra, kimi, trinity, meta). Built-in instructions:
  today's date, environment block (cwd, workspace root, git yes/no, platform, tmp).
- **Model choice**: session model → agent model → config `model` → first available.
  Variants: effort low/medium/high (+none/minimal/xhigh for OpenAI Responses),
  toggles none/thinking, budget high/max; Anthropic adaptive/manual thinking capped at
  16k/32k output. Cost: provider-reported wins, else models.dev price with context
  tiers; tokens input/output/reasoning/cache read+write per step and session.
- **Storage**: one sqlite `<data>/opencode.db` (tables project, session_v2,
  session_message, session_part, session_inbox, event, event_sequence, permission,
  credential, account, kv, job, automation, worktree, workspace, machine, blob,
  blob_ref, instruction_*); blobs in `<data>/blobs` 7 days. Worktrees at
  `<data>/worktree/<project id prefix>/` (`git worktree add --detach`). Automations
  (cron/interval/one-off/MCP-event ⇒ prompt, Code Mode or shell). Background jobs
  recovered after restart. File watcher skips Music/Library-style home folders.

## 2. Simplicity cues to keep, and pitfalls to avoid
Keep: zero-config start, "Suggested" connect action, plain-language permission
descriptions ("Run shell commands", "Access files outside the project directory"),
example prompts, "Reverted · Undo" toast, undo that restores files and puts the
prompt back, "Choose a model to start with. You can switch models anytime."
Avoid: jargon (agent, variant, steer vs queue, compact, fork, MCP, subagent, Glob/Grep
in titles), raw `key: value` dumps on permission cards, two-press escape, leader-key
scheme with ~280 keybinds, hidden modes (`!`, `:q`), duplicate surfaces (tabs vs
inbox vs list; 5 timeline presets), upsell screens, sound packs.

## 3. Where the Rust port already stands (Sovra Code tab, 2026-11-29)
See `2026-11-27-code-tab-roadmap.md`. Done: permission modes and rules, path
confinement, checkpoints/undo, sessions, instructions, tools read/list/glob/grep/edit/
write/run_command/todos, approval cards with diffs, streaming transcript, drafts,
git status/commit/branch/worktrees (`feat/code-git`), headless `--code-headless`.
Pi/board targets added on `feat/code-native` must leave the Code tab (plugin instead).
