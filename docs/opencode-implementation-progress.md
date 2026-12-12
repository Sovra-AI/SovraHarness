# OpenCode implementation progress and performance

The [audit](opencode-implementation-audit.md) is the reference baseline. This ledger tracks the full requested implementation, including missing product surfaces; an item is complete only after its acceptance scenarios pass. Partial fixes do not close a finding.

This ledger preserves the implementation and verification record of its dated
batches. A failed check below describes that batch, not the current `main` CI
result. The later [feature comparison](opencode-feature-parity.md) records its
own baseline; [Code](code-tab.md) describes the current user workflow.

## Verification contract

- Keep authorization checks, cancellation, confinement and expected-content writes when introducing concurrency.
- Benchmark synthetic fixtures with Criterion before and after each optimization; retain commands, machine details, distributions and limitations. No inferred application-wide speedup from a microbenchmark.
- Profile representative IO and runtime workloads before choosing concurrency limits. Preserve deterministic result order and bounded memory.
- Run targeted regressions, `cargo xtask ci`, and Development MCP checks for native user-facing changes. Record unavailable checks explicitly.

## Findings

| ID | Priority | Finding | Implementation and verification |
| --- | --- | --- | --- |
| S01 | P1 | Session resume does not restore the conversation | Implemented: versioned, private, atomic snapshots retain opaque model history, transcript, todos, turn counters and checkpoints. Resume restores the transcript before new work; completed turns save before acknowledgement. Stop/archive/shutdown save after cancelling owned model work. Adapter round-trip, private-storage, corrupt-format and real-runtime restart tests pass. The loopback integration resumes history, undoes a persisted edit, cancels compaction and continues with the earlier tool results. An additional successful-compaction round trip first reproduced an overly strict generation validator; the fix admits the legitimate state where a summary is saved before its next conversation is created. Corrupt/future-format files fail visibly and are preserved. In-flight crash journalling remains under S08. |
| S02 | P1 | Changing models silently starts a fresh model conversation | Implemented: changing the model replaces the harness while retaining the session store and compaction state. Offline model regression verifies that the second model receives prior messages and tool results; native verification remains pending. |
| S03 | P1 | Background completion promises an automatic continuation | Implemented: completion queues a saved result and wakes the owning session actor. Idle sessions continue automatically; busy sessions defer delivery. Automatic replies preserve the original request and undo turn. Stop suppresses automatic restarts while retaining results for the next explicit request. A real command/loopback model integration passes for idle completion, persisted notices, automatic delivery and Stop suppression. Additional busy/coalescing cases and native checks remain pending. |
| S04 | P1 | Stop does not stop the foreground shell job owned by the turn | Implemented: a foreground tool owns an abort guard for its process task; only an explicit background request or timeout transfers ownership to the session. The corrected real-process regression passes: Stop cancels the process before its delayed sentinel write. |
| S05 | P2 | Finishing a turn marks running background commands as failed | Implemented: background calls have an explicit state and survive the foreground turn ending. Late output/transfer events cannot overwrite a completed result. A real shell regression verifies continued execution and final success; pure reducer tests cover ordering and interrupted restart recovery. Archive also aborts its owned background jobs. Automatic model continuation remains S03. |
| S06 | P1 | Revert restores files without reverting conversation or reconciling checkpoints | In progress: completed before/after spans restrict file restoration, preflight later edits, and reject intervening changes. A new regression first reproduced overwriting unrelated files; the scoped-restore runtime batch passed 102 tests. Opaque model-history markers now restore the original generation across compaction without copying message bodies into every marker; all 20 model-session tests and 194 filtered core tests pass. The coordinated runtime path rewinds transcript/todos/history/turn/checkpoints, waits for background cancellation, saves before acknowledgement and attempts rollback after save failure. Its newer restart/save-failure regression is not yet verified because the disk filled during compilation. Staged revert/unrevert, crash journalling, per-operation ownership, and conflict-safe file-only Undo remain unfinished. Old or incomplete boundaries are refused rather than guessed. |
| S07 | P2 | Active turns cannot accept steering or queued user input | Pending. |
| S08 | P2 | History browsing, branching and recovery are much narrower | Pending. |
| C01 | P1 | Parsed model, snapshot and worktree settings are not applied | Partial: snapshots:false now skips both shadow capture and edit backups without weakening expected-content checks. A before/after runtime regression and file-adapter tests pass. A configured base model resolves an exact connection id or an unambiguous provider; an explicit session model overrides it. The real model integration passes without a global chat-model selection, after restart and during automatic continuation, and verifies explicit-override precedence. Unknown/ambiguous connections and unsupported variants fail visibly. Configured worktree directories now resolve relative to the repository or home, persist their created root, and survive restart. Removal checks Git registration, rejects the main repository and refuses dirty worktrees. The 101-test Code runtime batch and pure path cases pass. Two Git UI tests were found outside the registered test modules and are now enabled; their execution is pending. Variants remain under M03. |
| C02 | P1 | Configured instructions appear during opening but are omitted from model turns | Implemented: configured instruction files are passed into the model turn; four independent discovery jobs joined concurrently. Loopback model integration verifies the configured instruction reaches the actual request. |
| C03 | P1 | Environment placeholders are always emptied | Implemented: startup variables are injected by the app; debug output redacts values. Core and runtime regressions pass. |
| C04 | P1 | Placeholder order and JSON escaping break valid configurations | Implemented: lexical placeholder ordering, JSON escaping and bounded home-relative reads. Core and runtime regressions pass. |
| C05 | P1 | Configuration errors and unsupported policy fields can disappear into logs | Partial: malformed/unreadable config and unsupported security fields now block opening or sending with a visible error. Unknown non-security fields produce a notice without values. Unknown permission actions and misspelled rule fields are rejected. Runtime error/recovery and notice regressions pass. A full effective-configuration inspector and the remaining upstream settings are still pending. |
| C06 | P1 | Effective permissions and formatter configuration remain stale | Implemented: one validated config supplies each turn, replacing permissions and formatter settings while preserving saved approvals. Already-started operations retain their admitted settings; later calls use the replacement. Formatter settings and probe caches swap together. Runtime regressions verify allow → deny → allow changes in an already-live session and formatter off/on transitions. |
| C07 | P2 | Configuration discovery lacks upstream layers and path overrides | Pending. |
| C08 | P1 | Custom agent parsing is substantially ahead of agent execution | Pending. |
| C09 | P1 | Subagents are synchronous, ephemeral and lose agent-specific context | Pending. |
| C10 | P2 | Slash-command agent, model and background fields are ignored | Pending. |
| P01 | P1 | Glob and grep deny rules do not govern their corresponding tools | Implemented: separate action and folder checks, with deny precedence. Runtime deny and approval-card completion regressions pass. |
| P02 | P1 | Additional web tools bypass Code permissions | Implemented: web_search and read_web_page route through ProjectAccess alongside webfetch; every query is authorized and search never auto-fetches pages. The live Web search switch governs searches and page reads. Offline adapter and runtime deny/ask/switch regressions pass. |
| P03 | P1 | Filename recovery does not authorize the file it actually reads | Implemented: alternate reads, listings and suggestions filter denied/ask-only paths. Runtime protected-name regression passes. |
| P04 | P1 | Edit mismatch errors can reveal a read-protected file before approval | Implemented: edit mismatch hints omit source when read permission is absent. Runtime secret-disclosure regression passes. |
| P05 | P1 | An outside-directory approval can short-circuit a command deny | Implemented: all command/folder requirements are checked before prompting. Both deny-precedence regressions pass. |
| P06 | P1 | Imported file permission wildcards have different semantics | Implemented: imported file rules use cross-folder policy wildcards with host case/separator handling; native search globs keep their grammar. Regression tests pass. |
| P07 | P2 | Todo policy is neither imported nor enforced | Implemented: todowrite is imported and enforced; cancelled status is present in the current tree. Deny and approval-card completion regressions pass. |
| P08 | P2 | Outside-file approval cannot grant the requested file operation | Pending. |
| T01 | P1 | Agent edits can overwrite changes made while approval is pending | Implemented: adapter compares expected contents, snapshots and writes under one lock; records checkpoints only on success. Stale-approval and eight-writer concurrency regressions pass. |
| T02 | P2 | Large searches can silently stop before searching the whole project | Implemented: traversal cutoff/errors propagate incomplete-result status to glob and grep. A 20,001-file sparse-search regression passes. |
| T03 | P2 | Search input and glob behavior cover only a subset | Pending. |
| T04 | P1 | Retained output is advertised as readable but is outside file-tool access | Implemented: saved reports live in private session-specific folders. Approved reads of that session’s exact output paths use the existing bounded, symlink-confined file adapter. Other-session paths, traversal, filename suffixes and policy denials do not gain access. The new runtime regression failed before the fix and passes afterward; a real command/model/file integration reads lines 2,400–2,401 from a report truncated at 2,000 inline lines. Output remains read-only through this route. |
| T05 | P2 | Patch operations and persistent working-directory changes are absent | Pending. |
| T06 | P2 | Explicit line-ending changes and BOM preservation differ | Implemented: explicit line-ending edits reach disk, ordinary edits retain file endings, and whole-file writes retain an existing UTF-8 BOM. Core/runtime regressions pass. |
| T07 | P2 | Webfetch timeout and challenge handling differ | Implemented: fractional positive deadlines up to 120 seconds; one deadline covers redirects and a single Cloudflare challenge retry. Redirects recheck permission. The runtime cancels hanging transports. Adapter and runtime regressions pass. The retry identifies itself as Sovra. |
| T08 | P1 | Private-address rejection occurs after sending the HTTP request | Implemented: the runtime supplies asynchronous DNS; the HTTP connector receives only checked public answers. Mixed public/private answers are rejected. Page clients disable proxies so remote resolution cannot bypass the gate. Resolver and loopback no-connection regressions pass. |
| M01 | P1 | Compaction is a simplified end-of-turn summary rather than the upstream context lifecycle | Pending. |
| M02 | P2 | Provider reachability is broader than native provider compatibility | Pending. |
| M03 | P2 | Model variants, session usage and cost reporting are not connected | Pending. |
| M04 | P2 | Retry schedule exists but stream recovery and auxiliary calls differ | Pending. |
| U01 | P2 | The terminal panel is output history rather than an interactive terminal | Pending. |
| U02 | P2 | Headless mode cannot select the full upstream run configuration | Pending. |
| U03 | P1 | Headless success can precede background work completion | Implemented: a distinct session-idle acknowledgement waits for owned commands and background-result delivery. Headless runs consume all intermediate replies and report failure when a background command fails. Pure completion rules and scripted-driver regressions pass; the real-command integration also verifies that background-result delivery precedes session-idle acknowledgement. |
| U04 | P2 | Review and workspace controls are a smaller product surface | Pending. |
| U05 | P3 | LSP is absent in Rust but current upstream support needs separate qualification | Pending. |
| E01 | P2 | OpenCode server APIs and client interoperability are absent | Pending. |
| E02 | P2 | OpenCode plugins cannot run as Sovra plugins | Pending. |
| E03 | P2 | MCP tool calling exists but the full OpenCode MCP surface does not | Partial: imported connected-tool denies now match both the model-visible alias and server_tool name, including after a saved approval; regression passes. Full resources, notifications, elicitation and config compatibility remain pending. |
| E04 | P2 | Several upstream built-in tool families have no Code-session equivalent | Pending. |
| E05 | P2 | Remote environments and VCS support are narrower | Pending. |
| E06 | P3 | Standalone clients, ACP and editor integration are absent | Pending. |
| E07 | P3 | Hosted services and OpenCode release infrastructure are separate missing product surfaces | Pending. |
| E08 | P1 | No shared upstream-to-Rust behavioral conformance suite exists | Partial: 36 shared permission cases pass against pinned upstream TypeScript and Rust on simulated Linux, macOS and Windows policy inputs. Commit and source-hash checks prevent reference drift. The suite caught and fixed optional trailing command arguments (`rust *` matching `rust`). Other policy edge cases and subsystem corpora remain pending. |
| M05 | P1 | Manual compaction runs outside session task ownership | Implemented: manual summaries use the session busy state and owned task, reject overlapping work, and respond to Stop. Core, runtime and loopback model integration tests pass, including continued context after cancellation. The same integration also passes after restarting the runtime with saved history. |

