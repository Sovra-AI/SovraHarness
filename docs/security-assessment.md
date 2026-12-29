# Sovra security assessment

Historical source assessment — 12 December 2026. Not a current security guarantee.

Baseline: version 0.12.1, commit `2c7e02682d8ff50c717a70494df1d59075ec3f8b`.
This document is a source review of that baseline, not a penetration-test certificate.
Its findings are not a promise about later commits. For behavior in this checkout, see
[Security](../SECURITY.md), [Network access](network.md) and
[Configuration and local data](configuration.md). Later product notes are in the
[changelog](../CHANGELOG.md). A documentation refresh
does not constitute a new security assessment.

This checkout also documents the separately consented public crash reporting
boundary in [Bug reports](bug-reports.md), plus opt-in local data encryption
(`SVE1`), login and OAuth callback hardening, owner-only `logs/` directory
permissions on Unix, and paired-phone lock/sign-out gating summarized in the
current-checkout notes below. Public posting uses the connected
GitHub account after a click or separate automatic-reporting consent. It sends
the app version, platform and recognized Sovra source location. These behaviors
are outside the historical baseline below.
The assessment covers the major application trust boundaries; it does not
prove every code path safe or establish compliance certification.

**Overall judgment: substantial defensive engineering, with uneven protection across capabilities.**
Sovra has credible controls for production credential storage, native OAuth,
plugin isolation and authenticated control sessions. These are implemented
mechanisms, not just policy statements. Nevertheless, the inspected version
should be treated as a powerful desktop assistant operating with its user's
trust. It is not established here as a hardened environment for hostile code,
compromised plugins with allowed network access, or highly sensitive unattended
work. An overall numeric score would hide the difference between its stronger
plugin boundary and ordinary approved native command execution.

For routine personal work on a protected computer, with trusted providers,
limited integrations and careful approvals, the design has useful defenses.
For confidential organizational data, first address remote HTTP configurations,
platform file-permission assurance, signing assurance and external-tool scope.
For arbitrary untrusted repositories or native tools, use an independently
isolated environment with restricted credentials. This is a qualitative source
assessment, not a comparative benchmark against other assistants.

Assets considered are credentials, conversations, indexed documents, artifacts,
training data/models, account permissions, device keys and command authority.
Threats include malicious remote content, plugin publishers, network observers,
unpaired peers, compromised paired devices and local processes. A compromised
OS or same-user malware can bypass many application protections; no claim of
resistance to those threats is made. Provider retention, cloud account security,
relay operation and installed-binary provenance require evidence outside this
checkout. All findings below apply to the pinned baseline, not unreviewed later
branches or every published binary.

**WebAssembly plugin isolation has meaningful enforced limits.**
The implementation rejects imports other than the explicitly linked Sovra functions,
provides no WASI interface, creates a fresh store per invocation, and limits linear
memory to 64 MiB, tables to four with 10,000 entries each, and instances to one.
Input and output are each capped at 256 KiB. Fuel accounting limits executed
instructions; resumable tool execution additionally checks a 45-second elapsed-time
budget between fuel slices. These controls reduce direct filesystem/process access
and resource exhaustion by plugin code. They do not establish the safety of data
sent to an allowed network destination. A plugin may ask the host for patterns in
its own in-scope activity through the `sovra.mining` import. The host returns
measures and status only, including groups, unusual steps, recurrence, change,
out-of-date steps, and flow. That import does not let the plugin read another
plugin's records, excluded activity, or private reasoning, and it does not use
the network. The plugin cannot widen its consent.

Evidence: [interpreter implementation](../crates/sovra-wasm/src/lib.rs), especially
`WasmCodeEngine::load`, `LoadedCode::call`, `WasmCode::run`, and `link`.

Startup and the runtime join are both inside the time limit. The elapsed-time
budget starts before module instantiation and guest allocation, so a slow start
is reported as too slow and is not left to the later fuel-slice loop. When the
runtime's join wait expires, that call returns the timeout. A result that
arrives afterward is not reported as success. Tokio cannot preempt an
already-running blocking worker in the middle of a call, so this is a returned
timeout, not a claim that the worker thread has already exited.

**Credential protection: a sound production default with a deliberate development exception.**
The composition root selects `OsCredentialStore` unless both debug assertions
and `SOVRA_DEV=1` are present. Release builds therefore do not select plaintext
files through that flag. The production store uses the keyring library and
returns generic credential errors; the inspected path does not silently fall
back to disk when the keychain fails. Oversized credentials use a split-entry
adapter. Parts from two different saves are not returned, even when the combined
length still matches. A missing part returns no secret. Writes still replace
numbered parts before the header, so the update is not one atomic keychain
transaction. Evidence: [split storage](../crates/sovra-providers/src/storage/split.rs).

Development credentials are plaintext. On Unix, writes tighten the directory
to 0700 and the file to 0600, including existing files. These permissions reduce
access by other operating-system users; they do not protect against a process
already running as the same user. On Windows, new and rewritten private files and development credential files
get an owner-only access list with inheritance turned off. A list that grants
anyone else is refused. This Mac did not apply that list under a second Windows
account. Development stores should therefore contain
separate, limited test credentials. File reads follow ordinary filesystem
semantics, so this store is not a defense against a hostile local account.

Environment-provided model keys are only used for the recognized built-in
connection IDs, provider kinds and exact default endpoint URLs. This reduces
the risk of forwarding an environment key to an edited destination.
Evidence: [credential selection](../crates/sovra-app/src/main.rs),
[storage and endpoint binding](../crates/sovra-providers/src/storage.rs).
Keychain storage protects persisted credentials; it does not imply encryption
of conversations, attachments or every application setting.

While a coding agent works, a second file per agent under `code/unfinished/` holds its
request, the steps that can change something, waiting messages and background results
not yet saved elsewhere. It has the same owner-only permissions as the saved
conversation, its size is limited, its text is never logged, and it is removed once the
turn is over and saved. An orderly quit keeps it, so the agent is offered **Carry on**
then too. One that cannot be read is kept and reported.
Evidence: [record files](../crates/sovra-runtime/src/code/store/unfinished.rs),
[what they hold](../crates/sovra-core/src/code/unfinished.rs).

