# Advanced sign-in integration — in progress

This branch builds on the alpha login implementation at `b15765d0`. Authentication
remains in the public template-derived `Sovra-AI/sovra-auth-plugin` repository.
The companion uses native protocol version 1; its pinned revision is recorded below.

## Notes — current work, status and next steps

Updated 13 December 2026. Work is saved on `feat/advanced-sign-in-20261213`
in [PR #94](https://github.com/Sovra-AI/SovraHarness/pull/94).
The latest test correction incorporates `352108eb` from the related test branch.

**What I am working on:** a clear first-screen Advanced sign-in flow, also
discoverable through Skills and `/sign-in`, backed by the separate authentication
plugin. It supports project accounts and browser identity providers while keeping
local single-user use available without a cloud account.

**Where it is at:**

- The [public authentication plugin](https://github.com/Sovra-AI/sovra-auth-plugin)
  is published on `main`. Its 121 tests and macOS/Windows/Linux companion builds,
  workspace checks and container checks passed before publication.
- This native branch includes provider forms, the Supabase project default,
  password/MFA handling, recovery, saved sign-in, cancellation, credential removal
  and the macOS packaging metadata fix. Earlier full-gate results are below.
- Related [PR #99](https://github.com/Sovra-AI/SovraHarness/pull/99), branch
  `test/supabase-native-20261213`, owns the additional one-click local Supabase
  startup. Its recorded native journey started Docker/Supabase, connected 14 MCP
  tools, rejected a wrong password, accepted the correct account, and removed
  credentials on sign-out. The test app, account and settings were cleaned up.
- PR #99's [full gate at e621dace](https://github.com/Sovra-AI/SovraHarness/actions/runs/49078594009)
  passed: 3,661 tests, 32 configured skips. This is evidence for that revision,
  not every later combined revision.
- The latest [combined CI run](https://github.com/Sovra-AI/SovraHarness/actions/runs/49086280521)
  failed the Skills-entry regression. The slash-selection sequence was corrected
  in `d8ec0ace`; the remaining assertion expects an example button that this card
  intentionally does not render. That assumption is now corrected: the test
  asserts the example button is absent and uses the actual primary card button.
  Execution of the corrected test is still pending. PR #94's earlier green status skipped its macOS
  Test job, so it does not establish that this regression passes.

**What is left:**

1. Run the corrected Skills regression and final combined validation. The test
   now covers the actual primary card button and both slash names and asserts
   that the redundant example button is absent. No product change was needed.
2. Complete review/integration of PR #99's separate local-startup changes; they
   are not all included in this feature branch.
3. Verify Google/Entra and other configured deployments, including applicable MFA
   and recovery policies. Public test project/tenant/client IDs are still needed;
   passwords, tokens and administrator keys must stay out of these notes.
4. Finish installed-package checks on supported operating systems, including
   production macOS signing/notarization where configured. A development launch
   and standalone helper tests do not prove those installed journeys.

Local disk pressure is still a build constraint; queue heavy work and preserve
other sessions' files. Last verified release line: `Release status: not due yet`.
Keep this native work on its feature branch for review until the remaining work
is verified. The plugin's public publication is already complete.

## Implemented source paths

- First-screen Advanced sign-in opens a native provider form without installing a
  plugin or creating an account. Skills and `/sign-in` open the same form.
- Public setup types and validation live in `sovra-core::advanced_signin`.
- The runtime launches only the companion path selected by the composition root,
  with a fixed `host` argument and bounded JSON over private stdio. The plugin owns
  discovery, browser callback, signature verification and OS credential storage.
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

The companion is now pinned to `1856122`, whose 128 tests and cross-platform CI
pass. Supabase project accounts accept HTTP only at literal `127.0.0.1` or `::1`
addresses so the plugin's normal local Docker deployment needs no custom TLS
certificate. Remote projects still require HTTPS; redirects remain disabled.
