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
- Provider forms currently cover Supabase OAuth server, Google account login,
  Microsoft Entra workforce clouds and generic OIDC. They do not claim direct
  Firebase/Identity Platform or ordinary Supabase project-user login yet.

## Required before completion

- Verify the new pinned-source companion builder in development and packaged
  installers on every OS, including macOS code signing. Source staging is wired
  into `xtask dev`, `xtask dist` and the release packaging workflow, but those
  installed journeys have not passed yet.
- Finish project-user adapters, including MFA and safe recovery, using the
  provider-specific research recorded in the plugin repository.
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

Plugin commit `1ecf76e` adds saved public setup and direct project authentication
adapters; its local suite passes 98 tests. Windows and Linux frozen companions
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
