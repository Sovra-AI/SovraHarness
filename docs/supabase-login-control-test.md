# Local Supabase plugin and sign-in verification

Verified on macOS on 13 December 2026 at native commit `961adcb8` with the
separate authentication companion pinned to `1856122`. The one-click Docker
startup and native login lifecycle passed. The full `cargo xtask ci` gate passed
at `e621dace`: 3,661 tests passed and 32 were skipped by the CI profile.
See [the full CI run](https://github.com/Sovra-AI/SovraHarness/actions/runs/49078594009).

## One-click local startup

The earlier control used a manually started local Supabase stack with TLS. It
proved authentication, but did not prove the requested plugin workflow. That
stack was removed before this test; no hosted Supabase project was used.

For the final native test, Docker Desktop was stopped and there were no Supabase
images, containers or volumes. In an isolated `cargo xtask dev` app, Development
MCP operated the actual **Plugins → Supabase → Start on this computer** button.
One click installed and enabled the official plugin, started installed Docker,
downloaded the pinned Supabase CLI, created its project in Sovra's data folder,
and started the local stack. No CLI startup command or connection form was used.

The plugin showed startup progress and then **Supabase: connected**. Runtime
logs confirmed an MCP handshake with 14 tools. An independent MCP client also
initialized, listed the tools, and successfully called `list_tables`.

The database, authentication, gateway, storage, realtime, Studio and analytics
services became healthy. Every published Docker port was bound to `127.0.0.1`;
the Auth API was `http://127.0.0.1:54321`. The authentication companion permits
HTTP only for literal loopback Supabase addresses; remote services retain HTTPS.

## Authentication results

The requested disposable account was created through this local stack's Auth
administrative API. Passwords, administrative keys and session tokens stayed in
private temporary files or memory and were never committed or printed.

- The HTTP control accepted the correct password and returned the expected user.
- The authentication companion rejected a wrong password, signed in, persisted
  credentials in the OS keychain, restored them in a new process, signed out,
  removed credentials, and rejected restoration after sign-out.
- The actual bundled macOS companion also signed in and signed out successfully.
- Native Advanced sign-in rejected the wrong password. With the correct password,
  it reached the workspace; the saved principal matched the disposable user's UUID.
- Native sign-out returned to the sign-in screen and removed its credential entry.
  **Use saved sign-in** then displayed: “No saved sign-in was found for this
  connection. Sign in first.”

The UI test driver initially retained extra input while replacing the masked
password. A short-lived loopback diagnostic compared only equality and length,
without logging credentials. Explicitly clearing the selected field before typing
resolved the test input problem. The final native login used Supabase directly,
without the diagnostic endpoint. This did not weaken authentication checks.

The shared desktop changed screens during testing. Verification used the isolated
app's observed controls and confirmed endpoint ownership before continuing; no
other app process or workspace was stopped or edited.

## Regression coverage

- One core shortcut-resolution test passed, including aliases and disabled behavior.
- Seven local-host runtime tests passed: checksum rejection, archive validation,
  preserved project settings, bounded child processes, and service readiness.
- All 20 plugin UI tests passed, including one-click installation and connection,
  both themes, supported window sizes and enlarged text.
- The Skills-page buttons and both Supabase shortcuts passed their UI test.
- All five authentication-companion packaging tests passed.
- The separate authentication-plugin suite passed 128 tests and Ruff; its GitHub
  checks passed on macOS, Windows and Linux at `1856122`.
- Native Windows compilation, Linux nearby tests, lint and the full xtask gate
  passed at `e621dace`, including the two behavior-preserving Clippy corrections.
- The parallel PR merge run found an upstream sign-in discovery test that only
  selected a slash suggestion instead of sending it. The test-only correction
  from `d8ec0ace` is included; it asserts selection, then uses the Send button.
  Checks for the combined branch are recorded on
  [PR #99](https://github.com/Sovra-AI/SovraHarness/pull/99).
- The full gate reported: `Release status: not due yet`.

## Teardown

The disposable account was deleted, its native and diagnostic credential entries
removed, and the prior public connection settings restored. The owned development
app and diagnostic listener stopped. Supabase stopped without a backup, removing
its temporary database volumes. Its 12 downloaded images and owned bridge network
were removed, and Docker Desktop stopped.

Final Docker inventory: zero containers, zero volumes and zero build cache. One
unrelated `rhysd/actionlint` image was preserved. The initial user-authorized full
Docker cleanup had reclaimed 43.19 GB before either local control began.
