# Security Policy

SovraHarness is source-available under the Sustainable Use License (see
[LICENSE](LICENSE)). This policy applies to everyone with access to the
repository.

## Reporting a vulnerability

Use the repository's **Security → Report a vulnerability** option when available
to send a private report to the maintainers. Do not include vulnerability details
in public issues, pull requests, logs, or screenshots.

If private reporting is unavailable, contact a maintainer listed in
[CODEOWNERS](.github/CODEOWNERS) through a private contact method on their GitHub
profile. If no private contact is listed, open an issue asking only for a private
security contact, without describing the vulnerability. Repository maintainers
should enable private vulnerability reporting before the public launch.

Include the affected version or commit, OS, reproduction steps, expected impact,
and a minimal example with secrets and personal data removed. Coordinate a fix
and disclosure timeline with maintainers; no response-time guarantee is offered.

## Public crash reports

**Post public crash report** uses the connected GitHub account to post to
SovraHarness only when clicked. Automatic reporting starts off and requires
separate consent. Sovra keeps one recent crash record locally. Public reports
contain the app version, platform and recognized Sovra source location.
Logs, panic messages, conversations, files, absolute paths and secrets stay
out of the report.
See [Bug reports](docs/bug-reports.md).

## Supported versions

Report issues against the latest release or current `main`, and identify the
version you tested. There is no published long-term support or older-version
backport policy.

## Handling secrets

- Installed/release builds keep API keys in the **OS keychain** (via `keyring`).
  The user-approved exception is debug development with `SOVRA_DEV=1`, which uses
  separate plaintext files under the app data directory's `dev-credentials/`.
  Unix saves enforce directory mode 0700 and file mode 0600. Release builds ignore
  the flag. No key is copied automatically between stores or included in packages.
  The second development window has its own credential directory, phone identities, and authenticated control endpoint.
  Secrets must never enter repository files, logs, or commit history.
- Signing and notarization credentials exist only as GitHub Actions
  secrets consumed by `.github/workflows/release.yml`.
- The paused Apple Silicon packaging workflow targets a self-hosted Mac.
  The update rehearsal uses a disposable self-hosted Mac and accepts a
  manual run on `main` only. GitHub Actions is disabled for the repository.
- If a secret is ever committed, treat it as compromised: rotate it
  immediately, then remove it from history.

## Dependency and build posture

- TLS is rustls only; OpenSSL is banned (`deny.toml`).
- No git dependencies or wildcard versions; every dependency is pinned
  through the root `[workspace.dependencies]` and vetted by local `cargo xtask ci`
  (`cargo-deny` checks licenses and advisories).
- `unsafe` is forbidden across the workspace.
- The Rust toolchain is pinned (`rust-toolchain.toml`). Sovra is currently
  distributed from source; binary publishing is paused.
  Previously published installers remain on GitHub and their update checks still
  verify package hashes. New source changes are not delivered through those feeds;
  build them from this repository. See [Source versions](docs/releasing.md).

## Data and execution boundaries

The OS keychain protects credentials, not the whole workspace. By default,
memory, attached files, schedules, coding sessions, plugin data and group
records live in owner-only files under app data; WhatsApp pairing keys live in
its local session database. Development and installed launches share the
app-data root, apart from their separate credential stores. See
[Configuration and local data](docs/configuration.md).

