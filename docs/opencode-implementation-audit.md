# OpenCode implementation audit

This is the historical audit of the baseline below. It is not a list of
current defects: later fixes are recorded in the [progress ledger](opencode-implementation-progress.md)
and [feature comparison](opencode-feature-parity.md). For current usage, see
[Code](code-tab.md).

At that baseline, Sovra implemented a substantial native coding workspace but
was not behaviorally equivalent to the sibling OpenCode product. The most
consequential findings concerned permission enforcement, session continuity,
configuration application and background-process lifecycle. Similar tool names, parsers and unit tests do not establish end-to-end equivalence.

This audit records **52 findings** with source evidence and acceptance scenarios. It distinguishes defects from absent product surfaces and deliberate native-app adaptations. It does not implement fixes.

## Baseline and interpretation

- Audit date: **2026-12-01**.
- Sovra HEAD: `0c382b709cdf73d2ecfea7e0fe1cc7a15737cf5f`; the **working tree**, including staged, unstaged and untracked files, is the implementation audited.
- The audited tree still had the earlier Code screen (`code_view/workspace.rs` and its tests). `main` replaced that screen before these fixes merged, so those files are named here without links; the engine findings apply unchanged.
- OpenCode HEAD: `314842df119544845441fe6f7a3dec0bba857624`; root package version **2.4.1**. The active `packages/core`, server, protocol and client implementations are the primary reference.
- Upstream `packages/cli-rs` is an **unshipped native client of the TypeScript server**, according to its README. It is not the reference for a standalone Rust engine.
- Nested `opencode/opencode` is an **archived Go project**. It is catalogued as provenance, not mixed into the active v2 requirements. Upstream Git status contains the untracked nested `opencode/` directory.
- The old Sovra `/coding` builder in `crates/sovra-adk/src/opencode.rs` is a separate in-memory artifact-writing workflow. The real-project Code workspace is chiefly `code_session.rs`, core/runtime `code/`, `LocalProjectFiles`, and `code_view`. Both were located; the old builder is not mistaken for the whole port.
- `RS` evidence paths are relative to the Sovra repository root. `UP` paths are relative to the sibling OpenCode root. Upstream references are literal paths and line numbers so this document does not depend on a public branch matching the local checkout. Rust links point to repository files; line anchors identify the audited locations.

**Priorities:** P1 means incorrect authorization, potential loss of work, misleading completion or a foundational compatibility gap. P2 means a material workflow or compatibility limitation. P3 means an optional product surface, deliberate architecture difference or unresolved applicability. Missing-product priorities are proposed implementation priorities, not security severities.

**Evidence:** Findings are source-confirmed unless explicitly marked unverified. The verification section distinguishes actual executed probes/tests from proposed reproduction scenarios. The inventory covers the whole product, while detailed tracing concentrates on the Rust port and its upstream counterparts. This is not a claim that every line of the 14,000-plus-file upstream checkout has been individually reviewed or that no other defects exist.

## What is already implemented

The following capabilities are present and must not be treated as entirely missing:

- Real project folders with capability-confined reads/writes, line-numbered reads, regex search, edit matching and bounded output.
- Core permission modes and ordered rules, approval cards, persistent project approvals and question cards.
- A streaming ADK coding helper with tool calls, thinking/text output, basic retries and summary compaction.
- Local skill and agent-file discovery, slash-command files, nested instructions, webfetch and connected-service tools, subject to the findings below.
- File checkpoints, shadow Git snapshots, Git status/commit/switch/worktree operations and background command execution.
- A native folder explorer, editor with expected-content save protection, change previews, reply Save button, model/mode controls and an output panel.
- A headless JSON-lines runner, separate plugin/WASM infrastructure, model catalogue/credentials, MCP connections, saved artifacts and other application capabilities.

The audit does not count a feature as fully integrated merely because its domain parser or another Sovra page implements part of it.

## Coverage matrix

| Subsystem | Rust implementation examined | Upstream reference | Assessment |
| --- | --- | --- | --- |
| Agent loop and streaming | ADK `code_session`, `code_retry`, runtime turn dispatch | core session runner/model transport | Partial; S02, S07, C08–C09, M01–M04 |
| Sessions and recovery | metadata store, Code state/reducer, in-memory helper | session store/inbox/restart/revert | Foundational persistence gaps; S01–S08 |
| Permissions | core policy/matcher, runtime authorization and approvals | permission, file-access and tool plugins | Confirmed enforcement defects; P01–P08 |
| Configuration | core parser, runtime loader, app wiring | schema/config, discovery and config plugins | Many parsed/ignored/unwired fields; C01–C07 |
| Agents and commands | agent parsers/presets, slash loader and dispatcher | config agent/command and subagent jobs | Partial; C08–C10 |
| Skills and instructions | core skills, skills adapters, instruction loaders | skill discovery, session instructions | Local subset; C02, C07, C09, P08, M01 |
| Files/search/editing | `LocalProjectFiles`, tool request registry, output formatting | read/edit/write/glob/grep/patch | Partial with correctness gaps; T01–T06 |
| Web access | shared search tools and Code webfetch | websearch plugins and webfetch | Policy gap and request lifecycle differences; P02, T07–T08 |
| Processes/jobs | command host, Code jobs/notices, terminal adapter | shell, jobs, execution, persistent PTY | Execution exists; lifecycle and interactive gaps; S03–S05, U01, U03 |
| Snapshots/Git | checkpoint log, shadow Git, Git UI/runtime | snapshot, session revert, VCS/worktree | Partial; S06, C01, E05 |
| Providers/models | provider catalogue, model key, ADK construction | AI/provider plugins, model/variant/usage | Compatible gateways plus narrower native support; M02–M04 |
| Native workspace | Code view/files/git/transcript/workspace | app/session-ui, terminal and review clients | Native adaptation plus omitted workflows; U01, U04–U05 |
| Headless/API/ACP | app entrypoint, Code headless driver | CLI run, protocol/server, ACP | Limited CLI; no server protocol compatibility; U02–U03, E01, E06 |
| Plugins/MCP | Sovra plugin ABI/runtime and connected tools | plugin host, GUI plugins, MCP services | Present under different contracts; E02–E04 |
| Hosted/packaged product | composition/release docs | services, desktop, release infrastructure | Product differences; E07 |

### Whole-product inventory

Every immediate upstream package/service directory is accounted for below. “Inventory” means package/entrypoint/source-tree inspection and mapping, not a claim that every implementation detail is audited.

| Upstream directories | Role and Sovra mapping | Review depth |
| --- | --- | --- |
| `packages/core` | Coding services; mapped across Rust core/runtime/adapters | Detailed counterpart paths and registry inventory |
| `packages/ai` | Provider/model execution; ADK and provider adapters differ | Boundary/provider inventory and call-path review |
| `packages/schema`, `protocol`, `server` | Public contracts and server endpoints; no compatible Sovra service | Schema/API/handler inventory and selected contracts |
| `packages/app`, `desktop`, `session-ui` | Browser/desktop/session surfaces; native GPUI substitute | Workflow/entrypoint inventory and selected counterpart UI |
| `packages/cli`, `tui`, `cli-rs` | CLI/TUI clients, headless and native-client parity | Entrypoints, ACP, native CLI README/parity documentation |
| `packages/client`, `sdk`, `httpapi-codegen` | Client SDKs and generated API bindings | Boundary inventory; absent compatible server |
| `packages/plugin`, `gui-plugins`, `plugins`, `plugin-browser` | Runtime/GUI extensions, bundled Figma/browser integrations | Host/registry inventory; no compatible Sovra ABI |
| `packages/codemode` | Programmatic tool/agent orchestration | Registry/boundary inventory; absent Code equivalent |
| `packages/process-daemon` | Persistent process infrastructure | Boundary inventory; compare U01/S03–S04 |
| `packages/data`, `identity` | Data product and identity support | Product inventory; no full account-service parity claim |
| `packages/ui`, `theme`, `nav-menus`, `patchmark`, `latex`, `merman` | UI/rendering/menu/markdown/math/diagram support | Native substitutes; individual rendering algorithms not exhaustively compared |
| `packages/effect-drizzle-sqlite`, `util` | Shared persistence/runtime infrastructure | Inventory and selected helpers; Rust architecture differs |
| `packages/http-recorder`, `simulation`, `stories` | Recording, simulation, examples and UI test support | Inventory; no equivalent shared conformance suite |
| `packages/script` | Build/development automation | Inventory; Sovra uses xtask |
| `services/site`, `data`, `files`, `update`, `legacy` | Site/docs, statistics, file distribution, updates, legacy endpoints | Service README/entrypoint inventory; deployment and accounts not exercised |
| `sdks/vscode` | Editor integration | README/boundary inventory |
| `.github`, `script`, `specs`, `nix`, assets and localized docs | CI/build/spec/reference/support material | Discovery/supporting references; no line-by-line asset/docs parity audit |
| Nested `opencode/` | Archived Go predecessor | Provenance only; excluded from active-v2 equivalence |

## Finding index

