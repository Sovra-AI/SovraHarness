# Architecture

SovraHarness is a Rust workspace with a native GPUI UI, a background runtime, and
adapters for storage and external services. The allowed dependencies are defined
in [xtask/src/deps.rs](../xtask/src/deps.rs) and checked by `cargo xtask check-deps`.
The engineering rules are in [AGENTS.md](../AGENTS.md).

## Crate boundaries

| Crate | Responsibility |
| --- | --- |
| `sovra-core` | Domain types, commands/events, pure state reducers, validation, and adapter ports |
| `sovra-runtime` | Owned async tasks, cancellation, orchestration, and UI event delivery |
| `sovra-ui` | GPUI views, native controls, accessibility, and design tokens |
| `sovra-app` | Process startup, installer hooks, configuration, paths, and service wiring |
| `sovra-adk` | Model harness, helper delegation, tool adapters, and context admission |
| `sovra-providers` | Model catalogs, connection metadata, credentials, and authentication |
| `sovra-store-surreal` | Embedded SurrealDB implementation of `MemoryStore`, and of `WorkflowStore` for the journal of workflow runs |
| `sovra-files` | Managed attachments, document readers, and SQLite folder indexing |
| `sovra-audio` | Native microphone and speaker IO behind the core `AudioDevice` port. Its only workspace dependency is `sovra-core` (`xtask/src/deps.rs`); `sovra-app` wires `NativeAudio`. |
| `sovra-skills` | Imported skill packages, bounded YAML parsing, and downloaded plugin storage/catalog publishing |
| `sovra-google`, `sovra-github` | OAuth/token setup and service APIs behind core ports |
| `sovra-oauth` | Shared native browser callback, PKCE and cancellation for account adapters |
| `sovra-microsoft` | Microsoft public-client sign-in, rotating credentials and bounded Graph access behind core ports |
| `sovra-whatsapp`, `sovra-telegram` | Messaging adapters behind `MessagingChannel` |
| `sovra-mesh` | Group storage, signatures, peer transport, and audit replication |
| `sovra-wasm` | The sealed box plugin code runs in: a WebAssembly interpreter (`wasmi`) behind the core `PluginCodeEngine` port, with an instruction budget, a memory cap and no imports beyond Sovra's own. The only crate naming `wasmi`. |
| `sovra-laya` | Laya, the local decision model that sorts messages by difficulty: the `laya-candle` port and its candle tensor stack behind the core `DifficultyJudge`/`LayaLoader` ports. Runs on the processor inside the executable; the runtime downloads and verifies its weights. The only crate naming `laya-candle`. |
| `sovra-tune` | The engine for real AI models behind the core `TuneEngine` port: reads a downloaded open chat model (Llama or Qwen2 layout) from `safetensors` and `tokenizer.json`, teaches a small helper on top with the model frozen, and writes replies. On the processor, with the candle tensor stack Laya already brings, so it adds no second tensor library. The only crate naming `candle-core`, `candle-nn`, `tokenizers` and `safetensors`. |
| `sovra-train` | Burn training engine behind the core `TrainingEngine` port: built-in byte-level models on the processor or a checked graphics card, work packets, text writing, saved-run format, and the hardware probe. The only crate naming `burn` and `sysinfo`. |
| `sovra-embed` | The search helper built into Sovra: Model2Vec static embeddings (`minishlab/potion-retrieval-32M`, MIT) compiled into the executable behind the core `TextEmbedder` port, so saved details are found by meaning with no network and nothing sent to a service. `cargo xtask fetch-embedder` produces its model from a pinned, checksummed download; it is never committed. |
| `xtask` | Checks, development launch, hooks, and packaging |

```mermaid
flowchart TB
  app["sovra-app: composition root"] --> ui["sovra-ui"]
  app --> runtime["sovra-runtime"]
  app --> adapters["Storage, files, providers, skills, services, mesh"]
  ui --> runtime
  ui --> core["sovra-core: domain and ports"]
  runtime --> adk["sovra-adk"]
  runtime --> providers["sovra-providers"]
  runtime --> core
  adk --> core
  providers --> core
  adapters --> core
  app --> train["sovra-train: Burn training engine"]
  train --> core
  app --> wasm["sovra-wasm: plugin code sandbox"]
  wasm --> core
  app --> laya["sovra-laya: difficulty sorter"]
  laya --> core
  app --> tune["sovra-tune: real AI model engine"]
  tune --> core
  app --> audio["sovra-audio: mic and speaker IO"]
  audio --> core
  app --> embed["sovra-embed: built-in search helper"]
  embed --> core
```

