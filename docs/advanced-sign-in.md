# Advanced sign-in integration — in progress

This branch builds on the alpha login implementation at `b15765d0`. Authentication
remains in the public template-derived `Sovra-AI/sovra-auth-plugin` repository.
The companion uses native protocol version 1; its current pinned revision in
`scripts/build-auth-plugin.py` is `d0f9c11b3a83d34efef9401a1f3c609087a34c62`.

## Using Advanced sign-in

Open **Advanced sign-in** on the first screen or from **Skills**. When a saved
organization sign-in exists after a restart, the Login screen also surfaces a
notice (**Saved organization sign-in available — open Advanced sign-in**) with
a direct button to open it. Select the
service that manages your account. With a configured Google desktop client,
choose **Continue with Google** to sign in in the system browser. This uses the
same desktop flow as the first-screen Google button in v0.10.0. Sovra asks for
identity, email and profile. Connections shows the signed-in Google account as
**Signed in (identity only)** until Workspace services are connected, which has
its own consent step. **Use my own Google Cloud client** opens the custom form.

For a project account, copy the project's public connection details and use
your existing account. If you switch services, your public setup stays with
its service while you edit. Passwords and authenticator codes clear when
you switch. **Back to local sign-in** returns to the first screen.

## Verification still required

The desktop integration is tracked in [PR #94](https://github.com/Sovra-AI/SovraHarness/pull/94).
Its feature branch includes [PR #99](https://github.com/Sovra-AI/SovraHarness/pull/99)
for starting local Supabase. The [combined regression run](https://github.com/Sovra-AI/SovraHarness/actions/runs/49089590086)
completed its Test job on the earlier Supabase revision. For the current branch,
verify the full suite, the first-screen and Skills journeys in Development mode,
configured cloud accounts with applicable MFA and recovery, and the installed
packages. Candidate builds exercise the packaged desktop and companion on each
OS. These startup checks do not sign a person into a cloud account.

## Implemented source paths

- First-screen Advanced sign-in opens a native provider form without installing a
  plugin or creating an account. Skills and `/sign-in` open the same form.
- Public setup types and validation live in `sovra-core::advanced_signin`.
- The runtime launches only the companion path selected by the composition root,
  with a fixed `host` argument and bounded JSON over private stdio. Companion
  subprocess calls are serialized, `active_setup` is cleaned up cleanly across
  method switches and Sign Out, and federated sign-in users are added to
  `accounts` so they appear in walled Company Records people pickers. The
  plugin owns discovery, browser callback, signature verification and OS
  credential storage.
- The host accepts only HTTPS browser destinations and bounded public identities;
  old attempt results are ignored after cancellation or switching login methods.
- Provider forms cover Supabase project accounts and OAuth server, Firebase /
  Identity Platform, Google account login, Microsoft Entra workforce clouds and
  generic OIDC. Direct project forms use private password input and a separate
  TOTP step; submitted passwords and codes are cleared from the controls.
  These paths pass native headless UI tests. A live local Supabase journey also
  passed; other configured provider deployments remain unverified.

## Required before completion

- Verify the new pinned-source companion builder in development and packaged
  installers on every OS, including macOS code signing. Source staging is wired
  into `xtask dev`, `xtask dist` and the release packaging workflow, but those
  installed journeys have not passed yet.
- Verify project-user adapters and native TOTP completion with real configured
  test projects. Phone MFA, CAPTCHA and passkeys still need provider-specific flows;
  unsupported verification must fail without a session. Password reset email
  requests use the provider's configured recovery page, which needs live testing.
- Complete lifecycle regressions for coordinated logout, saved public setup and
  verified session restoration. The source paths now exist; persisted public
  identity alone never restores access. Removing cached credentials after an app
  restart has a confirmed form action covered by the passing UI regression.
- Finish the installed journeys and remaining provider-specific Development MCP
  checks. The full gate and subprocess regressions have passed as recorded below.
- Verify actual provider deployments separately from local protocol fixtures.

The shared Mac initially had only 3.2 GiB free. After space recovered, queued
`cargo check --locked -p sovra-core --lib` and `cargo check --locked -p sovra-ui --lib`
passed. Both native headless journey tests now pass.
The full gate and a live local Supabase Development MCP journey now pass.

Plugin commit `67ecd5e` includes Entra refresh permission, provider-managed
recovery, safe error guidance and cancellation cleanup that preserves a newer
saved sign-in. Its independent CI passed runtime and frozen-companion checks on
macOS, Windows and Linux, plus container and workspace checks. The functional
suite contains 121 passing tests.
These checks do not establish a working installed native sign-in journey.

## Build-time companion staging

`scripts/build-auth-plugin.py` verifies the source archive SHA-256 for a fixed
public plugin commit before extracting or building it. It rejects archive links
and paths outside the expected root, installs locked dependencies with build tool
uv, builds the standalone runtime and smoke-tests local mode before staging the
whole `sovra-auth/` directory on Windows/Linux or `sovra-auth.app` on macOS.
Build bookkeeping stays outside both the helper and host macOS app bundles.
Five boundary tests cover this layout and source validation. Python and uv are
build-time prerequisites only.
`python3 -m unittest discover -s scripts -p test_build_auth_plugin.py` checks the
source and staging boundaries without network access or a heavy build.

An existing unrecognized bundle directory is preserved. A bundle for an older
pinned commit must be removed as owned task build output before rebuilding;
shared targets and other agents' output must not be deleted.

## First-screen journey and limits

The plugin is bundled before sign-in. On the first screen, people can continue on
this computer or choose Advanced sign-in. They select a service, copy its public
connection details, and use either that provider's browser or the project's
account/password form. MFA remains a visibly incomplete step until verified.
Failed requests preserve connection details; private passwords and codes are
cleared. Saved connection details are prefilled only before editing starts.

A project owner still needs to enable the authentication method and provide the
public project or desktop-client configuration. Copying a cloud subscription name
or privileged administrator key cannot replace that setup. The basic local path
needs neither cloud registration nor an account. Kubernetes exec credentials and
workload identities remain separate, audience-bound integrations in the plugin;
a project identity does not automatically grant cloud-management permissions.

## Latest native verification

The [full `cargo xtask ci` run](https://github.com/Sovra-AI/SovraHarness/actions/runs/49057196320)
passed on `de5f5b95`: 3,618 tests passed and 32 were skipped by the configured
macOS profile, with the separate Linux Nearby job passing. It reported
`Release status: not due yet`. After synchronizing main, [PR CI](https://github.com/Sovra-AI/SovraHarness/actions/runs/49072180762)
passed on `3e901682`: 3,655 tests passed and 32 were skipped.

Coverage includes both native headless journeys, all five protocol/subprocess
tests, missing-plugin rejection and refusal to report sign-in when local session
persistence fails. The UI journeys cover pre-login discovery, failed-setup
preservation, both themes and window sizes, project MFA, password clearing,
recovery and confirmed credential removal.

The [separate Supabase control task](https://github.com/Sovra-AI/SovraHarness/pull/99)
recorded a live Development MCP journey based on `de5f5b95`: wrong-password
rejection, successful sign-in to an actual local Supabase deployment, arrival in
the workspace with the matching credential-store principal, sign-out removing
credentials, and rejection of subsequent saved-session restoration. Test account,
app process and temporary settings were cleaned up. This proves the local
Supabase path, not every cloud deployment or installed package.

That journey exposed build metadata inside the host's `Contents/MacOS` directory.
The isolated fix now keeps metadata beside the host app; all five builder tests
pass. Its related one-click local-service startup work remains in PR #99.

## Connection-detail guidance

The Supabase project form follows the official [API key guide](https://supabase.com/docs/guides/getting-started/api-keys):
copy the project URL and publishable key from the project's Connect dialog.
Firebase fields use the names from [Firebase API key guidance](https://firebase.google.com/docs/projects/api-keys).
Missing-field feedback names the selected provider's actual key or project ID;
it does not ask project-account users for an OAuth client ID.

Entra requests `offline_access` with identity scopes so saved sessions can renew
under tenant policy. This follows [Microsoft's documented refresh-token requirement](https://learn.microsoft.com/en-us/entra/identity-platform/scopes-oidc)
and does not request cloud-management permissions.

### macOS signing correction

The downloaded 62fab95 runtime passes command-line smoke tests, but placing its
raw directory inside the host app made `codesign` fail on an unsigned Python
resource. Pin 67ecd5e changes macOS packaging to a proper nested app bundle and
adds CI signing plus strict recursive verification in the host's directory
layout. Native executable discovery follows that bundle layout. CI passed for
`67ecd5e`, and its downloaded macOS artifact passed a local checksum check,
standalone protocol smoke tests and signing inside a test host bundle with
strict recursive signature verification. Installed-app verification remains
outstanding; an ad-hoc signature is not proof of Developer ID signing or
notarization.

## Local Docker verification

The temporary local Docker control passed native Development MCP login, wrong-password
rejection and sign-out; the stored account matched the disposable Supabase user.
The one-click plugin startup also passed: the native button installed the plugin,
started Docker and a fresh local Supabase stack, then connected its 14 MCP tools.
The same stack passed the native login and sign-out lifecycle.
See [the control report](supabase-login-control-test.md) for evidence and teardown.
No hosted Supabase project was used.

The original control run used companion revision `1856122`. An earlier update
pinned `82c30a4` to recognize the error fields returned by Supabase Auth
v2.199.0 (all 130 companion tests passed for that revision). The current
`scripts/build-auth-plugin.py` pin is `d0f9c11b3a83d34efef9401a1f3c609087a34c62`.
Supabase project accounts accept HTTP only at literal `127.0.0.1` or `::1`
addresses so the plugin's normal local Docker deployment needs no custom TLS
certificate. Remote projects still require HTTPS; redirects remain disabled.

## Linux companion verification

On 13 December 2026 the frozen Linux companion pinned to `1856122` completed
a real Supabase Auth v2.199.0 journey with a disposable Postgres database,
loopback gateway, mail catcher and isolated Secret Service keyring. It rejected
a wrong password, signed in with the correct password, restored the same
account from a fresh process, signed out and rejected restoration. A reset
email reached the isolated mailbox. After enrolling an authenticator, a new
sign-in prompted for its code and returned the same account after verification.
The fixture containers and their volumes and network were removed. This check
exercised the private companion protocol independently of the desktop UI.

The same frozen companion discovered Google's production issuer with the
repository's public desktop client ID. The custom companion Google flow still
requires an interactive provider check.

The Linux desktop at `c32c48a` completed the same journey through Development
MCP with companion `82c30a4`. The form explained an incorrect password, a reset
email reached the private mailbox, and entering a fresh authenticator code
opened the workspace. Immediately choosing **Use saved sign-in** after signing
out kept the person on the form and asked them to sign in again.

The **Connect my account** card and the typed `/sign-in` shortcut both opened
the form. The configured Google button started browser sign-in and cancelling
returned to the form. A later Linux Development MCP check on that revision
followed the configured welcome-screen button into Chrome; the tester completed
Google sign-in and Sovra opened the workspace. In the current checkout, the
Google card shows **Signed in (identity only)** until Workspace services are
connected under **Choose Google services**, and the Login screen surfaces any
saved organization sign-in after a restart.