People can turn on **opt-in local data encryption (`SVE1`)** during first-time
account setup (by checking **Encrypt Sovra's local data on this computer**) or
anytime under **Settings → Account & security** (also reachable via
`/encryption`, `/security`, `/local-encryption`, or clicking the account
profile in the sidebar). See
[Login and local encryption](docs/login-and-server-alpha.md#opt-in-local-data-encryption).

- **Cryptography and keys:** Sovra uses envelope encryption with a random
  256-bit Data Encryption Key (DEK) held in zeroized memory (`zeroize`) and
  wiped immediately on Lock or quit. Each covered store derives its own
  domain-separated subkey via BLAKE3 KDF (`sovra-local-v1:<domain>`) and
  encrypts with AES-256-GCM using 96-bit random nonces (`SVE1` envelopes:
  single-shot up to 64 KiB and 64 KiB chunked streaming with chunk-index and
  final-chunk AAD binding). The passphrase Key Encryption Key (KEK) uses
  Argon2id (`m = 64 MiB`, `t = 3`, `p = 1`, 16-byte random salt) recorded in
  owner-only `vault.json` (`0600` on Unix / owner-only DACL on Windows). A
  one-time 160-bit Crockford Base32 recovery key (`XXXX-XXXX-…`, 8 groups of 4
  characters) wraps an independent copy of the DEK and can be regenerated in
  Settings, invalidating the previous key.
- **Unlock modes and locking:** The default unlock mode (**Ask for my
  passphrase when Sovra opens**) keeps the key absent from disk and only in
  RAM while unlocked. Optional **Unlock automatically on this computer (OS
  keychain)** wraps the DEK with a profile-scoped random key in the OS
  keychain and is unavailable in `SOVRA_DEV=1` debug launches so plaintext
  `dev-credentials/` is never used for vault keys. Locking (**Lock Sovra now**,
  sidebar lock button, `/lock`, or optional idle auto-lock at 15 min / 30 min /
  1 hour) flushes encrypted memory, unmounts the in-memory store, wipes the
  DEK, clears visible UI workspace state, pauses paired-phone remote control
  (`"Sovra is locked on this computer."`), and shows the Unlock screen.
  Startup does not load workspace data or allow paired-phone remote control
  while locked or signed out.
- **Covered stores when enabled:** `memory/` (`SurrealStore` runs in memory
  via `kv-mem` while unlocked and persists atomically to `memory/memory.sve1`,
  leaving zero plaintext SurrealKV files on disk while encrypted),
  `attachments/`, `code/snapshots/`, `code/` (`sessions.json`, conversation
  files and `unfinished/`), `schedules.json`, `notifications/`,
  `models/connections.json`, `connected-services/services.json`,
  `storage/places.json`, `terminal/settings.json`, `remote-control/phones.json`,
  `plugins/` (`plugins.json` and plugin workspace data), and `groups/`
  (`groups.db` records, sealed while encryption is on, or `group*.json` if the
  database cannot be opened). Turning encryption on or off migrates these stores
  atomically without a restart; on SSDs and copy-on-write filesystems,
  deleting prior plaintext files when turning encryption on later does not
  guarantee physical erasure of old blocks (enabling it during first-time
  setup avoids writing plaintext first).
- **Outside Sovra's local encryption boundary:** Public downloaded AI model
  weights (`laya/`, `training/tune/models/`, `voice/installed/`,
  `screen-packages/`), external-process data (`chrome-profile`,
  `local-databases/mysql`, `local-databases/sqlite`, `whatsapp/session.sqlite`,
  `file-index/`), training runs and project recordings, ephemeral IPC files
  (`running/`, `development-control/`, `bug-reports/`), application logs
  (`logs/`, directory tightened to `0700` on Unix; no universal
  secret-redaction filter), external project folders (`~/Sovra Projects`), and
  data sent to cloud AI models, connected services or Groups.
  `sovra --code-headless` refuses to run against an encrypted profile; unlock
  Sovra in the desktop app instead.

Local account sign-in still shares one workspace profile per OS user and does
not establish per-account data isolation: use separate OS accounts to separate
people on one computer. Native Google App Sign-In refuses to silently merge
into an existing local password account with the same email, and its loopback
OAuth callback reads full headers, rejects duplicate `code`/`state`/`error`
parameters, sets `Content-Length`, `Cache-Control: no-store`,
`Content-Security-Policy` and `Referrer-Policy: no-referrer`, and closes the
socket cleanly. Local password sign-in, password changes, account deletion and
vault unlock enforce exponential backoff after 3 consecutive failed attempts
(`1s → 2s → 4s → 8s → 15s`, reset on success). Terminal commands and approved
local MCP programs run with the person's OS rights; they are not sandboxes.
Remote model and tool connections can receive content needed for the request.
Group Internet reach uses discovery and encrypted relays by default. Review the
[network inventory](docs/network.md) when assessing an offline deployment.

A screen made from a description runs code a model wrote. It runs in the same sealed
browser as plugin pages: no network and no browser storage. It can include libraries and
fonts from jsDelivr and cdnjs. Sovra downloads them without redirects, pins the exact version and a
SHA-256 of the contents, and serves them as local files, so library code runs inside the same
limits and cannot send information out. It reaches
only the connected tools it was made with, after the person allows them, and asks before
each change. A connected service labels its own tools as read-only, so a service that
labels one wrongly can have it run without that question. See
[What a screen can reach](docs/screens.md#what-a-screen-can-reach).

Development-control access is authenticated and local, with a visible indicator
and revocation in Settings. Debug `cargo xtask dev` starts it on; ordinary and
release launches start it off. The bridge cannot enable its own access. See
[Development MCP](docs/development-mcp.md) for the control boundary.

Every running Sovra also answers three local requests from programs that can read its
owner-only token file: show the window, say what is running (counts only), and save and
quit. `sovra --status` and `sovra --stop-agents` use it. It cannot approve a step, send a
prompt, read a conversation or operate the window. See
[One Sovra per folder](docs/configuration.md#one-sovra-per-folder).

Closing the window while agents or other work are running leaves Sovra running, with the
permissions already given. Steps that need permission still wait for the person, in Sovra
or on a paired phone: a computer notice only opens the agent and cannot allow anything.
Sovra saves the computer name locally and shares it in pairing codes and with paired phones when they connect. Choose a name you are comfortable sharing. Renaming grants no access.
Phone access that is on keeps Sovra running and reachable by paired phones with no window
open, until it is turned off or Sovra quits. **Settings → When you close Sovra** shows what is running and
stops it. See [Close the window and agents carry on](docs/coding-agents.md#close-the-window-and-agents-carry-on).

When Sovra stops while a coding agent works (a quit, a crash or being ended), a small
record per agent under `code/unfinished/` keeps its request, its steps and its waiting
messages, with the same owner-only permissions as the saved conversation; its size is
limited and its text is never logged. Nothing starts again by itself. **Carry on**, a
message, a queued message, a goal, a phone or the local server can start the agent's
next request; when a step may already have happened, every change in that request asks
first, saved **Always allow** approvals are ignored and deny rules still refuse. An agent
in **Auto** is the exception: the person chose not to be asked, so its next request runs
as any Auto request does (see [Auto mode](#auto-mode-for-coding-agents)).
Another company's engine must be put in its mode that asks first, or the request is not
sent; Claude and OpenCode are not sent it either while their own settings files allow
a step without asking (Codex's and Grok's own allow lists are not checked). On Linux,
programs a dead run left going are found by a `SOVRA_RUN` mark, listed by name, and
stopped only when the person presses **Stop it and carry on** or **Stop it**, after
their mark and start time are checked again; programs that moved to a session of their
own and any running Sovra, whatever its path, are never stopped. See
[Carry on after Sovra stopped](docs/coding-agents.md#carry-on-after-sovra-stopped).

[Say](docs/voice.md#read-pasted-text-with-say) registers two user-invoked
shortcuts for the desktop Voice controls when installed from the designated
public repository, its catalog package, or a matching local plugin folder.
The app checks that the package contributes only those two controls before
turning it on automatically. Playback uses the
same local engine and process-argument handling as built-in read-aloud.
Repository settings describe available voices and speeds.

## Known limits

These remain true after the connection, sign-in, file-permission, split-secret,
and plugin-deadline checks:

- Approved terminal commands, local MCP programs, and framework website builds
  (`npm install`, `npm run build`) run with the person's own rights. They are
  not inside an OS sandbox. `sandboxed: false` stays false on purpose. This
  policy does not claim an OS sandbox, and it does not claim that an installer
  is signed when the signing secret was absent: that installer is not uploaded,
  and the platforms whose signature check passed are still uploaded.
- One-click local database setup enables Sovra's built-in MCP tools for reading,
  adding, editing, archiving and restoring records in an app-owned database. MySQL runs as the desktop user
  from pinned SHA-256-verified packages. It listens on a private Unix socket,
  with a fresh password for its limited SQL account on each start. The record
  files use local filesystem protection. Records returned to chat may go to
  the selected model provider. [Storage on this computer](docs/local-storage.md).
- The Chrome plugin drives a separate Chrome profile once the person asks for a
  web task; it does not ask again for each page. What it reads can go to the
  selected model provider. Words on a page can try to mislead the model. The
  helper refuses password and payment fields. After each step, the helper sends
  a bounded viewport screenshot to Sovra so it can be displayed inline in chat
  (and on paired phones via `DataQuery::Media`); screenshots are skipped when a
  payment field or filled password field is visible on screen, and screenshot
  bytes are stored locally and never sent to the model provider. While that
  window is open, Chrome listens on a random local debugging port, so another
  program running as the same person can control that window and any site
  signed in there. The everyday Chrome profile is not used.
  [Chrome](docs/plugins.md#chrome).
- Online storage on the public internet, and on a home or office network, uses
  HTTPS. Plain HTTP is only for a service on this computer.
- A sign-in name is resolved before it is used, and Sovra connects only to the
  addresses it already checked. A plugin that runs out of time while starting,
  or that is still running when its time is up, is reported as too slow rather
  than as a late success. A split keychain secret is ignored when its parts
  come from different saves, even if the length still matches. Private files
  and development credential files stay owner-only. On Windows they receive an
  owner-only access list with inheritance turned off.
- Opt-in local data encryption (`SVE1`) is off by default and covers Sovra's
  own local stores listed above when turned on; turning it on for an existing
  unencrypted profile deletes prior plaintext files, which does not guarantee
  physical erasure of old blocks on SSDs or copy-on-write filesystems.
  External-process stores, downloaded model weights, training runs, project
  recordings, and logs stay outside the `SVE1` boundary. Remote database
  sign-in is not wired. The `logs/` directory is tightened to `0700` on Unix,
  but logs are not passed through a universal secret-redaction filter. Cached
  training files are checked by size and revision, not rehashed. Rewind
  snapshots keep old file contents (encrypted when local encryption is on).
  Owner-only permissions and local encryption do not stop same-user malware
  from reading unlocked memory or running as the same OS user.
- A plugin cannot read the disk or start a program, and it cannot contact a
  host its manifest did not list. It can still send data to a host that was
  listed. A plugin can ask for patterns in activity it was allowed to record.
  The answer is measures and status for that plugin only, including groups,
  unusual steps, recurrence, change, out-of-date steps, and flow. It cannot read raw
  records, another plugin's activity, excluded activity, or private reasoning,
  and it cannot widen that consent. Pattern discovery stays on this computer
  and does not teach a model. A catalog digest from the same publisher does not
  prove anyone else reviewed those bytes.
- A keychain value that is too long for one entry is saved in parts tied to one
  write. A crash between those parts leaves no usable secret; it is not a
  single atomic store transaction.
- Group discovery is optional. Relay-only mode does not start group mDNS.
  If nearby discovery fails, exchange a private invite link through a trusted
  channel. Sovra never sends the six-digit code to a public directory.
- Instructions to a model are not permission. A document, a saved fact, or a
  tool result can ask for the wrong action. Some trusted recipients and
  confirmed schedules send without a fresh confirmation, and a message that
  has already been delivered cannot be pulled back from this computer. Removing
  a computer from a group does not erase history or keys already shared.
  Paired phones keep the access they were granted. GitHub sign-in requests
  repository and organization read access. A development screenshot shows what
  is on screen. Read-aloud text is passed on the speech program's command line.
  A browser preview of a site hosted on this computer can run that site's scripts.
- Dependency advisory exceptions in `deny.toml` are reviewed on purpose and are
  not a ban on `unsafe` inside third-party libraries.


### Code progress pictures

The paired phone can read previews for its authorized Code session through the existing
authenticated result transfer. Sovra builds each preview itself from visible
project files recorded by Code’s successful writes, read through its confined
file reader. The coding helper is not told about previews and is never asked to
capture one, so a preview runs no command, writes no file and adds no approval.
Each agent keeps one preview entry that later frames replace.
The phone can display these offline from the development server. Each update
requires the result ID, session and current version to fetch its contents.

A pairing code can include a computer name. Anyone who sees the code can read
that name. The phone identifies each computer by its public key, even when
labels match. Each computer grants access independently.
On macOS, the code and replies to paired phones may include private IPv6 addresses
of active point-to-point interfaces, including a VPN or connected development device.
Keep the code private.

**Disconnect** revokes the selected phone. A phone can remove only its own
authenticated identity. Disconnecting the last phone stops listening and
invalidates any pairing code. If the computer is offline, check its paired
phones when it returns and disconnect any remaining entry there.

In desktop chat, dropping files or pasting copied files or pictures stages them
for local preparation. Sending the message shares the prepared content with the
selected model. Paired phone input cannot paste the desktop clipboard into chat.

A paired phone can read the active page, the sidebar names and badges, the
active plugin workspace ID and labelled page content while Sovra is unlocked
and signed in. This can include account names and project details even when a
control is scrolled out of view. While Sovra is locked or signed out,
paired-phone remote control is paused (`"Sovra is locked on this computer."`)
and startup does not allow phone control until Sovra is unlocked and signed in
locally. Use the computer to sign out of Sovra, unlock or manage encryption,
change Development mode or copy its connection command.

A paired phone can read help, structured capabilities, connector readiness, and
suggested drafts for enabled skills. The separate Groups help request returns
up to 20 group names from the paired computer. It carries no member names,
notes, invitation codes or keys. Opening help does not consult messaging
accounts or submit a prompt.

The `connector_status` query reads setup state and progress steps for one
allowlisted built-in connector required by an enabled skill. The
`install_connector` query only starts setup for an allowlisted built-in
connector or official plugin already installable from Sovra's UI (`chrome`,
`google`, `microsoft`, `github`, `supabase`, `raspberry-pi`). Both queries
require the named skill to be enabled and matched to that connector;
`install_connector` rejects unknown IDs, mismatched skills, and invalid skill
slugs, stays idempotent while setup is already running, never accepts arbitrary
URLs, commands, or credentials, and is never automatically replayed after a
lost reply.

For official plugin setup, the saved GitHub pin must match the allowlisted
repository, installed ID and source address. Sovra checks this again when
turning on an existing plugin through an official install request. A matching
catalog ID or a repository name in a URL cannot authorize that action.

The phone installation action reads public metadata from the fixed official
GitHub repositories without account credentials. The install QR code contains
only the selected public download or store link. The phone handles download,
signature checks and installation. Pairing requires a separate invitation.

A paired phone can stage a user-selected JPEG in the currently observed chat. The desktop checks the session, revision, chat identity and size, decodes the image using the normal attachment reader, and chooses its own storage ID. Sending the draft uses the saved picture model, or the active chat model when it supports image input and no picture model was assigned. Phone dictation uses the phone’s speech service and supplies editable text.

A paired phone can send a Chat or Code message in one request (`send_chat`
or `send_code`) with up to 32 KiB of text without NUL bytes. Both require an
active authenticated session, a matching observation revision, no active pairing
invitation and an open desktop window. Both use the normal desktop submit
path, including project, skill and navigation checks. A text-only message
cannot send staged files. To send chat attachments, the phone must request
them explicitly and identify the open chat.

A paired phone can fetch a sent attachment by its chat and attachment IDs, or stream authorized recordings, saved artifacts, project documents, and chat attachments via `DataQuery::Media`. Each bounded 512 KiB chunk travels over the authenticated, end-to-end encrypted Iroh QUIC link (never an unauthenticated LAN HTTP server; relays observe traffic size and timing only), requires a live authenticated session, excludes soft-deleted chats and artifacts, and never accepts a filesystem path. iPhone previews a temporary private copy; Android grants read access to the selected viewer for that file.

A paired phone can read the exact sender, recipient and body of a waiting WhatsApp or Telegram draft and reopen expired drafts in the same chat. Reopening creates a new review with a new ID and never sends. Send consumes one live review after checking its chat, deadline and linked session. A phone cannot grant ongoing trust through this operation. Neither phone app automatically retries an approval after a lost reply.

A paired phone can answer a terminal card that is already waiting in a chat, and only with a choice that card offers. Allow once runs that command once. Always allow saves the same rule the desktop card would save. Don't allow declines it. A choice the card does not offer does not run the command and does not change another card.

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

A [project](docs/projects.md) limits what Sovra's own look-ups may return in a chat.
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

### Auto mode for coding agents

**Auto** answers approval requests without asking the person, including the first
request after Sovra stopped mid-step. This applies to Sovra's own helper and to
requests that external helpers send to Sovra. A helper can have separate permissions.
In particular, Antigravity can run steps that Sovra never sees or checks. Edits and commands anywhere on the computer, commands
Sovra judges risky or cannot read, network use, connected-service and tool-server
changes, and steps the person's or a project's ask rules name all run without a card,
and Auto runs commands without an OS sandbox. Only two things are refused, at once and
with a plain reason the agent and the conversation both get: the person's own
Never-allow (deny) rules, and a short fixed list of steps that could wipe the computer
or expose its passwords: deleting or overwriting the home folder, the disk root or a
whole system folder (also by another engine's own delete or move tool, and by the
Windows names `$env:USERPROFILE` and `%USERPROFILE%`); reading or sending the places
that hold passwords and keys (`.ssh`, `.gnupg`, `.aws`, `.env` files, key files, key
chains anywhere; `.docker`, `.kube`, `.npmrc`, `credentials` and `secrets` only outside
the project, where they hold sign-ins); and erasing a disk. Sending means a file an
upload, copy, gist, cloud or mail command takes from the computer; what such a command
downloads or uses to connect (`-o`, `--cacert`, `scp -i`) is not sent. Switching to
Auto answers the approval cards already open in that session; each step is checked
again first, so a refused one is still refused. That list is read from the command's text: a
command Sovra cannot read (a variable, `eval`, code in another language, a script it
runs) runs, so the list stops an agent's mistake, not an attacker. Choosing Auto means
trusting the agent with the person's account. See
[Auto](docs/code-tab.md#four-steps) and
[`catastrophe.rs`](crates/sovra-core/src/code/catastrophe.rs).

### Project terminal

[Code → Terminal](docs/code-tab.md#project-terminal) starts an interactive
shell under your computer account. It inherits the host environment and can
access files outside the starting folder. A coding session's approval mode
does not limit commands you type or paste. Only open projects you trust.
The full terminal tab blocks paired-phone window control while visible.
Development mode still allows local UI testing, including keyboard input.

### Running a project and showing its page

**Run** in [Code](docs/code-tab.md#see-your-project-running) starts an app or website
project's own command, such as `npm run dev`, without a helper and **without the helper's
approval cards**. Pressing Run (or **Start**) is the approval. The button's name, its
tooltip, the pane and the terminal show the exact command, and Sovra refuses to start when
the project's command changed after it was shown. The command, the scripts of the packages it installs and
everything they start run unsandboxed under your computer account, whatever the session's
approval mode is. Only run projects you trust. A phone cannot start one this way: its Run
goes to the helper, with the helper's usual questions.

The project's page is **code Sovra does not control, shown in a web view inside Sovra's
window**. That web view has no channel to Sovra, no developer tools, no saved cookies or
storage, no downloads and no camera, microphone or clipboard permission. The page itself
stays on this computer's own addresses (`localhost`, `127.0.0.1`, `[::1]`). A link
elsewhere opens only in your own browser, and only from a Sovra button that names the
site. On a Mac and Linux that includes frames from other sites inside the page. Like in
any browser, a page can still load pictures, scripts and data from the internet and send
what you type into it; the web view is not a network barrier. It is separate from the sealed browser for plugins and screens, whose stricter
limits are unchanged.

Sovra also shows a page that a helper, or a program in a session's terminal, says is
running. That is text anyone can write, so it may not choose what is requested. Until you
press a button, Sovra asks only the first page (`GET /`) of the named server on this
computer, less and less often while nothing answers, and only a server's first page opens
by itself. For an address with a path, a query or a `#` part, **See it running** names the
whole address, and your press opens it. What your own Run prints is asked and opened as
printed.

For a plain `index.html`, Sovra serves the project folder itself, on this computer only
and while it runs. Other programs on the computer can read those files meanwhile. Hidden
files and anything outside the folder are never served.

### Helpers in other terminals

On Linux and macOS, Code checks local processes under your account, including
launch arguments and working folders, to find [helpers in known projects](docs/coding-agents.md#agents-in-other-terminals).
It checks Git worktrees and local provider indexes, including limited
portions of session files. Opening a session reads recent public conversation
turns locally. Messages, activity and titles may contain private information.
The overview does not read terminal screens. A reported status can be stale.

**Queue message** passes your text to Codex as a command argument that may
be visible to other local processes. **Resume and send** starts an installed
helper in the project's folder. The provider receives your message and can
act with its own tools and permissions. Review the project before sending.
Opening a session does neither. These actions require desktop access.

On Linux, **Sessions → Connections → Connect** adds a hook for your whole computer
account. The hook passes requests to Sovra locally, including arguments that
can contain secrets. Only matching requests appear for review. Check the full
action before allowing it once. A timeout or missing connection leaves the
helper's own rules in effect, which can allow an action. **Disconnect** removes
the hook. Restart the helper to reload its settings. A paired phone cannot
answer these requests. A trusted Development MCP client can interact with
the window while Development mode is on.

### Many coding agents

Agents started through Sovra can list others it started in the same project and
send them short messages. External terminal sessions are excluded from this
exchange and the project notes below.
Each agent's connection to Sovra's local tool server has its own secret, so the sender
is known and cannot be claimed. A message is labelled as another agent's words and never
as the person's approval. It stays inside one project, cannot wake an agent the person
stopped, and is held for the person when the receiver may do more without asking than
the sender, unless the sender is in **Auto**, which never waits on the person. Counts limit how many are sent between two of the person's own requests.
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
such as Antigravity can act under their own rules without asking Sovra. Anyone holding an unlocked paired phone can
do these things; remove a lost phone under **Remote control**.
