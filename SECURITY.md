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

The OS keychain protects credentials, not the whole workspace. Memory, attached
files, schedules and group records live in app data; WhatsApp pairing keys live
in its local session database. Development and installed launches share the
app-data root, apart from their separate credential stores. See
[Configuration and local data](docs/configuration.md).

Local account sign-in does not establish per-account data isolation. Terminal
commands and approved local MCP programs run with the person's OS rights; they
are not sandboxes. Remote model and tool connections can receive content needed
for the request. Group Internet reach uses discovery and encrypted relays by
default. Review the [network inventory](docs/network.md)
when assessing an offline deployment.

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
  helper refuses password and payment fields. While that window is open, Chrome
  listens on a random local debugging port, so another program running as the
  same person can control that window and any site signed in there. The everyday
  Chrome profile is not used. [Chrome](docs/plugins.md#chrome).
- Online storage on the public internet, and on a home or office network, uses
  HTTPS. Plain HTTP is only for a service on this computer.
- A sign-in name is resolved before it is used, and Sovra connects only to the
  addresses it already checked. A plugin that runs out of time while starting,
  or that is still running when its time is up, is reported as too slow rather
  than as a late success. A split keychain secret is ignored when its parts
  come from different saves, even if the length still matches. Private files
  and development credential files stay owner-only. On Windows they receive an
  owner-only access list with inheritance turned off.
- The memory database is not encrypted by the app, remote database sign-in is
  not wired, and logs are not passed through a secret redaction filter. Cached
  training files are checked by size and revision, not rehashed. Rewind
  snapshots keep old file contents. Owner-only permissions do not stop another
  program running as the same person.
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
authenticated result transfer. The helper can place a picture in a private,
turn-specific temporary directory. Its path is included in the coding helper’s instructions. Sovra accepts a bounded regular file, reads it
through its confined media reader, and stores decoded and re-encoded pixels.
Static previews use visible project files recorded by Code’s successful writes.
The phone can display these offline from the development server. Each update
requires the result ID, session and current version to fetch its contents.

**Disconnect** revokes the selected phone. A phone can remove only its own
authenticated identity. Disconnecting the last phone stops listening and
invalidates any pairing code. If the computer is offline, check its paired
phones when it returns and disconnect any remaining entry there.

In desktop chat, dropping files or pasting copied files or pictures stages them
for local preparation. Sending the message shares the prepared content with the
selected model. Paired phone input cannot paste the desktop clipboard into chat.

A paired phone can stage a user-selected JPEG in the currently observed chat. The desktop checks the session, revision, chat identity and size, decodes the image using the normal attachment reader, and chooses its own storage ID. Sending the draft uses the saved picture model, or the active chat model when it supports image input and no picture model was assigned. Phone dictation uses the phone’s speech service and supplies editable text.

A paired phone can fetch a sent attachment by its chat and attachment IDs. Each chunk requires a live authenticated session and a matching attachment on a message in an active chat. The phone cannot supply a filesystem path. iPhone previews a temporary private copy. Android grants read access to the selected viewer for that file.

A paired phone can answer a terminal card that is already waiting in a chat, and only with a choice that card offers. Allow once runs that command once. Always allow saves the same rule the desktop card would save. Don't allow declines it. A choice the card does not offer does not run the command and does not change another card.

### Projects

A [project](docs/projects.md) limits what Sovra's own look-ups may return in a chat.
Files, notes and folders added to a project, and details learned from its chats, are
returned only in that project's chats, unless the folder is also connected in
**Knowledge**. The runtime checks this on every read, in `sovra-core` rules that do not
depend on the AI's instructions. If the saved projects cannot be read, look-ups are
refused. Deleting a project keeps its contents held back until it is restored; it does
not erase them.

This is a boundary between one person's own chats, not between people using the same
computer. Approved terminal commands, plugins and connected services are not limited by
it, and anyone who can read the data folder can read the copied files there. What a chat
looks up is still sent to the AI that chat uses.

Sharing a project with a group sends one text document. The person sees its text first;
the preview stops after 6,000 characters and says how many more words are sent. It holds
the project's instructions and switched-on notes, and the saved work and chats the person
ticked. Names of switched-on files and folders are included. Their contents, their locations and remembered details are
not. It then follows the rules for every document shared with that group.

### Many coding agents

Coding agents can list the other agents in their project and send them short messages.
Each agent's connection to Sovra's local tool server has its own secret, so the sender
is known and cannot be claimed. A message is labelled as another agent's words and never
as the person's approval. It stays inside one project, cannot wake an agent the person
stopped, and is held for the person when the receiver may do more without asking than
the sender. Counts limit how many are sent between two of the person's own requests.
The label is a convention the receiving model reads, not an enforced barrier: an agent
can still be persuaded by what another one writes, within its own permission mode.
An agent's own copy (a Git worktree) keeps edits apart. It is not a sandbox.

A paired phone can read the list of agents (titles, project folders, file names and the
start of each reply) and allow or decline one waiting step, answer, message, stop or
start an agent. It can read the names of this computer's folders, never of files, to
choose where a project is, make one new folder for a new project, and start an agent in
any folder you can open. It cannot choose "always allow", change a permission mode, or
start an agent that acts without asking first. Anyone holding an unlocked paired phone can
do these things; remove a lost phone under **Remote control**.
