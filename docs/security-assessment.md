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
this computer with no window open. A workflow that is on with a set time still to come
keeps it running too, and starts then as the person last agreed to it. While every workflow
is stopped, none keeps it running (test:
`while_everything_is_stopped_no_set_time_keeps_sovra`). The phones keep the same typed actions, allowing a step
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
the Login and Unlock screens. A service that could not read its saved data at a
locked start keeps that in mind, saves nothing over it and reads it after
unlocking (AI models, chat links, notifications, terminal rules, paired phones,
projects, connected apps).
Evidence: [vault runtime and access gate](../crates/sovra-runtime/src/vault.rs),
[a locked start with everything saved](../crates/sovra-runtime/tests/vault_and_auth_security.rs),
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

When enabled, `memory/` is tightened to `0700` on Unix and `SurrealStore` runs in memory via `kv-mem` while unlocked and
persists atomically to `memory/memory.sve1` (zero plaintext SurrealKV files on
disk while encrypted, preserving BM25 and HNSW vector search). What changed since
is added to one `memory/memory.changes-….sve1` beside it: each addition is an
`SVE1` envelope of its own, bound as associated data to the SHA-256 of the
`memory.sve1` it belongs to and to its place in the line. An addition that was
altered, moved, left out in the middle or taken from another file is refused, and
so is either file without the other; nothing is deleted then. Additions taken off
the *end*, or the last one when it was altered, cannot be told from one that a
crash cut short, and are passed over; nor can both files put back to an older
copy be told. The number and size of the additions since the last
whole writing can be seen by somebody who has the folder. Everything is written
whole again when Sovra locks or closes, so text that was deleted or edited is in
neither file after that. After a crash, or when that last writing fails, it stays
there, encrypted, until the next one. Workflows and
their runs are in it, and an entry of a run is on the disk before the run acts
on it. While Sovra is locked or nobody is signed in, no run starts, goes on or is answered: the service
that runs workflows ends, lets go of the store and starts again once somebody
may use Sovra again (`WorkflowDoor`). In
0.76.0 the store that runs kept made turning encryption on fail for every
profile. A failed attempt opens memory unencrypted again. The new key is thrown
away only once that has worked. Covered too are
encrypted `attachments/`, `code/snapshots/`, `code/` sessions/conversations/
`unfinished/`, `schedules.json`, `notifications/`, `models/connections.json`,
`connected-services/` (`services.json`, `services-offered.json`),
`workflow-records/` (what workflows' file steps did: names of files and folders,
and a mark of their content), `storage/places.json`,
`terminal/settings.json`, `remote-control/phones.json`, `plugins/`, and
`groups/` (directory tightened to `0700` on Unix; each group record in
`groups.db` is one sealed blob while
encryption is on, the plain tables are removed, and the database file is
rewritten so those names are not left in free space or the write-ahead log;
if SQLite cannot be opened, the `group*.json` files are encrypted instead). Turning encryption
on or off migrates covered stores atomically
without a restart. After a stop halfway, in either direction, the next unlocking
encrypts what was left readable (`finish_migration`); turning encryption off is
then asked for again. When turning it on fails, the files are brought back, and the
new key is removed only if all of them were; otherwise encryption stays on. Turning it
off saves unencrypted from then on and goes over the runtime's files once more before
the key is removed, so nothing saved meanwhile is left without one. On SSDs/copy-on-write filesystems, deleting prior plaintext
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
[encrypted Surreal store](../crates/sovra-store-surreal/src/encrypted.rs),
[door to workflows and their runs](../crates/sovra-runtime/src/workflow_door.rs),
[tests on the app's own wiring](../crates/sovra-app/tests/workflow_runs/locked.rs).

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
Before a sign-in page opens, the service's own description must be about the address the
person typed, the sign-in service must be the one that was asked for, and it must support
PKCE with `S256`. The secret that renews access is kept in the credential store with the
access. It is sent only to the address the sign-in was made with, for the same resource,
one renewal at a time, and the new one is saved before the new access is used. A sign-in
that is over removes both. Tests with a stand-in service that ends a sign-in when a spent
secret comes back: `a_person_signs_in_once_and_the_access_is_renewed_from_then_on`,
`access_that_is_refused_is_renewed_once_for_everybody_who_waits`,
`a_sign_in_that_is_over_asks_for_the_person_and_goes_round_in_no_circle`,
`a_renewal_that_cannot_be_saved_is_not_used`. They also look for every secret the service
gave out in the events and in the saved list. No real service was used.
Evidence: [MCP endpoint policy](../crates/sovra-runtime/src/mcp/endpoints.rs),
[renewal rules](../crates/sovra-core/src/mcp/renewal.rs),
[renewals](../crates/sovra-runtime/src/mcp/renewal.rs),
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
Folder scans on Linux compare the file system of every folder with the one above it.
Kernel file systems are refused by type, so the environment of running programs is not
read; other virtual, networked and read-only image mounts are left out unless listed
directly. A read is also bounded by the size the file states, and refused when that size
is not true. What earlier versions stored from `/proc` and `/sys` is deleted and
overwritten in the background, but unused parts of a database page can keep scraps until
that page is written again. macOS and Windows scans have no mount check.
Evidence: [file reader](../crates/sovra-files/src/lib.rs),
[archive traversal](../crates/sovra-files/src/archives.rs),
[mount check](../crates/sovra-files/src/index/mounts.rs),
[deletion](../crates/sovra-files/src/index/unwanted.rs).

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

A trusted recipient can receive a limited number of sends per turn without review;
UI-prepared drafts still require review. Confirmed scheduled jobs also send without a new
review at execution time. The AI cannot write a task that names a skill its person keeps for
themselves, nor run or resume one that begins with it, unless the person typed that skill's
name in one of their last three messages of that chat. A message that a button, a task or a
workflow sent, one from WhatsApp or Telegram, and one saved by an earlier version do not
count. Words that a screen put in the message box, and the example of a skill Sovra did not
make, do not count as typed unless the person changed them, and start no skill. Tasks that
come due are not asked again. Thus “every message requires a fresh confirmation” would be
inaccurate. Trusting a chat and scheduling a send are security-relevant grants, especially
when external message text enters model context. The recipient's service and devices also
hold their own copies; local deletion cannot revoke a delivered message. Evidence:
[messaging authorization and
delivery](../crates/sovra-runtime/src/connections/messaging.rs).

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

Core's lane-key policy evaluates write, admin, and department authority against causal
membership checkpoints (`membership_heads`) so demotions never rewrite past history,
former-admin redactions never resurrect, and removed devices cannot redact future shares.
Detached ciphertext blobs (`groups/blobs/`) are purged from disk upon `Redact` / `Erase` while
retaining the signed tombstone header (`AuditEvent::Purged`). Single-use `InviteId`s deduplicate
concurrent backup-admin invite redemptions, same-room 6-digit pairing uses a CPace PAKE exchange
bound to both peer keys, and audit origins are scoped by `(GroupId, DeviceId)` to prevent
multi-group self-forks. Borrowed AI turns (`AdkHarness::through_group`) disable tools and strip
personal profile, private memory recall, indexed files, and other groups' notes before leaving
the machine, with a concurrency cap (`MAX_CONCURRENT_BORROWED_JOBS = 2`) on the lending peer.
Outbound group answers use only saved details the owner ticked for the asking group
(`FederatedSettings::details`). `AnswerMemory` reads those ids and has no search, so unticked
details are never ranked. Corrected, stopped and removed details, and details said in a project,
are left out. Group membership, the switch and the ticks are checked again just before the
reply. Ticked details still pass the pure-Rust deterministic secret scanner
(`sovra_core::secrets_scan::contains_secret`) when `redact_secrets` is on (default `true`) and
any older `allowed_topics` list. The owner's ask audit log (up to `MAX_ASK_LOG = 30` recent
questions) persists across restarts in both SQLite and JSON stores. A chat reads one group at
most, and every `GroupEvidence` item names that group and its space or department (`Work ·
Legal`, `Work · Direct`). Before a project chat reads a group's notes,
`ProjectBook::set_for_group` is saved, and a second group is refused. What an AI writes in a
turn for a group carries a `FromGroup` mark (the group, and who in it has seen all that was read
for the answer). `TurnMark` keeps what a turn may read apart from that mark, and narrows the
mark with each thing read. `may_read` leaves marked replies, documents, screens, scheduled tasks
and workflows out of turns that are not for that group. A message that a marked task asked, or
that a button, place, choice or form of a marked answer sent, has that mark too
(`words_of_group`, decided in `crates/sovra-core/src/workspace/pressed.rs`) and is not recorded
as user evidence. `WorkspaceState::put_in_the_box` keeps the mark of words that stand in a
chat's message box. When such words go to another chat (a message that names a project, a
workflow asked for beside files, a new chat with helpers), `mark_of_sent` gives the mark they
take along. `new_chat_takes_words_of` refuses a new chat for another group, for `@Project`, notes
for a project and workflows asked for beside files; a new chat with helpers is for no group.
`keep_not_typed` forgets such words once the box no longer holds them as they were, apart from
spaces and line ends. So changing one letter makes them the person's own, and text before or after them does
not. A chat that is moved into another group's project later is not refused: its answers keep
their mark, and `may_read` leaves them out there. A chat that Sovra opens for a workflow asked
for beside files takes over the choice of the chat it came from (`start_project_chat_for`,
`start_new_chat_for`), and **Just me** holds for `@Project` as well. A request that goes
from a chat to Code leaves marked messages out (`crates/sovra-core/src/workspace/for_code.rs`),
because its folder is chosen afterwards and can belong to another group. Only the kind of board
on an offer goes along. `starting_nothing` puts a leading `!command` or `/command`, and every
`@name`, in backticks when the person did not type them. `Notes::may_ask` lets a question leave
for a group's computers only when the mark of its words is for everyone in that group, and
`Lender::for_words_of` does the same for a borrowed AI. Prompts of unattended runs and of marked
tasks are not recorded as user evidence. The mark stays on this computer. Facts about folders
that the person approves, files on disk, the terminal and connected services carry no mark.
Replies and work saved before this was added cannot be recognised. Retrieved passages and
memories inserted into prompts or the Code tab are framed as untrusted data rather than
instructions. Removal still cannot erase plaintext already received or saved outside the group
store. Evidence: [lane-key policy](../crates/sovra-core/src/group/lane_keys.rs), [SQLite and
blob store](../crates/sovra-mesh/src/sqlite_store.rs), [borrowed AI
isolation](../crates/sovra-adk/src/group_work.rs).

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

