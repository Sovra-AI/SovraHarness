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

- Build, verify and package the companion next to the native binary on every OS;
  the current composition-root lookup alone does not install or ship it.
- Finish project-user adapters, including MFA and safe recovery, using the
  provider-specific research recorded in the plugin repository.
- Finish logout coordination with the companion, saved public setup and verified
  session restoration. Persisted public identity alone must never restore access.
- Review request/frame parsing, process ownership and cancellation with actual
  subprocess tests, including failed startup and unexpected termination.
- Run `cargo xtask ci`, headless UI/runtime regressions and Development MCP tests.
  Rustfmt success is not evidence of compilation or a working native journey.
- Verify actual provider deployments separately from local protocol fixtures.

The shared Mac had only 3.2 GiB free when these native changes were prepared. No
local Rust build was started. The plugin's independent CI passed at `a27601c`;
that does not validate the host changes in this repository.