## Performance coverage

| Domain | Workload and measurement | Status |
| --- | --- | --- |
| Permissions and paths | Ordinary URLs, repeated stars, nested path globstars; Criterion | Four wall-time cases, one CPU-time pair and two sampler profiles measured |
| Configuration | 10 and 500 ordered rules; Criterion | Two wall-time cases measured; quiet-machine recheck pending |
| Edits | Exact replacement in a 230 KB synthetic source file; Criterion | Wall-time case and same-executable CPU-time comparison measured |
| Discovery and search | Small and large projects, ignored trees, sparse/dense matches, Unicode | Eight baseline workloads and four same-executable serial/current pairs recorded. Sparse search is 2.86× faster at 100 files and 3.12× at 5,000 files in the paired fixtures; dense 5,000-file search is approximately unchanged. Four-worker batches, lazy filtering and short-lived child capabilities preserve order and bounds. All 15 project-adapter tests pass, including snapshot disabling. |
| Snapshots and Git | Initial/incremental capture, restore, worktrees | Pending |
| Runtime and tools | Concurrent independent calls, approval waits, cancellation, output bounds | Pending |
| Sessions | Save/load/resume/branch, large transcripts, compaction | Pending |
| Providers and network | Offline recorded streams, retries, DNS/redirect/fetch deadlines | Pending |
| Native UI | Large transcript/explorer, streaming, wide and minimum window, 200% scale | Pending |
| Headless/API/MCP | Completion latency, concurrent clients, backpressure | Pending |
| Plugins and remote work | Bounded dispatch, lifecycle, remote latency | Pending |