The graph summarizes ownership; the dependency table includes the exact allowed
normal, build, and test edges. Add crates for a real boundary or dependency set.
Configuration is read in `sovra-app` and passed down. Core defines async port
traits where needed but does not own an async runtime or perform IO.

## Training boundaries

The Training page uses two engine ports. `TrainingEngine` runs built-in
byte-level models through `sovra-train`, including eligible group work packets.
`TuneEngine` uses `sovra-tune` to teach an add-on to a downloaded chat model and
write local replies. It does not join the group-training protocol. Both are
orchestrated by the runtime and remain separate from the selected chat provider.
See [Training](training.md) for the user journeys and [Swarm internals](swarm.md)
for the small-model merge and delivery rules.

## UI and runtime protocol

The UI sends `sovra_core::Command` values and receives `sovra_core::Event` values
through `sovra_runtime::Client`. There is no shared mutable UI/runtime state.
Tokio runs on a background thread; views use GPUI's executor and retain their
subscription/task handles. Headless UI tests use `Client::loopback()`.

```mermaid
flowchart LR
  ui["sovra-ui"] -->|Command| client["Client"]
  client --> runtime["sovra-runtime"]
  runtime -->|Event| client
  client -->|Event| ui
```

One more process may ask for something: a second launch, or `sovra --status` and
`sovra --stop-agents`. They reach the running copy through `presence` in
sovra-runtime, which passes a request to show the window on as an event and stops
Sovra in order itself. It also counts what is still running from the same events;
the rule for staying without a window is `residency` in core. In sovra-ui,
`window_host` owns the one window and the life around it (opening, closing while the
view and its state stay, quitting once the runtime has stopped), `leaving` asks the
questions, and `system_notices` is the only sender of computer notices.

An agent that was working when Sovra stopped is known from a small record per agent
beside its conversation: what it holds and how a step is told are `code::unfinished`
in core, the runtime writes and reads it (`code/store/unfinished.rs`,
`code/unfinished.rs`) and finds programs a dead run left going (`code/leftovers.rs`,
Linux only), and `code_view/unfinished.rs` in sovra-ui draws the offer to carry on.

What each coding session changed is kept as numbers, per file: lines added and removed,
and whether the work is saved. What the numbers mean, and which files are a session's own
in a folder two sessions share, is `code::changes` in core. The runtime reads git for it
(`code/git/changes.rs`) when `CodeCommand::Changes` asks, when a session's turn ends,
after its work is saved or brought into the project, and while a turn runs after a step
changed a file: the runtime owns that trigger (`code/changes.rs`, `changes::due` in
core), at most one read every three seconds for a session and none over a read still
under way, so a page need not time its own asks. It answers with
`CodeEvent::Changes`, folded into `CodeState.changes`; when git cannot say, with
`CodeEvent::ChangesUnread`, which takes the session's entry out so an old count is not
shown as current. The list of new files is read as it arrives and only the first 200 by
name are kept, so a folder full of new files is counted and not refused. A session in
its own copy is counted from the commit where the copy left the project's branch. `code::checks` in core
recognises test, build and lint commands and reads their results from the output a step
kept. No view draws either yet.

A session's finished work has a journey: saved, then either brought into the project and
the project pushed, or pushed on its own branch, proposed as a pull request and merged.
`code::ship` in core decides where a session stands (`Facts`, `stage`), which steps a
button runs (`plan`) and which buttons are offered (`actions`); `code::pull_requests`
reads GitHub's replies and says when a pull request wants the owner. The runtime runs
the steps for `CodeCommand::Ship` (`code/ship.rs`, with `code/git/push.rs` for the
push), reusing the existing save and bring-in, and reports each as
`CodeEvent::Shipping`, folded into `CodeState.shipping`. It asks GitHub through
`CodeServices.github`, the same `GitHubConnector` the GitHub tools use, keeps each
session's pull request in the saved session book, and re-reads them while
`CodeCommand::WatchPullRequests` is on, answering with `CodeEvent::PullRequests`
(`CodeState.pull_requests`; the board counts the ones that want the owner in
`AgentBoard::needs_owner`). Every step that leaves the computer runs only on the owner's
press. No view draws this yet.

For a new capability, define its protocol and rules in core, perform IO through
the runtime/adapters, and render the state in UI. Register user-facing capabilities
in the Skills catalog; see [contribution rules](../CONTRIBUTING.md).

Plugin packages and static catalog publication follow the [plugin contract](plugins.md).
The existing skills IO boundary owns their persistence; the runtime owns downloads.
No additional crate or dependency-layer change is needed.