After such an interruption, nothing that may already have happened repeats unasked.
The agent's first request afterwards ignores saved **Always allow** approvals and
allow rules for anything that changes something, asks the person each time, and still
applies deny rules and Plan mode; it ends only when a request ends well. Another
company's engine must be put in its mode that asks first, or the request is not sent.
An engine's own saved allow rules would still let a step run unasked in that mode, so
Claude is not sent the request while `.claude/settings.json` or
`.claude/settings.local.json` in the project or a folder above it, `~/.claude/settings.json`
or the computer-wide managed settings hold an allow rule, and OpenCode is not sent it
while one of its settings files says "allow" in a `permission` setting; a file that
can't be read counts as allowing. Codex's and Grok's own allow lists are not checked.
Commands, `` !`…` `` blocks and engines started for an agent carry
`SOVRA_RUN=<run id>:<agent id>`. On Linux the programs of a run that ended suddenly
are found by that mark in `/proc` (the person's own programs only), excluding this
Sovra and any other running Sovra (recognised by its program name as well as its path),
what started each and what each started. One is stopped only at the person's request,
after its mark and start time are read again, so a reused process number is not
signalled: the agent's note lists each by name, and **Stop it and carry on** or **Stop
it** sends exactly the programs shown. With each, only marked programs below it in its
own session are stopped, so a server it started that detached into a session of its
own (tmux's, gpg-agent) is left alone. Code's own terminal removes the mark. The mark is a search
key, not a secret: a program could set it, so only a dead run's programs are matched.
Evidence: [permissions](../crates/sovra-core/src/code/permissions.rs),
[leftovers](../crates/sovra-runtime/src/code/leftovers.rs),
[the offer in the window](../crates/sovra-ui/src/code_view/unfinished.rs).

**Native OAuth: good protocol building blocks.**
The shared callback listener binds IPv4 loopback on an ephemeral port. State
and PKCE verifier each use 32 bytes from the operating-system random source;
the challenge uses SHA-256 and URL-safe base64. Debug formatting excludes the
verifier and authorization URL. Request and header sizes, socket read time,
overall wait time and cancellation are bounded. The callback parser checks the
expected state before returning a grant. This reduces callback forgery and
intercepted authorization-code reuse. Duplicate state/code/error parameters are
also rejected. Google token exchange uses fixed HTTPS endpoints and refreshes
under a serialized lock; token freshness considers monotonic and wall clocks.
Microsoft persists a returned replacement refresh token before caching the new
access token. These controls reduce concurrency and stale-session mistakes;
they do not make vault persistence atomic across multiple keychain entries.
Sources: [Google token lifecycle](../crates/sovra-google/src/oauth.rs),
[Google session locking](../crates/sovra-google/src/lib.rs),
[Microsoft session persistence](../crates/sovra-microsoft/src/lib.rs).
Evidence: [native OAuth implementation](../crates/sovra-oauth/src/lib.rs).

*Current-checkout login and OAuth hardening:* Native Google App Sign-In now
refuses to silently merge into an existing local password account with the same
email, preventing unverified-email collisions. Its loopback OAuth callback
loops to read full headers (`\r\n\r\n`), rejects duplicate `code`/`state`/`error`
parameters, sends `Content-Length`, `Cache-Control: no-store`,
`Content-Security-Policy` and `Referrer-Policy: no-referrer`, and flushes and
shuts down the socket cleanly. Local password sign-in, password changes,
account deletion and local-encryption unlock enforce exponential backoff
throttling after 3 consecutive failed attempts (`1s → 2s → 4s → 8s → 15s`,
reset on success). Federated (`Advanced sign-in`) users are added to `accounts`
for walled Company Records pickers, companion subprocess calls are serialized,
`active_setup` is cleaned up across switches and sign-out, and failed sign-ins
no longer clear an active Alpha stats server session.
Evidence: [auth core](../crates/sovra-core/src/auth.rs),
[vault throttle](../crates/sovra-core/src/vault.rs),
[auth runtime](../crates/sovra-runtime/src/auth.rs).

**Coding permissions: useful application checks, with a significant trust boundary.**
Rules use the last matching configured rule. Saved approvals can resolve an
ask but cannot override a configured deny. Plan mode refuses edit actions
before rule evaluation. Parsed command reads and directory changes are checked
separately, so a command approval cannot automatically erase those requirements.
These are valuable controls against accidental or model-selected actions.
A call an open model writes as text becomes an ordinary call before these checks,
so it passes through all of them; one that is incomplete, introduced as an example, or
repeated from what the person wrote or a tool returned is left as text. Telling a quoted
call from a meant one is a judgement about text, so the permission check remains the control.

The inspected runtime passes `sandboxed: false` and refuses selection of Bypass
mode without an active OS sandbox. Do not interpret the existence of sandbox
fields or the WebAssembly plugin sandbox as proof that ordinary coding commands
are contained by an OS sandbox. Once an ordinary command is approved, its
program's behavior is a separate trust decision; command-text analysis cannot
establish all effects of arbitrary executables or scripts. Auto mode should not
be described as providing the same isolation as plugin WebAssembly.

**Auto mode asks for nothing.** At the person's request, Auto never shows an approval
card, for the native helper or for an outside engine, including in the careful request
after an interruption. Ask rules, saved approvals, outside-folder checks, the
risky-command analysis and unreadable commands all resolve to "run" in Auto, without a
sandbox. Only configured deny rules and a short catastrophic list refuse a step:
deleting or overwriting the home folder, the disk root or a whole system folder;
reading or sending places that hold passwords and keys (project `.docker`, `.kube`,
`.npmrc`, `credentials` and `secrets` paths excepted; uploads are judged by what a
command sends, not what it downloads); erasing a disk. Engine delete and move steps of
a whole place count as wiping it. Switching a session to Auto answers its open cards
with allow, and both the native dispatcher and the engine client recheck for a deny
after any answer before the step runs. The list is
pure text analysis over the parsed command and the launchers it can read
(`sh -c`, `sudo`, `xargs`, `find -exec`), so anything it cannot read (variables,
`eval "$X"`, inline interpreter code, a script file) runs; it guards against model
mistakes, not a determined adversary. Outside engines in Auto stay in their asking
mode so that each step still reaches this check, and Sovra answers allow-once without
a card. Messages from an Auto agent to another agent are not held for the person.
Evidence: [Auto's decision](../crates/sovra-core/src/code/permissions.rs),
[catastrophic list](../crates/sovra-core/src/code/catastrophe.rs),
[engine answers](../crates/sovra-runtime/src/code/engine.rs).
Evidence: [permission decisions](../crates/sovra-core/src/code/permissions.rs),
[runtime mode selection and shell blocks](../crates/sovra-runtime/src/code.rs).
The native tool dispatcher evaluates the request actions, refuses deny results,
and waits for an answer on ask decisions. It rechecks for a configured deny
after the approval wait. This supports the native-path claim;
it is not proof that external helper engines enforce identical policy.
Evidence: [tool dispatcher](../crates/sovra-runtime/src/code/turn.rs).

**Development control: authenticated local access with platform qualifications.**
The endpoint binds only to IPv4 loopback, uses a fresh 256-bit random token and
activation generation, and validates a bounded newline-delimited request before
dispatch. Authentication compares all bytes after checking length. A private
endpoint descriptor and an OS-held owner lock coordinate discovery; stale
endpoint cleanup avoids sending an old token to a subsequently reused port.
The composition root explicitly starts development access off in release builds,
even if a development preference was retained. These are strong defaults for a
powerful interface that can inspect and operate the UI.

The shared private-storage helper rejects symlinks and enforces owner-only
permission bits on Unix. On Windows the file receives an owner-only access
list with inheritance off, and a grant to anyone else is refused. A second
Windows account was not used in this review. Same-user malware remains outside
what filesystem permissions and a local bearer token can reliably stop.
Evidence: [connection](../crates/sovra-runtime/src/local_endpoint.rs),
[endpoint](../crates/sovra-runtime/src/development/endpoint.rs),
[private storage](../crates/sovra-runtime/src/private_storage.rs),
[startup policy](../crates/sovra-app/src/main.rs).

**One running copy: a private local connection with three words.**
The copy of Sovra that has a data folder open answers **show**, **status** and
**stop** on an IPv4 loopback port. It uses the same connection code as development
control: a fresh 256-bit token in an owner-only file, an OS-held lock, and silence
for a wrong token. A request may be 1 KiB, must arrive within 1 second and is
answered within 5 seconds, with at most 8 connections at once. Unlike development
control it is on in every build, so it is kept small. It cannot approve a step, send
a prompt, read a conversation or operate the screen. Status carries the version, the
program's path, whether its window is open or it is stopping, and counts, never an
agent's title. A program that runs as the same
person and reads the token can stop Sovra and its agents, as it could by ending the
process. Evidence: [connection](../crates/sovra-runtime/src/local_endpoint.rs),
[words](../crates/sovra-runtime/src/presence.rs).

**Work with no window.**
Closing the window while something runs leaves Sovra running with the access it
already had. It gives agents nothing new: a step that needs permission waits, and the
computer's notice about it has no buttons and only opens that agent. Phone
access that is on keeps Sovra running with no time limit, so paired phones can reach
this computer with no window open. They keep the same typed actions, allowing a step
included, and screen control is refused while no window is open. A password
typed but not sent is cleared when the person signs in or out with the window closed.
Plugin and screen pages end with the window, and so does listening through the
microphone. Because Sovra can be running unseen, the first close of each run asks,
later ones post a notice, and Settings shows what is running with one button to stop
it. If the computer does not show Sovra's notices, only opening Sovra or
`sovra --status` tells the person.
Evidence: [window life](../crates/sovra-ui/src/window_host.rs),
[notices](../crates/sovra-ui/src/system_notices.rs),
[tests](../crates/sovra-ui/tests/window_life.rs).
**Phone app distribution.** The desktop checks the latest stable public release
from one fixed GitHub repository per platform on request. It accepts the exact
Android APK asset path, the Sovra Google Play listing, or a supported Apple
distribution URL from the official publication record. The camera handoff
carries a public URL. The phone handles the install and pairing separately.

**Phone control: layered authorization and replay defenses.**
The optional computer name is a display label in the pairing code and authenticated Hello reply. Sovra stores it separately from the phone list. Clearing or changing it leaves the desktop key and permissions intact.

The runtime ties requests to the transport-reported peer and live activation.
The session guard requires the exact activation, connection session and next
sequence, refusing repeats, gaps and old sessions. It renews after 4096 requests
rather than retaining an unbounded replay ledger. UI mutations require an
observation revision; data queries share the sequence counter. Invalid requests
consume their admitted sequence, avoiding ambiguous reuse after rejection.

The macOS phone adapter adds unique-local IPv6 addresses of active point-to-point
interfaces to pairing and Hello address hints only for a matching listening socket.
This can expose a private interface address to someone who sees a pairing link or
to a paired phone. These extra hints are not added to the public lookup record.
The connection still verifies the paired identity.

Connection handling caps live connections at 32, applies handshake/read/reply
deadlines (closing silent pre-Hello connections after 10 seconds and duplicate
connections from the same device on Hello), and closes a connection after three
pairing/authorization refusals. When all slots are full, the oldest unpaired
connection is evicted first, then the oldest idle non-controller connection.
Atomic `send_chat` and `send_code` requests enforce the same session, sequence,
observation revision, invitation pause, and open-window checks as other UI
mutations, bounding text to 32 KiB without NUL bytes and routing through the
normal Chat and Code submit handlers. A text-only send refuses files staged
on the computer. Sending chat attachments requires the observed chat ID,
an explicit request for attachments and a ready draft in the open chat.
The actor separates paired and unpaired request budgets and rechecks authorization
for pending UI replies. These controls address several common remote-control
failure modes. Their presence does not establish that every rendered secret is
redacted or that every UI target is safe; see the UI observation limits below.

The optional computer name is visible in the pairing code and is only a
display label. Selecting a saved computer selects its pinned public key.
Anyone with the unlocked phone may switch to any computer still paired to it.

Pairing is a continuing trust grant. The runtime can restore listening for a
remembered phone after launch. During a new pairing invitation, UI controls pause,
but authorized record reads continue. Disconnect revokes only the selected device.
A remote disconnect takes its identity from the authenticated connection and
cannot name another phone. Removing the last phone also stops listening. A compromised
paired phone is a materially different threat from an unauthenticated network
peer. The transport uses iroh endpoints restricted to the remote-control ALPN,
obtains peer identity from the established connection, and bounds request and
response reads. Pairing storage takes an owner lock and rejects a damaged
allowlist instead of enabling access. Evidence:
[remote transport](../crates/sovra-mesh/src/remote.rs),
[pairing storage](../crates/sovra-runtime/src/remote_control/storage.rs).
Evidence: [remote actor](../crates/sovra-runtime/src/remote_control.rs),
[connection worker](../crates/sovra-runtime/src/remote_control/worker.rs),
[session validation and regression tests](../crates/sovra-core/src/remote_control/session.rs).
The tests cited here were inspected, not executed during this review yet.

*Current-checkout lock and sign-out gating:* Startup does not load workspace
data or allow paired-phone remote control while Sovra is locked or signed out.
Locking the local encryption vault or signing out updates `WorkspaceAccessGate`
and immediately pauses paired-phone remote control (`"Sovra is locked on this
computer."` / requiring local unlock and sign-in), while clearing visible UI
workspace state from memory and hiding workspace titlebar/statusbar controls on
the Login and Unlock screens.
Evidence: [vault runtime and access gate](../crates/sovra-runtime/src/vault.rs),
[remote control gating](../crates/sovra-runtime/src/remote_control.rs),
[remote UI guard](../crates/sovra-ui/src/remote_control_view.rs).

**Plugin network boundary and timeout qualification.**
The inspected plugin HTTP client requires HTTPS, refuses redirects, disables
system proxies and installs a dedicated public-address DNS resolver. It sets a
15-second request timeout and 10-second connection timeout. Workspace calls bind
the grant to the installed package checksum and declared tool, permit only two
concurrent workspace tools, and retain the semaphore permit inside the blocking
worker. Those are substantive restrictions beyond model instructions.

The runtime waits at most 60 seconds for the blocking plugin call and gives its
network gate that deadline. When that wait expires, the caller receives the
timeout and a result that arrives later is not reported as success. The wait
does not itself kill an already-running blocking worker at that instant. Fuel
still bounds the guest. A targeted regression covers a start that is already
past the budget and a join that must not return a late success.
Evidence: [plugin runtime](../crates/sovra-runtime/src/plugins/code.rs).

**Data at rest and logs: baseline plaintext storage and current-checkout opt-in encryption (`SVE1`).**
In the 0.12.1 baseline, the memory adapter opened an embedded SurrealKV
directory without application-level encryption, and `logs/` had no explicit
owner-only directory permission or secret-redaction filter. The adapter's
remote URL variant still does not wire remote authentication; this is not
evidence that the desktop exposes a database server, and it remains unsuitable
as an authenticated remote store.
Evidence: [store configuration](../crates/sovra-store-surreal/src/lib.rs).

*Current-checkout update — opt-in local data encryption (`SVE1`) and log
directory permissions:* Users can now opt into local data encryption during
first-time account setup or under **Settings → Account & security**
(`/encryption`, `/security`, `/local-encryption`). It uses envelope encryption:
a random 256-bit DEK held in zeroized RAM (`zeroize`) and wiped on Lock or
quit, per-store BLAKE3 KDF domain-separated subkeys (`sovra-local-v1:<domain>`),
AES-256-GCM with 96-bit random nonces (single-shot ≤64 KiB and 64 KiB chunked
streaming with chunk-index and final-chunk AAD binding), Argon2id passphrase
KEK (`m = 64 MiB`, `t = 3`, `p = 1`, 16-byte random salt) in owner-only
`vault.json` (`0600` on Unix / owner-only DACL on Windows), and an independent
160-bit Crockford Base32 one-time recovery key (regenerable in Settings).
The default unlock mode asks for the passphrase on every launch; optional OS
keychain auto-unlock is unavailable in `SOVRA_DEV=1` debug launches so
plaintext `dev-credentials/` is never used for vault keys.

When enabled, `SurrealStore` runs in memory via `kv-mem` while unlocked and
persists atomically to `memory/memory.sve1` (zero plaintext SurrealKV files on
disk while encrypted, preserving BM25 and HNSW vector search), alongside
encrypted `attachments/`, `code/snapshots/`, `code/` sessions/conversations/
`unfinished/`, `schedules.json`, `notifications/`, `models/connections.json`,
`connected-services/services.json`, `storage/places.json`,
`terminal/settings.json`, `remote-control/phones.json`, `plugins/`, and
`groups/` (each group record in `groups.db` is one sealed blob while
encryption is on, the plain tables are removed, and the database file is
rewritten so those names are not left in free space or the write-ahead log;
if SQLite cannot be opened, the `group*.json` files are encrypted instead). Turning encryption
on or off migrates covered stores atomically
without a restart; on SSDs/copy-on-write filesystems, deleting prior plaintext
files after enabling encryption later does not guarantee physical erasure of
old blocks. Public downloaded AI weights (`laya/`, `training/tune/models/`,
`voice/installed/`, `screen-packages/`), external-process stores
(`chrome-profile`, `local-databases/mysql`, `local-databases/sqlite`,
`whatsapp/session.sqlite`, `file-index/`), training runs, project recordings,
ephemeral IPC files (`running/`, `development-control/`, `bug-reports/`),
`logs/`, and external project folders (`~/Sovra Projects`) stay outside `SVE1`.
`sovra --code-headless` refuses to run against an encrypted profile, and local
accounts still share one workspace profile per OS user.
Evidence: [vault core](../crates/sovra-core/src/vault.rs),
[vault cipher and manifest](../crates/sovra-providers/src/vault.rs),
[vault runtime](../crates/sovra-runtime/src/vault.rs),
[encrypted Surreal store](../crates/sovra-store-surreal/src/encrypted.rs).

Logging retains at most 14 daily files and defaults to info in release builds,
with more verbose development logging and a `RUST_LOG` override. In the current
checkout, `logs/` is tightened to `0700` on Unix, but the logging initializer
still does not implement a universal secret-redaction filter. Individual call
sites must avoid sensitive fields. Plugin debug logging can contain
guest-supplied text, so logs deserve review before sharing. File-count
retention is not a strict byte budget or a promise that a record disappears
exactly fourteen days later.
Evidence: [logging setup](../crates/sovra-app/src/logging.rs),
[plugin log host function](../crates/sovra-wasm/src/lib.rs).

**Model endpoints: plain HTTP stays on this computer.**
`validate_connection` accepts plain HTTP only for `localhost`, a name ending in
`.localhost`, or a literal loopback address. Online storage uses the same rule,
including a server on a home or office network. Embedded URL credentials, query
strings, and fragments stay rejected. A remote plain-HTTP endpoint is refused
so prompts and keys are not sent in the clear.
Evidence: [model connection validation](../crates/sovra-providers/src/connection.rs),
[storage addresses](../crates/sovra-core/src/storage.rs).

**Connected services: do not generalize the plugin network sandbox.**
The MCP HTTP client refuses redirects and sets request/connect deadlines.
A sign-in host name is resolved before use. Every address is classified, and a
private, link-local, or loopback answer is refused unless it is the address
already typed. The fetch connects only to those checked addresses, so a later
lookup cannot move it. Local MCP programs are a separate limit, below.
Evidence: [MCP endpoint policy](../crates/sovra-runtime/src/mcp/endpoints.rs),
[MCP client](../crates/sovra-runtime/src/mcp.rs).
Local MCP programs launch as child processes with kill-on-drop; that lifecycle
control is not a WebAssembly or operating-system sandbox. Their publisher and
executable require trust. Evidence: [program transport](../crates/sovra-runtime/src/mcp/programs.rs).

**Supply chain and releases: useful gates with accepted residual risk.**
Workspace code forbids unsafe Rust. This does not forbid unsafe implementation
inside dependencies or native libraries. `deny.toml` rejects unknown registries,
unknown Git sources, wildcard versions and yanked dependencies, while retaining
explicit advisory exceptions with stated rationales. Those rationales are
repository assertions requiring periodic revalidation against the release
platform graphs and reachable inputs; a passing deny gate does not mean zero
known advisories. No advisory exploitability determination is made here solely
from an ignore entry.
Evidence: [workspace lints](../Cargo.toml), [dependency policy](../deny.toml),
local `cargo xtask ci`.

Binary publishing is paused, and the release workflow has no push or tag
trigger. Previously published installers remain available and are not changed;
verify their signatures separately when using one. Current source changes are
built by users from this repository. The paused Apple Silicon workflow targets a
self-hosted runner. An update rehearsal would use a disposable runner on a
manual run from `main`, since Sovra uses the runner account's home. Evidence: [source version procedure](releasing.md).

**AI-specific threat model.**
A malicious document, repository instruction, retrieved fact or tool response
can influence the model to request an inappropriate action. Model instructions
are not an authorization boundary; deterministic permission checks, limited
credentials and isolation determine the consequence. Retrieval and fine-tuning
do not eliminate this class of risk. This review must assess each tool's actual
authorization path rather than assume that a careful system prompt protects it.
See [OWASP prompt-injection guidance](https://genai.owasp.org/llmrisk/llm01-prompt-injection/).
The loopback/PKCE OAuth design discussed above uses building blocks described in
[RFC 8252](https://www.rfc-editor.org/rfc/rfc8252); this is not a claim of complete
protocol conformance across every provider.

**Files and model downloads: bounded parsing and integrity checks help.**
The attachment reader bounds encoded bytes, extracted text, media counts and
image allocations/dimensions. Archive traversal operates in memory; member
names do not become extraction paths. A shared expanded-byte budget limits
nested extraction, and ordinary attachment traversal caps entry counts. Indexed
reading uses different budgets, so attachment limits must not be advertised as
universal indexing limits. Parser dependencies remain an attack surface even
when the surrounding Rust code is safe.
Evidence: [file reader](../crates/sovra-files/src/lib.rs),
[archive traversal](../crates/sovra-files/src/archives.rs).

Training model downloads carry pinned byte counts and SHA-256 values into the
shared downloader, which verifies the digest before finalizing the file.
The later readiness check verifies the revision marker and sizes, rather than
rehashing all contents. Download integrity therefore does not establish ongoing
protection from a same-user attacker modifying a cached file without changing
its size. Training on private records can also carry information into the
resulting model; model files and training datasets deserve the same access and
sharing controls as their sources.
Evidence: [verified downloader](../crates/sovra-runtime/src/download.rs),
[training model readiness](../crates/sovra-runtime/src/training/tune/download.rs).

**Messaging: approvals have explicit exceptions.**
Messaging access binds callers to a session and turn. Channel-originated sessions
are refused the generic messaging accessor, reducing a direct route from inbound
messages to arbitrary outbound messaging tools. Read results explicitly label
message content untrusted. The send actor distinguishes not-sent, unconfirmed,
and refused outcomes; an ambiguous lost send is not blindly repeated.

A trusted recipient can receive a limited number of sends per turn without
review; UI-prepared drafts still require review. Confirmed scheduled jobs also
send without a new review at execution time. Thus “every message requires a
fresh confirmation” would be inaccurate. Trusting a chat and scheduling a send
are security-relevant grants, especially when external message text enters
model context. The recipient's service and devices also hold their own copies;
local deletion cannot revoke a delivered message.
Evidence: [messaging authorization and delivery](../crates/sovra-runtime/src/connections/messaging.rs).

**Group discovery.** Local multicast can be unavailable at startup or stop
delivering announcements later. Switching to an explicit invite uses the
existing invitation checks and transport policy. It does not scan the subnet,
publish the pairing code or enable a relay in local-only mode. Relay-only
mode does not start group multicast discovery.
See [Groups](groups.md#start-or-join).

**Groups: content encryption with explicit history-sharing semantics.**
The mesh cipher uses AES-256-GCM with random 96-bit nonces for lane content,
and binds authenticated data to group/lane/key/author context supplied by core.
Device-key sealing uses ephemeral X25519 agreement with a domain-separated
SHA-256 derivation, rejects all-zero shared secrets, and excludes secret material
from Debug output. These are substantive cryptographic controls; this review
has not independently audited the protocol or established forward secrecy.
Evidence: [mesh cipher](../crates/sovra-mesh/src/cipher.rs).

Core's lane-key policy evaluates write, admin, and department authority against
causal membership checkpoints (`membership_heads`) so demotions never rewrite
past history, former-admin redactions never resurrect, and removed devices
cannot redact future shares. Detached ciphertext blobs (`groups/blobs/`) are
purged from disk upon `Redact` / `Erase` while retaining the signed tombstone
header (`AuditEvent::Purged`). Single-use `InviteId`s deduplicate concurrent
backup-admin invite redemptions, same-room 6-digit pairing uses a CPace PAKE
exchange bound to both peer keys, and audit origins are scoped by
`(GroupId, DeviceId)` to prevent multi-group self-forks. Borrowed AI turns
(`AdkHarness::through_group`) disable tools and strip personal profile, private
memory recall, indexed files, and other groups' notes before leaving the
machine, with a concurrency cap (`MAX_CONCURRENT_BORROWED_JOBS = 2`) on the
lending peer. Removal still cannot erase plaintext already received or saved
outside the group store. Evidence:
[lane-key policy](../crates/sovra-core/src/group/lane_keys.rs),
[SQLite and blob store](../crates/sovra-mesh/src/sqlite_store.rs),
[borrowed AI isolation](../crates/sovra-adk/src/group_work.rs).

**UI observation, voice and connected accounts.**
Development inspection omits native input values to avoid disclosing passwords
or keys through accessibility values. Screenshots use the rendered window image,
so visible sensitive text remains visible to an authorized viewer. Omitting
input values is not screenshot redaction. Evidence:
[UI control implementation](../crates/sovra-ui/src/development_view.rs).

GitHub's configured device-flow scopes are `repo read:org`, which represent a
broad repository/account trust grant; a narrow pasted token should be preferred
where it can satisfy the task. Google and Microsoft build requests from selected
services and track returned grants, but individual service scope breadth still
matters. Token storage cannot reduce privileges already granted by the provider.
Evidence: [GitHub scopes](../crates/sovra-core/src/github.rs),
[Google adapter](../crates/sovra-google/src/lib.rs),
[Microsoft adapter](../crates/sovra-microsoft/src/lib.rs).

The local database setup creates a database in the app profile and enables its
built-in MCP server. The tools read, add, edit, archive and restore bounded
records. They accept named fields and list names. MySQL uses fixed SQL and
an account limited to reading and writing records and their archive flags. MySQL starts from pinned Oracle and Debian
packages with digest checks, under the desktop user's account over a private
Unix socket. The files rely on local filesystem protections. MCP results can
reach the selected chat model. [Storage on this computer](local-storage.md).

Online storage accepts plain HTTP only for a service on this computer.
A home or office server has to use HTTPS. It describes
separate permission to save and confirmation before replacement. Treat those
as capability-specific rules, not a universal guarantee against accidental
sharing. Native voice is another distinct trust boundary: its documented
speech executable receives one-shot read-aloud text as a process argument,
visible to software with process-list access. A resident speaker, when the
installed library can stay loaded, receives that text on its input instead.
The enabled Say package contributes two fixed native shortcuts. The host
recognizes its public repository and catalog source, and verifies the two
skills and settings in a local copy before activating it. The host owns audio access and validates the repository's voice and
speed choices. Say text follows the same local synthesis path.
Its local processing helps avoid sending
raw audio to a speech provider, while subsequently sent transcripts still go
to the selected chat model. These points are documented behavior, not live
verification in this review. Sources: [online storage](online-storage.md),
[voice privacy](voice.md).

**Priorities for improvement and verification.**

| Priority | Finding or risk | Recommended action | Evidence needed to close |
| --- | --- | --- | --- |
| High when used remotely | Plain HTTP is only for this computer | Keep refusing every other plain-HTTP server | Regressions cover localhost, loopback, and a refused home-network address |
| High for hostile code | Ordinary coding/MCP programs are trusted native processes | Provide real OS isolation or clearly scope execution to trusted projects | Platform escape and denied-access tests |
| High while binaries are paused | Existing installers remain on the old feed; new source changes are not delivered as packages | Users build current source; resume signed packages only after complete platform verification | Local source build and, if binary distribution resumes, signature logs from every platform |
| Medium, exposure-dependent | Windows private files get an owner-only access list with inheritance off | Keep refusing a grant to anyone else | The access-list decision is tested. A second Windows account was not used |
| Medium | A sign-in name is resolved before the browser opens | Keep refusing a private, link-local, or loopback answer unless it is the typed address | Injected answers cover 127.0.0.1, a private address, and 169.254.169.254 |
| Medium, availability | A plugin that runs out of time is reported as too slow | Keep the startup clock, and do not treat a late join as success | Regressions cover a slow start and a late join. The blocking worker is not killed at that instant |
| Medium, confidentiality | Opt-in `SVE1` local encryption and Unix `0700` `logs/` dir are now in place; encryption is off by default, external-process stores and logs stay outside `SVE1`, logs lack universal redaction, and cached models rely on size/revision checks | Keep clear disclosure of what `SVE1` covers, consider log redaction, and keep integrity checks current | Vault round-trip/lock-gating, filesystem, and log-content tests |
| Ongoing | Dependencies include explicit advisory exceptions | Revalidate reachability and remove exceptions as fixes become usable | Current platform dependency graphs and advisory review |

The priorities describe deployment consequences, not CVSS scores or confirmed
remote exploits. Plain HTTP, Windows file access, sign-in names, plugin time,
and release upload are stated as they behave now. A second Windows account was
not used, and same-user malware is still outside what a file access list stops.
Keep development access off when
unneeded, disconnect lost phones, review trusted recipients and scheduled sends,
use limited service credentials, and protect the host and its backups. Those
steps reduce exposure without implying they repair the implementation gaps.

**Project files and plugin provenance.**
Native project-file operations use a cap-std directory capability for reads and
writes, with bounded search and snapshot sizes. This is a useful path boundary
for those APIs, distinct from an approved shell program's ambient access.
Rewind snapshots also retain old content, including potentially sensitive files;
a reversible edit is not secure erasure. Evidence:
[project file adapter](../crates/sovra-files/src/project.rs).

Plugin package parsing verifies the exact downloaded bytes against the catalog
SHA-256 and binds code approval to the installed package checksum. This prevents
an unchanged approval from silently describing different bytes. A checksum
provided by the same publisher as the package does not authenticate an honest
publisher: a compromised catalog can publish both malicious bytes and their
correct digest. Repository revision pinning helps reproducibility, while the
chosen repository remains a trust decision. Evidence:
[plugin validation](../crates/sovra-core/src/plugins.rs),
[plugin distribution contract](plugins.md).

**Generated websites: source viewing, browser execution and builds differ.**
The native source view does not execute generated JavaScript. Static hosting
serves an in-memory snapshot on loopback and validates the Host header against
its own localhost address/port. Browser previews can nevertheless execute
JavaScript and make outbound requests. Treat opening generated content as a
trust decision rather than assuming that loopback hosting makes its behavior
safe.

Framework projects also introduce native build execution. The project runner
requires terminal access and invokes npm installation and the project's build
command through the terminal executor. `--ignore-scripts` reduces automatic
package lifecycle execution; explicitly invoking `npm run build` still runs
the selected build script. This is outside the WebAssembly plugin sandbox.
Evidence: [static hosting](../crates/sovra-runtime/src/artifacts/hosting.rs),
[framework builds](../crates/sovra-runtime/src/artifacts/project.rs),
[website behavior](teams-and-artifacts.md).

**Where sensitive information crosses a boundary.**

| Activity | Boundary | Practical implication |
| --- | --- | --- |
| Send to a hosted model | Computer → selected provider | Relevant prompt/context leaves the computer; provider policy matters |
| Use a local model | App → configured local server | Avoids a hosted inference destination, but other enabled tools may still use the network |
| Call a connected tool | App → external service or local process | Its credentials and implementation define additional access |
| Enable plugin network access | WebAssembly → approved destinations | Sandboxing does not prevent disclosure to a destination deliberately allowed |
| Ask for mined patterns | Plugin → local activity recorded for that plugin | The answer is measures and status for that plugin's own in-scope activity, including groups, unusual steps, recurrence, change, out-of-date steps, and flow. Raw records, other plugins, and excluded activity are not returned. Discovery stays on this computer |
| Pair a phone | Desktop → authenticated device | Device trust includes authorized observations, record reads, chunked client-local media streaming via `DataQuery::Media` over E2E-encrypted Iroh QUIC (relays observe size/timing only; no LAN HTTP server), and answering waiting terminal and messaging cards, only with a choice that card offers |
| Share group content | Local records → authorized member devices | Previously received data cannot be recalled by removing membership |
| Train or export a model | Source records → model artifact | Treat resulting artifacts as potentially sensitive |
| Browse a website in Chrome | Request → separate Chrome profile → page text to the model; bounded viewport screenshots saved locally for chat and paired phones (never sent to the model) | No per-page confirmation; screenshots skipped on visible payment or filled password fields; a local debugging port stays open with the window ([Chrome](plugins.md#chrome)) |
| Open/build a website | Source → browser or native build tools | Browser requests and native build scripts have different permissions |

**Review coverage and evidence limits.**
The source review covered credential selection/storage, native OAuth, native
coding permissions and project IO, WebAssembly execution and networking,
MCP endpoints/processes, development and phone control, local memory/logging,
file parsing, downloads/training caches, messaging, group encryption, provider
connections, dependency policy and release configuration. Voice and online
storage include explicitly identified documentation-based observations.

No live exploitation, provider-account mutation, binary signature verification,
cross-platform ACL test, cryptographic protocol audit or exhaustive dependency
reachability analysis was performed. No app was launched for this documentation
change. Existing regression tests were inspected as implementation evidence;
they are not reported as passed without execution. The recommended validation
items are follow-up engineering work, not proof of currently exploitable flaws.

Verification: local source links resolve and `git diff --check` passed.
The full repository CI suite was not run for this documentation-only assessment:
the shared machine lacked sufficient free disk to start the queued check.
No test pass, live security validation or release-status verdict is claimed.

### Code progress pictures

The paired phone can read previews for its authorized Code session through the existing
authenticated result transfer. Sovra builds each preview itself from visible
project files recorded by Code’s successful writes, read through its confined
file reader. The coding helper is not told about previews and is never asked to
capture one, so a preview runs no command, writes no file and adds no approval.
Each agent keeps one preview entry that later frames replace.
The phone can display these offline from the development server. Each update
requires the result ID, session and current version to fetch its contents.

### Projects

Typing a file or folder path into the project chat opens a local review.
The user must confirm the path and project on the computer before scanning.
The project reader checks source membership and its switch before showing
notes or indexed text. Changing the source invalidates an open reading.

The owner's Knowledge map and search include active project records, such as
meeting notes and board cards. This local view does not grant another chat,
a group or a model access to project documents.

Explicit project chat commands can change notes, meetings, reminders, board
cards and enabled sources within the active project. Linking a note copies
its current text into the meeting. Later changes to the source do not revoke
that copy. Group sharing still requires review and a separate send.

The desktop Record panel requires a local start action. Paired remote input
cannot start recording. Closing the window stops capture and saves the
recording, even if other tasks continue in the background. Discard
confirmation applies to the current recording only.
Development mode grants trusted local automation
access to desktop controls. The app uses the existing audio device adapter
or runs the installed FFmpeg executable with fixed capture arguments. Use
a trusted installation and executable search path. Screen and output capture
can include other applications, alerts and private information. Recordings
are local, unencrypted media in a separate per-project directory. They are
not added to the index, sent to a model or included in a project share by
the recorder. Local programs with file access can still read them.

A paired phone with control access can open project chats and read the
personal library, including active project notes, indexed text, folder listings
and meeting notes. Recording metadata includes the project, type, time and size
(`recording_name`, `recorded_at_ms`, `mime`, `media_kind`, `size_bytes`).
`DataQuery::LibraryItem` still refuses `"recording"` as a text-reader query.
To play a recording or view a file on the phone, the phone requests bounded
512 KiB chunks via `DataQuery::Media` over the authenticated, end-to-end
encrypted Iroh QUIC connection (never an unauthenticated LAN HTTP server;
relays observe traffic size and timing only) and plays or displays it locally
on the phone. Remote phone input never triggers the computer's speakers, media
players, or desktop browser windows. The library and media queries accept
opaque, scoped IDs instead of filesystem paths. For every read, Sovra checks
active-project membership before and after reading, validates generated
recording names with `SavedRecording::parse_name`, opens files with
`O_NOFOLLOW`, requires regular non-executable files with `nlink == 1`, validates
container magic bytes (`RIFF..WAVE..data` or EBML), checks any supplied
`version_ms`, enforces `offset <= len`, bounds each response to 512 KiB, and
excludes soft-deleted artifacts and chats.
A paired phone can also change document links. The apps ask before confirming
the change, and the computer checks the project revision and item timestamp.
This grants access to future edits until the link is removed.

The desktop Artifacts library and inline chat cards list recordings by project
without adding them to search indexes, AI audio uploads or context, or group
shares. On desktop, WAV audio plays inline through the app's streaming
`AudioPlaybackDevice` after the same project, `SavedRecording::parse_name`,
`O_NOFOLLOW`, regular non-executable `nlink == 1`, and container magic-byte
checks; **Show in chat** presents an authorized item as an inline card.
Agent tools `list_viewable_items` and `show_in_chat` expose recording metadata
only (never raw audio bytes). `render_image` rejects arbitrary local filesystem
paths. HTML, SVG, and Mermaid remain previewed as source on desktop (never
executed in-app), and `ArtifactKind::Screen` remains confined to the sealed
plugin browser.

Confirming **Add to project** lets that project's chats read the current saved
document and future edits. This grants no access to the source conversation,
older versions or other documents. Removing a link leaves prior replies and
any independent access through a project chat intact. The link does not
publish the document to a group.

A [project](projects.md) limits what Sovra's own look-ups may return in a chat.
For chat retrieval, files, notes, folders and details learned in a project are
restricted to its chats, unless the folder is also connected in
**Knowledge**. The runtime checks this on every read, in `sovra-core` rules that do not
depend on the AI's instructions. If the saved projects cannot be read, look-ups are
refused. Deleting a project keeps its contents held back until it is restored; it does
not erase them.

This is a boundary between one person's own chats, not between people using the same
computer. Approved terminal commands, plugins and connected services are not limited by
it, and anyone who can read the data folder can read the copied files there. What a chat
looks up is still sent to the AI that chat uses.

The selected AI receives a bounded project inventory including enabled source names,
active cards, recent meeting excerpts, coding workspace names and excerpts of saved work from the project's
chats and linked documents. A coding link grants no file or terminal access. Project tools check current
membership and board revision. Chat can add and move cards. A dedicated document
question such as `Ask files: What is due?` in ordinary project chat uses a fresh
session with only scoped file readers. Sovra rechecks the source version and access
before appending indexed references. Saved replies and paired phones retain the text
and references even after access changes. References do not verify an AI's reasoning.

An authenticated paired phone can list projects and meetings, read a selected
meeting and save notes and actions. Each save checks the meeting revision.
Action detection runs locally. A project chat can read that project's meeting
notes, while document-only lookups exclude them. The bell and system alerts
may show project names, to-do titles and times on paired or locked devices.
Meeting records stay out of Group copies. Selected cards can include meeting
titles and actions, and selected chats and saved work can quote notes.

Sharing sends one reviewed text copy (or, in **Live Sync** mode, causal
`ProjectSyncBody` deltas for board cards, notes, meetings, and attached shared
files) to the selected group, circle, or person. Static snapshot preview pages
hold up to 6,000 bytes and the whole copy up to 512 KB, omitting file contents,
local paths, coding links, and remembered details. Sovra rechecks membership,
causal authority (`membership_heads`), permission, recipient, and previous
version under the group write lock. Borrowed AI turns (`AdkHarness::through_group`)
disable tools and exclude `about_you`, personal memories, indexed files, and
other groups' notes from requests sent to lending peers.

### Interactive project terminal

[Terminal](code-tab.md#project-terminal) uses the existing local
[pseudo-terminal](../crates/sovra-runtime/src/code/console.rs). A project-only
request is checked against the current known project. A session selects its
own checkout. Both open a real shell with the host account's environment and
permissions. The working directory is a starting point, never a sandbox.
The full tab guards against remote input and marks the page private for
paired phone inspection. Development MCP retains its existing local input
permissions. It gains no command execution endpoint.

### A project's page in Code

[Run](code-tab.md#see-your-project-running) crosses two boundaries. It starts a
project's command, and it renders a page that project controls.

**Starting.** [`run_plan`](../crates/sovra-core/src/code/live_output.rs) derives the command
from the lock file and a script name of `package.json`. The person's press carries the plan
they read, and the [runtime](../crates/sovra-runtime/src/code/live_output.rs) works it
out again and refuses a different one. No helper approval card is involved, and no
catastrophe list applies: the command is a script the project wrote, running unsandboxed
with the host account's environment. Install scripts of packages run too. A paired phone's
press is sent to the helper instead. The program runs in a
[pseudo-terminal](../crates/sovra-runtime/src/code/console.rs) of the session. Stop,
archive, removal of the copy and quitting end its whole process group; a program that
deliberately leaves its group is not followed.

**Finding the address.** Terminal output and helper replies are untrusted text. Only `http`
and `https` with a loopback host and an explicit port are read. Requests use no proxy and
follow no redirect. Words alone cannot choose a request:

- For an address nobody pressed Run for, the check asks `GET /` of that server and never
  sends the path or query from the text. A server that gives nothing is asked again after
  0.4, 0.8, 1.6 and 3.2 seconds, then every 5, for two minutes after it was last named. One
  that answers but is not shown is left alone for two minutes.
- Such a page opens by itself only at `/`, with no query and no fragment. Anything more waits
  for a press on a button that names the whole address (cut after 160 characters), also
  when the pane is open already. One press opens it once: after the server went away, it is
  asked for again.
- What a start prints after the person pressed Run is asked and opened whole, with waits of
  at most 2 seconds between checks. The person approved that command.

A hostile text can still make Sovra ask the first page of another service listening on this
computer, and show it: in the pane, with its address in the heading, without cookies or a
sign-in. A service that acts on `GET /` is not protected by this.

**Showing.** The [host](../crates/sovra-ui/src/code_view/live_output/page.rs) sets no message
handler, so the web engine gets no bridge object, and it injects no script. It is
incognito, denies permissions, downloads and new windows, and has developer tools off in
every build. Navigation is checked against loopback. An outside link becomes a question in
native controls, since the web engines do not say reliably whether a person clicked. The
check covers frames too with WebKit (macOS, Linux); WebView2 on Windows reports only the
page itself, so frames from other sites load there. Limits that remain: the page's own
requests can reach the internet and other local services as in any browser, subject to
their own cross-origin rules. The plugin and screen
[policy](../crates/sovra-ui/src/plugin_workspace.rs) is not shared; only the code that places
a native view is.

**Serving files.** A plain `index.html` is served by a
[loopback server](../crates/sovra-runtime/src/code/live_output/files.rs) on a random port. It
answers `GET` and `HEAD`, checks the `Host` header against DNS rebinding, resolves links and
refuses anything outside the folder or hidden, and forbids other sites from embedding
the files. Any local program can read the folder through it while it runs.

### External terminal sessions

[Discovery](../crates/sovra-runtime/src/code/terminal_agents/discovery.rs)
examines same-user processes via Linux `/proc` or macOS `ps` and `lsof`.
Arguments, paths and Git worktree metadata can be read before a project matches.
Linux also checks Claude session records against process ID, start time and
folder. Matching includes known, visible projects even when another project
is selected. The rows are transient. Process names and session files are
hints. A same-user program can imitate them.

The native overview reads bounded portions of local provider files.
These include Claude project and session records, Grok summaries and events,
Codex thread indexes, Antigravity conversation summaries and presence locks,
the OpenCode session database and Gemini CLI session headers. SQLite queries
use read-only connections. The [adapters](../crates/sovra-runtime/src/code/terminal_agents/)
select titles, identifiers, times, locations and activity cues. A title can
contain personal information even after checks for common secrets. No
provider shell, remote connection or message is triggered by opening a row.
A selected session loads recent public messages and tool activity into memory.
Filtering common secret patterns is a precaution. It cannot guarantee that
private text is absent. A saved record alone cannot authorize a decision.

[Delivery](../crates/sovra-runtime/src/code/terminal_agents/delivery.rs)
uses a selected local session ID. Codex receives message text in process
arguments and a request to resume. Other supported adapters must accept
`session/load` for that session before a prompt can be sent. These helpers
run as the current user with their own permissions, project configuration
and network access. They can act without asking Sovra. A request during
a resumed turn may use an explicit one-time permission only. A refusal
to load never falls back to a fresh session. No keystrokes go to a terminal.

A paired phone may see basic live row metadata through window inspection.
[Window control](../crates/sovra-ui/src/remote_control_view.rs) blocks access
while private session rows or approval details are displayed. Development
MCP remains privileged.

On Linux, confirming **Connect** registers the current Sovra executable in
the helper's account-wide settings. **Disconnect** removes the matching entry.
[Settings edits](../crates/sovra-core/src/code/terminal_agents/settings.rs)
rewrite JSON and refuse duplicate keys and conflicting Sovra registrations.
The default paths are `~/.claude/settings.json`, `~/.codex/hooks.json` and
`~/.gemini/config/hooks.json`. Absolute `CLAUDE_CONFIG_DIR` and `CODEX_HOME`
override the first two directories. Protect the executable and its path.
Disconnect before changing builds.

The [local bridge](../crates/sovra-runtime/src/code/terminal_agents/bridge.rs)
checks peer user ID and executable identity on a private Unix socket. Hook
events up to 64 KiB may reach the bridge before project filtering. It requires
a matching provider, working folder and terminal ancestor. For a shared Codex
service it requires one matching terminal. [Request checks](../crates/sovra-core/src/code/terminal_agents/hooks.rs)
defer oversized arguments and common credential patterns. Other secrets may
still appear in the review. A random request ID binds one decision to the
waiting connection. No standing grant is created.

Claude Code and Codex send `PermissionRequest`. Antigravity's `PreToolUse`
covers `run_command`, including calls it would normally allow. **Allow once**
returns `auto_approve` for that call subject to explicit rules. An ambiguous
match, disconnection or 90-second timeout yields no decision. This leaves
the provider's policy in force and cannot guarantee a prompt.

### Many coding agents

Agents started through Sovra can list others it started in the same project and
send them short messages. External terminal sessions are excluded from this
exchange and the project notes below.
Each agent's connection to Sovra's local tool server has its own secret, so the sender
is known and cannot be claimed. A message is labelled as another agent's words and never
as the person's approval. It stays inside one project, cannot wake an agent the person
stopped, and is held for the person when the receiver may do more without asking than
the sender. Counts limit how many are sent between two of the person's own requests.
The label is a convention the receiving model reads, not an enforced barrier: an agent
can still be persuaded by what another one writes, within its own permission mode.

With every request, each agent is also given a note about the other agents on the same
project: name, state, the start of its first request, plan items, the start of its
latest reply, changed file names and whether it works in the same folder. This reaches
every agent Sovra started on the project without anyone sending it, including one that may act
without asking, and it is not held for the person. So one agent's request and reply
text reach the other agents' models, and the outside programs' providers with them.
Sovra bounds each piece (500 characters of the request, 6 KB for the note, 6 agents),
puts it on one line, removes control and hidden characters, turns double quotation
marks into single ones, puts every piece another agent chose (its name, words, file
names and branch name) inside quotation marks, and labels the note as information from Sovra, not an instruction, not from the person and
not permission. That is the same kind of label as on a message, not an enforced
barrier. The note never crosses projects and grants nothing: each agent's own
permission mode still decides every step.
A session's own copy (a Git worktree) keeps edits apart. It is not a sandbox.
When an agent's work can't be brought into the project because the project folder has
unsaved changes in the same files, **Save these changes** saves exactly the files the
person was shown by name, and only after they agreed: one local step in the project's
own history, without the person's hooks or signing. A paired phone can do it only after
its person confirmed the same question, naming the same files, and only when every file
name shows exactly as it would be saved; the computer refuses any other list, so a phone
never saves more than the window would. It is
refused while an agent works in the project folder itself, or when the unsaved files
are no longer the ones shown. **Ask this session to fit its work to the project** and **Update this copy
from the project** send a fixed request written by Sovra, labelled as from Sovra and not
the person; the agent's own permission mode still decides each step it takes.
**Bring into project** never replaces a file the project leaves out of its history
(such as a settings file with keys) with one an agent's work adds, and never offers to
save such a file. It undoes only a half-finished step Sovra itself began and noted in
the project's own git folder, and only while that step is still exactly as Sovra left
it, so what a person staged in a step of their own stays.

To make copies of a folder that has no saved history, Sovra can save a starting
point of it: it runs `git init` there when needed and saves the folder's files as one
local state. It does this only after the person at the computer agreed to a question
that names the number of files, never for a request from a phone, never for a folder
that is part of another project with nothing saved or that holds other projects with
their own history, never for the home folder, a folder above it, a general folder
directly inside it (Desktop, Documents, Downloads and the like, matched by English
name only) or a hidden folder directly inside it such as `~/.ssh`, and never above
20,000 files or 1 GB. Files the folder's `.gitignore` leaves out are not saved.
Files whose names usually hold a password or key (`.env`, `.env.*` except the
`.example`, `.sample` and `.template` forms, `*.pem`, `*.p12`, `*.pfx`, `id_rsa*`,
`id_ed25519*`, `.npmrc`, `.netrc`, `.pypirc`, `.aws/`, `.ssh/`) are left out too,
counted in the question, and written to the project's `.git/info/exclude` so later
saves of an agent's work skip them. This is a list of names, not a scan of
contents: a secret in a file with any other name is saved into that local history
like any other file, and it leaves with the project if the person or an agent later
publishes it. Nothing is sent anywhere by the save itself. The save does not run the
person's Git hooks or commit signing. A save that fails part way is undone: a `.git`
folder Sovra created in that call is deleted (only when none existed before it), and
an existing empty history gets its index put back. When Git has no name or email
configured, Sovra sets "Sovra" and `sovra@localhost` in that project's own Git
settings after a save that worked.

Google Antigravity runs the locally installed `agy acp --process-per-session --disable-telemetry`
in the selected checkout. Its CLI manages authentication. Prompts, code, tool
results and related context may go to Google and tools configured in that CLI.
The telemetry flag does not make the service offline. **Set up** opens Google’s
guide. Sovra does not install Antigravity or modify its permission rules.
[Antigravity’s own settings](https://antigravity.google/docs/permissions/?tab=cli)
can permit workspace edits, sandboxed commands and project hooks without
a request reaching Sovra. Sovra applies its controls only to requests the CLI
sends. It requests `plan` for planning and `default` otherwise. It blocks work if
mode selection fails, and refuses a recovery turn requiring guaranteed review.

Signing in to Claude, Codex, Grok, OpenCode or Antigravity uses the tool’s own sign-in.
Sovra uses the sign-in the tool offers over the Agent Client Protocol (`authenticate`), or its
own login command (`claude auth login`, `codex login`, `grok login`,
`opencode auth login` or `agy login`) in a terminal inside Sovra. The program is found by name on the
person's `PATH` and in the folders these tools install into; the command and its
arguments are fixed in Sovra and cannot be changed by a plugin, a project or a phone.
It runs unsandboxed as the person, like their own terminal. What is typed goes to that
program; Sovra does not read, log or store the password, code or key, and the tool
keeps its own credentials where it always does. To learn whether a helper needs
sign-in, Sovra starts the helper's installed program in an empty temporary folder and
asks it to open a conversation; no prompt is sent. A sign-in that waits on the helper
can be stopped by the person, which ends the helper's program, and one press waits
at most five minutes. A phone cannot start a sign-in.

When Chat prepares a new coding project, a named folder lookup scans local
directory names under the home folder, up to five levels deep. It skips hidden
directories and symbolic links while scanning. An explicit path or picked
folder is checked directly. The lookup reads no project file contents. Requested
web research uses the web search setting and skill. The query is built from
recognized public topics, without sending the folder path or conversation to
search engines. Sovra can also read public setup guides for that topic.
The proposed path and results appear in chat history. Check the editable
request before starting. The chosen helper receives the included chat context
and web excerpts, which should be treated as untrusted references.
Opening Git, refreshing and reviewing a merge use local data. A paired
phone can read branch names, worktree paths, commit details and changed file
names for a known project. The desktop and phone can approve a local merge
or a fast-forward pull after review. The confirmation must match the kind
of review. The computer rechecks the destination and reviewed commits. A pull can contact the configured upstream over HTTPS
or SSH or read an absolute local path. Git prompts and credential helpers
are disabled. SSH can use existing authentication. These actions never push,
switch branches or remove the source worktree. Git hooks are disabled and
new merge commits are unsigned. Use Git directly for required hooks or signing.
Instructions are a personal checklist. Asking a helper sends the instructions
as a normal coding message with that helper’s permissions.

A paired phone can read the list of sessions (titles, full project and worktree paths, branches, file names and the
start of each reply, how many messages wait for each, and the full words of the next
one) and allow or decline one waiting step, answer, message, stop or start a session, or
send that next waiting message now. It sends only the message it was shown: if another
is next by then, nothing is sent. For a session in its own copy it can press **Bring into
project** (which changes nothing when the work does not fit), ask the agent to fit its
work to the project or update its copy, and save the project's unsaved changes after
confirming the list it was shown, as above. It cannot remove a session's copy. It can read the names of this computer's folders, never of files, to
choose where a project is, make one new folder for a new project, and start a session in
any folder you can open. The session controls cannot choose "always allow" or
change a permission mode. New sessions start in **Ask first**. A paired phone can
switch an idle session to Sovra or a ready helper by ID. This preserves the session’s
permissions and can change which service receives later requests. External helpers
such as Antigravity can act under their own rules without asking Sovra. Anyone holding an unlocked paired phone can do these things; remove a lost
phone under **Remote control**.

### Concurrent development windows

The second development window uses a separate app-data root for credentials, phone
identities and its authenticated MCP endpoint. An OS lock prevents two windows
from writing the second profile concurrently. Its debug bridge selects the profile
with `--development-mcp --second`.

In desktop chat, dropping files or pasting copied files or pictures stages them
for local preparation. Sending the message shares the prepared content with the
selected model. Paired phone input cannot paste the desktop clipboard into chat.

Phone inspection includes sidebar names, activity badges, the current page
and the active plugin workspace ID. Labels can include signed-in account names
and project details, including items outside the visible scroll area.
The desktop checks the input source before signing out of Sovra, changing
Development mode or copying its connection command. Those actions require
local input. Opening **More** grants no additional pairing rights.

A paired phone can read help, connector status and suggested drafts for
enabled skills. It can request setup of the Chrome helper, Google, Microsoft,
GitHub, or the official Supabase and Raspberry Pi plugins. The computer chooses
the setup action. A phone cannot supply a plugin address or credentials.
For an existing official plugin, Sovra checks the saved GitHub owner and
repository against the allowlist and validates the pin against the installed
record before enabling it. An unrelated catalog entry with the same ID stays
under **Your plugins**. This source check does not grant permission to run
plugin code.

The separate Groups help request returns up to 20 group names from the
paired computer. It carries no member names, notes, invitation codes or keys. Opening
help does not consult messaging accounts or submit a prompt.

A paired phone can stage a user-selected JPEG in the currently observed chat. The desktop checks the session, revision, chat identity and size, decodes the image using the normal attachment reader, and chooses its own storage ID. Sending the draft uses the saved picture model, or the active chat model when it supports image input and no picture model was assigned. Phone dictation uses the phone’s speech service and supplies editable text.

A paired phone can fetch a sent attachment by its chat and attachment IDs, or stream authorized recordings, saved artifacts, project documents, and chat attachments via `DataQuery::Media`. Each bounded 512 KiB chunk travels over the authenticated, end-to-end encrypted Iroh QUIC link (never an unauthenticated LAN HTTP server; relays observe traffic size and timing only), requires a live authenticated session, excludes soft-deleted chats and artifacts, and never accepts a filesystem path. iPhone previews a temporary private copy; Android grants read access to the selected viewer for that file.

A paired phone can read the exact sender, recipient and body of a waiting WhatsApp or Telegram draft and reopen expired drafts in the same chat. Reopening creates a new review with a new ID and never sends. Send consumes one live review after checking its chat, deadline and linked session. A phone cannot grant ongoing trust through this operation. Neither phone app automatically retries an approval after a lost reply.

A paired phone can answer a terminal card that is already waiting in a chat, and only with a choice that card offers. Allow once runs that command once. Always allow saves the same rule the desktop card would save. Don't allow declines it. A choice the card does not offer does not run the command and does not change another card.

### Screens written by a model

`/build-ui` runs model-written HTML and JavaScript inside Sovra. The page is treated as hostile.

- It loads in the sealed plugin browser under `SCREEN_POLICY`: no connections, frames,
  workers or inline script, and only its own files. Unlike plugin pages it may use `data:`
  pictures and fonts, which make no request.
- Libraries and fonts come from jsDelivr and cdnjs. Other addresses, redirects and oversized files
  are refused. Sovra fixes the exact version and a SHA-256 when a screen is made, checks the hash on
  every use, and serves the copy locally. The first download is trusted: a library that was already
  harmful would run inside the sealed page, with that page's approvals.
- Before building, a web search is sent a general description of the screen. The model is told not
  to include names or private details, but that is an instruction, not a filter.
- Each message is size-limited, parsed strictly and answered one at a time, at most 90 a minute.
  A page can name a data source but not a service or tool.
- Approval covers the service, tool and fixed details together, and is stored apart from what the
  page can save. A changed source needs a new approval.
- A tool the service marks as changing things asks each time. The question is drawn by Sovra,
  outside the page. A record's name in it comes from the service's answers, never from the page.
- Remaining risk: the read-only mark comes from the service and is not verified. A page can also
  draw misleading text inside its own area.

Evidence: [screen rules](../crates/sovra-core/src/screens.rs),
[screen runtime](../crates/sovra-runtime/src/screens.rs),
[library downloads](../crates/sovra-runtime/src/screens/packages.rs).