Baseline commands:

```sh
cargo bench -p sovra-core --bench code_hot_paths -- --save-baseline audit-before
cargo bench -p sovra-core --bench code_hot_paths -- --baseline audit-before
```

Criterion supports `--profile-time` for repeated sampling by an external profiler. Its statistical analysis is documented in the [Criterion reference](https://docs.rs/criterion/0.8.2/criterion/). More benchmarking domains remain to be implemented; this is not yet full performance coverage.

## Current validation

The first batch passed 842 core unit tests (one unrelated ignored test), nine audit regressions and 13 project-adapter tests. Six core regressions and five runtime regressions failed against the original implementation before their fixes. Later targeted runs passed 844 core unit tests, nine audit regressions, 194 adapter tests (two ignored), 92 Code runtime tests and the loopback Code workspace integration. The 36-case conformance fixture passes in both Rust and the pinned upstream TypeScript runner. Two new adapter tests verify serialized history round-trip and rejection of future formats. All 19 Code-session adapter tests now pass, including saving immediately after successful compaction.

The background-state follow-up passed 190 filtered core tests, 94 selected runtime tests, and its additional real-process lifecycle regression. The persistence and search batches passed 848 core unit tests (one ignored), the conformance and nine audit regression tests, 94 selected Code runtime tests, 14 project-adapter tests and the restart/undo/compaction loopback integration. The latest completed `cargo xtask ci` passed fmt, clippy, layering, styling and documentation checks, then failed at the existing dependency advisory gate. The patched 5.1.0 dependency removes one advisory occurrence; the remaining 4.x dependency still fails the gate. The previous full CI failed on concurrent People enum edits; those files were not reverted. A later targeted clippy run failed because the volume ran out of space and also reported a `field_reassign_with_default` lint in `people.rs`. The disposable isolated target created for this audit was removed, recovering space without touching the shared target. An initial persistence runtime build found a test fixture passing the new transcript event wrapper into a terminal API that expects a plain sender; that fixture has been corrected and a rerun is queued.

`cargo xtask ci` currently fails the dependency advisory gate on `curve25519-dalek` ([RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620)). The directly pinned 5.0.0 was updated to patched 5.1.0 without changing the advisory rules. The separate 4.1.3 copy arrives through `ed25519-dalek 2.2.0` → `jsonwebtoken 10.4.0` → SurrealDB 3.3.4 in the all-features dependency graph. A database major-version migration has not been bundled into the Code changes. All 20 local mesh regressions pass with 5.1.0 (three public-network cases remain ignored). The subsequent full CI again passed through docs and failed on the remaining 4.1.3 advisory. The CI test stage lies after deny and has not run in the latest full gate attempt; the targeted passes above are separate. A separate workspace nextest run reached 1,542 of 2,067 tests: 1,541 passed, one existing memory-concurrency fixture timed out waiting for its four reads, and fail-fast left 525 unrun (17 skipped). That exact test passed alone in 1.60 seconds without changing its assertions or deadlines. A full retry uses four workers and `--no-fail-fast`; it completed all 2,067 tests: 2,055 passed and 12 UI tests failed (17 skipped). The memory fixture passed in that run. Three failures are in Code workspace controls: two fixtures assume the chat pane is already open, and duplicate chat-switch IDs make the file-pane test ambiguous. A focused retest exposed compact-toolbar clipping at 200% scale; a compact labelled icon and explicit pane navigation are being verified. The other nine failures concern Knowledge, empty-chat navigation, work-log expansion, memory citations, messaging, general navigation, terminal approval and two Raspberry Pi layouts; none are reported as passing.

Native feature verification remains outstanding. The documented stdio MCP bridge successfully initialized and `sovra_inspect` observed the existing native Schedules window and enabled Development-mode indicator. That process belongs to another active development session and its revision has not been established; it was not restarted or used for mutations. A user coordination question is pending about whether the existing window is available to close and relaunch. No response has authorized that action. No current-revision Code interaction or screenshot is claimed. No second GUI or watcher was started. The first bridge initialization attempt timed out at 12 seconds; a second attempt using the documented 30-second startup allowance succeeded.

No finding is declared fully complete while required CI and live checks are outstanding. All other findings and broader performance domains remain in scope.

## Measured first-batch performance

Raw point estimates, 95% confidence intervals, source fingerprints and machine/method details are saved in [the benchmark data](benchmarks/opencode-2026-12-01.json). Machine: Apple M4 Max, macOS 26.3.1, Rust 1.99.1; optimized Cargo bench profile, 30 samples, one-second warmup, two-second measurement target. Unrelated builds were running on the same machine, so elapsed times have substantial scheduling noise.

| CPU-time workload | Audited reference | Current implementation | Interpretation |
| --- | --- | --- | --- |
| Exact edit, 230 KB | 66.90 µs (65.55–68.24) | 58.32 µs (57.55–58.95) | About 13% less CPU time; reference covers this exact-match fixture |
| Repeated-star non-match | 948.17 µs (929.53–966.77) | 68.13 ns (67.13–69.06), including policy dispatch | About 13,900× faster for this adversarial pattern; not an application-wide multiplier |

The CPU-time suite uses [cpu-time](https://docs.rs/cpu-time/1.0.0/cpu_time/struct.ProcessTime.html) through [Criterion's Measurement interface](https://docs.rs/criterion/0.8.2/criterion/measurement/trait.Measurement.html). Both reference and current kernels run in the same executable. Process CPU time excludes time when the process is descheduled; it is not a substitute for end-to-end latency measurements.

| Elapsed-time workload | Before | After | Qualification |
| --- | --- | --- | --- |
| Ordinary URL permission | 903 ns | 103 ns | Improved in both post-change runs |
| Repeated-star permission | 1.822 ms | 202 ns | Recursive search removed |
| Typical Rust path glob | 1.590 µs | 363 ns | Fewer allocations, iterative matching |
| Repeated globstars | 5.777 ms | 922 ns | Recursive directory backtracking removed |
| Parse 10-rule JSON config | 13.04 µs | 10.38 µs | Strict JSON fast path; JSONC still supported |
| Parse 500-rule JSON config | 525 µs | 326 µs | Confidence intervals are too noisy for a confirmed improvement |
| Exact edit, 230 KB | 101 µs | 175 µs | Wall-time regression under contention; same-executable CPU comparison above is faster. Quiet-machine latency recheck remains open |

macOS `sample` captured five seconds of each repeated-star benchmark. The audited matcher was the top stack frame in 461 of 462 samples, with repeated recursive frames. The replacement uses an iterative wildcard matcher with constant scratch space; no recursive matcher frames appeared. This confirms the source of the pathological CPU cost. The full application, IO, network and UI still need profiling.

```sh
cargo bench -p sovra-core --bench code_cpu_time
cargo bench -p sovra-core --bench code_cpu_time -- --profile-time 10 wildcard_audited
cargo bench -p sovra-core --bench code_cpu_time -- --profile-time 10 wildcard_current_with_policy
```

When launching the benchmark executable directly for an external sampler, include `--bench`; without it Criterion runs a quick correctness check rather than the profiling workload. Capture only the PID of the benchmark process you started.

## Next implementation sequence

Finish verification of the web/DNS, config, model-continuity and foreground-cancellation changes; then continue durable sessions, background completion and revert ownership (S01, S03, S05–S06). Preserve all remaining rows, including the server, plugin, MCP, client and hosted-product findings; none has been removed from scope. The later performance work must include representative file IO, process, session, network and native UI workloads, with bounded concurrency and measured before/after results.

## Measured project IO

[IO benchmark data](benchmarks/opencode-project-io-2026-12-02.json) includes the initial serial baseline, the unsuccessful parallel-only attempt, the cached-directory attempt and a same-executable reference comparison. Criterion uses 20 samples, a one-second warmup and a three-second measurement target (extended automatically for slower cases). Setup and fixture deletion are excluded. The fixtures contain 100 or 5,000 Unicode source files plus an equally sized ignored tree; sparse searches find one final-file match, while dense searches hit the result limit early.

| Same-executable workload | Serial reference mean | Current mean | Ratio |
| --- | --- | --- | --- |
| Sparse, 100 source files | 4.7095 ms | 1.6479 ms | 2.86× faster |
| Sparse, 5,000 source files | 240.1712 ms | 77.0910 ms | 3.12× faster |
| Dense, 100 source files | 0.6182 ms | 0.4909 ms | 1.26× faster |
| Dense, 5,000 source files | 6.3259 ms | 6.2409 ms | Approximately unchanged |

Every pair first asserts identical results. Confidence intervals and full estimates are in the data file. The reference implements the original serial root-capability read loop for these fixture inputs, with the same regex, ignore rules, result bounds and path filters. This is a fixture comparison, not a claim about every filesystem, project or application interaction. Other builds were active; unrelated read/write and traversal results varied across runs, so those differences are not attributed to this optimization.

The first four-worker attempt did not improve sparse search and regressed dense search through eager filtering. The profiler located most sampled search time in capability path opens. The final implementation filters lazily, searches an eight-file prefix serially, then reads batches of 64 through a shared pool of at most four workers. Each worker reuses a short-lived child directory capability for sibling files; it retains capability confinement and never caches handles across searches. Indexed results preserve traversal order, and the existing output and file-size bounds remain.

```sh
cargo bench -p sovra-files --bench project_io -- --save-baseline serial-before
cargo bench -p sovra-files --bench project_io -- --baseline serial-before
cargo bench -p sovra-files --bench project_io -- project_io_same_build
# Sample a --profile-time run after fixture setup, using the platform profiler.
# On macOS use /usr/bin/sample explicitly; an unrelated Python command can shadow it.
```

The automatic-continuation integration passed with a real background process, a restarted session and an offline scripted model. The session-idle follow-up passed 191 filtered core tests and 96 selected Code runtime tests. The real-command idle-order integration passes. All seven Code workspace UI regressions now pass, including minimum, wide and 200% text-size scenarios. The toolbar uses a labelled folder icon when compact; a redundant heading is omitted when only the chat pane is visible so the composer remains reachable. Retained-output access passes 97 selected Code runtime tests and the real-file loopback integration. The configuration follow-up passes 99 selected runtime tests, 15 file-adapter tests, three model-resolution tests, and the integration with a project-default model plus explicit session override.

Two later CI attempts stopped at new clippy findings (identical completion match arms, then a test using an underscore-prefixed owner field). Both were fixed without changing lints. Full CI will be rerun after the current worktree batch; the remaining 4.1.3 advisory and nine unrelated UI failures are still open.


## Worktree and rewind follow-up — 2026-12-02

The completed worktree batch passed 193 filtered core tests, 101 selected runtime tests, and nine UI tests selected by `code_` (including seven Code workspace cases). That UI filter did **not** run the existing Git-strip tests: their file had never been registered in `tests/styling.rs`. It is now registered, with a custom-directory removal fixture, and awaits execution. The application integration rebuild failed while linking the desktop binary with `ld: write() failed, errno=28 (No space left on device)`. The previous successful application integration predates the worktree and rewind changes.

The first scoped-revert regression failed against the old restoration path: it returned four restored files, including an unrelated editor file and a new file outside the turn. The replacement passed 102 Code runtime tests. The later history-marker batch passed 20 adapter model-session tests and 194 filtered core tests. The coordinated runtime/restart/save-failure tests remain unverified: normal compilation failed writing its incremental query cache; a non-incremental retry also exhausted the disk. Only the failed build’s temporary working directory and 13 partial object files were removed. No shared-cache clean or running-app shutdown was performed.

The latest completed `cargo xtask ci` passed formatting and failed during clippy while writing the UI incremental cache: `No space left on device (os error 28)`. The affected temporary clippy directories were removed. No lint rules were weakened. The previously reported dependency advisory and nine UI failures are still unresolved; this run did not reach those gates. A storage coordination question is pending, alongside the existing Development-mode window question.

Rewind currently records a before/after span for a whole turn, so it cannot establish ownership of an unrelated external edit made *during* that turn. It does protect files changed after the completed span, detects discontinuities between recorded spans, and refuses turns without a completed snapshot. The existing **Undo changes** action still uses file checkpoints; it now waits for owned background cancellation, but its expected-content conflict checks are not yet implemented. Reversible staging and a crash-safe multi-file transaction are still required before S06 can close.

The final single-worker runtime build also exhausted the disk. Its failed incremental working directory was removed after the compiler exited. Manual compaction is excluded from file-span capture so it cannot absorb editor changes made after the preceding turn; that final guard and the save-failure rollback follow-up still need executable verification.

## Merge onto `main` — 2026-12-02

The work above was written in a checkout whose base was two days behind `main`, beside an earlier Code screen that `main` has since replaced. It was carried over by a three-way merge of each changed file onto the current `main`, in a separate worktree:

- **Kept from `main`:** `/goal` and its reviewer, the status line while the helper works, the language choice, the skill library and the simpler Code page. Goals, background continuation and saved conversations now share one send path: a goal's turn still shows its short line, an automatic continuation neither names the session nor starts a new undo point, and a finished turn is saved before the goal reviewer or a background result continues it.
- **Not carried over:** the earlier Code screen (`code_view/workspace.rs`, its tests and `tests/code_folder.rs`) and its toolbar fix, because that screen no longer exists.
- **Completed during the merge:** the file adapter now implements the checked multi-file restore the earlier batch had only a failing test for. It refuses before writing anything when any file differs from what the helper left, and puts back its own writes if a later file fails. **Undo changes** does not call it yet (S06 stays open).
- **Shutdown:** the orderly stop saves every live session; if the actor is dropped without it, owned commands, git reads and running turns are still released.

Verification on the merged tree: formatting, clippy (all targets), layering, styling, documentation links, the plugin check, dependency advisories and unused-dependency checks pass locally. All 1,051 core tests pass, including the 36-case conformance fixture and the audit regressions; all 163 file-adapter tests pass, including the checked restore; the adapter (`sovra-adk`) tests passed in the same run. The runtime, UI and application test binaries could not be linked locally: the volume ran out of space twice during the workspace test build, so those suites run in GitHub CI on the pull request. No native Development-mode check of these changes has been made.
