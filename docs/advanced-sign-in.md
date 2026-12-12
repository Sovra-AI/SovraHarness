# Advanced sign-in integration — in progress

This branch builds on the alpha login implementation at `b15765d0`. Authentication
remains in the public template-derived `Sovra-AI/sovra-auth-plugin` repository.
Its current integration branch is `feat/advanced-sign-in` (protocol version 1).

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
  These newest native paths are not yet proven by compilation or a live app.

## Required before completion

- Verify the new pinned-source companion builder in development and packaged
  installers on every OS, including macOS code signing. Source staging is wired
  into `xtask dev`, `xtask dist` and the release packaging workflow, but those
  installed journeys have not passed yet.
- Verify project-user adapters and native TOTP completion with real configured
  test projects. Phone MFA, CAPTCHA, passkeys and account recovery still need
  provider-specific flows; unsupported verification must fail without a session.
- Complete lifecycle regressions for coordinated logout, saved public setup and
  verified session restoration. The source paths now exist; persisted public
  identity alone never restores access. Removing cached credentials after an app
  restart still needs an explicit form action.
- Review request/frame parsing, process ownership and cancellation with actual
  subprocess tests, including failed startup and unexpected termination.
- Run `cargo xtask ci`, headless UI/runtime regressions and Development MCP tests.
  Rustfmt success is not evidence of compilation or a working native journey.
- Verify actual provider deployments separately from local protocol fixtures.

The shared Mac initially had only 3.2 GiB free. After space recovered, queued
`cargo check --locked -p sovra-core --lib` and `cargo check --locked -p sovra-ui --lib`
passed. The native headless journey test is queued behind other agents' jobs.
The full gate and live Development MCP journey have not passed yet.

Plugin commit `9861900` adds saved public setup, direct project authentication
adapters and private native MFA input; its local suite passes 104 tests. Windows and Linux frozen companions
passed at the preceding packaging commit, while macOS jobs remained queued.
These checks do not establish a working installed native sign-in journey.

## Build-time companion staging

`scripts/build-auth-plugin.py` verifies the source archive SHA-256 for a fixed
public plugin commit before extracting or building it. It rejects archive links
and paths outside the expected root, installs locked dependencies with build tool
uv, builds the standalone runtime and smoke-tests local mode before staging the
whole `sovra-auth/` directory. Python and uv are build-time prerequisites only.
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