| ID | Priority | Classification | Finding |
| --- | --- | --- | --- |
| S01 | P1 | Partial | Session resume does not restore the conversation |
| S02 | P1 | Incorrect | Changing models silently starts a fresh model conversation |
| S03 | P1 | Incorrect | Background completion promises an automatic continuation that never happens |
| S04 | P1 | Incorrect | Stop does not stop the foreground shell job owned by the turn |
| S05 | P2 | Incorrect | Finishing a turn marks running background commands as failed |
| S06 | P1 | Partial | Revert restores files without reverting conversation or reconciling checkpoints |
| S07 | P2 | Missing | Active turns cannot accept steering or queued user input |
| S08 | P2 | Missing | History browsing, branching and recovery are much narrower |
| C01 | P1 | Implemented but unwired | Parsed model, snapshot and worktree settings are not applied |
| C02 | P1 | Incorrect | Configured instructions appear during opening but are omitted from model turns |
| C03 | P1 | Incorrect | Environment placeholders are always emptied |
| C04 | P1 | Incorrect | Placeholder order and JSON escaping break valid configurations |
| C05 | P1 | Partial | Configuration errors and unsupported policy fields can disappear into logs |
| C06 | P1 | Partial | Effective permissions and formatter configuration remain stale |
| C07 | P2 | Partial | Configuration discovery lacks upstream layers and path overrides |
| C08 | P1 | Implemented but unwired | Custom agent parsing is substantially ahead of agent execution |
| C09 | P1 | Partial | Subagents are synchronous, ephemeral and lose agent-specific context |
| C10 | P2 | Implemented but unwired | Slash-command agent, model and background fields are ignored |
| P01 | P1 | Incorrect | Glob and grep deny rules do not govern their corresponding tools |
| P02 | P1 | Incorrect | Additional web tools bypass Code permissions |
| P03 | P1 | Incorrect | Filename recovery does not authorize the file it actually reads |
| P04 | P1 | Incorrect | Edit mismatch errors can reveal a read-protected file before approval |
| P05 | P1 | Incorrect | An outside-directory approval can short-circuit a command deny |
| P06 | P1 | Incorrect | Imported file permission wildcards have different semantics |
| P07 | P2 | Incorrect | Todo policy is neither imported nor enforced |
| P08 | P2 | Partial | Outside-file approval cannot grant the requested file operation |
| T01 | P1 | Incorrect | Agent edits can overwrite changes made while approval is pending |
| T02 | P2 | Incorrect | Large searches can silently stop before searching the whole project |
| T03 | P2 | Partial | Search input and glob behavior cover only a subset |
| T04 | P1 | Incorrect | Retained output is advertised as readable but is outside file-tool access |
| T05 | P2 | Missing | Patch operations and persistent working-directory changes are absent |
| T06 | P2 | Incorrect | Explicit line-ending changes and BOM preservation differ |
| T07 | P2 | Partial | Webfetch timeout and challenge handling differ |
| T08 | P1 | Incorrect | Private-address rejection occurs after sending the HTTP request |
| M01 | P1 | Partial | Compaction is a simplified end-of-turn summary rather than the upstream context lifecycle |
| M02 | P2 | Partial | Provider reachability is broader than native provider compatibility |
| M03 | P2 | Missing | Model variants, session usage and cost reporting are not connected |
| M04 | P2 | Partial | Retry schedule exists but stream recovery and auxiliary calls differ |
| U01 | P2 | Partial | The terminal panel is output history rather than an interactive terminal |
| U02 | P2 | Partial | Headless mode cannot select the full upstream run configuration |
| U03 | P1 | Incorrect | Headless success can precede background work completion |
| U04 | P2 | Partial | Review and workspace controls are a smaller product surface |
| U05 | P3 | Unverified | LSP is absent in Rust but current upstream support needs separate qualification |
| E01 | P2 | Missing | OpenCode server APIs and client interoperability are absent |
| E02 | P2 | Intentional divergence | OpenCode plugins cannot run as Sovra plugins |
| E03 | P2 | Partial | MCP tool calling exists but the full OpenCode MCP surface does not |
| E04 | P2 | Missing | Several upstream built-in tool families have no Code-session equivalent |
| E05 | P2 | Partial | Remote environments and VCS support are narrower |
| E06 | P3 | Missing | Standalone clients, ACP and editor integration are absent |
| E07 | P3 | Intentional divergence | Hosted services and OpenCode release infrastructure are separate missing product surfaces |
| E08 | P1 | Missing | No shared upstream-to-Rust behavioral conformance suite exists |
| M05 | P1 | Incorrect | Manual compaction runs outside session task ownership |

## Detailed findings

### S01 Session resume does not restore the conversation

**Partial · P1.** Upstream stores messages and tool results in its session database. Sovra’s durable book contains only `CodeSessionSummary` values: folder, title, mode, model, draft, archive flag and device. `CodeHelper` owns an `InMemorySessionService`; checkpoints, turn numbers, background notices and snapshot references also live in memory. Restarting can reopen a named session but cannot reconstruct what the model or user previously saw. Headless `--continue` therefore does not provide conversational continuation across processes.

**Correction and acceptance:** Persist model messages, tool calls/results, compaction state and checkpoint references under a versioned session format. Test a two-process conversation, including a tool result and an interrupted turn; assert that the next model request contains the recovered context.

