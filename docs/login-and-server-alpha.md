# Login and server sharing — Alpha

Local profiles and password accounts belong to this computer. They are not server
accounts. Local sign-in never authorizes a plugin to upload data. Google establishes
a local account using browser authorization code sign-in with PKCE and a loopback
callback. Installed builds use the operating system's credential store; the
[development-only exception](development.md) stays separate.

New password accounts require at least 15 characters; existing passwords still
work. No character-mixture rule is imposed. This adopts current length guidance
without claiming complete NIST assurance-level compliance.

Local profiles are convenience identities within a shared desktop profile per
OS user, not an OS security boundary between people on one computer. To encrypt
Sovra's local data at rest on this computer, turn on
[opt-in local data encryption](#opt-in-local-data-encryption) during first-time
account setup or anytime under **Settings → Account & security**.

## Start locally, without setup

On first launch, Create Account shows your name first, along with two optional
toggles: **Add an email and password (optional)** and **Encrypt Sovra's local
data on this computer**. Type your name and choose **Create account & start**
for a name-only profile, or check **Add an email and password (optional)** to
add an email and a password (at least 15 characters) with live
password-strength feedback and **Confirm password**. Check **Encrypt Sovra's
local data on this computer** to encrypt local data during setup (reusing your
account password when set, or choosing a dedicated 15+-character encryption
passphrase for name-only signups). None of this requires a network, server, API
key or app registration. **Continue as guest** also opens Sovra without
creating an account. After signing out, choose your saved name to reopen a
name-only profile.

Email/password accounts are also local: the email is an identifier, not a verified
mailbox, and there is no email delivery or password-reset service. Keep the password
safe; Sovra cannot send a reset link. Guest access does not reset a password or
impersonate the protected account. Saved sessions restore on restart until signed
out. Use separate operating-system accounts for people who need private workspaces:
Sovra's chat history, installed plugins and provider connections still share one
profile per OS user, not per-account isolated folders.

Startup does not load workspace data or allow paired-phone remote control while
Sovra is locked or signed out. Workspace titlebar and statusbar controls stay
hidden on the Login and Unlock screens, and signing out or locking clears
sensitive UI state from memory. Local password sign-in, password changes,
account deletion and vault unlock enforce exponential backoff throttling after
3 consecutive failed attempts (`1s → 2s → 4s → 8s → 15s`, reset on success).

To manage your local account after signing in, open
**Settings → Account & security** (or click your account profile in the
sidebar, or run `/encryption`, `/security`, or `/local-encryption`):

- **Rename** updates your local profile's display name.
- **Add password** adds an email and password to a name-only profile, and
  **Change password** updates an existing password.
- **Sign out** ends the active session explicitly (replacing accidental
  one-click sidebar logout) and clears sensitive UI state from memory. A reply
  that is still being written ends as with **Stop**, and is saved first.
  [Workflows](workflows.md#when-sovra-is-locked-or-you-sign-out) wait until
  somebody signs in.

The review follows creation, password verification, saved-profile selection,
restart, sign-out, unreadable storage, failed writes and later storage recovery.
Account creation and sign-in report failure when local storage cannot save,
including when the local store could not open at all. Guest access can work
for the current run without replacing unreadable saved accounts. Recovering the
store must preserve a guest or signed-out choice instead of reviving an older
identity. Failed sign-ins do not wipe an active Alpha stats server session.
The login form clears its password after sign-in and sign-out.

On copies configured for Google, choose **Continue with Google** below the local
account fields. Sign in in your browser and Sovra brings the workspace forward.
Native Google App Sign-In refuses to silently merge into an existing local
password account with the same email, preventing unverified-email collisions.
When signed in with Google before connecting Gmail, Calendar, Drive, Contacts
or Tasks, **Connections → Google** shows **Signed in (identity only)** rather
than **Connected**. Server setup is separate from local login and is never
required to enter Sovra. Future centralized identity, password recovery, tenant
isolation and enforced enterprise access would need an explicit server-backed
authentication design; the stats connection below does not claim to supply
those controls.

## Opt-in local data encryption

Local data encryption (`SVE1`) protects Sovra's covered local files with
AES-256-GCM when Sovra is locked or closed. It is off by default and can be
turned on or off without restarting Sovra.

### Turn it on and save your recovery key

- **During first-time account setup:** On the Create Account screen, check
  **Encrypt Sovra's local data on this computer**. If you checked **Add an
  email and password (optional)** and entered an account password above, Sovra
  reuses it as your encryption passphrase; for a name-only signup, Sovra
  prompts for a dedicated passphrase of at least 15 characters.
- **Anytime later:** Open **Settings → Account & security** (also reachable via
  `/encryption`, `/security`, `/local-encryption`, clicking your account
  profile in the sidebar, or Stop 15 of the built-in guided tour, **Keep your
  data private & locked**). The section shows a clean status summary
  (**Encryption on** or **Off**) and a collapsible **What's protected & what
  isn't** panel. When encryption is off, select **Turn on encryption**, choose
  a passphrase of at least 15 characters, pick an unlock mode and optional idle
  **Auto-lock** period, and confirm.

As soon as encryption is turned on, Sovra shows a one-time **160-bit Crockford
Base32 recovery key** (`XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`, 8 groups of
4 characters) with a **Copy** button and a confirmation checkbox. The recovery
key wraps an independent copy of the encryption key so you can recover your
data and set a new passphrase if you ever forget your passphrase. It is shown
only once and is never saved in plaintext on disk. You can replace it anytime
with **New recovery key** in **Settings → Account & security** (which
invalidates the previous key).

### Unlock modes, locking and auto-lock

- **Ask for my passphrase when Sovra opens** (default; strongest): the
  encryption key stays in zeroized RAM only while unlocked and is never stored
  on disk.
- **Unlock automatically on this computer (OS keychain)**: wraps the encryption
  key with a profile-scoped random key in the OS keychain so Sovra unlocks
  while you are signed in to your computer account. This option is unavailable
  in `SOVRA_DEV=1` debug launches so plaintext `dev-credentials/` files are
  never used for vault keys.

While **Encryption on** is active under **Settings → Account & security**, you
can switch unlock modes, adjust **Auto-lock**, use **Change passphrase**
(which re-wraps the DEK without re-encrypting every file), generate a
**New recovery key**, or select **Turn off encryption** after entering your
current passphrase.

Lock Sovra anytime with **Lock Sovra** in **Settings → Account & security**,
the **Lock Sovra** button in the sidebar, the `/lock` skill, or optional idle
**Auto-lock** (**Off**, **15 minutes**, **30 minutes**, or **1 hour**). Locking
flushes encrypted memory to disk, unmounts the in-memory store, wipes the DEK
from memory, clears visible UI workspace state, pauses paired-phone remote
control (`"Sovra is locked on this computer."`), and shows the Unlock screen.
A reply that is still being written ends as with **Stop**, and what there is of
it is saved first. **Auto-lock** ends it too, and keeps it up to its last step.
[Workflows](workflows.md#when-sovra-is-locked-or-you-sign-out) wait until you unlock Sovra, and
Sovra gives a step that is going about two seconds to finish before it locks.

### How encryption works

- **Envelope and key hierarchy:** Sovra generates a random 256-bit Data
  Encryption Key (DEK) held in zeroized memory (`zeroize`) and wiped on Lock or
  quit. Each store derives a domain-separated subkey using BLAKE3 KDF
  (`sovra-local-v1:<domain>`).
- **Authenticated encryption:** Covered files are encrypted as `SVE1` envelopes
  using AES-256-GCM with 96-bit random nonces — single-shot for payloads up to
  64 KiB, and 64 KiB chunked streaming with chunk-index and final-chunk AAD
  binding for larger files.
- **Passphrase wrapping:** The passphrase Key Encryption Key (KEK) is derived
  with Argon2id (`m = 64 MiB`, `t = 3`, `p = 1`, random 16-byte salt) and
  stored alongside the wrapped DEK slots in owner-only `vault.json` (`0600` on
  Unix, owner-only DACL on Windows).
- **Migration:** Turning encryption on or off migrates covered stores
  atomically with no restart required. On SSDs and copy-on-write filesystems,
  deleting old plaintext files after turning encryption on later does not
  guarantee physical erasure of prior disk blocks; turning encryption on during
  first-time setup avoids writing plaintext first. When encryption cannot be
  turned on, Sovra says why, opens your data as it was and goes on without a
  restart. If Sovra or the computer stops while encryption is being turned on or
  off, encryption is on when you open Sovra again. Unlocking then encrypts
  whatever was left readable. To turn it off, choose **Turn off encryption** again.

### What is encrypted and what stays outside

When local data encryption is enabled, Sovra encrypts:

- `memory/` — `SurrealStore` runs in memory via `kv-mem` while unlocked and
  persists atomically to `memory/memory.sve1` and a small file of newer changes
  beside it, leaving zero plaintext SurrealKV files on disk while full BM25 and HNSW vector search continue working. This
  holds your [workflows](workflows.md), their versions and what their runs keep.
- `attachments/` (managed chat attachments) and `code/snapshots/` (file rewind
  snapshots).
- `code/` (`sessions.json`, conversation files, and `unfinished/` records).
- `schedules.json`, `notifications/`, `models/connections.json`,
  `connected-services/` (`services.json` and `services-offered.json`),
  `storage/places.json`, `terminal/settings.json`, and
  `remote-control/phones.json`.
- `workflow-records/` (what the file steps of your workflows did).
- `plugins/` (`plugins.json` and plugin workspace data) and `groups/`
  (`group*.json`).

The following stay **outside** Sovra's local encryption boundary:

- Public downloaded AI model weights (`laya/`, `training/tune/models/`,
  `voice/installed/`, `screen-packages/`).
- External-process data managed outside Sovra's cipher: Chrome profile
  (`chrome-profile`), local MySQL (`local-databases/mysql`), local SQLite MCP
  databases (`local-databases/sqlite`), WhatsApp SQLite session
  (`whatsapp/session.sqlite`), and local folder-index (`file-index/`).
- Training runs (`training/`) and project recordings (`recordings/`).
- Ephemeral IPC files (`running/`, `development-control/`, `bug-reports/`),
  application logs (`logs/`, directory tightened to `0700` on Unix; no
  universal secret-redaction filter), and external project folders
  (`~/Sovra Projects`).
- `sovra --code-headless` refuses to run against an encrypted profile (unlock
  Sovra in the desktop app instead).
- Data sent to cloud AI models, connected services, or Groups still leaves this
  computer under those services' own policies. Local accounts still share one
  workspace profile per OS user; separate OS accounts remain the boundary for
  multi-person sharing of one computer.

## Connect a server

Open **Settings → Server connection · Alpha**, or use `/server-login` (an alias for
`/settings`, also discoverable through the Settings skill). Enter your organization's
server address and access key, then choose **Sign in**. Sovra checks the key with the
server before reporting success. **Use saved connection** checks a saved key again.
**Sign out** stops sharing and removes the saved key. Changing or signing out of a
local profile also clears the server connection. The server itself must provide
key issuance, expiry and revocation; signing out of Sovra is not server-side revocation.

This prepares a connection for a future enterprise stats plugin. No central server
is bundled, and this work does not deploy or test against a live enterprise server.
Signing in does not start tracking activity. The plugin defines what it tracks.

HTTPS is required except for a server on this computer's loopback interface. URLs
cannot contain credentials, queries or fragments. Redirects are refused. The key
is bound to the server's exact root address, stored outside ordinary settings, and
never exposed to plugin JavaScript or WebAssembly.

## Prepare stats from a workspace plugin

An installed and enabled workspace can suggest its server in `sovra-workspace.json`:

```json
"stats_server": "https://stats.example.com/sovra/"
```

This is an optional field in the existing workspace manifest, alongside its title,
entry, assets and state version. Omit it to use the server the person configured.
Older hosts may reject manifests containing this alpha field. Installing or enabling
a plugin never initiates sign-in, data collection or an upload on its behalf.

In the plugin's interface, call the bounded host bridge:

```javascript
await sovra.prepareStats({ tasks_completed: 12, input_tokens: 4500 });
```

The result acknowledges a **queued local preview**, not a successful upload. If
a request is running, the latest preview appears after it finishes. Tell the person
to open Settings, review the destination and counters, then choose **Send stats**.
The preview names the plugin. Changing the destination or counters requires reviewing
the current preview. There is no automatic/background sending in this alpha.

Counters must have 1–64 ASCII lowercase letters, digits, underscores or dots as names,
with unsigned integer values. Each snapshot has 1–32 counters. Use fixed descriptive
names, never names derived from employees, email addresses, filenames or prompts.
JavaScript publishers must keep values within `Number.MAX_SAFE_INTEGER`. Do not encode
personal data in counter names or numeric values. The host limits shape and size;
it cannot establish the meaning or truth of counters supplied by a plugin.

The existing package grant, enabled state and workspace lease are checked before
preparing a preview. Preparation grants no HTTP access. Plugin code never handles
local passwords, Google tokens or the server access key.

## Alpha server contract

For root `https://stats.example.com/sovra/`:

- `GET /sovra/v1/session`, with `Authorization: Bearer <access-key>`, returns a 2xx
  response containing `{"display_name":"Sam"}`. The display name must be nonempty,
  at most 120 bytes and contain no control characters. Unknown fields are rejected.
- `POST /sovra/v1/stats`, with the same authorization header and JSON content type,
  accepts the following snapshot and returns 2xx (204 is fine):

```json
{
  "schema_version": 1,
  "release_channel": "alpha",
  "app_version": "0.13.0",
  "stats": { "counters": { "tasks_completed": 12, "input_tokens": 4500 } }
}
```

The application version reflects the running build. No local profile, machine ID,
chat, file, path or email is attached by Sovra. Requests have a 20-second timeout and
responses are capped at 16 KiB while downloading. Errors show safe generic messages;
server response bodies and credentials are not surfaced in logs or the interface.

Treat submitted counters as snapshots, not increments: a lost response can leave
receipt uncertain. Sovra does not automatically retry. Check server receipt before
retrying manually. Production enterprise deployment will need its own ingestion,
retention, identity/tenant authorization and operational policies; these are outside
this client-only alpha. A browser-login extension should use authorization code +
PKCE with an external browser, rather than sharing local or Google credentials.

## Login review and sources

The review retained Argon2id password hashing with random salts, browser OAuth with
S256 PKCE, state checks and a loopback listener. It corrected password-bearing debug
output, acceptance of a missing Google email-verification claim, unbounded OAuth
response reads, raw token-exchange errors, and browser responses superseding a later
local sign-in choice. Invalid-state callbacks no longer cancel a legitimate
browser sign-in, and failed account saves are reported instead of looking successful.

Subsequent hardening added refusal to silently merge native Google sign-in into
an existing local password account with the same email; loopback OAuth callback
full-header reads (`\r\n\r\n`), duplicate `code`/`state`/`error` rejection,
explicit `Content-Length`, `Cache-Control: no-store`,
`Content-Security-Policy` and `Referrer-Policy: no-referrer` headers, and clean
socket flush/shutdown; exponential backoff throttling (`1s → 2s → 4s → 8s → 15s`)
after 3 failed local password or vault-unlock attempts; serialized companion
subprocess calls and `active_setup` cleanup for federated sign-in; preserving
active Alpha stats sessions across failed sign-ins; and opt-in `SVE1` local data
encryption with lock/sign-out gating for workspace data and paired phones.

- [RFC 8252: OAuth 2.0 for Native Apps](https://www.rfc-editor.org/rfc/rfc8252.html):
  external browser authorization, public clients, PKCE and loopback redirects.
- [RFC 9700: OAuth 2.0 Security Best Current Practice](https://www.rfc-editor.org/rfc/rfc9700.html):
  endpoint security, redirect protection and refresh-token protections.
- [OWASP OAuth 2.0 Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/OAuth2_Cheat_Sheet.html):
  practical OAuth defenses and token protection.

- [NIST SP 800-63B-4](https://pages.nist.gov/800-63-4/sp800-63b.html):
  the current 15-character minimum for single-factor passwords.