## Persistence and credentials

The composition root opens embedded SurrealDB through `MemoryStore`; only
`sovra-store-surreal` names that dependency. By default, the desktop uses a
local SurrealKV directory. When opt-in local data encryption (`SVE1`) is
enabled, `SurrealStore` runs in memory via `kv-mem` while unlocked and persists
atomically to `memory/memory.sve1` and an encrypted file of newer changes beside
it, leaving zero plaintext SurrealKV files on disk while keeping full BM25 and HNSW vector search working. A remote database
service is not exposed as a desktop configuration option. The adapter owns
schema application and migrations. Startup reports memory-store failures and
can continue without memory.

Local encryption follows the same crate layering: `sovra-core::vault` owns the
pure `SVE1` header checks, `VaultCipher` / `SharedVaultCipher` ports, 160-bit
Crockford Base32 recovery-key formatting, and brute-force backoff state
machine; `sovra-providers::vault` implements AES-256-GCM + BLAKE3 KDF +
Argon2id (`m = 64 MiB`, `t = 3`, `p = 1`) + zeroized DEK (`zeroize`) and
owner-only `vault.json`; `sovra-runtime::vault` owns startup unlock,
`SwitchableMemoryStore`, atomic store migration without restart, idle
auto-lock, and `WorkspaceAccessGate` (which pauses paired-phone remote control
while locked or signed out, and
[workflow runs](workflow-internals.md#while-sovra-is-locked-or-nobody-is-signed-in)).

Conversation evidence, interpreted facts, temporal corrections, and withdrawal
are described in [Memory capture and recall](memory-capture-and-recall.md).
Folder indexing uses its own SQLite catalog and search data; it is separate from
chat memory and stays outside `SVE1` encryption. See [Files](files.md).

Installed/release keys use the OS keychain. Debug `SOVRA_DEV=1` uses separate
plaintext development files outside the checkout and disables OS-keychain
auto-unlock for local encryption so plaintext `dev-credentials/` is never used
for vault keys. Local accounts still share one workspace profile per OS user
(not per-account isolated folders), while opt-in `SVE1` encryption protects the
profile's covered local stores at rest. See
[Configuration](configuration.md),
[Login and local encryption](login-and-server-alpha.md), and
[Security](../SECURITY.md).

## UI and build dependencies

GPUI is confined to `sovra-ui` and pinned exactly in the workspace manifest.
Approved plugin workspaces also render there through Wry's native child view;
Linux's WebKitGTK event integration stays in that UI boundary. The package and
message rules are pure core code, and the runtime owns data IO, tool calls and
revocation. This adds no browser engine or shared UI state to core or runtime.
Its API must be checked against the pinned source when changing views. The
native theme, embedded SVG logo, and responsive layout contract are in
[Styling](styling.md).

All workspace dependencies and lints are declared in [Cargo.toml](../Cargo.toml).
The current profiles keep line tables for workspace crates, optimize dependency
builds, use thin LTO for releases, and provide a `profiling` profile. Consult the
manifest for exact settings instead of copying them into crate manifests.

Library boundaries use `thiserror`; the composition root and xtask use `anyhow`.
Structured logging uses `tracing` and daily rolling logs. The workspace forbids
unsafe code; this does not claim that third-party dependencies contain none.

## Distribution and updates

Sovra is currently distributed from source; binary installers and
update feeds are paused. Users can build the host platform with
`cargo xtask dev`; the current version and steps are in the [README](../README.md).
The code still contains Velopack installer hooks and the `AppUpdater` port for
existing installs, but no new binary releases are published. See
[Source versions](releasing.md), [Notifications and updates](notifications.md)
and the [roadmap](roadmap.md).

## Checks and tests

Before opening a PR, run local CI. All tests run locally through the harness built-in MCP server
([Development MCP](development-mcp.md): Development mode and
`sovra --development-mcp`).

- Pure rules are tested next to core code.
- Runtime tests drive `Client` and inspect emitted events.
- UI tests use headless GPUI and loopback events.
- Live native verification uses the same built-in MCP server.
- Optional model and performance evaluations are documented separately in
  [Memory evaluation](agent-memory.md) and [Retrieval benchmarks](knowledge-benchmark.md);
  speed benchmarks, profiling and the rules that keep render paths fast are in
  [Performance](performance.md).

License and advisory exceptions remain in [deny.toml](../deny.toml), with
version-specific [license evidence](dependency-licenses.md). These policies are
not waived by a successful build.