**Evidence:** [RS crates/sovra-runtime/src/code/store.rs:22](../crates/sovra-runtime/src/code/store.rs#L22); [RS crates/sovra-core/src/code/mod.rs:99](../crates/sovra-core/src/code/mod.rs#L99); [RS crates/sovra-adk/src/code_session.rs:152](../crates/sovra-adk/src/code_session.rs#L152); `UP packages/core/src/session/store.ts:58`.

### S02 Changing models silently starts a fresh model conversation

**Incorrect · P1.** When the selected `ModelKey` changes, the runtime replaces the helper by calling `code_helper`, which allocates a new in-memory session service. The visible transcript remains, but the new model receives no prior conversation. Upstream publishes a model-selection event against the existing durable session. The same concern applies to rebuilding a helper after future connection changes.

**Correction and acceptance:** Separate durable conversation state from the model adapter. Test model A followed by model B and ensure B sees A’s replies and tool results without replaying side effects.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1060](../crates/sovra-runtime/src/code.rs#L1060); [RS crates/sovra-adk/src/code_session.rs:156](../crates/sovra-adk/src/code_session.rs#L156); `UP packages/core/src/session/session.ts:104`.

### S03 Background completion promises an automatic continuation that never happens

**Incorrect · P1.** The tool tells the model it will be resumed when a background command finishes and must not poll. `Job::run` instead pushes a string into an in-memory notice queue. The only consumer is `send`, on the next user request. No completion message schedules another model turn. A build can finish while the helper remains idle indefinitely. Upstream has background-job and execution coordination rather than a next-prompt-only queue.

**Correction and acceptance:** Admit a completion event into the session execution queue and wake an idle session exactly once; deliver into an active turn at a safe boundary. Test completion before and after the parent response, failure, cancellation and duplicate notifications.

**Evidence:** [RS crates/sovra-runtime/src/code/turn.rs:1060](../crates/sovra-runtime/src/code/turn.rs#L1060); [RS crates/sovra-runtime/src/code/turn.rs:1185](../crates/sovra-runtime/src/code/turn.rs#L1185); [RS crates/sovra-runtime/src/code.rs:1129](../crates/sovra-runtime/src/code.rs#L1129); `UP packages/core/src/session/background.ts:1`; `UP packages/core/src/session/execution.ts:1`.

### S04 Stop does not stop the foreground shell job owned by the turn

**Incorrect · P1.** Every command is spawned independently and retained in `Shared.jobs`. `stop_turn` aborts the helper task and declines cards but never cancels those jobs. This includes a foreground command still awaiting its first result, not just a dev server intentionally moved to the background. The stopped command can continue changing files for its remaining lifetime. The Stop comment says dropping the turn stops its command, which the ownership graph does not ensure.

**Correction and acceptance:** Track foreground versus explicitly detached jobs and cancel foreground process trees on Stop. Preserve detached-job behavior deliberately and expose individual cancellation. Test Stop during a long foreground command with a delayed fixture write.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1264](../crates/sovra-runtime/src/code.rs#L1264); [RS crates/sovra-runtime/src/code/turn.rs:1029](../crates/sovra-runtime/src/code/turn.rs#L1029); [RS crates/sovra-runtime/src/code/turn.rs:245](../crates/sovra-runtime/src/code/turn.rs#L245); `UP packages/core/src/session/execution.ts:35`.

### S05 Finishing a turn marks running background commands as failed

**Incorrect · P2.** Background command rows deliberately remain `Running`, but `CodeTranscript::end` changes every unsettled call to `Failed` with “Stopped before it finished.” A later process event may change the row again. The UI can therefore report failure while the command is still running normally.

**Correction and acceptance:** Represent background jobs separately from foreground turn calls or retain a background flag in call state. Test a successful turn ending while a job runs, followed by output and successful job completion.

**Evidence:** [RS crates/sovra-core/src/code/turns.rs:168](../crates/sovra-core/src/code/turns.rs#L168); [RS crates/sovra-runtime/src/code/turn.rs:1306](../crates/sovra-runtime/src/code/turn.rs#L1306); `UP packages/core/src/session/background.ts:1`.

### S06 Revert restores files without reverting conversation or reconciling checkpoints

**Partial · P1.** `revert_to` restores a shadow tree and forgets later tree IDs. It does not move the model conversation, reset the turn counter, truncate the file checkpoint log, or stage a reversible conversation rewind. Undo uses that separate checkpoint log. Background jobs are not stopped before either restore. The shadow restore also restores every differing file, rather than limiting restoration to files attributed to reverted messages, so unrelated edits made after the snapshot can be overwritten. Consequently the helper can reason from work that was reverted, and a subsequent Undo can apply stale snapshots. Upstream stages a revert against a message ID and supports clearing or committing it.

**Correction and acceptance:** Make revert a coordinated session operation: quiesce affected jobs, restore the intended files, reconcile model/history/checkpoint state and support unrevert where offered. Test revert-then-undo, revert-then-send and revert while a background writer exists.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1303](../crates/sovra-runtime/src/code.rs#L1303); [RS crates/sovra-runtime/src/code.rs:1333](../crates/sovra-runtime/src/code.rs#L1333); `UP packages/core/src/session/revert.ts:1`.

### S07 Active turns cannot accept steering or queued user input

**Missing · P2.** `send` rejects another request while `live.run` exists. There is no durable inbox, delivery mode or steering operation in `CodeCommand`. Upstream distinguishes prompt admission and execution with an inbox and interruption/resume machinery. This also blocks faithful background subagent delivery.

**Correction and acceptance:** Add an owned session inbox with explicit queue/steer semantics and cancellation ordering. Test input arriving during streaming, an approval wait and a background completion.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1021](../crates/sovra-runtime/src/code.rs#L1021); [RS crates/sovra-core/src/code/mod.rs:136](../crates/sovra-core/src/code/mod.rs#L136); `UP packages/core/src/session/inbox.ts:1`; `UP packages/core/src/session/execution.ts:1`.

### S08 History browsing, branching and recovery are much narrower

**Missing · P2.** The Code transcript is a bounded in-memory UI reducer, capped at 600 entries, without a durable paginated history API. There is no Code-session fork/import/export/search implementation or recovery of active work after process restart. Creating a Git worktree is not a fork of conversation history. Upstream exposes stored messages, session search, transfer and execution restart paths.

**Correction and acceptance:** Build these on S01 rather than adding more UI-only state. Test history beyond the display cap, a fork at a chosen message and restart during tool execution.

**Evidence:** [RS crates/sovra-core/src/code/turns.rs:9](../crates/sovra-core/src/code/turns.rs#L9); [RS crates/sovra-core/src/code/mod.rs:136](../crates/sovra-core/src/code/mod.rs#L136); `UP packages/core/src/session/search.ts:1`; `UP packages/core/src/session/transfer.ts:1`; `UP packages/core/src/session/execution/restart.ts:1`.

### C01 Parsed model, snapshot and worktree settings are not applied

**Implemented but unwired · P1.** `ProjectConfig` parses `model`, `snapshots` and `worktree.directory`. Runtime setup applies permissions, default agent and formatter only. New sessions start with `model: None`, `send` captures a shadow snapshot whenever a data directory exists, and worktrees use Sovra’s fixed location. In particular, `snapshots: false` does not disable copying the project into the snapshot store.

**Correction and acceptance:** Wire each field through the composition/runtime boundary or visibly reject it. Test model selection precedence, zero snapshot writes when disabled, and creation/removal under a configured worktree directory.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:22](../crates/sovra-core/src/code/config.rs#L22); [RS crates/sovra-runtime/src/code.rs:948](../crates/sovra-runtime/src/code.rs#L948); [RS crates/sovra-runtime/src/code.rs:1047](../crates/sovra-runtime/src/code.rs#L1047); [RS crates/sovra-runtime/src/code/git.rs:204](../crates/sovra-runtime/src/code/git.rs#L204); `UP packages/core/src/config/plugin/snapshot.ts:1`; `UP packages/core/src/config/plugin/provider.ts:1`; `UP packages/core/src/config/plugin/worktree.ts:1`.

### C02 Configured instructions appear during opening but are omitted from model turns

**Incorrect · P1.** Opening/resuming a session calls `configured_instructions`, which expands `instructions` entries. `send` reloads only `instructions::load` and appends the selected agent prompt; it never adds those configured instruction files to the turn. The UI can list instructions that the model does not receive. URL instruction sources are also intentionally skipped by the Rust loader.

**Correction and acceptance:** Use one instruction-resolution result for display and model execution. Test a unique marker from an explicitly configured local file in the actual model request; separately declare or implement URL support.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1492](../crates/sovra-runtime/src/code.rs#L1492); [RS crates/sovra-runtime/src/code.rs:1023](../crates/sovra-runtime/src/code.rs#L1023); [RS crates/sovra-core/src/code/config.rs:154](../crates/sovra-core/src/code/config.rs#L154); `UP packages/core/src/config/plugin/instruction.ts:1`.

### C03 Environment placeholders are always emptied

**Incorrect · P1.** The runtime handles every `Placeholder::Env` as `None`; the composition root supplies no environment lookup values. Existing OpenCode configs that use `{env:NAME}` lose those values even when the variable is set. Upstream accepts a supplied environment map and otherwise resolves process environment. Keeping environment reads in the composition root is a sound boundary, but substituting empty for every variable is not equivalent behavior.

**Correction and acceptance:** Pass a bounded, explicitly resolved variable map from the application boundary. Test a present variable, a missing variable, escaped characters and redaction of sensitive values.

**Evidence:** [RS crates/sovra-runtime/src/code/project_config.rs:77](../crates/sovra-runtime/src/code/project_config.rs#L77); [RS crates/sovra-core/src/code/config.rs:67](../crates/sovra-core/src/code/config.rs#L67); `UP packages/core/src/config/variable.ts:31`.

### C04 Placeholder order and JSON escaping break valid configurations

**Incorrect · P1.** `placeholders` searches for an environment token before considering any file token, rather than choosing the earliest occurrence. An earlier `{file:...}` is skipped when a later `{env:...}` exists. `fill` performs raw string replacement, so a quote, backslash or newline in file content can invalidate JSON or alter its structure. File references beginning with `~` are also discarded. Upstream JSON-escapes file values and expands home-relative paths. Two failures were reproduced with the actual compiled core library.

**Correction and acceptance:** Scan tokens in lexical order and perform JSON-context-aware substitution. Test interleaved file/env tokens, quoted Windows paths, multiline values, repeated tokens and home-relative files.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:42](../crates/sovra-core/src/code/config.rs#L42); [RS crates/sovra-core/src/code/config.rs:67](../crates/sovra-core/src/code/config.rs#L67); [RS crates/sovra-runtime/src/code/project_config.rs:120](../crates/sovra-runtime/src/code/project_config.rs#L120); `UP packages/core/src/config/variable.ts:1`.

### C05 Configuration errors and unsupported policy fields can disappear into logs

**Partial · P1.** Unreadable/malformed config files are accumulated as problems and skipped; live setup only logs them. Unknown keys are ignored, and parsed `unsupported` permission actions are not surfaced by the runtime. A user can believe a policy is active while the session uses defaults. The Rust config subset also omits upstream `policies`, `providers`, `agents`, `commands`, `mcp`, `skills`, `references`, `compaction`, `tool_output`, `shell`, `websearch`, `watcher`, media, warming and other controls.

**Correction and acceptance:** Expose effective configuration and errors in the Code workspace. Fail closed for invalid security policy; label unsupported non-security features. Add import/compatibility tests using upstream schema examples rather than silently accepting unused fields.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:76](../crates/sovra-core/src/code/config.rs#L76); [RS crates/sovra-runtime/src/code/project_config.rs:87](../crates/sovra-runtime/src/code/project_config.rs#L87); [RS crates/sovra-runtime/src/code.rs:946](../crates/sovra-runtime/src/code.rs#L946); `UP packages/schema/src/config.ts:26`.

### C06 Effective permissions and formatter configuration remain stale

**Partial · P1.** Project configuration is read when `Live` is first created. Later turns refresh agent files and skills, but reuse the original configured permissions and formatter object. Editing `opencode.json` to deny a tool does not necessarily change an already-live session. Upstream config plugins subscribe to entry changes and reload their transforms.

**Correction and acceptance:** Resolve and atomically replace effective configuration at defined turn boundaries, with explicit treatment of running calls and saved approvals. Test adding a deny rule between two turns without restarting the app.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:926](../crates/sovra-runtime/src/code.rs#L926); [RS crates/sovra-runtime/src/code.rs:1116](../crates/sovra-runtime/src/code.rs#L1116); `UP packages/core/src/config/watch.ts:1`; `UP packages/core/src/config/plugin/entry-observer.ts:1`.

### C07 Configuration discovery lacks upstream layers and path overrides

**Partial · P2.** Sovra searches a hard-coded home `.config/opencode` folder and ancestors up to the Git root. Upstream discovery includes system/global roots, personal per-project overlays, compatibility roots and discovery controls. The Rust composition also points global commands only at `commands`, while upstream recognizes both command directory spellings. These differences matter when importing a working upstream installation.

**Correction and acceptance:** Define and test a documented discovery/precedence contract against upstream fixtures. Pass resolved platform paths and overrides from the application boundary; preserve Sovra-specific storage and credential policy.

**Evidence:** [RS crates/sovra-app/src/main.rs:166](../crates/sovra-app/src/main.rs#L166); [RS crates/sovra-runtime/src/code/project_config.rs:13](../crates/sovra-runtime/src/code/project_config.rs#L13); [RS crates/sovra-runtime/src/code/slash.rs:46](../crates/sovra-runtime/src/code/slash.rs#L46); `UP packages/core/src/config/discovery.ts:1`; `UP packages/core/src/config/plugin/command.ts:119`.

### C08 Custom agent parsing is substantially ahead of agent execution

**Implemented but unwired · P1.** Agent files parse IDs, modes, descriptions, hidden/disabled flags, model variants and step limits. Runtime selection is still the four-value `CodeAgent` enum. Only a matching built-in ID’s system text and rules affect the parent. Custom IDs cannot be selected by `default_agent` or the subagent tool; per-agent model and steps are not applied. Helpers still use the same generic guide and fixed 120-step setting.

**Correction and acceptance:** Use a resolved agent registry for primary and child selection, honoring disable/mode/model/system/steps fields and validating missing agents. Test a custom primary, custom child, disabled built-in and per-agent model override end to end.

**Evidence:** [RS crates/sovra-core/src/code/agent_files.rs:87](../crates/sovra-core/src/code/agent_files.rs#L87); [RS crates/sovra-core/src/code/agents.rs:16](../crates/sovra-core/src/code/agents.rs#L16); [RS crates/sovra-runtime/src/code/turn.rs:177](../crates/sovra-runtime/src/code/turn.rs#L177); [RS crates/sovra-adk/src/code_session.rs:33](../crates/sovra-adk/src/code_session.rs#L33); `UP packages/core/src/config/plugin/agent.ts:1`.

### C09 Subagents are synchronous, ephemeral and lose agent-specific context

**Partial · P1.** The Rust subagent call awaits one fresh helper and returns its final report. It has no durable child session/job identity, resumption or follow-up messaging. It supplies empty project instructions, no skills, no connected tools and no search client. Nested delegation is unconditionally refused, whereas upstream has a configurable subagent-depth limit. The child’s agent-file system prompt is not used, and the generic parent guide replaces upstream’s specialized explore instructions. Permission presets alone do not recreate an explore agent. Upstream has child sessions, jobs and completion delivery.

**Correction and acceptance:** Resolve child identity and prompt independently, persist child sessions, and use the inbox from S07 for asynchronous reports. Test an explore child observing its read-only system prompt, custom instructions and the intended restricted tool set.

**Evidence:** [RS crates/sovra-runtime/src/code/turn.rs:550](../crates/sovra-runtime/src/code/turn.rs#L550); [RS crates/sovra-core/src/code/subagent.rs:1](../crates/sovra-core/src/code/subagent.rs#L1); `UP packages/core/src/tool/plugin/subagent.ts:1`; `UP packages/core/src/session/subagent-job.ts:1`; `UP packages/core/src/plugin/agent.ts:1`.

### C10 Slash-command agent, model and background fields are ignored

**Implemented but unwired · P2.** Rust command files parse `agent`, `model`, `subagent`/`subtask`, but `run_slash` only evaluates shell blocks, expands text and calls the current session’s `send`. Upstream selects the agent/model and can launch a child session. Config-defined commands are absent, YAML parsing is limited to single key/value lines, and discovered commands refresh on opening/resuming rather than each execution. Shell blocks requiring approval are replaced with a note instead of an approval flow.

**Correction and acceptance:** Apply command metadata through resolved agent/model selection, use the standard approval/task path for shell blocks, and support structured frontmatter/config definitions. Test multiline templates and a command explicitly selecting a different model and child agent.

**Evidence:** [RS crates/sovra-core/src/code/commands.rs:17](../crates/sovra-core/src/code/commands.rs#L17); [RS crates/sovra-runtime/src/code.rs:345](../crates/sovra-runtime/src/code.rs#L345); [RS crates/sovra-runtime/src/code/slash.rs:1](../crates/sovra-runtime/src/code/slash.rs#L1); `UP packages/core/src/config/plugin/command.ts:53`.

### P01 Glob and grep deny rules do not govern their corresponding tools

**Incorrect · P1.** Config maps `glob` and `grep` rules to `RuleTarget::Tool`, but `CodeToolRequest::action` maps both searches to `ToolAction::Read`. Their action-specific deny/ask rules never match. Actual-library probes returned `Allow` for both with an explicit deny rule. Upstream checks the search action and pattern separately from file-access permissions.

**Correction and acceptance:** Authorize both the search operation and its underlying file access. Regression: deny/ask/allow each action and assert tool invocation, approval behavior and filtered content.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:258](../crates/sovra-core/src/code/config.rs#L258); [RS crates/sovra-core/src/code/tools.rs:102](../crates/sovra-core/src/code/tools.rs#L102); `UP packages/core/src/tool/plugin/glob.ts:68`; `UP packages/core/src/tool/plugin/grep.ts:86`.

### P02 Additional web tools bypass Code permissions

**Incorrect · P1.** `CodeHelper::runner` registers `web_search::agent_tools` directly when the app-wide search setting is on. Those tools call their own client instead of `ProjectAccess::call`, so Code rules for `websearch`/`webfetch` and the Code approval/call transcript do not govern them. A denied `webfetch` can coexist with an ungated `read_web_page`. The separate Code `webfetch` transport is constructed even when the app-wide search setting is off; the intended distinction needs to be explicit.

**Correction and acceptance:** Wrap every network tool in the same Code authorization and event boundary. Test deny and ask policies against all aliases and verify whether the application network switch is intended to disable search only or all page retrieval.

**Evidence:** [RS crates/sovra-adk/src/code_session.rs:426](../crates/sovra-adk/src/code_session.rs#L426); [RS crates/sovra-adk/src/web_search.rs:252](../crates/sovra-adk/src/web_search.rs#L252); [RS crates/sovra-runtime/src/code.rs:973](../crates/sovra-runtime/src/code.rs#L973); `UP packages/core/src/tool/plugin/websearch.ts:1`; `UP packages/core/src/tool/plugin/webfetch.ts:150`.

### P03 Filename recovery does not authorize the file it actually reads

**Incorrect · P1.** Permission is checked for the requested path. If that path is missing, `read_missing` finds a look-alike sibling and calls `files.read_text` directly, with no rules/context parameter or second permission check. A rule protecting the actual filename can be skipped by requesting a look-alike missing name. Upstream explicitly calls `authorizeRead` on the alternate target. Directory listings and suggestions also need a documented policy for exposing protected names.

**Correction and acceptance:** Re-enter authorization for the resolved alternate target before reading any bytes; filter suggestions consistently. Test a synthetic denied file whose name differs from the request by one supported look-alike character.

**Evidence:** [RS crates/sovra-runtime/src/code/turn.rs:483](../crates/sovra-runtime/src/code/turn.rs#L483); `UP packages/core/src/tool/plugin/read.ts:142`.

### P04 Edit mismatch errors can reveal a read-protected file before approval

**Incorrect · P1.** `prepare` reads the file and calls `apply_edit` before waiting for edit approval. A missing match produces `EditError::NotFound` containing closest source lines, returned to the model as a failure. Read permissions are not checked on this hint. Upstream explicitly checks `permission.allows(read)` before constructing its mismatch hint and performs edit authorization first.

**Correction and acceptance:** Keep preview content local to the approval UI and gate any model-visible source hint on read authorization. Test denied/ask reads combined with allowed/ask edits and an intentionally missing old string; the model must receive no protected source.

**Evidence:** [RS crates/sovra-runtime/src/code/turn.rs:642](../crates/sovra-runtime/src/code/turn.rs#L642); [RS crates/sovra-runtime/src/code/turn.rs:1259](../crates/sovra-runtime/src/code/turn.rs#L1259); [RS crates/sovra-core/src/code/tools.rs:457](../crates/sovra-core/src/code/tools.rs#L457); `UP packages/core/src/tool/plugin/edit.ts:335`.

### P05 An outside-directory approval can short-circuit a command deny

**Incorrect · P1.** `decide` evaluates a command’s outside directories first. If any directory needs approval it immediately returns `Ask(OutsideProject)`, before evaluating configured command deny rules. After approval, `Access::call` executes without a second command-policy decision. Thus a command that should be denied can be represented as a directory approval instead. This is a source-confirmed control-flow defect; no destructive command was executed to test it.

**Correction and acceptance:** Compose all required decisions so a deny always defeats an unrelated ask, and revalidate the complete action at execution. Test an outside workdir plus an explicitly denied harmless fixture command.

**Evidence:** [RS crates/sovra-core/src/code/permissions.rs:163](../crates/sovra-core/src/code/permissions.rs#L163); [RS crates/sovra-runtime/src/code/turn.rs:1297](../crates/sovra-runtime/src/code/turn.rs#L1297); `UP packages/core/src/tool/plugin/shell.ts:1`; `UP packages/core/src/file-access.ts:37`.

### P06 Imported file permission wildcards have different semantics

**Incorrect · P1.** Upstream permission wildcards allow `*` across separators. Rust converts a bare pattern to `**/pattern`, but patterns containing a slash retain segment-local `*`. An upstream deny on `secrets/*` does not deny `secrets/nested/key` in Rust; an actual-library probe returned `Allow`. File-search glob semantics and policy wildcard semantics should not share this incompatible translation.

**Correction and acceptance:** Use a dedicated upstream-compatible permission matcher. Test nested paths, question marks, literal separators and precedence independently from file discovery globs.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:231](../crates/sovra-core/src/code/config.rs#L231); [RS crates/sovra-core/src/code/glob.rs:29](../crates/sovra-core/src/code/glob.rs#L29); `UP packages/core/src/util/wildcard.ts:1`.

### P07 Todo policy is neither imported nor enforced

**Incorrect · P2.** `todowrite` is absent from recognized permission actions. Todo requests return early from `Access::call`, before all authorization, and `action` returns `None`. A compiled probe confirms a deny is stored as unsupported rather than an effective rule. The general/explore presets can therefore still mutate the shared todo list through the registered tool. The Rust todo state also lacks upstream’s `cancelled` status.

**Correction and acceptance:** Give todos an explicit permission action, apply policy before emitting updates, and support or explicitly translate cancelled tasks. Test a blanket deny and a targeted todowrite deny.

**Evidence:** [RS crates/sovra-core/src/code/config.rs:219](../crates/sovra-core/src/code/config.rs#L219); [RS crates/sovra-runtime/src/code/turn.rs:1234](../crates/sovra-runtime/src/code/turn.rs#L1234); [RS crates/sovra-core/src/code/tools.rs:636](../crates/sovra-core/src/code/tools.rs#L636); `UP packages/core/src/tool/plugin/todo.ts:9`.

### P08 Outside-file approval cannot grant the requested file operation

**Partial · P2.** The domain can ask about an outside path and save an approval, but `LocalProjectFiles` always rejects paths escaping its capability root. Accepting the card cannot make an outside read/edit succeed. This also affects global skill resource paths and retained tool-output files. Upstream resolves and authorizes external directory access separately from the requested read/edit.

**Correction and acceptance:** Either make the restriction explicit before offering approval or implement a narrowly scoped approved external capability. Do not weaken the existing capability boundary. Test approved and denied external files and sibling resources of a global skill.

**Evidence:** [RS crates/sovra-core/src/code/permissions.rs:171](../crates/sovra-core/src/code/permissions.rs#L171); [RS crates/sovra-files/src/project.rs:257](../crates/sovra-files/src/project.rs#L257); `UP packages/core/src/file-access.ts:101`.

### T01 Agent edits can overwrite changes made while approval is pending

**Incorrect · P1.** The agent computes replacement content before asking. After approval it snapshots the current file but writes the old prepared content without comparing current bytes to the prepared source. The file adapter serializes only the final write, not the whole read/prepare/write transaction. Two Sovra sessions or a human edit can therefore lose an intervening change. The editor’s `save_text` already has an expected-content check; the agent path does not. Upstream edit uses a shared mutation transaction lock, although external writes can still race there too.

**Correction and acceptance:** Use an expected-content compare and conflict response at commit time, plus per-file transaction ownership. Test two pending edits against the same file and an external edit during approval; neither may silently erase the other.

**Evidence:** [RS crates/sovra-runtime/src/code/turn.rs:329](../crates/sovra-runtime/src/code/turn.rs#L329); [RS crates/sovra-runtime/src/code/turn.rs:775](../crates/sovra-runtime/src/code/turn.rs#L775); [RS crates/sovra-files/src/project.rs:174](../crates/sovra-files/src/project.rs#L174); `UP packages/core/src/tool/plugin/edit.ts:365`; `UP packages/core/src/file-mutation.ts:102`.

### T02 Large searches can silently stop before searching the whole project

**Incorrect · P2.** `walk` stops at 20,000 files but returns only a vector, with no truncation flag. Grep’s later `searched == MAX_SEARCHED_FILES` check cannot detect the omitted 20,001st file because it never receives one. Glob can also report an untruncated result when fewer than 200 matches occur in that partial walk. Files beyond the walk cap are invisible without a warning.

**Correction and acceptance:** Propagate traversal truncation separately from result truncation and preferably stream traversal under a bounded budget. Test a fixture exceeding the walk limit with a match only beyond it; the result must never claim an exhaustive no-match.

**Evidence:** [RS crates/sovra-files/src/project.rs:291](../crates/sovra-files/src/project.rs#L291); [RS crates/sovra-files/src/project.rs:134](../crates/sovra-files/src/project.rs#L134); `UP packages/core/src/tool/search.ts:1`.

### T03 Search input and glob behavior cover only a subset

**Partial · P2.** Upstream grep accepts a file or directory, literal matching and case-sensitivity options. Rust accepts a directory, a regex and an include pattern; its walker rejects file paths. The custom glob matcher implements `*`, `?`, `**` and a limited brace expander, not the whole upstream ripgrep/glob contract. Both result ordering and supported pattern grammar need compatibility tests rather than assuming parity from similar output formatting.

**Correction and acceptance:** Implement file-target search and explicit literal/case controls; document or support the remaining grammar. Test character classes, nested braces, ignored files, file-only paths and deterministic truncation.

**Evidence:** [RS crates/sovra-adk/src/code_session.rs:762](../crates/sovra-adk/src/code_session.rs#L762); [RS crates/sovra-core/src/code/tools.rs:591](../crates/sovra-core/src/code/tools.rs#L591); [RS crates/sovra-files/src/project.rs:300](../crates/sovra-files/src/project.rs#L300); `UP packages/core/src/tool/plugin/grep.ts:29`; `UP packages/core/src/tool/plugin/glob.ts:1`.

### T04 Retained output is advertised as readable but is outside file-tool access

**Incorrect · P1.** Long reports are saved under the app’s Code data directory and the model is given the absolute filename. The read/search tools only have project-confined file access, with no managed-output read operation. Even approval does not overcome that confinement. Shell access might read the path after separate approval, but that does not fulfill the promised read/search workflow. Additionally, search/read tools truncate before generic retention, so the saved report cannot recover content already omitted earlier.

**Correction and acceptance:** Expose bounded managed-output references through a dedicated read/search capability, and distinguish full captures from already-truncated reports. Test a result exceeding 2,000 lines and retrieve its final lines through the advertised mechanism.

**Evidence:** [RS crates/sovra-runtime/src/code/tool_output.rs:33](../crates/sovra-runtime/src/code/tool_output.rs#L33); [RS crates/sovra-files/src/project.rs:257](../crates/sovra-files/src/project.rs#L257); [RS crates/sovra-core/src/code/output.rs:1](../crates/sovra-core/src/code/output.rs#L1); `UP packages/core/src/tool-output.ts:1`.

### T05 Patch operations and persistent working-directory changes are absent

**Missing · P2.** The fixed Rust tool registry has no upstream patch tool or `cd` tool. Whole-file write and string replacement cannot express the same structured multi-file add/delete/move patch contract. A command’s `workdir` affects that command only; it does not maintain the upstream session working-directory state and its instruction context.

**Correction and acceptance:** Add typed patch and working-directory operations behind the same permission and checkpoint boundaries. Test multi-file failure/rollback, rename/delete, path confinement and subsequent relative tools after changing directory.

**Evidence:** [RS crates/sovra-adk/src/code_session.rs:663](../crates/sovra-adk/src/code_session.rs#L663); [RS crates/sovra-core/src/code/tools.rs:31](../crates/sovra-core/src/code/tools.rs#L31); `UP packages/core/src/tool/plugin/patch.ts:1`; `UP packages/core/src/tool/plugin/cd.ts:1`; `UP packages/core/src/session/cwd-store.ts:1`.

### T06 Explicit line-ending changes and BOM preservation differ

**Incorrect · P2.** Rust normalizes old/new edit strings to the file’s existing newline style before replacement. An explicit CRLF-to-LF edit consequently returns unchanged CRLF text; reproduced in the compiled library. Whole-file writes do not preserve an existing UTF-8 BOM. Upstream special-cases edits whose sole change is carriage returns and its shared write layer preserves BOM state.

**Correction and acceptance:** Preserve ordinary edits’ newline style while recognizing explicit conversion requests, and carry BOM state across whole-file writes and formatting. Test LF, CRLF, mixed endings and BOM-prefixed files byte-for-byte.

**Evidence:** [RS crates/sovra-core/src/code/tools.rs:432](../crates/sovra-core/src/code/tools.rs#L432); [RS crates/sovra-files/src/project.rs:383](../crates/sovra-files/src/project.rs#L383); `UP packages/core/src/tool/plugin/edit.ts:317`; `UP packages/core/src/file-write.ts:83`.

### T07 Webfetch timeout and challenge handling differ

**Partial · P2.** Rust applies the full timeout separately to each redirect GET. Upstream wraps the whole redirect/body sequence in one deadline, so a Rust request can substantially exceed the requested duration. Upstream also retries a detected Cloudflare challenge with a different user agent; the Rust implementation immediately returns the HTTP error. Both current implementations reject non-SVG fetched images, so image fetching is not counted as a Rust-only gap.

**Correction and acceptance:** Apply an overall deadline across redirects and body collection, and implement or document the challenge fallback. Test a delayed redirect chain, timeout during body streaming, and a synthetic challenge response.

**Evidence:** [RS crates/sovra-adk/src/web_search/fetch.rs:62](../crates/sovra-adk/src/web_search/fetch.rs#L62); `UP packages/core/src/tool/plugin/webfetch.ts:60`; `UP packages/core/src/tool/plugin/webfetch.ts:177`.

### T08 Private-address rejection occurs after sending the HTTP request

**Incorrect · P1.** This is a Sovra safety-contract defect, not a claim that upstream has stronger SSRF protection. `HttpWebFetch::get` checks the URL spelling before sending, but checks the connected IP only after `.send().await`. A public hostname resolving to a private IP can receive the GET before the client refuses to read its response. The comment promises local/private addresses are refused on every hop. No network exploit was attempted.

**Correction and acceptance:** Validate and pin DNS results before connecting, account for proxies and redirects, and verify the actual connection remains within the approved set. Use a controlled local test server and resolver to assert zero requests reach denied addresses.

**Evidence:** [RS crates/sovra-adk/src/web_search/fetch.rs:52](../crates/sovra-adk/src/web_search/fetch.rs#L52); [RS crates/sovra-adk/src/web_search/fetch.rs:159](../crates/sovra-adk/src/web_search/fetch.rs#L159); [RS crates/sovra-adk/src/web_search/page.rs:1](../crates/sovra-adk/src/web_search/page.rs#L1); `UP packages/core/src/tool/plugin/webfetch.ts:69`.

### M01 Compaction is a simplified end-of-turn summary rather than the upstream context lifecycle

**Partial · P1.** Rust checks usage after an entire successful turn, or retries once after a recognized overflow. It uses a fixed reserve, clips each tool result to 2,000 characters for summarization, drops old transcript text at a character limit and starts a fresh conversation from the summary. It has no imported compaction settings, recent-message retention model or upstream model/input-limit selection. Nested instruction paths remain marked “shown” across compaction even though their original messages may be gone. Failure can therefore lose essential context or wait until the provider rejects a mid-turn request.

**Correction and acceptance:** Budget before model steps, retain explicit recent context and durable summaries, honor compaction settings, and invalidate/reinject scoped instructions as needed. Test small windows, large tool output, repeated compactions and summary failure without history loss.

**Evidence:** [RS crates/sovra-adk/src/code_session.rs:221](../crates/sovra-adk/src/code_session.rs#L221); [RS crates/sovra-runtime/src/code.rs:1179](../crates/sovra-runtime/src/code.rs#L1179); [RS crates/sovra-core/src/code/compaction.rs:1](../crates/sovra-core/src/code/compaction.rs#L1); [RS crates/sovra-runtime/src/code/turn.rs:79](../crates/sovra-runtime/src/code/turn.rs#L79); `UP packages/core/src/session/compaction.ts:1`.

### M02 Provider reachability is broader than native provider compatibility

**Partial · P2.** Sovra’s four provider kinds are OpenRouter, Ollama, OpenAI-compatible and Anthropic. An OpenAI-compatible endpoint or OpenRouter can reach many model families, but this does not implement upstream provider-specific authentication and request behavior: ChatGPT/Copilot subscriptions, Bedrock, Vertex, Azure, enterprise gateways and dynamic provider packages. GitHub account OAuth elsewhere in Sovra is not Copilot model authentication. Imported provider definitions are not applied.

**Correction and acceptance:** Publish a provider compatibility matrix and implement native adapters only where needed; do not mark a provider unsupported merely because it is reachable through a compatible gateway. Test auth refresh, model resolution, streaming/tool calls and provider-specific errors per supported adapter.

**Evidence:** [RS crates/sovra-core/src/models.rs:16](../crates/sovra-core/src/models.rs#L16); [RS crates/sovra-adk/src/lib.rs:379](../crates/sovra-adk/src/lib.rs#L379); `UP packages/core/src/plugin/provider.ts:1`; `UP packages/core/src/config/plugin/provider.ts:1`.

### M03 Model variants, session usage and cost reporting are not connected

**Missing · P2.** `ModelKey` identifies only a connection and model. Although agent-file parsing understands `#variant`, the Code runtime does not use it. Usage metadata is reduced to one total-token value used internally for compaction; Code events provide no cumulative input/output/cache/cost or remaining-context UI. Upstream has model variants, session statistics and usage APIs.

**Correction and acceptance:** Carry variant and provider options through resolved model configuration, and emit/persist typed usage without mixing context size and billed usage. Test model switches, cached tokens, retries and compaction accounting.

**Evidence:** [RS crates/sovra-core/src/models.rs:172](../crates/sovra-core/src/models.rs#L172); [RS crates/sovra-adk/src/code_session.rs:389](../crates/sovra-adk/src/code_session.rs#L389); [RS crates/sovra-core/src/code/mod.rs:288](../crates/sovra-core/src/code/mod.rs#L288); `UP packages/core/src/variant.ts:1`; `UP packages/core/src/session/stats.ts:1`; `UP packages/protocol/src/groups/usage.ts:1`.

### M04 Retry schedule exists but stream recovery and auxiliary calls differ

**Partial · P2.** The Rust retry adapter handles request failure or an error in the first stream item; once any item is emitted it passes the remainder through without recovery. Child helpers are created without retry hooks, and naming uses the raw model. Upstream has richer runner/model transport and retry handling. Retrying after output is not automatically safe, so this is a recovery gap rather than a recommendation to blindly replay tools.

**Correction and acceptance:** Define safe retry boundaries for main, child, summary and naming calls; preserve emitted text/tool identity on recovery. Test disconnect after partial text and after a tool call, asserting no duplicated side effects.

**Evidence:** [RS crates/sovra-adk/src/code_retry.rs:63](../crates/sovra-adk/src/code_retry.rs#L63); [RS crates/sovra-runtime/src/code/turn.rs:578](../crates/sovra-runtime/src/code/turn.rs#L578); [RS crates/sovra-adk/src/code_session.rs:293](../crates/sovra-adk/src/code_session.rs#L293); `UP packages/core/src/session/runner/retry.ts:1`; `UP packages/core/src/session/model-transport.ts:1`.

### U01 The terminal panel is output history rather than an interactive terminal

**Partial · P2.** The Code OUTPUT panel renders command rows. The process adapter closes stdin and uses a Unix PTY only to improve output buffering; it is not a controlling terminal. There are no Code operations for terminal input, resize, attachment or reconnection. Upstream exposes PTY and persistent-PTY services and client controls. Calling the panel “Terminal and output” must not imply an interactive shell.

**Correction and acceptance:** Implement an owned PTY session with bounded input/output, resize and cancellation, or label the surface as output-only. Test interactive input, resize, disconnect and Windows behavior separately.

**Evidence:** `RS crates/sovra-ui/src/code_view/workspace.rs:302` (in the audited tree; replaced on `main` by the simpler Code page); [RS crates/sovra-runtime/src/terminal/process.rs:8](../crates/sovra-runtime/src/terminal/process.rs#L8); `UP packages/core/src/persistent-pty.ts:1`; `UP packages/protocol/src/groups/pty.ts:1`.

### U02 Headless mode cannot select the full upstream run configuration

**Partial · P2.** The Rust CLI accepts folder, prompt, mode, auto, continue and text files. It lacks explicit model/agent/variant/session selection and upstream client/server attachment behavior. More concretely, the driver only sends `SetMode` when the requested mode is not Manual. Continuing a session saved in AcceptEdits with `--mode manual` leaves the old mode in place.

**Correction and acceptance:** Always apply the requested mode and add explicit selection arguments for supported runtime capabilities. Test continue from every persisted mode into Manual, missing model and a nondefault agent; document intentional CLI syntax differences.

**Evidence:** [RS crates/sovra-core/src/code/headless.rs:34](../crates/sovra-core/src/code/headless.rs#L34); [RS crates/sovra-runtime/src/code/headless.rs:127](../crates/sovra-runtime/src/code/headless.rs#L127); `UP packages/cli/src/`.

### U03 Headless success can precede background work completion

**Incorrect · P1.** The headless driver exits on `TurnEnded` and decides success solely from its error field. A parent can finish after launching a background build, so the process can report success before the build result is known and shutdown can cancel it. The event stream does not provide a durable outstanding-job completion contract. This compounds S03 and makes the headless path unreliable for tasks whose result depends on background commands.

**Correction and acceptance:** Define completion as the requested work plus required owned jobs settling, or explicitly report detached jobs and their lifecycle. Test a background command that fails after the parent’s reply; CI must not receive an unconditional success.

**Evidence:** [RS crates/sovra-core/src/code/headless.rs:195](../crates/sovra-core/src/code/headless.rs#L195); [RS crates/sovra-runtime/src/code/headless.rs:191](../crates/sovra-runtime/src/code/headless.rs#L191); [RS crates/sovra-runtime/src/code.rs:1285](../crates/sovra-runtime/src/code.rs#L1285); `UP packages/core/src/session/background.ts:35`.

### U04 Review and workspace controls are a smaller product surface

**Partial · P2.** Rust has an editor, file search, per-call change previews, aggregate change counts, Git status and worktrees. It does not expose the upstream review workflow’s comment-to-prompt machinery, persistent session navigation/history, media attachments or interactive terminal services. There is also no per-file accept/reject review command or split of multiple active session conversations in `CodeCommand`; these are Sovra roadmap gaps, not independently verified requirements of every upstream client. These are missing workflows, not an argument to copy web layouts into GPUI.

**Correction and acceptance:** Prioritize native equivalents for review comments, selected changes, attachments and multi-session navigation. Test minimum/wide/200% layouts and keyboard accessibility for each added workflow.

**Evidence:** [RS crates/sovra-core/src/code/mod.rs:136](../crates/sovra-core/src/code/mod.rs#L136); [RS crates/sovra-ui/src/code_view/transcript.rs:1](../crates/sovra-ui/src/code_view/transcript.rs#L1); [RS crates/sovra-ui/src/code_view/files.rs:1](../crates/sovra-ui/src/code_view/files.rs#L1); `UP packages/app/src/composer/editor/quote-comment.tsx:1`; `UP packages/app/src/composer/attachments/attachments.ts:1`; `UP packages/app/src/session/timeline/turn-diffs.ts:1`.

### U05 LSP is absent in Rust but current upstream support needs separate qualification

**Unverified · P3.** No Rust LSP client, Code diagnostics/completion protocol or LSP dependency was found. The upstream checkout contains an LSP configuration schema, but this review did not establish a corresponding active v2 runtime service. The archived nested Go project does contain LSP code. Therefore “Rust lacks LSP” is supported, while “active upstream v2 already implements all LSP features” is not established by this audit.

**Correction and acceptance:** Trace active upstream registration before treating LSP as a current parity requirement. If implementing the Sovra roadmap independently, specify diagnostics/completion/hover/definition and test real protocol fixtures.

**Evidence:** [RS crates/sovra-core/src/code/mod.rs:136](../crates/sovra-core/src/code/mod.rs#L136); `UP packages/schema/src/config/lsp.ts:1`; `UP packages/core/src/plugin/internal.ts:1`; `UP opencode/README.md:1`.

### E01 OpenCode server APIs and client interoperability are absent

**Missing · P2.** Sovra’s internal Command/Event channel and development MCP bridge do not implement OpenCode’s HTTP API, event feed, authentication, pairing or location protocol. Upstream SDKs, browser clients and the native Rust CLI cannot simply connect to Sovra as an OpenCode server. No compatibility endpoint was found in the Code runtime or composition root.

**Correction and acceptance:** If interoperability is required, add an explicit adapter and contract suite for the selected upstream protocol version. Keep development-only controls separate. Test session creation, streaming, tools, permissions, reconnect and authentication.

**Evidence:** [RS crates/sovra-core/src/protocol.rs:1](../crates/sovra-core/src/protocol.rs#L1); [RS crates/sovra-runtime/src/code.rs:1](../crates/sovra-runtime/src/code.rs#L1); `UP packages/protocol/src/api.ts:1`; `UP packages/server/src/routes.ts:1`; `UP packages/server/src/event-feed.ts:1`; `UP packages/sdk/README.md:1`.

### E02 OpenCode plugins cannot run as Sovra plugins

**Intentional divergence · P2.** Sovra has its own plugin catalogue, skills and bounded WebAssembly tool ABI. Upstream uses its TypeScript/Effect plugin host and extension contracts for agents, providers, tools, sessions and GUI, with additional native-CLI plugin support. The package formats, lifecycle, hooks and UI APIs are not compatible. Existing Sovra plugin support must not be counted as OpenCode plugin parity.

**Correction and acceptance:** Document the boundary and provide a feature-by-feature migration guide, or build a deliberate compatibility adapter for a supported subset. Test package rejection clearly rather than accepting upstream files and dropping their hooks.

**Evidence:** [RS crates/sovra-core/src/plugins/code.rs:1](../crates/sovra-core/src/plugins/code.rs#L1); [RS crates/sovra-runtime/src/plugins/code.rs:1](../crates/sovra-runtime/src/plugins/code.rs#L1); `UP packages/core/src/plugin/host.ts:1`; `UP packages/core/src/plugin/hooks.ts:1`; `UP packages/cli-rs/README.md:1`.

### E03 MCP tool calling exists but the full OpenCode MCP surface does not

**Partial · P2.** The Code helper receives connected service tools through `RemoteTools`, wraps calls in Code approvals and consumes text output. This is real integration, not a missing MCP client. However imported OpenCode MCP config is ignored, child agents receive no remote tools, and the fixed registry has no upstream MCP resource/event tools or Code Mode integration. Rich resource/media/event behavior is not demonstrated by text-only call bridging.

**Correction and acceptance:** Map supported transports/auth separately from Code-session capabilities. Add configuration translation and resource/event interfaces only with bounded validation. Test tool discovery changes, revocation, child access and structured/non-text results.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:1107](../crates/sovra-runtime/src/code.rs#L1107); [RS crates/sovra-runtime/src/code/turn.rs:885](../crates/sovra-runtime/src/code/turn.rs#L885); [RS crates/sovra-runtime/src/code/turn.rs:570](../crates/sovra-runtime/src/code/turn.rs#L570); `UP packages/core/src/config/plugin/mcp.ts:1`; `UP packages/core/src/tool/plugin/mcp-resource.ts:1`; `UP packages/core/src/tool/plugin/mcp-events.ts:1`.

### E04 Several upstream built-in tool families have no Code-session equivalent

**Missing · P2.** Beyond patch and cd, the Rust fixed tool registry has no equivalents for upstream session search/interruption, artifact management, automation management, machine management, image/video generation, browser automation or Code Mode agent orchestration. Sovra has separate saved-work, scheduling, device and chat capabilities; those do not automatically become tools in `CodeHelper::runner`. Saving a Code reply is implemented in the UI, so this is specifically a tool/workflow integration gap.

**Correction and acceptance:** Choose which existing Sovra services to expose through typed Code operations and register new capabilities on Skills. Validate the complete tool catalogue and one safe fixture operation per supported family.

**Evidence:** [RS crates/sovra-adk/src/code_session.rs:663](../crates/sovra-adk/src/code_session.rs#L663); [RS crates/sovra-ui/src/code_view/transcript.rs:145](../crates/sovra-ui/src/code_view/transcript.rs#L145); `UP packages/core/src/plugin/internal.ts:1`; `UP packages/core/src/tool/plugin/artifact.ts:1`; `UP packages/core/src/tool/plugin/automation.ts:1`; `UP packages/core/src/tool/plugin/machine.ts:1`.

### E05 Remote environments and VCS support are narrower

**Partial · P2.** Code sessions use a local `LocalProjectFiles` root and local command host. Device context can instruct the model to run SSH commands, but it is not an upstream environment/machine abstraction spanning file IO, tools, terminals and session working directories. Git status/commit/switch/worktree operations exist, but upstream’s VCS interface and Mercurial provider have no corresponding Code abstraction. A generic shell command can perform some operations without providing integrated parity.

**Correction and acceptance:** Introduce remote/VCS capabilities only at real adapter boundaries. Test local and remote path identity, trust prompts, reconnect, cancellation and file operations; separately document supported Git workflows.

**Evidence:** [RS crates/sovra-app/src/main.rs:174](../crates/sovra-app/src/main.rs#L174); [RS crates/sovra-runtime/src/code/git.rs:1](../crates/sovra-runtime/src/code/git.rs#L1); [RS crates/sovra-adk/src/code_session.rs:77](../crates/sovra-adk/src/code_session.rs#L77); `UP packages/core/src/environment/index.ts:1`; `UP packages/core/src/machine/machines.ts:1`; `UP packages/core/src/plugin/vcs/hg.ts:1`.

### E06 Standalone clients, ACP and editor integration are absent

**Missing · P3.** Sovra supplies its native GPUI app and a limited headless runner. It has no OpenCode-compatible terminal UI, web/desktop client pair, ACP server/client integration or VS Code SDK extension. Upstream’s Rust CLI is itself an unshipped HTTP client of the TypeScript server, not an independent Rust implementation of that server. Porting that client alone would not fill the engine gaps above.

**Correction and acceptance:** Keep native UI substitution explicit; treat ACP or third-party-client support as separate integrations with protocol tests. Do not copy an unshipped CLI’s omissions into the primary behavioral baseline.

**Evidence:** [RS crates/sovra-app/src/main.rs:1](../crates/sovra-app/src/main.rs#L1); [RS crates/sovra-core/src/code/headless.rs:1](../crates/sovra-core/src/code/headless.rs#L1); `UP packages/cli-rs/README.md:1`; `UP packages/cli/src/acp/service.ts:1`; `UP sdks/vscode/README.md:1`.

### E07 Hosted services and OpenCode release infrastructure are separate missing product surfaces

**Intentional divergence · P3.** The sibling repository includes the site/docs application, public-file distribution, release-selection service, data/statistics site and legacy services. Sovra uses GitHub releases and Velopack, with in-app updates read from that feed ([Notifications and updates](notifications.md)), and does not reproduce those hosted deployments. Enterprise/sharing/account behavior and the data service need product decisions; their absence is not automatically a native coding-engine bug.

**Correction and acceptance:** Keep these surfaces in the whole-product inventory, but implement only explicitly selected product requirements. Verify Sovra packaging independently; do not replace its approved release/version/security rules merely to imitate upstream infrastructure.

**Evidence:** [RS crates/sovra-app/src/main.rs:1](../crates/sovra-app/src/main.rs#L1); [RS docs/releasing.md:1](releasing.md); `UP services/README.md:1`; `UP services/update/src/index.ts:1`; `UP services/data/README.md:1`; `UP services/files/README.md:1`.

### E08 No shared upstream-to-Rust behavioral conformance suite exists

**Missing · P1.** Rust has meaningful unit/runtime tests, but many assert the port’s own simplified contracts. Upstream contains extensive tests and a native-CLI parity suite; neither is a Sovra differential test suite. Passing 183 Code-domain tests did not detect the reproduced policy and configuration failures. Without shared fixtures, comments such as “as OpenCode” can remain true only for selected details while behavior drifts.

**Correction and acceptance:** Build fixture-driven conformance suites by subsystem, with explicit intentional deviations and pinned upstream provenance. Start with permissions/config, durable sessions, process lifecycle and file mutation; track unsupported scenarios rather than treating them as passing.

**Evidence:** [RS crates/sovra-core/src/code/tests.rs:1](../crates/sovra-core/src/code/tests.rs#L1); [RS crates/sovra-runtime/src/code/turn_tests.rs:1](../crates/sovra-runtime/src/code/turn_tests.rs#L1); `UP packages/core/test/`; `UP packages/cli-rs/docs/testing.md:1`.

### M05 Manual compaction runs outside session task ownership

**Incorrect · P1.** The Compact command checks that no turn is running, then spawns a task without retaining its handle or marking the session busy. A second Compact or a new Send can start while the summary request is in flight. The summary can be based on an earlier event list and then switch the helper generation after newer messages arrive. Stop/archive/shutdown do not own this detached task through Live.run. Automatic end-of-turn compaction has different ownership.

**Correction and acceptance:** Serialize manual compaction with turn admission and retain a cancellable task handle. Test Compact followed immediately by Send, duplicate Compact, Stop and archive; no accepted message may disappear from the next model context.

**Evidence:** [RS crates/sovra-runtime/src/code.rs:577](../crates/sovra-runtime/src/code.rs#L577); [RS crates/sovra-adk/src/code_session.rs:221](../crates/sovra-adk/src/code_session.rs#L221); `UP packages/core/src/session/execution.ts:1`; `UP packages/core/src/session/inbox.ts:1`.

## Intentional differences and applicability

- GPUI, tokio, core reducers and ADK are valid architectural choices; React/Effect/Bun source structure is not a parity requirement.
- Sovra’s Manual/Accept edits/Plan/Auto/Bypass modes deliberately constrain upstream-style blanket allows. Keep this distinction documented; do not weaken permissions to obtain superficial equivalence.
- `sandboxed: false` is hard-coded in Code access and no OS sandbox is wired. This is a known Sovra roadmap gap, not evidence that upstream universally provides the same proposed sandbox. Auto/Bypass behavior must continue to reflect actual sandbox availability.
- File capability confinement, bounded reads and public-web restrictions can be intentional stronger limits. The defect is offering an approval or recovery path that cannot fulfill its promise, or claiming a restriction that is not actually enforced.
- `.sovra` worktree naming, a Sovra-specific session environment variable, native saved-work storage and Velopack packaging are reasonable defaults. Imported explicit settings still need to be honored or rejected visibly.
- Reply **Save** exists in the Code transcript. Do not file a blanket “Code replies cannot be saved” defect. Agent-driven artifact management is the separate E04 gap.
- Both current webfetch implementations reject fetched raster images; it would be incorrect to report that as a Rust-only omission.
- OpenCode LSP schema presence alone is insufficient to claim active v2 LSP runtime parity; see U05. Similarly, archived Go behavior and unshipped native-client behavior must remain separate baselines.

## Verification record

### Executed checks

| Check | Result | What it establishes |
| --- | --- | --- |
| `cargo test -p sovra-core code:: --lib` | **183 passed** | Existing Code domain tests pass; they do not establish upstream equivalence |
| `cargo test -p sovra-runtime --lib code::` | **76 passed** | Existing runtime Code tests pass, including metadata persistence and queued background notices |
| `cargo test -p sovra-adk --lib code_` | **24 passed** | Existing helper/retry tests pass |
| `cargo test -p sovra-files --lib project::` | **Not run to completion**: cancelled while waiting for the shared build-directory lock | No new project-IO test result is claimed |
| Compiled-library compatibility probes | **Eight observations reproduced** | Direct calls into the built `sovra_core` library, with synthetic values and no network/filesystem mutations |
| `cargo xtask ci` | **Failed at `deny`** | fmt, clippy, dependency layering, styles and docs completed before advisory failure; later CI gates were not reached |
| Post-write documentation validation | **Passed** via `target/debug/xtask check-docs` (62 Markdown files); Cargo wrapper cancelled while waiting for the shared build lock | Same xtask documentation checker, invoked from this workspace |
| `git diff --check` | **Passed** | Tracked working-tree whitespace check; new report whitespace checked separately |

The probe executable was built outside the checkout using `rustc --edition=2024`, the built `libsovra_core` rlib and `target/debug/deps` as its dependency search path. It called the actual public `parse_config`, `decide`, `CodeToolRequest::action`, `placeholders`, `fill` and `apply_edit` functions. It did not reimplement them. Exact observations:

```text
deny glob: Allow
deny grep: Allow
denied command with outside workdir: Ask(OutsideProject)
mixed placeholders: [Env("NAME")]
quoted substitution valid JSON: false
todowrite rules=0 unsupported=["deny todowrite *"]
deny secrets/* read secrets/nested/key: Allow
explicit CRLF to LF edit: Ok("a\r\nb\r\n")
```

Minimal probe inputs and expected conformance assertions:

1. `permissions: [{action: "glob", effect: "deny"}]` plus a `Glob` request, and the corresponding `grep` case: expect Deny, observed Allow.
2. A shell deny on `echo blocked` combined with an outside workdir: expect Deny, observed an outside-project Ask.
3. `{"instructions":["{file:note.txt}","{env:NAME}"]}`: expect both placeholders, observed only the environment token.
4. Substitute `a"b` into a quoted file placeholder: expect valid escaped JSON, observed parse failure.
5. `permissions: [{action: "todowrite", effect: "deny"}]`: expect an effective rule, observed zero effective rules and an unsupported entry.
6. Deny read `secrets/*`, then read `secrets/nested/key`: expect upstream cross-separator matching, observed Allow.
7. Replace explicit `a\r\nb` with `a\nb` in a CRLF file: expect the requested line-ending change, observed unchanged CRLF output.

The first numbered case contains two observations, giving eight in total. The 183 core, 76 runtime and 24 ADK tests total **283 passing focused tests**. These probes are diagnostic reproductions, not committed regression tests; each finding specifies the test to add with its eventual fix.

### CI failure output

The workspace already had these dependency versions; the documentation change does not change dependencies. Relevant output from the required CI invocation:

```text
==> fmt
==> clippy
    Finished `dev` profile [unoptimized + debuginfo]
==> check-deps
check-deps: 17 crates respect the layering rules
==> check-styles
==> check-docs
check-docs: required architecture diagrams present; ... resolving relative links ...
==> deny
error[vulnerability]: Scalar Multiplication Arithmetic Bug in AVX-512 Backend
    curve25519-dalek 4.1.3
    ID: RUSTSEC-2026-0620
error[vulnerability]: Scalar Multiplication Arithmetic Bug in AVX-512 Backend
    curve25519-dalek 5.0.0
    ID: RUSTSEC-2026-0620
advisories FAILED, bans ok, licenses ok, sources ok
xtask: `deny` failed ... exited with exit status: 1
```

This records the local check output; it does not claim exploitability on the current machine or every release target. No dependency versions, advisory policy or lint rules were changed. The complete CI log was retained locally during the audit, not committed with machine-specific paths.

### Verification limits

- No live model/provider calls, production account operations, network exploits or destructive command reproductions were performed. Provider compatibility and some lifecycle findings are source-confirmed, not live-provider reproductions.
- No Development-mode GUI test was performed. The audited tool catalogue already included `sovra_inspect`, `sovra_click` and `sovra_screenshot` (`crates/sovra-runtime/src/development/server.rs`); this audit did not call them. This documentation-only change did not launch or take over another running GUI. Native interactions, approval rendering, interactive layout and screen results remain unverified by MCP in this audit.
- Windows/Linux execution, platform sandboxing, hosted deployments, ACP clients, browser sessions and upstream TypeScript tests were not run. Existing Rust tests are not substitutes for those checks.
- Detailed review followed feature registration and execution paths, plus selected tests. Supporting renderers, every third-party provider adapter, every hosted-service handler, archived Go internals and all upstream tests were inventoried rather than individually audited.
- No fixes are included. “Source-confirmed” means the cited path supports the behavior; it does not mean all triggering scenarios have been exercised on a live app.

## Recommended correction order

1. **Repair authorization first:** P01–P07 and T08, then make unsupported policy/configuration visible (C05). Add real tool-invocation regressions, not only parser tests.
2. **Protect work and honor explicit controls:** T01, C01–C04, C06, S01–S02 and S06. Establish durable session state before extending resume/fork/search.
3. **Unify execution ownership:** S03–S05, S07 and U03. Use one session inbox/job lifecycle for foreground tools, background completion, subagents and headless completion.
4. **Finish imported behavior:** C07–C10, P08, T02–T07, M01–M04 and U02. Use upstream fixtures with explicit native deviations.
5. **Choose product expansions:** U01/U04/U05 and E01–E07. Decide separately whether OpenCode client/plugin/ACP compatibility and hosted services are desired; a native coding workspace need not recreate all infrastructure.
6. **Maintain conformance evidence:** E08 should begin alongside step 1. Pin the upstream baseline, store accepted deviations, and require new source evidence when an upstream upgrade changes behavior.

## Rust source inventory and audit stability

The inventory below identifies the port’s Rust source/test surface for follow-up work. It includes the older `/coding` workflow, Code domain/runtime/UI files and the skill/file adapters. Shared provider, plugin, MCP, process and application boundaries are additionally cited above. Listing a file records coverage of the implementation surface; the evidence references identify the paths actually supporting individual findings.

| Source | Lines | Kind |
| --- | --- | --- |
| [crates/sovra-adk/src/code_activity.rs](../crates/sovra-adk/src/code_activity.rs) | 302 | Implementation (may include inline tests) |
| [crates/sovra-adk/src/code_retry.rs](../crates/sovra-adk/src/code_retry.rs) | 154 | Implementation (may include inline tests) |
| [crates/sovra-adk/src/code_retry_tests.rs](../crates/sovra-adk/src/code_retry_tests.rs) | 197 | Tests |
| [crates/sovra-adk/src/code_session.rs](../crates/sovra-adk/src/code_session.rs) | 1071 | Implementation (may include inline tests) |
| [crates/sovra-adk/src/code_session_tests.rs](../crates/sovra-adk/src/code_session_tests.rs) | 539 | Tests |
| [crates/sovra-adk/src/opencode.rs](../crates/sovra-adk/src/opencode.rs) | 767 | Implementation (may include inline tests) |
| [crates/sovra-app/tests/suite/code_workspace.rs](../crates/sovra-app/tests/suite/code_workspace.rs) | 263 | Tests |
| [crates/sovra-core/src/code/agent_files.rs](../crates/sovra-core/src/code/agent_files.rs) | 545 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/agent_files_tests.rs](../crates/sovra-core/src/code/agent_files_tests.rs) | 317 | Tests |
| [crates/sovra-core/src/code/agents.rs](../crates/sovra-core/src/code/agents.rs) | 435 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/checkpoints.rs](../crates/sovra-core/src/code/checkpoints.rs) | 147 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/commands.rs](../crates/sovra-core/src/code/commands.rs) | 349 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/compaction.rs](../crates/sovra-core/src/code/compaction.rs) | 258 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/config.rs](../crates/sovra-core/src/code/config.rs) | 532 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/devices.rs](../crates/sovra-core/src/code/devices.rs) | 303 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/diff.rs](../crates/sovra-core/src/code/diff.rs) | 255 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/formatter.rs](../crates/sovra-core/src/code/formatter.rs) | 469 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/git.rs](../crates/sovra-core/src/code/git.rs) | 461 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/glob.rs](../crates/sovra-core/src/code/glob.rs) | 107 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/headless.rs](../crates/sovra-core/src/code/headless.rs) | 643 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/mod.rs](../crates/sovra-core/src/code/mod.rs) | 807 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/mode.rs](../crates/sovra-core/src/code/mode.rs) | 133 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/models.rs](../crates/sovra-core/src/code/models.rs) | 134 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/output.rs](../crates/sovra-core/src/code/output.rs) | 458 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/path.rs](../crates/sovra-core/src/code/path.rs) | 135 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/permissions.rs](../crates/sovra-core/src/code/permissions.rs) | 1337 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/question.rs](../crates/sovra-core/src/code/question.rs) | 194 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/retry.rs](../crates/sovra-core/src/code/retry.rs) | 220 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/skills.rs](../crates/sovra-core/src/code/skills.rs) | 245 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/skills_tests.rs](../crates/sovra-core/src/code/skills_tests.rs) | 154 | Tests |
| [crates/sovra-core/src/code/subagent.rs](../crates/sovra-core/src/code/subagent.rs) | 134 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/tests.rs](../crates/sovra-core/src/code/tests.rs) | 474 | Tests |
| [crates/sovra-core/src/code/title.rs](../crates/sovra-core/src/code/title.rs) | 113 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/tools.rs](../crates/sovra-core/src/code/tools.rs) | 664 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/tools_tests.rs](../crates/sovra-core/src/code/tools_tests.rs) | 403 | Tests |
| [crates/sovra-core/src/code/truncate.rs](../crates/sovra-core/src/code/truncate.rs) | 208 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/turns.rs](../crates/sovra-core/src/code/turns.rs) | 309 | Implementation (may include inline tests) |
| [crates/sovra-core/src/code/webfetch.rs](../crates/sovra-core/src/code/webfetch.rs) | 244 | Implementation (may include inline tests) |
| [crates/sovra-files/src/project.rs](../crates/sovra-files/src/project.rs) | 418 | Implementation (may include inline tests) |
| [crates/sovra-files/src/project_tests.rs](../crates/sovra-files/src/project_tests.rs) | 266 | Tests |
| [crates/sovra-runtime/src/code/agent_defs.rs](../crates/sovra-runtime/src/code/agent_defs.rs) | 31 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/approvals.rs](../crates/sovra-runtime/src/code/approvals.rs) | 169 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/formatter.rs](../crates/sovra-runtime/src/code/formatter.rs) | 462 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/git/tests.rs](../crates/sovra-runtime/src/code/git/tests.rs) | 142 | Tests |
| [crates/sovra-runtime/src/code/git.rs](../crates/sovra-runtime/src/code/git.rs) | 269 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/headless/tests.rs](../crates/sovra-runtime/src/code/headless/tests.rs) | 379 | Tests |
| [crates/sovra-runtime/src/code/headless.rs](../crates/sovra-runtime/src/code/headless.rs) | 255 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/instructions.rs](../crates/sovra-runtime/src/code/instructions.rs) | 460 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/project_config.rs](../crates/sovra-runtime/src/code/project_config.rs) | 180 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/shadow.rs](../crates/sovra-runtime/src/code/shadow.rs) | 289 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/skill_files.rs](../crates/sovra-runtime/src/code/skill_files.rs) | 117 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/slash.rs](../crates/sovra-runtime/src/code/slash.rs) | 227 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/store.rs](../crates/sovra-runtime/src/code/store.rs) | 149 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/tests.rs](../crates/sovra-runtime/src/code/tests.rs) | 953 | Tests |
| [crates/sovra-runtime/src/code/tool_output.rs](../crates/sovra-runtime/src/code/tool_output.rs) | 160 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/turn.rs](../crates/sovra-runtime/src/code/turn.rs) | 1332 | Implementation (may include inline tests) |
| [crates/sovra-runtime/src/code/turn_tests.rs](../crates/sovra-runtime/src/code/turn_tests.rs) | 1114 | Tests |
| [crates/sovra-runtime/src/code.rs](../crates/sovra-runtime/src/code.rs) | 1560 | Implementation (may include inline tests) |
| [crates/sovra-skills/src/code.rs](../crates/sovra-skills/src/code.rs) | 276 | Implementation (may include inline tests) |
| [crates/sovra-skills/src/code_agents.rs](../crates/sovra-skills/src/code_agents.rs) | 297 | Implementation (may include inline tests) |
| [crates/sovra-skills/src/code_agents_tests.rs](../crates/sovra-skills/src/code_agents_tests.rs) | 128 | Tests |
| [crates/sovra-skills/src/code_tests.rs](../crates/sovra-skills/src/code_tests.rs) | 139 | Tests |
| [crates/sovra-ui/src/code_view/files.rs](../crates/sovra-ui/src/code_view/files.rs) | 778 | Implementation (may include inline tests) |
| [crates/sovra-ui/src/code_view/git.rs](../crates/sovra-ui/src/code_view/git.rs) | 572 | Implementation (may include inline tests) |
| `crates/sovra-ui/src/code_view/tests.rs` (in the audited tree; replaced on `main` by the simpler Code page) | 137 | Tests |
| [crates/sovra-ui/src/code_view/transcript.rs](../crates/sovra-ui/src/code_view/transcript.rs) | 652 | Implementation (may include inline tests) |
| `crates/sovra-ui/src/code_view/workspace.rs` (in the audited tree; replaced on `main` by the simpler Code page) | 375 | Implementation (may include inline tests) |
| [crates/sovra-ui/src/code_view.rs](../crates/sovra-ui/src/code_view.rs) | 2014 | Implementation (may include inline tests) |
| `crates/sovra-ui/tests/code_folder.rs` (in the audited tree; replaced on `main` by the simpler Code page) | 308 | Tests |

Baseline inventory recorded 761 hashed Sovra files and 14227 hashed upstream files (files under 3 MB). Large binaries/assets were not hashed. Both commit IDs and dirty working trees are part of the baseline, so HEAD alone is insufficient to reproduce this audit.

No pre-existing hashed source file changed between the initial snapshot and document generation. The only intended repository edits from this audit are this document and its documentation-index link.
