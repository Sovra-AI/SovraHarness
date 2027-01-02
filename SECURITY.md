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
  (`"Sovra is locked on this computer."`), makes
  [workflows](#workflows) wait, and shows the Unlock screen.
  Startup does not load workspace data or allow paired-phone remote control
  while locked or signed out. What could not be read then is not taken for
  empty and nothing is saved over it. AI models, chat links, notifications,
  terminal rules, paired phones and projects are read after unlocking.
- **Covered stores when enabled:** `memory/` (directory tightened to `0700` on
  Unix; `SurrealStore` runs in memory
  via `kv-mem` while unlocked and persists atomically to `memory/memory.sve1`
  and, for what changed since, to one `memory/memory.changes-….sve1` beside it,
  leaving zero plaintext SurrealKV files on disk while encrypted; workflows and
  their runs are in it), the records of workflows' file steps
  (`workflow-records/`: names of files and folders, and a mark of their content),
  `attachments/`, `code/snapshots/`, `code/` (`sessions.json`, conversation
  files and `unfinished/`), `schedules.json`, `notifications/`,
  `models/connections.json`, `connected-services/` (`services.json` and
  `services-offered.json`, what each linked service offers),
  `storage/places.json`, `terminal/settings.json`, `remote-control/phones.json`,
  `plugins/` (`plugins.json` and plugin workspace data), and `groups/`
  (directory tightened to `0700` on Unix; `groups.db` records, sealed while
  encryption is on, or `group*.json` if the database cannot be opened). Turning
  encryption on or off migrates these stores atomically without a restart. If
  Sovra stops halfway, in either direction, encryption stays on and the next
  unlocking encrypts what was left readable. The same holds when turning it on
  fails and a file cannot be brought back: the key is only removed once nothing
  is encrypted with it. A profile that was encrypted in 0.76.0 keeps a readable
  `services-offered.json` until a service next connects. On SSDs and
  copy-on-write filesystems,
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

**Secret scrubbing, directory permissions, and federated recall:** On Unix,
`memory/` and `groups/` (including `groups/blobs/` and JSON fallback records)
are tightened to owner-only `0700`, with record files at `0600`. A question from another group member is answered only from saved details the owner ticked for
that one group. Nothing is ticked at the start, and a tick does not carry over to a corrected
detail. Sovra reads only the ticked details and ranks only those, so an unticked detail is
never a candidate, and the reply does not reveal that one exists. Details said in a project are
never used. Before an answer leaves the computer, `sovra_core::secrets_scan` also drops any
ticked detail containing recognizable keys, private keys, JWTs, or high-entropy credential
assignments when `redact_secrets` is enabled (the default, including for older saved records).
An `allowed_topics` list from an older record still applies as a further limit. Ticks are kept
in the group record on this computer, encrypted when local encryption is on, and are never sent
to another computer. A paired phone that controls the window cannot change a tick. The owner's log of questions (up to 30 recent asks) is kept across
restarts.

A chat uses one group at most, and its question goes to that group's computers at most. An
ordinary chat is **Just me**: no group's notes reach the AI and no group is asked. The person
chooses one group for a chat, or the chat follows the one group its project is shared with. When
that is not certain, no group is used. A project is for one group at most: before a chat in it
reads a group's notes, Sovra saves that the project is that group's, and reads none if that
cannot be saved or another group was first. In a project that is shared live, a chat's AI is
given only the notes, and only those texts of others in the project, that everyone it is shared
with can see. A **Just me** chat in such a project still reads the project itself, which can
hold what the group wrote, and its answers count as that group's. Answers, documents, screens,
scheduled tasks, workflows and coding sessions that the AI writes for a group keep a mark with
that group, on this computer only. The mark also names who in the group has seen everything the
AI read for it. In a project nobody else sees, the AI reads all that the person sees there. Once
the project is shared, its chats leave out work that can hold what not everyone there has seen.
The AI's look-ups leave marked work out of every other chat and say that something was left out,
without its title or the group's name. The person still sees and opens all of it. Work saved
before this was added has no mark. What a scheduled task asks when it runs by itself is not
remembered as the person's words, and a task the AI wrote for a group never is. In the chat of
its run, the task's words are left out of turns for another group. The same goes for the words
of a button, a choice, a place or a form that an AI wrote in an answer for a group: the message
that a press sends keeps the mark of that answer, also when it is pressed on a phone, and is not
remembered as the person's words. Words that Sovra puts together from cards in a chat count as
part of every marked answer there. Words in the message box that the person did not type keep
their mark when they go to another chat. Text typed before or after them changes nothing, but
once the person changes one letter of them they are the person's own words. Words with a mark
are not sent when Sovra would open a new chat for another group with them: for a question or a
note that names a project, and for a workflow asked for in a chat with files. They stay in the
box and Sovra says why. When the person chose **Just me** in the chat they wrote in, such a new
chat is **Just me** too. A chat that the person moves into another group's project later is not
refused: its answers keep their mark there, and are left out of turns for that group. **Run in
chat** opens a new chat for that group, or a **Just me** chat when this computer has left it. A
coding session is given the notes of one group at most, also after a restart. When a chat goes
on in Code, its answers and buttons that
can hold a group's words are left out, whichever folder is chosen, and Code says so. Words that
the person did not type start no command, shortcut or skill there. The group's computers are
asked only while **Ask this group from my chats** is on for it, and only with words that
everyone in the group may read. What the person types is sent as they wrote it. A button, a
task, a workflow or a lookup by the AI that can hold what not everyone there has seen is sent to
none of them, neither to ask for notes nor to borrow an AI, and Sovra says so. Other people who
write on a messaging service get nothing from any group. The check behind "Family has something
about this" reads only what is already on this computer, and neither the match nor the group's
name goes to the AI. Retrieved snippets in prompts and the Code tab are framed as untrusted data
rather than instructions.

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
open, until it is turned off or Sovra quits. So does a workflow that is on with a set time
still to come, and it starts then with no window open. **Settings → When you close Sovra** shows what is
running. **Quit Sovra** there lists what will stop, and what goes on by itself when Sovra is
opened again: phone access that was on, the workflows that were running, and those that
start at a set time. See [Close the window and agents carry on](docs/coding-agents.md#close-the-window-and-agents-carry-on).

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
- The Chrome plugin drives a separate Chrome profile; it does not ask again for
  each page. With **Web search** on, the AI may use it for a web task in a chat
  and in a scheduled task. With it off, the AI is given the window only in a
  chat, and only when the person's own typed words name Chrome or the browser or
  give an address to open, or they send `/browse-the-web`, and for the messages
  that follow from that. A task that runs by itself never gets it then. What it
  reads can go to the selected model provider. Words on a page can try to
  mislead the model. The helper refuses password and payment fields. After each
  step, the helper sends a bounded viewport screenshot to Sovra so it can be
  displayed inline in chat (and on paired phones via `DataQuery::Media`);
  screenshots are skipped when a payment field or filled password field is
  visible on screen, and screenshot bytes are stored locally and never sent to
  the model provider. While that window is open, Chrome listens on a random
  local debugging port, so another program running as the same person can
  control that window and any site signed in there. The everyday Chrome profile
  is not used. [Chrome](docs/plugins.md#chrome).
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
- Instructions to a model are not permission. A document, a saved fact, or a tool result can
  ask for the wrong action. Some trusted recipients and confirmed schedules send without a
  fresh confirmation, and a message that has already been delivered cannot be pulled back
  from this computer. The AI cannot write a task that names a skill its person keeps for
  themselves, nor run or resume one that begins with it, unless the person typed that
  skill's name in one of their last three messages of that chat. A message that a button, a
  task or a workflow sent, one from WhatsApp or Telegram, and one saved by an earlier
  version do not count. Words that a screen put in the message box, and the example of a
  skill Sovra did not make, do not count as typed unless the person changed them, and start
  no skill. Words the AI wrote for a button, a place or a choice are sent without the `/` of
  a shortcut, also from a paired phone, so a press starts and names no skill. Tasks that
  come due are not asked again. Removing a computer from a group does not erase history or
  keys already shared. Paired phones keep the access they were granted. GitHub sign-in
  requests repository and organization read access. A development screenshot shows what is
  on screen. Read-aloud text is passed on the speech program's command line. A browser
  preview of a site hosted on this computer can run that site's scripts.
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

A paired phone can read the active page, the sidebar names and badges, the
active plugin workspace ID and labelled page content while Sovra is unlocked
and signed in. This can include account names and project details even when a
control is scrolled out of view. While Sovra is locked or signed out,
paired-phone remote control is paused (`"Sovra is locked on this computer."`)
and startup does not allow phone control until Sovra is unlocked and signed in
locally. Use the computer to sign out of Sovra, unlock or manage encryption,
change Development mode or copy its connection command.

A paired phone with research controls can see the plan and progress, pause
the timer, change the team and focus, request a new plan, start searches or
cancel before starting. It can also save research defaults on the computer.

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

A paired phone can read Connections and toggle safe settings while Sovra is unlocked
and signed in, also while no window is open. Replies omit API keys, tokens, passwords,
client IDs, OAuth sign-in URLs, pairing codes, raw local commands, and `device_jid`
values. A phone can check links, reconnect already-linked WhatsApp, Telegram, or
approved MCP connections, check a saved online storage place, toggle WhatsApp or
Telegram reply switches, toggle already-granted Google or Microsoft 365 services, pause or resume a connected
NotebookLM account (`set_notebook_lm_paused`), pause or resume approved MCP servers (or
installed local databases), and switch known MCP tools on or off. It cannot enter secrets,
URLs, or commands, start browser OAuth consent for new services, approve unapproved local
programs, download MySQL, show QR codes, delete or share NotebookLM notebooks/sources, or
disconnect, unlink, or remove any account.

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

NotebookLM credentials and settings are isolated from consumer Google under dedicated vault keys
(`connection.notebooklm`, `connection.notebooklm.settings`, and `connection.notebooklm.client`)
for standalone or Enterprise sign-ins. When the user connects consumer Google with the granular
`notebook` scope enabled, Personal NotebookLM can reuse that active sign-in (read-only fallback)
without revoking or deleting `connection.google` on NotebookLM disconnect. Enterprise
`cloud-platform` access always stays strictly in `connection.notebooklm`. Read-only mode
requests `notebook.readonly` in Personal mode and blocks writes, uploads, deletes and sharing in
both modes. Notebook and source text is framed as untrusted evidence
(`sovra_core::notebooklm::UNTRUSTED`), NotebookLM tools are excluded for untrusted senders, and
every local file upload, delete or share action requires an explicit desktop **Allow** card
before running. Asking a notebook, creating or renaming one, starting an audio overview, and
adding text, web pages, Google Drive files and videos run without a card, also in a notebook
that is shared with others; that the AI does this only when asked is an instruction to it, not a
check. While **Web search** is off, a web page or video is added only when the person typed its
exact address in one of their last three messages in that chat, and never by a task that runs by
itself.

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
may show project names, to-do titles and times on paired or locked devices.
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

### Workflows

A [workflow](docs/workflows.md) is a list of steps that Sovra follows the same way
each time. You say in a chat what you want, and Sovra's helper builds it. It does nothing
until you press **Run**, send its name in a chat, or switch on that it starts by itself.

**What is new is asked about before it runs.** The first time, Sovra lists what the workflow
will do outside Sovra: the files it reads or changes, the apps it uses, and what it gives to
the AI you chose for your chats. Your yes covers that from then on. When something is added
later, you are asked about that. The sentence about the AI is there wherever that AI runs,
because you can choose another one later. You are not asked about what stays in Sovra, such as
a line in a chat or a notice, nor about an AI that is given only words you can read in the
workflow and answers to its questions, as long as its own answer stays in Sovra too.

**Other words that leave Sovra are new as well.** These are the words and values written in a
step that uses an app, a file or the AI: what it looks for, the text it sends, which file it
takes, what the AI is asked about something it is given. When Sovra's helper changes one, or
you bring back an older version, you are asked before the next run. Words you typed into a card
yourself need no question, if you had said yes to that step before. A place is always asked
about. Words that stay in Sovra, such as a line in a chat or a note, can change without a
question. The cards show them.

**So is another question, when something outside Sovra can still come after it.** Your answer
lets the workflow go on, and the words of a choice are the workflow's. So you are asked before
the next run when Sovra's helper, or an older version you bring back, changes what a question
asks, its choices or its boxes, and a step that uses a file or an app, or gives the AI what was
read, can still be reached from there. A question you wrote on its card
yourself needs none, if you had said yes to that step before.

**Sovra also asks when another answer than before decides, or when a step is done in more cases
than before.** The first is so when the answer to one box would go where the answer to another
went, or would decide what that one decided, even if the question looks as it did. The second
counts for a step that changes something or sends something off this computer: a look-up that
waited for your yes, for example, and would now always be done. It makes no difference whether
the step was moved or taken out and written again.

A question can also show words from a file, an app or the AI. Those are different in each run.
Sovra asks only when they are taken from somewhere else, or the AI is told to write something
else. A line the workflow writes in the chat just before a question can say anything. So can a
question that is added, unless its answer goes on to something outside Sovra.

The question says how much of a very long text it leaves out, and the card has all of it. A
paired phone cannot say yes when part of what is new does not fit there. Read it on your
computer then.

**A workflow with a set time starts by itself while it is switched on**, as long as Sovra is
open and whether or not you are there. What starts is the version you last said yes to, at
most once for each time, and never for a time before you switched it on. If times were missed
while Sovra was closed or locked, while nobody was signed in, or while the computer was asleep,
it starts once when Sovra is
back. It does not start while everything is stopped, nor after you switched it off.

**While Sovra is locked or nobody is signed in, workflows wait.** No run starts, goes on,
comes due or is answered. No workflow is shown, changed or built either: not in the window, not
in a chat, not on a paired phone and not in a notification. A step that is going gets about two
seconds to finish and is then cut off. After you unlock Sovra and sign in, each run goes on from what it had written down. A
step that was cut off is looked into first, and Sovra asks you when it cannot tell whether it
was done. Locking never waits longer than about ten seconds for a workflow.

**A step is carried out only after the entry that announces it is on the disk**, with local
encryption on too.

**A test run changes nothing.** You never have to do one. It shows what each step would do and
asks its questions, and an answer to one lets nothing through in a real run. It does really
look: it reads the files the steps name, looks things up in the apps where you allow that, and
gives your AI what the workflow gives it. Sovra asks you about that first. That a test run worked
means no fault was found. It does not show that a step will do what you want.

**What a step can do.** It can show a notice on this computer, write a line in a chat and
save a note. It can list the files in a folder, read the text
of a file, copy a file, move a file and make a folder. File steps use your account's
access and do not ask each time. They work only in folders written in the workflow. A
folder cannot come from what an earlier step found, and Sovra does not follow a link
out of a folder. A move that replaces a file cannot be put back, so a yes-or-no
question must stand directly before it.

**Folders a workflow cannot use.** Sovra refuses these when you pick a folder, and again
each time a step runs, by where the folder really is:

- Sovra's own data folder, and that of its second development copy.
- Folders that hold passwords and keys, such as `.ssh`, `.aws` and the system's
  keyrings. The names are the ones [Auto](#auto-mode-for-coding-agents) refuses, and more.
- The profiles of common browsers, which hold your sign-ins.
- Folders whose programs start by themselves, such as `.config/autostart` and
  `Library/LaunchAgents`.
- Folders the computer keeps its own settings in, such as `/etc` and `C:\Windows`.
- Your home folder as a whole, and any folder that has one of these inside it.

Every other folder you can open is allowed. Sovra knows these places by a list, so a
program that keeps its keys somewhere else is not noticed, and neither is a file of keys
in an ordinary folder. A folder that holds a copy of a home folder deep inside it is
allowed, because a step reaches only what is directly in its folder. The copy itself is
refused.

**A step can ask the AI you chose for your chats about a text.** The question and the text go
to that AI: a program on this computer, or the online service you picked in **Models**. You are
asked about it once, before the first run that gives the AI something it read from a file or an
app. After that it happens without a question, also at a set time and when you have chosen
another AI since, so choose an AI you trust with that text. Only such a step and one in an app
you connected send anything off this computer.

**What was read never tells that AI what to do.** The step gives the AI a question and a text
to read. The question holds only the workflow's own words and what a person answered. Nothing
from a file, a folder or an app can stand in it, not even a file's name, and no answer the AI
gave about one. Sovra goes by where the words come from: when the workflow is built, when it is
checked, and once more right before the AI is asked. So this does not depend on the AI noticing
an order in a letter, or on it obeying Sovra. An older workflow that breaks the rule opens and
says what to put right. Until then it does not run.

**And the AI can only answer there.** It has no tools. Its answer is text, or a yes or a no. It
cannot add a step, pick a folder or stand for your yes.

What this does not promise:

- **The answer can still be wrong.** The AI reads the text, and a text can be written to mislead
  it. When the workflow goes by such an answer, the text can decide which of the ways you see on
  the cards is taken. On such a way a step can copy or move a file in the folders you agreed
  to without asking again. Where that matters, put a question to yourself before the step.
- **The words of the question can be the helper's**, and the helper may have read something in
  your chat while it built. Read them on the card.
- **What a person answers counts as theirs**, also when they copied it from a letter. Whoever may
  answer a question of the workflow can tell the AI what to do, if the workflow hands their
  answer on as the question.
- **An app can have an AI of its own.** This rule is for the AI Sovra asks. What a step read goes
  to an app only after you have seen it and said yes, but Sovra cannot tell what the app does
  with it.

**A step can use an app you connected, and only as far as you allowed.** For each app under
**Connections** you say whether workflows may look things up there, change things there,
both or neither. Right before each call Sovra checks
again, by rules in its own code and not by asking an AI:

- The app is connected and not paused, the tool is on, you allow workflows to use it, and
  it still says about itself what it said when you allowed it. Sovra reads that from the
  app once more each time. A tool that changed waits until you have looked at it.
- A step that changes something runs only after your yes, with exactly what you were shown.
- So does a step that hands an app what an earlier step read, a look-up included.
- What an app answers is kept as text. Nothing in it can add a step, choose what the next
  one does or stand for your yes.
- When the app asks something back while it works, Sovra says no for you.

A look-up whose words are written in the workflow needs your yes once, and again when those
words change. After that it happens without a question, also when the workflow starts by itself.
The app then learns what is looked up, and when. **An app
says itself which of its tools only look.** Sovra takes any other tool as one that changes
things, and cannot notice an app that says so falsely. Allow only apps you trust. A connected
program on this computer runs with your own rights, whatever its tools say.

When Sovra sent a change and heard nothing back, it says that it cannot tell, asks you, and
does not send it again by itself.

What a workflow holds can also leave in other ways:

- When Sovra's helper builds or reads a workflow in chat, the AI that chat uses gets
  its name, its steps and the full location of its folders.
- A run writes in the chat where you pressed **Run**, otherwise where the workflow last ran or
  was built, otherwise in a chat of its own. What it says and asks stands there, with your
  answers and with how a run went that you started by its name. This can hold text from your
  files. When you write in that chat, its AI gets those lines too. It is told that a workflow
  wrote them, and that they are text to read and not something you asked for. It can still be
  misled.
- When you share a project's chat with a group, the lines already in it are shared too. Each
  begins with "A workflow:". A run writes nothing more in a project's chat once other people
  share the project, nor in a chat that answers WhatsApp or Telegram.
- A paired phone can see workflows, their chats, their notes and their notices.
- You can share a saved workflow with a group from **Artifacts**.
- A folder that another program copies to an online service is an ordinary folder to
  Sovra. What a step saves there can leave.

**Only you can have a workflow made in a chat.** Sovra's helper can make one in two cases:

- **You ask for it in your own message.** You begin with `/workflows` and your words, or your
  words clearly ask for one, or you write more after a request that brought nothing yet, as
  when the helper asked you something. One message makes one workflow. When your words ask
  without the shortcut, Sovra looks for that only up to the first empty line, quote (`>`) or
  piece of code, because what you copied from an email or a page most often comes after one.
- **You press Build it on a plan.** Sovra shows a plan when an app has to be connected first,
  when another plan still waits, or when the helper offers a workflow you did not ask for. One
  press makes one workflow. Typing yes does not.

What this does not cover: text you paste right behind your own words, without an empty line,
counts as yours. After `/workflows`, and when you write more after such a request, all of your
message counts. And the AI always reads the whole message, so words in something you pasted can
change what it builds. Look at the cards before you press **Run**.

While it plans or builds, the helper has the tools for workflows and no others: it cannot run
a command, open a file, search the web or send anything then. Once there is a workflow or a
plan, or when you press **Not now**, send another shortcut or start a new chat, it has all its
tools again. What Sovra says it has built is read from the saved steps, not from what the
helper says. Sovra does not check whether the steps are what you meant, or match a plan.

**The helper cannot decide for you.** It has no way to run a workflow, switch one on, keep its
own suggestion, delete or restore a workflow, stop a run or answer a question. Before it
changes something you made or changed yourself, Sovra keeps your workflow as a version, which
you can bring back.

- **In a workflow that starts by itself** and sends or changes something outside Sovra, every
  change the helper makes to what it does waits for your **Keep**.
- **In any other workflow** its changes are made at once. Nothing new in them happens before
  you said yes to it at the next **Run** or at the switch.
- **Your own change** to a workflow that starts by itself counts a few seconds after you made
  it when there is nothing new in it. Otherwise it waits until you press **Make it live** or
  **Run**, and what you said yes to before goes on starting until then.

**What a connected app says about itself reaches the AI as the app's words.** When a plan
or a workflow is about an app you connected, such as Notion, the AI that chat uses gets the
app's name, the names of what it can do there, and at most 100 letters of the app's own
description of each, marked as the app's words. Such a description can still mislead the AI.
It cannot let a workflow do more than you allowed under **What may workflows do in …?**, and
it cannot take away the question a workflow asks you before it changes something in an app.
Sovra never connects an app by itself, and uses only the official address from its own
list or one that you typed.

**A test run asks first about everything it really does.** Sovra lists each folder and file it
will read, each look-up in an app and what your AI will be given, and does none of it until you
say yes. What you said yes to before a run is not asked about again. Your yes counts for the
workflow exactly as you read it: after any change you are asked again. It allows no run. A
phone cannot give this yes. What a test run reads is not written in a chat and not told to Sovra's helper. Your
AI gets it only from a step that asks the AI.

**Only a person starts one by its name.** A workflow you have run or switched on before runs
when you send its shortcut, such as `/morning-summary`, in Sovra or from a paired phone. In an
answer of the AI, a page, a document or a task in Schedules the same words start nothing. In a
chat that answers WhatsApp or Telegram they are words for the AI. The shortcut goes through
every check that **Run** goes through, and what is new is asked about under **Run**. A workflow
never gets the shortcut of a skill, and wherever it stands among skills it is marked
**Workflow** with its name in quotes.

A yes counts for the version you were shown. If the workflow changes while you are reading
what is new or what the helper suggests, your yes is not used, and Sovra asks you to look
again. A place in that question is never cut.

**What a yes lets through is on the card that asks.** The question stands in a block of
its own, because those words are the workflow's or come from a file. Under it, in Sovra's
words, is exactly what the step will do, with every folder in full, what cannot be undone,
and by when you have to answer. When your choice or your words are given to an app, the card
says which one. It does not say when only the AI or a file gets them. When all of that does not
fit on screen, **Yes** stays off until you have scrolled to its end. **No** never waits. An
answer that comes too late, or that someone gave already, does nothing. An answer counts as soon
as Sovra has saved it. If Sovra closes right after that, the line about it in the chat can be
missing. **Past runs** has it.

**Stop** stops a run: a step that has begun may finish, and nothing after it starts.
**Stop everything** on the Workflows page stops every run, and none starts until you
press **Let workflows run again**.

A paired phone counts as you here. Through the window it can change a workflow, do a test run,
run it, stop it, switch it on or off, answer its questions and delete it. By message, also
while Sovra's window is closed, it can read your workflows, their runs and their questions, and
it can do a test run, run and stop them, switch them on and off, answer a question and approve
a plan. Sovra sends the phone what is new before a run, and does not run until the phone says
that you said yes. It cannot see whether the phone app showed you the question. A phone cannot
change or delete a workflow by message, or keep a change the helper suggests. Each press on the
phone is done once, names what was on the phone's screen, and is refused when that is no longer
what is there. A question is sent with the exact thing a yes lets through, or without what an
answer needs. Anyone holding your unlocked phone can do all of this; remove a lost phone under
**Remote control**. Sovra writes down which phone changed a workflow, said yes to a suggestion,
switched it on or off, deleted it, started or stopped a run, or answered. It does not write
down where a workflow was made, an undo or a redo, a version kept or brought back, or a
suggestion declined.

**What is kept.** Every run, a test run too, keeps a history in Sovra's data folder. It holds
what each step was given and gave back: file names, up to 128 KB of text from each file read,
the words of questions, and your answers. It is encrypted only while you have
[local encryption](#data-and-execution-boundaries) turned on. Without that, other programs running under your
account can read it and change it.

- Deleting a workflow deletes the history of all its runs. A run that is still going is
  stopped first.
- Sovra keeps at most 1,000 runs of one workflow. When there are more, the ones that
  started first are deleted. A run that has not ended is never deleted this way, and
  neither is one that started today, so a very busy day can go over the limit.
- The limit counts runs, not space, and there is no way to delete the history of one run.
- Something stays: the names of the events that started the runs, so that an old event
  cannot start a second run, and the deleted workflow itself, which no page shows any
  more. The files and notes a run made and the lines it wrote in chats stay where they are.

**Be careful about these things.**

- Choose a folder that holds only what the workflow needs.
- A test run that worked is no promise that the workflow does what you want.
- Read the cards, not only **What it is allowed to do**. The words of a question, a message
  and a notice are the workflow's own words. Sovra refuses hidden characters in them, and
  line breaks where they are shown on one line. Beside the chat, one that was saved before
  is shown as a mark, so the words cannot pass for a heading of Sovra's. Sovra does not
  judge what they say. A notice from a workflow is titled with that workflow's name.
- When you are asked directly before a step that copies or moves a file, your yes covers
  the file as it was when you were asked. If it changes before you answer, Sovra leaves it
  alone and asks you what to do. A question further up covers no file.
- "There is a way back" means that what would put a change back is known. Nothing in
  this version does it for you.
- If Sovra cannot save at that moment, a stop still holds while Sovra is open, and Sovra
  keeps trying to save it. If Sovra closes before a stop of one run is saved, that run can
  go on at the next start. A run that was going when you switched its workflow off does not.
- The rules for files have been tried on Linux only, not on macOS or Windows.

What holds each of these, and what is not covered, is in the
[security assessment](docs/security-assessment.md#workflows).

### Connected folders

Sovra copies the text of files in a connected folder into its own index, which is not
encrypted. On Linux it never reads the kernel's view of running programs and devices
(`/proc`, `/sys` and others like them): the environment of a program can hold passwords
and keys. Such a folder cannot be connected, and inside a connected folder it is left
out and named under **What could not be read**. So are network drives, connected services, temporary
storage and read-only images, unless that folder was connected itself. macOS and Windows
have no such rule. A file that holds more or less data than its size states is refused
on every system.

Versions up to 0.66.0 did read those folders when `/` was connected. Sovra now deletes
what they stored, with the search entries and automatic knowledge made from it, and
overwrites the space. Scraps can remain in unused parts of the index file. Knowledge a
person accepted, saved answers and summaries are kept. Text that was already sent to an
online helper cannot be called back, so change the passwords and keys your programs use
if one searched that folder.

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

### Coding programs in their own screens

With [Use its own screen](docs/code-tab.md#use-its-own-screen) on, Sovra starts the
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
as the person's approval. An `@` in it that names a skill
the person keeps for themselves starts nothing. Only words the person typed do, also when the
message waited, was passed on by them or is taken up again after a restart. It stays inside one project, cannot wake an agent the person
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
such as Antigravity can act under their own rules without asking Sovra. Anyone holding an unlocked paired phone can
do these things; remove a lost phone under **Remote control**.
