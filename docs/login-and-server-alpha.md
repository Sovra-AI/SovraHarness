# Login and server sharing — Alpha

Local profiles and password accounts belong to this computer. They are not server
accounts. Local sign-in never authorizes a plugin to upload data. Google establishes
a local account using browser authorization code sign-in with PKCE and a loopback
callback. Installed builds use the operating system's credential store; the
[development-only exception](development.md) stays separate.

New password accounts require at least 15 characters; existing passwords still
work. No character-mixture rule is imposed. This adopts current length guidance
without claiming complete NIST assurance-level compliance.

Local profiles are convenience identities within a shared desktop, not an OS
security boundary or encryption for the stored workspace.

## Start locally, without setup

On first launch, enter your name and choose **Create account & start**. Leave
email and password blank. This requires no network, server, API key or app
registration. **Continue as guest** also opens Sovra without creating an account.
After signing out, choose your saved name to reopen a name-only profile.

Email/password accounts are also local: the email is an identifier, not a verified
mailbox, and there is no email delivery or password-reset service. Keep the password
safe; Sovra cannot send a reset link. Guest access does not reset a password or
impersonate the protected account. Saved sessions restore on restart until signed
out. Use separate operating-system accounts for people who need private workspaces:
Sovra's chat history, installed plugins and provider connections are shared on this
desktop, not isolated by the login form.

The review follows creation, password verification, saved-profile selection,
restart, sign-out, unreadable storage, failed writes and later storage recovery.
Account creation must report failure when it cannot save, including when the local
store could not open at all. Guest access can work
for the current run without replacing unreadable saved accounts. Recovering the
store must preserve a guest or signed-out choice instead of reviving an older
identity. The login form clears its password after sign-in and sign-out.

On copies configured for Google, choose **Continue with Google** above the local
account fields. Sign in in your browser and Sovra brings the workspace forward. Server setup is
separate from local login and is never required to enter Sovra. Future centralized
identity, password recovery, tenant isolation and enforced enterprise access would
need an explicit server-backed authentication design; the stats connection below
does not claim to supply those controls.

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

- [RFC 8252: OAuth 2.0 for Native Apps](https://www.rfc-editor.org/rfc/rfc8252.html):
  external browser authorization, public clients, PKCE and loopback redirects.
- [RFC 9700: OAuth 2.0 Security Best Current Practice](https://www.rfc-editor.org/rfc/rfc9700.html):
  endpoint security, redirect protection and refresh-token protections.
- [OWASP OAuth 2.0 Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/OAuth2_Cheat_Sheet.html):
  practical OAuth defenses and token protection.

- [NIST SP 800-63B-4](https://pages.nist.gov/800-63-4/sp800-63b.html):
  the current 15-character minimum for single-factor passwords.