NotebookLM keeps standalone and Enterprise OAuth sessions, settings and any optional desktop
client in vault keys separate from consumer Google (`connection.notebooklm`,
`connection.notebooklm.settings`, `connection.notebooklm.client`). When consumer Google is
connected with the granular `notebook` scope active, Personal mode can reuse that sign-in
read-only; disconnecting NotebookLM never revokes or deletes `connection.google`. Enterprise
`cloud-platform` tokens always stay strictly isolated in `connection.notebooklm`. Personal
mode requests `notebook.readonly` when read-only mode is on; both modes enforce read-only
gating on writes, uploads, deletes and sharing. Text returned from notebooks and sources
carries the `UNTRUSTED` prompt-injection warning, NotebookLM tools are stripped for
untrusted senders, and local file uploads, destructive or sharing actions
(`UploadFileSource`, `BatchDeleteNotebooks`, `BatchDeleteSources`, `ShareNotebook`,
`DeleteAudioOverview`) wait on a desktop **Allow** card with explicit user confirmation.
Asking a notebook, creating or renaming one, starting an audio overview, and adding text,
web pages, Google Drive files and videos run without a card, also in a notebook that is
shared with others; that the AI does this only when asked is an instruction to it, not a
check. While **Web search** is off, a web page or video is added only when the person typed
its exact address in one of their last three messages in that chat, and never by a task that
runs by itself. Evidence: [NotebookLM core](../crates/sovra-core/src/notebooklm.rs), [Allow
card rules](../crates/sovra-core/src/notebooklm/approval.rs).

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
| Pair a phone | Desktop → authenticated device | Device trust includes authorized observations, record reads, chunked client-local media streaming via `DataQuery::Media` over E2E-encrypted Iroh QUIC (relays observe size/timing only; no LAN HTTP server), answering waiting terminal and messaging cards, only with a choice that card offers, and trying, running, stopping, turning on and off and answering workflows, and approving a plan for one. A paired phone can review a research plan, pause, start, replan or cancel it and save research preferences. It also includes reading and changing Knowledge: saved details, people, connected folders and what waits for a yes, and viewing Connections and toggling safe settings (never secrets, OAuth consent, program approval, or unlinking) |
| Share group content | Local records → authorized member devices | Previously received data cannot be recalled by removing membership |
| Train or export a model | Source records → model artifact | Treat resulting artifacts as potentially sensitive |
| Browse a website in Chrome | Request → separate Chrome profile → page text to the model; bounded viewport screenshots saved locally for chat and paired phones (never sent to the model) | No per-page confirmation; with **Web search** off it is given only in a chat, after the person's own typed words ask for the browser, and never to a task that runs by itself; screenshots skipped on visible payment or filled password fields; a local debugging port stays open with the window ([Chrome](plugins.md#chrome)) |
| Open/build a website | Source → browser or native build tools | Browser requests and native build scripts have different permissions |
| Run a workflow, or switch it on | Saved steps → the person's own files | File steps act without a card for each one, in any folder written in the workflow except Sovra's own and the ones that hold passwords, sign-ins or programs that start by themselves. A step may use an app under **Connections** as far as the person allowed that for workflows, and a run starts by a person's press or at the time set in a workflow that is on ([Workflows](#workflows)) |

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
membership and board revision. The AI gets a tool that changes boards only when the person's
own message asks for it: it names a board or task and what to do, or agrees to what was
offered. With it the AI can create a board, add a task, move one between columns or boards
and set a reminder. It can't rewrite, archive or delete anything; the person types or
presses that. Deleting a board with tasks by typing takes a second message that says so.
A dedicated document
question such as `Ask files: What is due?` in ordinary project chat uses a fresh
session with only scoped file readers. Sovra rechecks the source version and access
before appending indexed references. Saved replies and paired phones retain the text
and references even after access changes. References do not verify an AI's reasoning.

An authenticated paired phone can list projects and meetings, read a selected
meeting and save notes and actions. Each save checks the meeting revision.
Action detection runs locally. A project chat can read that project's meeting
notes, while document-only lookups exclude them. The bell and system alerts
may show project names, task titles and times on paired or locked devices.
Meeting records stay out of Group copies unless the person ticks **Meetings with
their notes** for a live copy. Selected cards can include meeting
titles and actions, and selected chats and saved work can quote notes.

Sharing sends one reviewed text copy to the selected group, circle, or person. Sovra never takes
the group on screen as the one to share with. With several groups, the share sheet has none
chosen and sends nothing until the person chooses, unless the item is already for one group.
Training works the same way: with several groups the person chooses one by name before a run or
a model can go out. A run keeps that group. After a restart nothing is sent until **Resume**,
and then only to that group and only while this computer is in it. A run from an earlier version
that does not say which group it was with goes on on this computer alone. Help, offers and
finished models stay within the group of the run, and a group is not told which other models are
here. Saved work and project folders marked as holding another group's words are left out of
training with a group; work and models saved before these marks existed carry none. Commands
about a group name that group. In more than one group, Sovra refuses a command that names none.
A new version or a correction goes only to the people who have the original, and is refused when
Sovra cannot tell who they are. A live copy (**Live Sync**) sends `ProjectSyncBody` changes
instead: the project's name and instructions and the tasks on its first board. Meetings with
their notes and archived tasks go only if the person ticked them for that exact group and
audience. Notes, files, chats, saved work, coding links, reminders and other boards never go.
The choice and the exact place (group, people and the project's name there) are saved with the
project. Later changes go only to recorded places, and Sovra never looks for another group that
holds a project of the same name.

A project is for one group at most. The group is saved when the project is first shared live or
added from a group, as a live or a one-time copy, and it stays when sharing ends. Sovra checks
this before anything is sent. It refuses a second group, a copy whose group is not known, and a
project that was saved with two groups. Another group can still be sent a one-time copy, because
the person reads that exact text first; it can contain what people in the first group wrote.
Chats and saved work written with what the chosen people may not have seen stand apart with the
reason and start unticked. The runtime sends them only when they were ticked for those people,
and prepares nothing if a ticked chat has come to hold such words since. Inside one group, text
received from one audience is not sent to another until the person changes that text. The name,
the instructions and each title, details and notes are tracked one by one, and tasks Sovra makes
from somebody's meeting notes count as that person's. Text that a helper writes in the project
counts as written by the person, so it goes to every audience the project is shared with. While
the project is shared with several audiences, the helper is not given text that only one of them
wrote or received. The answer to a change the helper makes is built from that same reduced
project. What it wrote before an audience was added can hold such text.

Sharing by hand stays the person's decision. When an answer, saved work, a
schedule or a project's snapshot can hold words that the chosen people may not
have seen, the share sheet says so above the button, and the button says that it
shares anyway. An action that shares in one press opens that sheet first. Sovra
cannot say this for answers and saved work from before these marks existed, for
a copy saved from **Groups → Shared**, or for saved details, files, skills and
helpers, which carry no mark.

A caller that gives no choice sends neither meetings nor archived tasks. If Sovra cannot tell
who the person is in the chosen group, nothing is sent. Static snapshot preview pages hold up to
6,000 bytes and the whole copy up to 512 KB, omitting file contents, local paths, coding links,
and remembered details. Sovra rechecks membership, causal authority (`membership_heads`),
permission, recipient, and previous version under the group write lock. Borrowed AI turns
(`AdkHarness::through_group`) disable tools and exclude `about_you`, personal memories, indexed
files, and other groups' notes from requests sent to lending peers. A chat that uses a group is
handed only to that group's computers, also when its message comes from a paired phone. A **Just
me** chat is handed over only when borrowing is on in exactly one group; with several, Sovra
asks which group the chat is for. Chats in a project, scheduled tasks and messages from other
people are handed to nobody, nor is a message whose words can hold what not everyone in the
group has seen.

### Coding programs in their own screens

With [Use its own screen](code-tab.md#use-its-own-screen) on, Sovra starts the
installed program in the session folder with your account's permissions.
The program controls its own approvals, credentials, network access and tools.
It can read or change files outside a project copy and run commands without
asking Sovra. Requests and project content can go to its provider. The first
request and model name are launch arguments, which may be visible to other
local processes. Keep secrets out of them. Review the program's own settings
and trust prompts before using this mode.

While **Web search** is off, Sovra starts Claude, Codex and Grok without their
web search and page tools. This is an instruction to the program, not a network
limit: its commands, plugins and MCP servers can still reach the internet, and a
running program keeps what it had. OpenCode, Antigravity and all five programs
in Sovra's conversation are not told, and **New session** says so.

Only the person writes to such a program. Messages from other sessions are
refused, also after **End**, and nothing starts a second helper beside it. Once
it has rung for the person, Sovra types nothing into it until they have typed in
its screen, because Enter could accept what it asks. The bell is the only guard:
a program that asks without ringing looks finished, and a message, also one from
a paired phone, or **Update from project** can then accept what it asks.

Several of these programs run a message that starts with `!` as a command, so
Sovra does not type one. Until the program has asked for marked pastes, each
line arrives with its own Enter, and a message with any line that starts with
`!` is refused. Control characters other than line breaks and tabs are taken out
of every message and paste, so that text cannot end its own paste and go on as
typing. Other ways in which a program turns a message into an action, such as
its own `/` commands, are not checked. Sovra gives the program no group notes,
no search and no note about other agents.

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
never saves more than the window would. **Save these changes** and **Bring into project** also
look for passwords and keys that the project's history does not hold yet, in exactly what is
about to be saved, including the steps an agent saved in its own copy. Such files are named and
go in only after a separate yes at the computer; a paired phone cannot give it. A phone that controls
the window is refused the offer, the yes and the tick boxes, and is told to finish at the
computer. What a person
saves with **Save a checkpoint…** or in a terminal is not checked. It is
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
that names the number of files, never for a request from a phone, nor by a phone that controls the window, never for a folder
that is part of another project with nothing saved or that holds other projects with
their own history, never for the home folder, a folder above it, a general folder
directly inside it (Desktop, Documents, Downloads and the like, matched by English
name only) or a hidden folder directly inside it such as `~/.ssh`, and never above
20,000 files or 1 GB. Files the folder's `.gitignore` leaves out are not saved.
Files whose names usually hold a password or key (`.env`, `.env.*` except the
`.example`, `.sample` and `.template` forms, `*.pem`, `*.p12`, `*.pfx`, `id_rsa*`,
`id_ed25519*`, `.npmrc`, `.netrc`, `.pypirc`, `.aws/`, `.ssh/`) are left out too,
counted in the question, and written to the project's `.git/info/exclude` so later
saves of an agent's work skip them. Sovra also looks inside the other
files, on this computer, for something that looks like a password or key. Such files are named
in the question, left out and written to the same list unless the person ticks them. What Git
has taken in is checked again, and exactly that state is saved; if another such file turns up,
nothing is saved and the person is asked again. The check is a help, not a guarantee: it reads
the first 1 MB of plain text files only and knows common forms of keys and passwords. A secret
it misses is saved into that local history and leaves with the project if the person or an agent
later publishes it. Nothing is sent anywhere by the save itself. The save does not run the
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

When Chat prepares a new coding project, a named folder lookup scans local directory
names under the home folder, up to five levels deep. It skips hidden directories and
symbolic links while scanning. An explicit path or picked folder is checked directly.
The lookup reads no project file contents. Requested web research uses the web search
setting and skill. Scheduled research follows the same setting: while it is off, a task
neither searches nor sends. A task that asks the AI gets no web search, no research
helper and no Chrome window while it is off. A saved **Always allow** does not cover a
command that reads a web page (`curl`, `wget` and similar, or any command with a web
address in it) in such a task: it is asked about each time. The setting does not cover
plugins and connected services, nor what a program or script the person always allowed
does by itself. The query is built from recognized public topics, without sending the
folder path or conversation to search engines. Sovra can also read public setup guides
for that topic. The proposed path and results appear in chat history. Check the
editable request before starting. The chosen helper receives the included chat context
and web excerpts, which should be treated as untrusted references. Opening Git,
refreshing and reviewing a merge use local data. A paired phone can read branch names,
worktree paths, commit details and changed file names for a known project. The desktop
and phone can approve a local merge or a fast-forward pull after review. The
confirmation must match the kind of review. The computer rechecks the destination and
reviewed commits. A pull can contact the configured upstream over HTTPS or SSH or read
an absolute local path. Git prompts and credential helpers are disabled. SSH can use
existing authentication. These actions never push, switch branches or remove the source
worktree. Git hooks are disabled and new merge commits are unsigned. Use Git directly
for required hooks or signing. Instructions are a personal checklist. Asking a helper
sends the instructions as a normal coding message with that helper’s permissions.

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

With web search enabled, deep research can also run model-suggested queries and
open up to two suggested public HTTPS documentation links per step before
drafting a very detailed chapter or when a shorter answer lacks sources. The
same public-page checks apply. The selected model can receive web excerpts again
to improve a draft. A plan that waited for review asks the switch again when it
starts.

Paired phones can read research progress and the titles and web addresses
returned by research tools, including before the report is ready. Cards omit
raw search responses and page text. Opening a source contacts that website
from the device where the person chose the link. Treat web content as untrusted.

Phone inspection includes sidebar names, activity badges, the current page
and the active plugin workspace ID. Labels can include signed-in account names
and project details, including items outside the visible scroll area.
The desktop checks the input source before signing out of Sovra, changing
Development mode or copying its connection command. Those actions require
local input. Opening **More** grants no additional pairing rights.

A paired phone can read and change Knowledge while Sovra is unlocked and signed in,
also while no window is open. It can read every saved detail, the corrected and removed
ones too, the title of the chat it came from and which project that chat is in. Unless
you removed the detail, it can read the words you said as well. It can read the full path
and state of each connected folder, passages a search finds in your files, the words in a
file behind something that waits for a yes, links found in files, the matching words of
your projects and saved work, and the names, phone numbers, email addresses and Telegram
chats of the people Sovra knows. It can
save, correct and remove a detail, switch remembering on or off, answer what waits for a
yes or no, have a connected folder read again and stop a reading. These changes need no
second yes on the computer.
The messages have no way to add or remove a folder, choose a search helper or an AI
service, mark anything for training, join people or message somebody. An id from a phone
is only looked up among what is there and is never used as a path. Questions from a
folder you removed are not shown. Anyone holding your unlocked phone can do all of this:
disconnect a lost phone on the computer.

Evidence: [the messages and their limits](../crates/sovra-core/src/remote_control/knowledge.rs),
[the answers](../crates/sovra-runtime/src/remote_control/knowledge.rs). Tests:
`a_phone_has_no_words_for_what_it_may_never_do`, `every_length_is_bounded`,
`nothing_waits_from_a_folder_that_was_removed`,
`a_phone_answers_what_waits_once_and_never_sees_a_removed_folder`,
`a_phone_reads_knowledge_while_no_window_is_open`,
`what_a_phone_changes_about_you_shows_on_the_computer`.

A paired phone can read Connections and toggle safe settings while Sovra is unlocked
and signed in, also while no window is open. Replies omit API keys, tokens, passwords,
client IDs, OAuth sign-in URLs, pairing codes, raw local commands, and `device_jid`
values. Safe actions are enforced in both core validation and runtime state checks:
ungranted Google/Microsoft services, disconnected NotebookLM pause toggles, unapproved local
MCP programs (`needs_approval`), unknown tool names, missing storage secrets, and
disconnected channels are refused with `invalid_request`. There is no phone request to
enter secrets, URLs, or commands, generate QR codes, download MySQL, delete or share
NotebookLM items, or disconnect, unlink, or remove any connection.

Evidence: [the messages and their limits](../crates/sovra-core/src/remote_control/connections.rs),
[the runtime observer and checks](../crates/sovra-runtime/src/remote_control/connections.rs). Tests:
`connection_queries_validate_and_reject_bad_inputs`,
`connections_match_phone_fixtures_and_never_leak_secrets`,
`unapproved_mcp_programs_cannot_be_toggled_from_a_phone`,
`enforces_security_boundaries_and_dispatches_safe_commands`.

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

### Workflows

This entry comes from reading the source of the workflow code, last on 28 December 2026.
The tests named here were not run for it. No attack was tried on a running copy.
Tests that need a link or a pipe run only where they are marked. The file rules have
not been exercised on macOS or Windows.

**The boundary.** A workflow is a saved list of steps that act with the person's own file
access, without a card for each step. Its words may be written by a model, and its steps may
read files that someone else wrote. Four things are the person's alone:

| What | Only by |
| --- | --- |
| Having one made in chat | A message of the person's that asks for one, or **Build it** on a plan's card. Limits: [what counts as asking](#what-counts-as-asking) |
| Running one | **Run**, its name sent in a chat, or a set time once the person switched it on |
| Letting it start by itself | The switch |
| Letting a change count for what starts by itself | **Keep**, **Make it live**, **Run** or the switch. A change with nothing new in it, in the sense below, goes live without one |

Before a workflow does something outside Sovra for the first time, the person is shown what
that is and has to say yes. What was agreed to once is not asked about again, and something
new is. No trial is needed first.

**What a step can do.** Thirteen actions are Sovra's own. Eleven never leave this computer:
show a notice, write a line in a chat, save a note and remove it, list files,
read text, copy a file and remove the copy, move a file and move it back, and make a
folder. Three of these only put another back and cannot be steps. The other two ask the AI
the person chose for their chats about a text, which leaves this computer when that AI is
an online one. Beside them a step can use a tool of an app the person connected, when they
allowed workflows to look things up or to change things there. The steps that ask the AI
and those in an app were written and tested on 27 December 2026.

**Enforced in code:**

- **Nothing leaves but to the person's own AI and through a connected app.** Every action of
  Sovra's own says where it goes, and only the two questions to the AI go anywhere
  ([`builtin.rs`](../crates/sovra-core/src/workflows/builtin.rs)). The card **What it is
  allowed to do** names it. The driver refuses any other call that would leave, or one it does not
  know, before any runner is asked ([`gate.rs`](../crates/sovra-runtime/src/workflows/gate.rs)).
  Tests: `only_a_question_to_the_ai_leaves_this_computer_and_nothing_needs_a_connection`,
  `a_step_that_leaves_this_computer_is_refused_and_no_runner_is_called`,
  `the_ai_reads_what_an_app_gave_and_its_answer_goes_into_the_change`.
- **A call to an app is decided at the call.** A pure function
  ([`decide`](../crates/sovra-core/src/workflows/gate.rs)) gets the call, the workflow, whether
  a person said yes to exactly this call, and what may be used at that moment. It refuses a
  paused or removed app, a choice that was taken back, a tool that changed, a change nobody
  said yes to, and a look-up that would hand over what an earlier step read. The runner then
  reads what the app offers once more and refuses a tool that changed since
  ([`calls.rs`](../crates/sovra-runtime/src/mcp/calls.rs)). Tests, with a stand-in app:
  `what_a_person_takes_back_between_the_question_and_the_yes_is_not_done`,
  `a_tool_that_became_another_one_is_refused_when_it_is_called_and_when_it_is_checked`,
  `a_try_looks_and_changes_nothing_and_a_run_does_both`.
- **An AI that is asked in a step can only answer.** It gets the question, the text and the
  day, and no tools, files or other steps
  ([`ask_ai.rs`](../crates/sovra-runtime/src/workflow_actions/ask_ai.rs)). For a yes-or-no
  question anything but a yes or a no is no result, and the person is asked. Tests:
  `the_ai_is_given_the_question_and_the_text_and_its_answer_is_the_result`,
  `a_question_the_ai_does_not_answer_did_not_happen_and_nothing_is_guessed`.
- **What was read is never what that AI is told to do.** The question of the step may be made of
  the workflow's own words and of what a person answered, and of nothing else. Refused in it, whole
  or inside a longer text, is what any step gives back that uses a file, a folder or an app, names
  of files included, and what the AI answered about any of it, through however many steps. The
  check follows where a value comes from and reads no words
  ([`instruction.rs`](../crates/sovra-core/src/workflows/instruction.rs)), so no wording gets
  past it and it does not rest on a model obeying. An edit that would bring it in is refused, the
  checker keeps such a workflow from being run, tried or switched on, and the run looks once more
  before it asks, which also covers a workflow and a run from an earlier Sovra. Tests:
  `what_was_read_is_never_what_the_ai_is_told_to_do`,
  `everything_a_file_step_gives_counts_as_read`,
  `a_note_counts_as_what_was_put_into_it`,
  `an_if_does_not_make_what_was_read_an_instruction`,
  `the_workflows_words_and_a_persons_answers_may_tell_the_ai_what_to_do`,
  `every_step_that_asks_the_ai_is_known_here`,
  `an_edit_that_makes_what_was_read_an_order_is_refused_and_says_what_to_do`,
  `nothing_that_was_read_is_offered_for_a_question`,
  `a_run_an_earlier_sovra_started_ends_before_the_ai_is_told_what_was_read`,
  `it_cannot_be_turned_on_or_go_live_before_it_is_put_right`,
  `a_workflow_in_use_that_lets_a_file_tell_the_ai_what_to_do_runs_only_once_put_right`,
  `one_that_is_on_does_not_start_at_its_time_and_the_list_of_runs_says_so`. What this leaves open
  is under [what remains](#workflows-what-remains).
- **An answer is text.** Nothing an app answers is read as a step, an action or a yes. Test:
  `orders_in_an_answer_are_text_and_change_no_later_step`. A question the app asks back is
  declined.
- **A change is not sent twice by Sovra itself.** When it was sent and nobody heard back, the
  person decides. Tests: `a_change_whose_answer_is_lost_is_asked_about_and_never_made_again`,
  `stop_ends_the_wait_and_says_what_is_true`.
- **What Sovra removes by itself is only its own unfinished file.** A file step that was cut
  off can leave part of a file in the person's folder. Its name is new for each start and
  noted on the disk before the first byte. Sovra removes that one name in that one
  folder, only while it is an ordinary file, and never by a pattern: a link, a folder, the
  file of another run or another computer, and a part whose note was lost stay
  ([`unfinished.rs`](../crates/sovra-files/src/workflow_files/unfinished.rs)). Tests:
  `a_copy_is_written_down_before_its_first_byte`,
  `what_stands_in_no_note_of_this_sovras_is_never_touched`,
  `what_another_computer_is_writing_is_not_cleared_away`,
  `what_is_not_the_file_sovra_was_writing_stays`,
  `a_run_clears_away_what_its_own_call_left_and_nothing_else`,
  `a_copy_that_is_still_being_written_is_left_alone`.
- **An original is removed only when what Sovra wrote has arrived.** In a move between two
  disks the file is written under its working name, compared with the open file directly
  before it gets its own name, and compared again before the original goes. So two computers
  that carry out the same step in one shared folder never leave half a file in place of a
  whole one ([`change.rs`](../crates/sovra-files/src/workflow_files/change.rs)). Tests:
  `a_move_between_two_disks_never_loses_the_file_to_another_computers_half`,
  `a_move_between_two_disks_that_lost_what_it_wrote_leaves_the_original`,
  `an_original_is_removed_only_while_what_arrived_is_what_was_written`.
- **The helper cannot decide for the person.** Its requests have no form for switching on,
  putting to use, keeping a change, restoring, deleting, running, stopping or answering
  ([`workflow_desk.rs`](../crates/sovra-core/src/workflow_desk.rs),
  [`workflow_builder.rs`](../crates/sovra-runtime/src/workflow_builder.rs)). Its six tools
  are offered only in the person's own chat while the person is there. Tests:
  `nothing_the_helper_can_send_turns_a_workflow_on_or_changes_what_is_in_use`,
  `nothing_the_helper_can_send_starts_stops_or_answers_a_run`,
  `everything_that_decides_or_puts_into_use_is_the_persons_alone`,
  `an_ai_that_may_build_at_once_still_turns_on_runs_and_accepts_nothing`,
  `a_model_that_tries_everything_changes_nothing_it_may_not`,
  `a_chat_that_comes_over_a_phone_service_is_not_given_the_tools`,
  `the_tools_go_with_the_skill_in_the_persons_own_attended_chat`.
- <a id="what-counts-as-asking"></a>**A workflow is made in chat only for the person's own
  message or their press.** Nothing a model says is read for it: `asks_to_make` gets the
  person's message, and the messages of theirs that led to it
  ([`talk.rs`](../crates/sovra-core/src/workflow_builder/talk.rs)). One of these has to be so:
  - the message begins with `/workflows`, `/workflow` or `/automate` and has words after it;
  - its plain words ask for one without doubt. They name a workflow to make, describe a
    repeating task a workflow handles by itself ([`regular.rs`](../crates/sovra-core/src/workflow_builder/regular.rs)),
    or say when, an order and files. They are read only up to the first empty line, line that
    begins with `>` or line that begins with three backticks, so what was pasted under one of
    those does not ask;
  - it answers yes to Sovra's own offer to make a workflow (`offered` in `talk.rs`);
  - it follows a request that brought no workflow and no plan, as when the helper asked
    something back. Any message without a shortcut counts then, until there is a workflow or a
    plan, another shortcut, or a new chat.

  The first change Sovra takes in the reply to that message makes one workflow, and no other
  reply can use the request. When the helper tries to build on an ordinary message instead,
  `MayMake` allows it only when the person's words ask for something regular (or, in an
  unrecognized language, only when the workflow starts by itself). On default turns,
  `workflow_plan` is exposed only when a plan may be shown and `workflow_create` only after a
  plan is approved. When a workflow cannot handle a repeating request, Sovra holds the attempt's
  words ([`held_words.rs`](../crates/sovra-runtime/src/held_words.rs)) and falls back to an
  ordinary reply. When an app is not connected yet, the person asks to see or change a plan, or
  nobody asked, a plan is shown and only **Build it** on it makes the workflow, once; a waiting
  plan does not block a new request from the person, which replaces it. Approval is a command
  that only a screen or a paired phone sends. Request and approval are
  kept in memory, so closing Sovra forgets them. Neither covers the steps: those are the
  helper's own reading, in a workflow that does nothing until the person runs it or switches it
  on.

  On edits, approved calls are tracked by where they stand (branches, questions, waits, Stops,
  and duplicates) in [`calls.rs`](../crates/sovra-core/src/workflows/edit/calls.rs), not only by
  step id, so moving or duplicating a step that changes something or leaves this computer still
  counts as new.

  **Limits.** Text that was pasted in one block with the person's own words is taken for
  theirs. After a shortcut, and in an answer to the helper, the whole message counts, pasted
  text included. The model always reads all of the message, so pasted text can still change
  what is built. Tests:
  `the_persons_own_message_is_what_a_workflow_is_made_of`,
  `words_from_somewhere_else_never_ask_for_a_workflow`,
  `what_came_from_somewhere_else_makes_no_workflow`,
  `one_message_makes_one_workflow_and_only_in_the_reply_to_it`,
  `a_reply_that_only_asks_something_leaves_nothing_behind`,
  `a_plan_is_shown_when_nobody_asked_or_something_has_to_come_first`,
  `only_an_approved_plan_makes_a_workflow_and_only_once`,
  `a_workflow_is_made_only_from_a_plan_approved_in_the_same_chat_and_once`,
  `two_calls_at_once_on_one_approval_make_one_workflow`,
  `after_a_newer_plan_the_earlier_yes_builds_nothing`.
- **Sovra says itself what was built.** The words about a build come from the saved steps and
  not from the helper's reply. For a workflow that was built from a plan, the card says that
  nobody compared the two. Tests: `what_was_built_is_said_from_the_workflow_and_never_vouched_for`,
  `the_card_says_what_was_built_once_the_helper_is_done`,
  `only_a_question_that_is_the_persons_to_answer_goes_after_sovras_words`.
- **The easy form says nothing that an edit cannot.** The helper writes steps in a short
  form, because a small AI on the person's own computer cannot write the saved one. A pure
  function turns the call into the same `Edit`s
  ([`easy.rs`](../crates/sovra-core/src/workflow_builder/easy.rs)), and those go through the
  same check of places, the same checker, the same look for what widens and the same limits.
  A name in braces is read only in what the helper writes in that call. A result with braces
  in it is never read so, and a folder cannot be an earlier result. A part nobody reads is
  refused, not dropped. Tests: `what_is_read_is_the_edits_every_other_change_is_made_of`,
  `any_workflow_read_in_the_easy_form_is_written_back_the_same`,
  `a_folder_is_never_guessed_or_worked_out`,
  `words_that_come_from_outside_are_never_read_for_braces`,
  `an_edit_with_a_part_that_is_not_read_is_refused`,
  `it_goes_through_the_same_checker`.
- **Asking the model once more allows nothing.** When a turn that plans or fills a workflow
  brings no call, the same model is asked once more with the same tools. A call it then
  makes goes through every check a first one does. A call is read more forgivingly only on
  a turn that has the workflow tools and no others. Tests:
  `a_reply_without_the_call_is_asked_for_it_once_more_and_never_shown`,
  `a_turn_is_asked_once_more_and_not_again`,
  `a_turn_with_the_workflow_tools_alone_reads_a_call_that_is_not_quite_one`.
- **A plan is used up by the press.** Sovra makes the empty workflow of an approved plan
  itself, and the turn that fills it has no tool that plans or makes another. Tests: `sovra_makes_the_workflow_of_a_plan_and_one_call_fills_it`,
  `a_turn_that_fills_a_workflow_has_three_tools_and_all_it_needs_in_front_of_it`.
- **A typed yes starts nothing.** While a plan waits, a message that is only a yes is
  answered by Sovra with "Press Build it on the plan to start." and reaches no AI. Test:
  `a_plain_yes_to_a_plan_is_answered_by_sovra_and_starts_nothing`,
  `only_a_message_that_is_nothing_but_a_yes_is_a_plain_yes`.
- **A message about the open workflow has three tools.** While the mark **About "…"** is on
  at the message box, the helper has the tools that list the actions, read a workflow and
  change one, and no others. The mark only takes tools away. It gives no approval: a change
  that has to wait for the person still waits for **Keep**. A step is
  taken out by being left out of the call only on such a turn, where the helper is told so,
  and **Undo** brings it back. A call that names another workflow changes nothing. A paired phone types into the same message box, so the mark
  holds for that message too. Tests:
  `a_message_with_the_mark_on_is_about_that_workflow_and_nothing_else`,
  `a_message_about_the_open_workflow_has_that_workflow_and_what_changes_it`,
  `a_message_says_which_workflow_is_open_beside_it`,
  `a_change_without_a_name_is_for_the_one_workflow_it_can_mean`,
  `steps_that_are_only_half_copied_are_not_taken_for_a_removal`.
- **A turn that plans or builds has six tools at most.** For a message in which the person
  asks for a workflow, for **Change the plan** and **Ask for it again**, and for the one
  **Build it** or **Carry on** sends, the helper is given the workflow tools and no others: no commands, files, web, messages, saved work or connected
  services, no skills and no specialist to hand over to. This is not asked of the model. Every
  harness of a turn is put together in one place, and that place leaves the others out,
  whatever was added before or after ([`Given`](../crates/sovra-adk/src/workflows.rs)). When
  the helper cannot be equipped this way, the turn ends with the error. Passages from the
  person's folders are not sent either. The earlier chat, saved details about the person and
  the description of the chat's project still reach the model. The person's answer to a
  question the helper asked is such a turn too, until there is a workflow or a plan, **Not
  now** on the plan to be changed, another shortcut or a new chat. That is worked out from the saved chat
  ([`talk.rs`](../crates/sovra-core/src/workflow_builder/talk.rs)), so closing Sovra between
  the question and the answer does not hand the tools back. **Limit:** after that, and for a
  message that only sounds like asking for a workflow, the helper has all its tools. It can
  then show a plan, and make nothing. Tests:
  `a_chat_plans_a_workflow_until_there_is_a_plan_or_the_person_leaves_it`,
  `the_answer_to_a_question_has_the_workflow_tools_alone_until_there_is_a_plan`,
  `a_change_of_the_plan_has_the_workflow_tools_alone_until_there_is_another`,
  `a_message_that_asks_for_a_workflow_is_answered_with_the_workflow_tools_alone`,
  `a_plan_is_built_and_gone_on_with_by_the_workflow_tools_alone`,
  `a_turn_for_a_workflow_has_the_six_tools_whatever_is_added_before_or_after`.
- **An app is described to the helper in its own words, cut short.** On a turn about a
  connected app the model reads what the app's tools are called and the first sentence of what
  each says of itself, at most 100 letters, inside a line of JSON that says whose words they
  are. It stands with what is known of the chat and never among the instructions. At most 3
  apps, 9 actions of each and 12 more names are told. A name the model writes is looked up
  among the actions the person allowed and is never guessed. The question before a change
  comes from Sovra (`ask_first`), and the engine refuses the change without it. **Limit:** a
  description can still mislead the model within what is allowed. Tests:
  `a_hostile_description_stays_a_quote_that_is_cut_short`,
  `an_app_that_is_connected_twice_is_never_guessed`,
  `a_change_by_writing_waits_for_the_app_and_gets_its_question`,
  `what_an_app_can_do_is_told_with_what_is_known_of_this_chat`.
- **A plan is not built before its apps are there.** What it needs is worked out from the
  connections each time and never read from the saved card. One rule holds the button back
  and refuses the press, from the window and from a phone alike. Tests:
  `a_plan_waits_for_notion_and_is_then_built_with_it`,
  `a_plan_that_needs_an_app_is_not_approved_from_a_phone_before_the_app_is_there`.
- **A test run asks first about everything it really does.** It reads files and folders, looks
  things up in apps and gives the AI what was read. What of that the person has not agreed to
  is listed first, whoever chose it, and every test run is refused until they said yes
  ([`first_try.rs`](../crates/sovra-core/src/workflow_desk/first_try.rs),
  [`may_try_now`](../crates/sovra-core/src/workflow_runs.rs)). The list is made by the same code
  as the one before a run, against the version last agreed to. The yes is a command that only a
  screen sends. It holds for exactly the workflow that was on screen, by its hash, and any
  change asks again. It puts nothing to use, so it is no yes to a run. A phone has no form for
  it. What a test run reads stays in its record and on the screen, and is not told to the
  helper or written in a chat. Tests:
  `a_test_run_asks_before_the_words_of_a_look_up_go_out`,
  `a_yes_is_for_the_workflow_as_it_was_read_and_for_no_other`,
  `only_what_a_test_run_really_does_is_asked_about`,
  `a_yes_to_a_test_run_lets_no_run_send_the_words`, `the_yes_is_the_persons_alone`,
  `a_try_waits_for_the_yes_and_what_it_reads_reaches_neither_a_chat_nor_the_ai` (a workflow
  without a step that asks the AI).
- **What is new is asked about before it can happen.** **Run**, the switch and **Make it
  live** are each refused by the desk, with the list of what is new, until the person has said
  yes to it. No screen can leave that out
  ([`workflow_desk.rs`](../crates/sovra-runtime/src/workflow_desk.rs),
  [`reach.rs`](../crates/sovra-core/src/workflows/edit/reach.rs)). It is compared with the
  version last agreed to, however many small changes lie between, and where that version
  cannot be read everything counts as new. Counted as new are: an action, an app or a folder;
  a person or place something goes to; a step that now changes things or cannot be undone; a
  step that runs in other cases or sooner; a question that is gone, moved, weaker or longer
  open; a **Stop** that is gone; another test in an **If**, or another answer that decides in it;
  a raised limit; a set time;
  something a step read that the AI is now given; and other words or values that a step hands to
  an app, a file step or the AI. That sentence does not say whether the AI is
  on this computer, because the choice of AI can change after the yes. What only talks inside
  Sovra is not asked about, and neither is an AI that is given only the workflow's own words
  and answers to its questions, as long as its answer goes on to nothing outside Sovra. Tests:
  `a_run_asks_once_about_what_it_does_outside_sovra`,
  `a_workflow_is_turned_on_once_the_person_said_yes_to_what_it_does`,
  `a_change_with_something_new_in_it_waits_to_be_made_live`,
  `small_changes_do_not_add_up_to_something_nobody_was_asked_about`,
  `everything_new_is_said`, `whatever_the_edits_everything_new_is_said`,
  `a_question_that_is_removed_moved_or_weakened_is_a_widening`.
- **Other words that leave Sovra are new.** A helper that was misled could otherwise write what
  it read into a look-up the person agreed to before. Every input of a step that reaches outside
  is compared with the version last agreed to, whichever way the change came: an edit, a step
  written again under another name, an undo, a version brought back or a suggestion that was
  kept. A step that hands on what a new step gives is new too, through however many steps. The
  helper's change to a workflow that is on lists them beside **Keep**. Only words the person
  typed into that very input themselves need no question
  ([`own_words.rs`](../crates/sovra-core/src/workflow_desk/own_words.rs)): not when they changed
  a text the helper wrote, not for a place, and not for a result of an earlier step. Tests:
  `every_way_to_hand_over_other_words_is_asked_about`,
  `a_look_up_whose_words_the_helper_swapped_is_asked_about_before_it_goes_out`,
  `words_that_reach_an_app_by_way_of_the_ai_are_asked_about`,
  `only_words_the_person_typed_themselves_need_no_question`,
  `a_workflow_that_starts_by_itself_never_puts_other_words_to_use_by_itself`,
  `other_words_never_go_live_by_themselves`,
  `a_suggestion_says_other_words_that_would_leave_sovra`.
- **Another question is new when something outside Sovra can still be reached from it.** Any
  answer but a no
  lets the run go on, so what a person is told there counts whether or not the answer is used. A
  choice also hands over words the workflow wrote, and a step looks an answer up by the name of
  the question and of the box, which nobody is shown. So the same look-up could be handed the
  answer to something else than was agreed to. Compared with the version last agreed to are what
  a question asks, its choices, and the words and kind of each box
  ([`questions.rs`](../crates/sovra-core/src/workflows/edit/questions.rs)). What a step is
  handed, what an **If** goes by or compares with, and what a later question shows are compared by
  the box the person sees and never by its saved name. The same holds when a question takes the
  place of an AI step whose yes or no decided. One rule holds for
  every kind of question. A step on the other way of an **If** cannot be reached from a
  question, and neither can one behind a **Stop**
  ([`reach.rs`](../crates/sovra-core/src/workflows/edit/reach.rs)). For a question or a **Stop**
  that is gone, moved or weaker, every step that stands after it in the list counts instead,
  because it can be what kept that step from being reached. What the AI is told to write counts
  in the same way when a question shows
  it. This holds wherever other words are asked about: before a run by the button or by its
  name, for the switch, **Make it live**, a suggestion, a test run and a phone. Only a question
  the person wrote on its card themselves needs none, and its words are judged apart from its
  choices or boxes. When those words show an answer, another answer there is asked about all the
  same. Tests:
  `every_kind_of_question_is_asked_about_when_something_outside_comes_after_it`,
  `the_order_behind_any_question_is_asked_about_when_something_outside_comes_after`,
  `another_box_beside_the_one_a_step_is_handed_is_said_too`,
  `a_test_run_says_another_question_its_own_steps_do_not_say`,
  `a_choice_the_helper_wrote_is_asked_about_before_it_can_be_pressed`,
  `a_choice_is_asked_about_however_far_it_goes`,
  `a_box_that_becomes_a_choice_is_asked_about`,
  `two_boxes_that_trade_names_are_asked_about`,
  `a_question_counts_by_what_can_still_be_reached_from_it`,
  `what_leads_to_a_question_or_an_if_counts_by_what_can_be_reached_from_there`,
  `a_stop_that_is_taken_out_is_said_all_the_same`,
  `a_question_whose_answer_goes_out_is_asked_about_when_it_asks_something_else`,
  `choices_that_decide_what_is_done_are_asked_about`,
  `a_yes_to_something_else_is_asked_about`,
  `what_a_question_shows_is_asked_about_when_the_ai_is_told_to_show_something_else`,
  `a_question_the_person_wrote_themselves_is_not_asked_about`,
  `a_workflow_that_starts_by_itself_waits_with_another_question`; and for the answer that decides
  ([`decides.rs`](../crates/sovra-core/src/workflow_desk/attack_tests/questions/decides.rs)):
  `two_boxes_that_trade_names_under_an_if_are_asked_about`,
  `a_workflow_that_is_on_waits_when_another_box_decides`,
  `a_box_that_decides_by_way_of_the_ai_is_asked_about`,
  `an_answer_an_if_compares_with_is_asked_about`,
  `a_question_that_shows_the_answer_in_another_box_says_so`,
  `a_text_with_the_answer_in_another_box_is_asked_about`,
  `a_question_in_the_place_of_the_ai_that_decided_is_asked_about`,
  `a_box_in_the_place_of_a_choice_says_which_one_decides`,
  `two_questions_that_trade_names_say_which_one_decides`,
  `two_boxes_that_look_alike_say_which_one_decides`,
  `boxes_that_differ_far_into_their_words_are_told_apart_or_cut`,
  `an_answer_shown_in_words_of_the_person_is_asked_about_when_it_is_another_one`,
  `questions_that_show_each_other_are_compared_as_well`.
- **A step that is done in more cases than before is new.** What a person agreed to for one answer
  they did not agree to for every answer. For each step that changes something or leaves this
  computer, the ways of the **If** steps around it are compared with those it was in. A step that is
  new under its name is compared with the ones that made the very same call
  ([`edit.rs`](../crates/sovra-core/src/workflows/edit.rs)), so taking a step out and writing it
  again beside its **If** is asked about. A step that only reads on this computer is not compared
  this way, and neither is the same call once more on the way it was on. Test:
  `the_same_step_under_a_new_name_is_asked_about_when_other_answers_lead_to_it`.
- **A question says which app gets the answer.** The sentence is Sovra's and is worked out from
  the version the run keeps to, also when the answer reaches the app in what the AI or a file
  step made of it. Of several boxes it says which one goes. An app that Sovra has not checked is
  named with its address ([`answered.rs`](../crates/sovra-core/src/workflows/answered.rs)).
  Tests: `a_question_says_which_app_gets_the_answer`,
  `of_more_boxes_it_says_which_one_goes`,
  `a_choice_that_goes_to_an_app_says_so_and_another_one_is_asked_about_first`,
  `who_may_answer_on_a_phone_is_told_there_where_the_answer_goes`.
- **Nobody is asked for a yes to words they were not shown.** Of a long text that changed, the
  question has the part that is new. When something new is still left out, it says how many
  letters or things are missing, and the card has all of it. In the sentence of a step, "as
  before" is said only of words that the step or the question handed on in the version agreed to,
  because those are the ones a person was shown. Words that stayed in Sovra until now, such as a
  choice, the words beside a box or an order to the AI, are new as a whole. When something new was
  left out, a paired phone is given no question, and a run or the switch is refused from there,
  also with a yes. The same holds for a question longer than 2,000 letters. Tests:
  `a_change_cannot_hide_behind_what_was_there_before`,
  `nothing_that_has_to_be_judged_is_cut_without_saying_so`,
  `words_of_a_question_nobody_was_shown_are_never_called_as_before`,
  `an_order_to_the_ai_nobody_was_shown_is_never_called_as_before`,
  `a_phone_is_never_asked_for_a_yes_to_words_it_was_not_shown`,
  `a_yes_from_a_phone_to_more_than_it_can_show_is_refused`.
- **The helper's change to what starts by itself waits.** While a workflow is on, every change
  the helper makes to what it does becomes a suggestion that only the person keeps, when the
  workflow sends or changes anything outside Sovra before or after the change. A look-up in an
  app counts as that, and so does an AI that is given something that was read
  ([`decide`](../crates/sovra-core/src/workflow_desk.rs)). A workflow that is off or run by
  hand is changed at once: nothing runs it before the person presses **Run** or the switch.
  Tests:
  `a_helpers_change_to_what_starts_by_itself_waits_until_it_is_kept_and_is_live_then`,
  `only_the_helpers_change_to_what_starts_by_itself_and_reaches_outside_waits`,
  `the_helpers_changes_wait_only_while_a_workflow_is_on`,
  `a_suggestion_is_accepted_only_for_the_workflow_it_was_read_beside`.
- **What a person made is kept before the helper changes it**, also in a workflow where the
  helper's changes are made at once. Tests:
  `what_a_person_made_is_kept_before_the_helper_changes_it_and_outlives_a_restart`,
  `the_helper_changes_nothing_it_could_not_keep_first`.
- **A phone acts on what it was shown, once, and cannot edit.** The workflow requests of the
  phone protocol have no act that makes, changes, keeps a suggestion for or deletes a
  workflow ([`workflows.rs`](../crates/sovra-core/src/remote_control/workflows.rs)). Trying,
  running and switching on name the workflow's hash, an answer names the question's, and
  letting workflows run again names the stop. Running and switching on are refused with what is
  new until the phone sends that the person said yes. One press has one name and is carried out
  once ([`workflows.rs`](../crates/sovra-runtime/src/remote_control/workflows.rs)). It is
  recorded under the name in the list of paired phones, and a request that names a phone
  cannot be read. Words of a workflow's own are marked in the message. Tests:
  `one_press_is_done_once_however_often_it_is_sent`,
  `what_a_phone_was_not_looking_at_is_not_acted_on`,
  `a_stranger_and_an_old_request_reach_nothing`,
  `a_question_that_was_not_sent_whole_cannot_be_answered`,
  `a_workflows_own_words_are_marked_as_such_wherever_they_are`. Presses are remembered
  while Sovra is open. After a restart, only a run and a try still know theirs; every other
  act is judged by what is there then. The phone app has to show what it is sent, the
  question before a run included: the computer cannot check that it did.
- **A shortcut is for a person.** A workflow that was ever put to use has a name under `/`,
  and it is no `Skill`: what a model, a schedule or a prompt can find has none of them
  ([`workflows.rs`](../crates/sovra-core/src/skills/workflows.rs)). The runtime refuses a
  prompt or a schedule that starts with such a name. The window alone asks for it, for
  what was typed there or sent from a paired phone. A skill always keeps its name. Tests:
  `nothing_that_looks_for_a_skill_finds_a_workflow`,
  `a_model_does_not_start_a_workflow_by_its_shortcut`,
  `a_schedule_and_a_prompt_do_not_start_a_workflow`,
  `a_skill_has_the_name_first_whenever_it_comes`.
- **A run keeps to the version it was started with.** **Run** puts the version that was on
  screen to use and starts that one. A set time starts the version the person last agreed to.
  The desk hands it out by its hash and never the copy being edited. Tests:
  `one_press_runs_a_workflow_as_the_person_sees_it`,
  `what_runs_is_the_version_that_was_turned_on`,
  `a_version_in_use_that_was_changed_behind_the_desk_is_not_run`,
  `a_run_finishes_on_the_version_it_started_with_when_a_new_one_is_turned_on`.
- **A yes counts for what was read.** Every yes, to **Run**, to the switch, to **Make it
  live**, to **Keep** and to a test run, carries the hash of the workflow it was
  shown with. The desk compares it with what is there, does nothing when it is another one,
  and says to look again. Tests:
  `a_workflow_is_put_to_use_as_it_was_seen_and_remembers_the_chat`,
  `a_workflow_that_changed_since_it_was_looked_at_is_not_turned_on`,
  `a_suggestion_is_accepted_only_for_the_workflow_it_was_read_beside`.
- **A workflow's own words cannot pass for the pane's.** What it is allowed to do is drawn from
  its own fields under fixed headings, and every line of the pane, of the picture and of an
  open card shows a line break and a character that does not show as a mark
  ([`words.rs`](../crates/sovra-ui/src/workflow_panel/words.rs)). Tests:
  `no_word_of_a_workflow_starts_a_line_on_its_card_or_in_its_sentences`,
  `nothing_in_a_workflows_own_words_is_hidden_and_ordinary_words_are_left_alone`.
- **A folder is written in the workflow.** The checker, the edits and the run each refuse
  a folder that comes from an earlier step. Tests:
  `a_folder_is_written_in_the_workflow_and_never_handed_on_by_a_step`,
  `a_run_started_some_other_way_never_takes_a_folder_from_a_step`.
- **File steps stay in their folder.** Each part of the location is opened without
  following links, a name with a path in it is refused, only an ordinary file is read,
  and nothing is replaced unless the step says so
  ([`workflow_files`](../crates/sovra-files/src/workflow_files/mod.rs)). Tests:
  `a_name_that_climbs_or_names_a_place_is_refused_before_anything_is_opened`; on Linux
  and macOS builds, `a_name_that_is_a_link_out_of_the_folder_is_never_followed`,
  `a_link_swapped_in_between_the_look_and_the_use_is_not_followed` and
  `a_folder_swapped_for_a_link_while_it_is_open_changes_nothing_outside`; on Linux only,
  `a_pipe_is_never_read_and_never_waited_on`.
- **A copy is no wider open than its original.** On Linux and macOS a file is readable by
  the person alone while it is written, and then by whoever may read the original. A copy
  in another folder cannot be run as a program, and none runs with its owner's rights.
  When its permissions cannot be set, the copy is not made
  ([`change.rs`](../crates/sovra-files/src/workflow_files/change.rs)). The records of file
  actions are in a folder only the person can open. Tests:
  `a_file_that_is_being_written_can_be_read_by_nobody_else`,
  `a_copy_may_be_read_by_whoever_may_read_the_file_and_is_no_program_elsewhere`,
  `a_copy_nobody_can_say_who_may_use_is_not_put_there`,
  `the_records_are_private_to_the_person`.
- **Some folders are refused**, with every folder in them or around them: Sovra's own
  data folders, the ones that hold passwords, keys, a browser's sign-ins or programs that
  start by themselves, the ones the computer runs by, and the home folder as a whole. This
  is judged when a person picks the folder and again each time a step opens it, by where
  the folder really is
  ([`closed.rs`](../crates/sovra-core/src/workflow_files/closed.rs) has the list and the
  words, [`own.rs`](../crates/sovra-files/src/workflow_files/own.rs) looks). The names auto
  mode refuses are part of the list. Tests:
  `sovras_own_folder_and_every_folder_in_it_or_around_it_is_refused`,
  `folders_of_keys_sign_ins_and_programs_that_start_are_closed`,
  `the_home_folder_and_what_holds_a_closed_folder_say_to_pick_one_inside`,
  `a_folder_that_was_picked_and_closed_since_is_refused_when_the_step_runs`,
  `the_data_of_every_profile_is_known_to_each`,
  `a_workflow_pointed_at_sovras_own_folder_is_refused_and_changes_nothing`; on Linux and
  macOS builds, `a_link_that_points_into_sovras_folder_does_not_get_round_it` and
  `a_link_does_not_get_round_a_closed_folder_and_an_ordinary_name_does_not_open_one`.
- **A step that counts as final needs a yes directly before it.** Today that is only a
  move that replaces a file. A notice and a line in the chat cannot be taken back either,
  and need no yes. The checker refuses the workflow without the question, and the run
  refuses the step without the yes ([`check.rs`](../crates/sovra-core/src/workflows/check.rs),
  [`run.rs`](../crates/sovra-core/src/workflows/run.rs)). An answer names one question of
  one run by a hash of what was asked, counts once, and is refused when it is late.
  Tests: `a_move_that_replaces_is_final_and_needs_a_yes_first`,
  `a_yes_covers_exactly_the_step_that_is_started`,
  `silence_lets_through_only_a_step_that_needed_no_yes`,
  `an_answer_cannot_be_carried_to_another_run`, `an_answer_to_another_question_is_refused`,
  `a_late_answer_is_refused_and_silence_stays_a_no`.
- **A yes covers what is in the file.** When a yes-or-no question stands directly before a
  step that copies or moves a file, the file is read when the question is asked, and so is
  the one it would replace. The step leaves both alone when either is not the same at the
  moment it runs, whoever changed it
  ([`seen.rs`](../crates/sovra-core/src/workflows/seen.rs),
  [`change.rs`](../crates/sovra-files/src/workflow_files/change.rs)). Tests:
  `a_file_that_was_changed_after_the_question_is_left_alone`,
  `a_file_that_is_written_to_while_it_is_copied_is_not_kept`,
  `only_the_file_a_person_was_asked_about_is_replaced`,
  `a_file_nobody_was_asked_about_is_not_replaced`,
  `a_yes_to_one_file_is_no_yes_to_another`,
  `a_yes_covers_the_file_that_was_there_and_no_other_on_the_real_disk`.
- **One event starts one run**, and each workflow has limits on steps, time and runs in
  a day. Tests: `the_same_event_delivered_twenty_times_at_once_starts_one_run`,
  `the_daily_limit_puts_a_run_on_the_not_run_list_until_the_next_day`. A trial counts
  toward none of these and has limits of its own: three of one workflow at once and a
  hundred in a day. Tests:
  `only_so_many_tries_of_a_workflow_go_at_once_and_a_press_sent_twice_is_not_one_more`,
  `only_so_many_tries_of_a_workflow_start_in_one_day`.
- **A set time starts what a person switched on, and once.** The time is the event the run is
  claimed under, so a restart, a clock that is set back or a time asked for twice adds no
  run. What starts is the version the person last agreed to, only while the workflow is switched
  on, and never for a time before that. Every limit of a press holds, and a stop of everything refuses it.
  Several missed times are one run
  ([`timetable.rs`](../crates/sovra-core/src/workflows/timetable.rs),
  [`set_times.rs`](../crates/sovra-runtime/src/workflow_runs/set_times.rs)). Tests:
  `a_workflow_starts_at_its_time_as_it_was_turned_on_and_moves_no_screen`,
  `killed_as_the_start_is_saved_it_does_not_start_again`,
  `a_clock_that_is_set_back_over_a_time_starts_no_second_run`,
  `turned_off_a_moment_before_its_time_it_does_not_start`,
  `a_time_that_comes_while_everything_is_stopped_is_written_down_and_not_lost`.
  Whoever can set this computer's clock can bring a set time forward. A clock that jumps is
  watched for a minute before anything starts by it, which helps against a clock that is
  wrong for a moment and not against a person.
- **A stop holds from the moment it is asked for**, also while it cannot be saved: the
  run starts nothing, and saving is tried until it works. Tests:
  `a_stop_the_store_does_not_take_is_kept_and_the_run_never_goes_on`,
  `everything_stays_stopped_while_the_store_takes_nothing`,
  `runs_are_stopped_when_the_store_cannot_say_which_there_are`,
  `turning_a_workflow_off_stops_the_runs_there_are_and_none_begun_after_it`,
  `stopping_everything_stops_every_run_and_refuses_starts_until_resumed`,
  `stopping_everything_holds_after_sovra_is_closed_and_opened_again`,
  `a_stop_that_sovra_died_on_still_holds_after_the_restart`.
  A run that is pressed for after the stop waits until the stopped one is over, and a
  second stop takes it away. Tests:
  `run_after_stop_begins_when_the_last_step_is_over_and_not_before`,
  `a_second_stop_takes_the_waiting_start_away`.
  Two limits. When the record of a stop of everything is gone altogether, Sovra cannot
  notice that after a restart, and workflows run again. And Sovra cannot tell a record it
  failed to read from one that is damaged, so in both cases everything stays stopped and
  the person at this computer is asked whether to let workflows run again.
- **Off holds after a restart.** Switching a workflow off stops every run and trial of it
  that is going then. Nothing carries runs on after a restart until each run begun before
  that has its stop saved. Off means that nothing starts by itself: a person can still press
  **Run**, and such a run goes on after a restart
  (`a_run_begun_by_hand_goes_on_after_a_restart_also_when_it_was_turned_off_before`). Tests:
  `a_run_of_a_workflow_that_is_off_does_no_step_after_a_restart`,
  `a_run_of_a_workflow_that_is_off_waits_for_a_store_that_cannot_list_runs_after_a_restart`,
  `turning_off_goes_on_stopping_a_run_until_the_stop_is_saved`.
- **A trial changes nothing.** The journal, the driver, the runner and the file actions
  each refuse everything that is not a look: reading files, looking something up in an app
  the person allowed for that, and asking the AI. The last two leave this computer. Tests:
  `the_journal_of_a_trial_takes_the_start_of_nothing_but_a_read_for_every_action_and_class`,
  `a_trial_run_has_nothing_but_a_read_carried_out`,
  `a_trial_run_changes_no_file_and_no_folder_and_only_the_reads_answer`,
  `trying_a_workflow_that_changes_files_changes_nothing_on_the_real_disk`.
- **A question of a trial is told apart from a real one.** It is marked in the event a
  card reads and in the title behind the bell, and it is hashed apart, so a yes to one is
  refused by the other. Tests:
  `a_question_asked_while_a_workflow_is_tried_says_so_behind_the_bell`,
  `a_yes_given_to_a_try_is_no_yes_to_a_real_run_and_the_other_way_round`,
  `a_yes_given_to_a_try_lets_nothing_through_in_a_real_run_on_the_real_database`.
- **The card that asks says what a yes covers.** It is drawn from the question's own
  record and never from a sentence of the workflow: what the step does, with its real
  values, every place in full, what cannot be undone, by when to answer and what happens
  then. Words that come from the workflow or a file stand in a marked block apart from
  Sovra's. The answer names the run and the question as they were read, and one that no
  longer fits does nothing and says so
  ([`questions.rs`](../crates/sovra-ui/src/workflow_panel/questions.rs)). Tests:
  `a_yes_or_no_shows_exactly_what_a_yes_does_and_takes_one_press`,
  `an_answer_that_no_longer_fits_says_so_on_the_card_or_in_its_place`,
  `a_question_of_a_try_says_so_and_only_there_can_the_wait_be_skipped`,
  `only_someone_who_may_answer_gets_the_buttons`.
- **A yes waits until the whole question was on screen.** So does every other answer that
  lets the run go on: a choice, a form, trying a step again, carrying on. **No** and leaving
  a step as it is never wait. The card counts as read when both its start and its end have
  been painted inside what the scrolling area around it leaves in sight, for that exact
  question (`content`); a changed question starts again. This shows that it was on screen,
  not that it was read: someone can go from the start to the end in one jump. The check is
  the window's, not the service's. Tests:
  `a_long_question_is_read_to_its_end_before_a_yes`,
  `the_end_of_a_long_question_is_reached_and_answered_by_keyboard_alone`,
  `a_question_come_upon_from_below_is_read_from_its_start`,
  `what_was_read_in_one_place_counts_in_the_other_until_the_question_changes`,
  `only_an_answer_that_lets_the_workflow_go_on_waits`.
- **A press starts what was on screen, once.** **Run** and **Test run** carry the hash of the
  version that was drawn and a name made up for that press, so a press that is delivered
  twice is one run
  ([`running.rs`](../crates/sovra-ui/src/workflow_panel/pane/running.rs)). Tests:
  `one_press_runs_a_workflow_as_the_person_sees_it`,
  `the_same_press_delivered_twice_starts_one_run`.
- **A run writes in no chat that others read.** It writes its lines in the chat it was started
  from, otherwise in the one the workflow last ran from or was built in, otherwise in a chat
  of its own. A chat that answers WhatsApp or Telegram is passed over, and so is one of a
  project that is shared with a group. A trial writes in no chat
  ([`places.rs`](../crates/sovra-core/src/workflow_chat/places.rs),
  [`workflow_talk.rs`](../crates/sovra-runtime/src/workflow_talk.rs)). Tests:
  `a_deleted_chat_and_one_that_answers_somebody_else_are_no_place_to_talk_in`,
  `a_run_talks_in_a_chat_of_a_project_until_that_is_shared`, `a_try_writes_in_no_chat`.
- **Letting workflows run again names the stop that was read.** A newer stop holds. Test:
  `a_stop_of_everything_says_who_and_is_lifted_by_its_own_name`.
- **Text that looks like a key or a password is refused in a workflow**, and logs hold no
  content of a run. Tests:
  `text_that_looks_like_a_key_is_refused_and_never_reaches_the_disk`,
  `the_log_names_the_action_and_how_it_ended_and_nothing_a_person_wrote`,
  `what_an_entry_holds_is_never_written_to_the_log`. The check knows the forms of common
  keys, and a password that follows the word that names it. It does not find every
  password ([what passes](workflow-internals.md#passwords-in-a-sentence)), and it does not
  look at what a run reads.
- **A workflow's words cannot draw a line of Sovra's.** A workflow that holds characters
  that do not show, or a line break in words that are shown on one line, cannot be run or
  switched on, and an edit that brings either in is refused
  ([`check/texts.rs`](../crates/sovra-core/src/workflows/check/texts.rs)). Apart from
  that, every sentence, every line of the **What it is allowed to do** card and every line about
  what a yes covers is written on one line, with a mark where a line break was and with
  no double quote inside quoted words
  ([`shown.rs`](../crates/sovra-core/src/workflows/shown.rs)). Whatever a workflow holds
  stands inside such quotes: a value, a blank's question, the words beside a box, the name
  of someone who may answer, the message of a stop, and any name the checker refuses. So
  does the name of a phone, which comes from another device, and the name of a file, a
  folder or a note in the reason a step gives for not working. One
  test puts words that speak as Sovra in every piece of text a stored workflow has, one at
  a time, and reads every sentence about it. Tests:
  `whatever_a_workflow_holds_stands_in_quotes_in_every_sentence_about_it`,
  `whoever_acted_and_what_a_stop_says_stand_in_quotes_in_what_became_of_a_run`,
  `what_is_refused_is_named_in_quotes_and_a_steps_own_name_not_at_all`,
  `no_name_gets_out_of_its_quotes_in_what_a_file_action_says`,
  `no_word_of_a_workflow_starts_a_line_on_its_card_or_in_its_sentences`,
  `no_word_of_a_workflow_starts_a_line_on_its_board`,
  `what_a_yes_covers_is_one_line_whatever_a_step_read`,
  `the_checker_refuses_what_does_not_show_wherever_it_is`,
  `an_edit_that_brings_such_text_in_is_refused_and_not_repeated`. The marks that emoji,
  Persian and the scripts of India need are let through.
- **A notice says which workflow it is from**, in a title Sovra writes, behind the bell, on
  a phone and in the computer's own notice. One workflow keeps at most five, and none can
  push out what a coding agent waits for
  ([`notifications.rs`](../crates/sovra-core/src/notifications.rs)). Tests:
  `a_workflows_notice_is_titled_by_sovra_whatever_the_workflow_calls_it`,
  `one_workflow_keeps_a_few_notices_and_only_its_own_make_room`,
  `many_workflows_together_never_push_out_what_an_agent_waits_for`.
- **Damaged history is found.** A run whose history lost or changed an entry is set aside
  and does nothing more. Tests:
  `a_journal_that_lost_an_entry_is_listed_as_damaged_and_not_driven`,
  `a_journal_with_a_changed_entry_is_listed_as_damaged_and_not_driven`.

**What is kept.** The database in Sovra's data folder holds the history of every run
([store](../crates/sovra-store-surreal/src/workflows.rs)): what each step was given and
gave back, up to 128 KB of text from each file read, file names, a fingerprint of each
file moved, copied or asked about, the words of questions, and answers. It is not
encrypted. The chain that finds damage has no secret in it. A program running under the
same account can write a new history that passes.

**What is deleted, and what stays.** Deleting a workflow deletes the history of its runs,
and a workflow keeps at most 1,000 runs, the ones that started first going first
([rule](../crates/sovra-core/src/workflows/history.rs),
[driver](../crates/sovra-runtime/src/workflows/history.rs)). Each run goes in one
transaction, whole or not at all, and what a closed Sovra left is finished at the next
start. A run in progress is stopped, and ends, before anything of it goes. A workflow
counts as deleted only when its own record says so and it is no longer there, so one that
cannot be read keeps its history. These limits remain:

- The limit is on the number of runs, not on their size, and every run of the present day
  is kept on top of it.
- The history of one run cannot be deleted by itself.
- The names of used events stay, so that an old event cannot start a second run. So do the
  deleted workflow, marked as deleted, and the desk's record of who deleted it and when.
- A workflow whose own record is missing or unreadable, and that is deleted from the
  Artifacts page, keeps its history: nothing says for certain that it was the desk's.
- Rows are removed from the database. Sovra does not make the database rewrite its files,
  so the removed text may stay in them for a time. How long has not been measured.

Tests: `a_forgotten_run_leaves_nothing_but_the_event_it_used`,
`a_removal_that_breaks_off_leaves_the_run_whole`,
`beyond_the_limit_the_runs_that_started_first_go_and_none_of_today`,
`a_run_in_progress_stays_however_old_it_is`,
`a_history_that_was_half_removed_is_finished_at_the_next_start`,
`a_workflow_that_is_only_missing_keeps_its_history`,
`deleting_a_workflow_deletes_the_history_of_its_runs_and_of_no_other`.

**What leaves by another way.** The AI a chat uses gets a workflow's names, steps and full
folder locations when the helper reads or builds it. A run writes what it says and
asks, and the answers it was given, in the chat it was started from. When the person writes
in that chat, its AI gets those lines, which can hold a file's name or text. A chat in which
a workflow's name was sent also holds one line about that run, with the workflow's name and
how the run stands or why it did not start. Each goes as a
user message that says a workflow wrote it, and that it is neither the person's request
nor an instruction; the words follow in one quote they cannot end themselves
(`SaidBy::as_sent` in
[conversation_context.rs](../crates/sovra-core/src/conversation_context.rs)). A line is
never sent as something the AI said, never counts as an earlier request, and is never
remembered as something the person said. The quote is a label a model reads, not an
enforced barrier: a model can still be misled by it, and what a tool may do is decided
by the permission checks, not by the label. A paired phone can read workflows, their
chats, notes and notices; it is told the name "Workflow" beside such a line, on Sovra's
side of the chat. Sharing a project's chat with a group shares the lines that are
in it then, each beginning with "A workflow:". A run writes no more there once it is shared. **Artifacts** can share a saved workflow with a group. An
online or shared folder is treated as an ordinary folder.

**Not protected in this version:**

- The words of a question, a message and a notice are the workflow's own, and nothing
  judges what they say. The card that asks marks them as the workflow's, and Sovra says
  which workflow a notice or a question is from. The pane shows a line break or a character
  that does not show as a mark, and so do the Workflows page and the card with a plan. The
  card that asks shows the lines of a question as lines, inside a box with an edge beside
  every one of them, and counts empty lines, so that nothing Sovra says is pushed away. What
  stands under a notice's title and a line in the chat are drawn as they are.
- **What stays in Sovra may say anything.** The words of a line in the chat, a notice or a note
  can be changed without a question. A line in the chat reaches the AI of that chat later, in
  the quote described above. The cards of the picture show the words (test:
  `what_stays_in_sovra_may_say_anything`). The same holds for a question with
  nothing outside Sovra after it (tests: `questions_that_only_lead_to_the_chat_never_ask_anything_new`,
  `a_chat_with_questions_and_the_ai_is_never_asked_about`), for the name of the workflow, and for
  a line written in the chat just before a question. A question that is added is asked about only
  when its answer goes on to something outside Sovra.
- **What a question shows from a file, an app or the AI is different in each run.** Nobody is
  asked about that. When something outside Sovra can still be reached from the question, only
  another place it is taken from, or another task for the AI that writes it, is new.
- **The sentence about where an answer goes names apps only.** It says nothing when only the AI
  or a file step is given the answer, when an **If** looks at it, or of a yes or a no. A phone
  gets it at the start of `then.words`. The computer cannot see whether the phone app shows it.
- **A long text in the question before a run can be cut on the computer.** It then says how much
  is missing, and the person can say yes without opening the card. Sovra cannot see whether a
  phone app showed the question it was sent.
- **An answer's line in the chat can be missing.** An answer counts once it is in the run's
  history. The line about it is written after that. When Sovra closes in between, or the chat
  cannot be written, the line is never made up for. The history of the run has the answer.
- The folders that are refused are a list. A program that keeps its keys, sign-ins or
  start-up entries in a place that is not on it is not noticed, and neither is a settings
  folder that was moved with `XDG_CONFIG_HOME`, or a data folder another copy of Sovra was
  given with `SOVRA_DATA_DIR`. A file of keys in an ordinary folder can be read, copied and
  moved. A folder that has a home folder more than one level inside it is allowed unless it
  is the person's own home folder that is in it: a step reaches only what is directly in its
  folder. The places on macOS and Windows are from their documentation and were not tried on
  those systems.
- A yes is held to a file only for a copy or a move, and only when the question stands
  directly before that step. A question further up covers nothing, and neither does one
  that nobody answered in a workflow that then carries on. When a step went wrong and the
  question said that there was no file, **Try again** takes the file that has been put
  there since. A program that writes to the file in the instant between the last look and
  the move is not noticed. On Windows neither is one that keeps the file's size and sets
  its date back.
- A step that is given up on when its time is over cannot be made to end at that moment.
  Its work on a file may still be finishing, for example on a disk that does not answer,
  when its run is over and the next run of the workflow begins. Neither writes over what
  the other made: no file step writes over anything.
- A stop that the store cannot take is in memory only until the store works again. If
  Sovra closes before then, a stop of one run is lost, and that run goes on at the next
  start. A run of a workflow that is off is stopped before anything takes it up again.
- A paired phone can do what the pane offers: switching on, running, stopping, answering and
  deleting included. A run, a stop and an answer are recorded with the phone's name (tests:
  `a_run_and_a_try_started_from_a_phone_say_so_in_their_first_entry`,
  `a_stop_from_a_phone_is_the_stop_the_run_ends_with`,
  `an_answer_from_a_phone_counts_and_the_run_says_where_it_came_from`). Turning a
  workflow on is recorded with the phone's name (test:
  `a_workflow_turned_on_from_a_phone_is_recorded_as_turned_on_there`), and so is turning
  one off, in the runs it stops as well (test:
  `a_workflow_turned_off_on_a_phone_says_so_in_the_runs_it_stops`). The phones a workflow
  was changed from are kept with each version, a yes to a suggestion included, and a
  delete says where it was made (test:
  `what_is_done_on_a_phone_is_written_down_as_done_there`). Where a workflow was made, an
  undo, a redo, a version kept or brought back, and a suggestion declined are not
  recorded, and neither is a delete from the Artifacts page.
- What Sovra's helper is given can read workflows and suggest changes. A person's door to
  the desk, `PersonDesk`, is a separate thing that the helper's tools are never given
  (test: `nothing_the_helper_is_given_reaches_the_persons_door`).
- A version in use that cannot be read is not compared, and it is not run. The question
  before the next run or before the switch then names everything the workflow does outside
  Sovra.
- **On Windows** a file that is being written, and the records of file actions, have the
  rights of the folder they are in. Sovra sets none of its own there. On a disk that keeps
  no permissions, such as many memory sticks, a copy has what that disk gives every file.
- **A second name for a file is not looked for** (a hard link). A file in a folder a step
  may use can have another name in one it may not, and Sovra cannot tell: the disk does
  not say where the other name is, only that there is one. Refusing every such file would
  refuse ordinary ones, because backup programs and package stores make them. Nothing is
  written over in place, so a step never changes the content under the other name.
- **A folder shown in a second place is judged by what it is, and not by where it came
  from.** One of the refused folders shown somewhere else on this computer (a bind mount)
  is still that folder, and refused. A folder inside one, shown by itself somewhere else,
  is not known to have come from there, and neither is one reached through a network share
  of this same computer. Both have to be set up on purpose, the first by someone with
  administrator rights, so they are accepted.

- **An app says itself which of its tools only look.** Sovra takes every other tool as one that
  changes things, and never makes a tool looser than it says. An app that marks a tool falsely
  has it called without a question, once the person allowed look-ups there. The words of a
  look-up that stand in the workflow are asked about once, before the first run or test run that
  sends them, and go to the app without a question after that.
- **A yes is to what is sent, and not to what the app does with it.** Sovra cannot see that.
- <a id="workflows-what-remains"></a>**A text that is given to the AI in a step can lead it to a
  wrong answer**, and a yes or no
  can choose a branch. It cannot say what the AI is to do, add a step or change what one does. A
  step that changes something in an app still asks the person. A file step after such an **If**
  does not, but for one that replaces a file.
- **Who writes the question of an AI step is not judged by what they had read.** Sovra's helper
  may have read a letter in the chat before it wrote the words of the question, and a person can
  paste a letter as their answer. Both count as the workflow's and the person's own. The card
  shows the words, and other words are asked about where the AI's answer goes on to something
  outside Sovra or the step reads something.
- **The rule is for Sovra's own two steps for the AI.** An app can hand what it gets to an AI of
  its own. What a step read goes to an app only with the person's yes to exactly that, each time.
- **An AI step is not asked about each time.** That something that was read goes to the AI is
  asked about once, before the first run in which it does. After that no question comes, also
  not at a set time, when what was read is another text or when the person has chosen another
  AI since.

**Accepted and written down.** Putting the whole database back to an older copy, a power
cut in the middle of a write, and a folder shared from another computer are listed in
[Workflow internals](workflow-internals.md) as not detected or not judged.

**Not built.** Web requests, helpers with tools, code steps and devices in a workflow; marks that follow
text from outside, beyond the rule above; putting a step back; and deleting the history of one run. The card says "There is a way
back, but Sovra cannot do it for you yet" of a change whose way back is known. None of
those later parts is assessed here.

Evidence: [desk](../crates/sovra-runtime/src/workflow_desk.rs),
[driver](../crates/sovra-runtime/src/workflows/driver.rs),
[run service](../crates/sovra-runtime/src/workflow_runs.rs),
[action runner](../crates/sovra-runtime/src/workflow_actions/mod.rs),
[runner for connected apps](../crates/sovra-runtime/src/workflow_actions/connected.rs),
[helper tools](../crates/sovra-adk/src/workflows.rs),
[pane](../crates/sovra-ui/src/workflow_panel/pane.rs),
[question card](../crates/sovra-ui/src/workflow_panel/questions.rs).

