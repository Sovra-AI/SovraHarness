# Local Supabase feature handoff

## Branch and integration

`feat/local-supabase-handoff-20261213` preserves the feature plus this handoff.
It starts from Advanced sign-in revision `f8b43320f00ea04857e1a9e22bca09d1578856bb`.
This handoff changes documentation only; it does not deploy a service or cut a release.
The repository tracker is [issue #107](https://github.com/Sovra-AI/SovraHarness/issues/107).
GitHub Projects placement is pending authorization for the CLI's `project` scope.

[PR #99](https://github.com/Sovra-AI/SovraHarness/pull/99) integrated the local
Supabase work into the Advanced sign-in branch. The companion's local HTTP
support is merged through [auth PR #2](https://github.com/Sovra-AI/sovra-auth-plugin/pull/2).
The native feature is still awaiting main integration through
[PR #94](https://github.com/Sovra-AI/SovraHarness/pull/94).
The latest base pins the merged companion at `d0f9c11`.

## What works

**Plugins → Supabase → Start on this computer** installs/enables the official
plugin, starts installed Docker Desktop, obtains the pinned and checksum-verified
Supabase CLI, creates a local project and connects its MCP service. Skills and
`/start-supabase` expose the same capability. No hosted Supabase project is needed.
The macOS control started from stopped Docker and no Supabase stack; it exposed
14 MCP tools with published ports bound to loopback.

Native wrong-password rejection, correct login, matching saved account identity,
sign-out and rejected saved-session restoration passed. Later PR #94 verification
also covered Linux password reset email delivery, TOTP, immediate restoration
rejection after logout, and the installed Linux AppImage journey. These later
results are recorded by that PR's owner, separately from the original macOS control.

The disposable account, credentials, containers, volumes, owned images, network
and private test files were removed. Docker and the owned development app stopped.
No test password or administrative key belongs in this branch or tracker.

## Verification evidence

- [Original full gate](https://github.com/Sovra-AI/SovraHarness/actions/runs/49078594009)
  at `e621dace`: `cargo xtask ci` passed, 3,661 tests passed and 32 skipped.
- [Combined branch CI](https://github.com/Sovra-AI/SovraHarness/actions/runs/49089590086)
  at `352108eb`: 3,662 tests passed and 32 skipped; platform and lint checks passed.
  The upstream discovery test was corrected to use the real Send sequence and
  the single no-argument sign-in card button.
- [Detailed local control report](supabase-login-control-test.md) records the
  native journey, independent MCP check and teardown.
- Current-base [full gate](https://github.com/Sovra-AI/SovraHarness/actions/runs/49126575492)
  and [installer verification](https://github.com/Sovra-AI/SovraHarness/actions/runs/49126625262)
  were still running when this handoff was prepared. Check their final result
  before relying on the current revision for release.

The earlier full gate reported `Release status: not due yet`. That is historical
evidence, not proof of publication or a replacement for a fresh release-status check.

## Continuing the work

The authoritative outstanding checklist is
[Roadmap → Local Supabase and Advanced sign-in](roadmap.md#local-supabase-and-advanced-sign-in).
Keep that list current rather than creating another independent backlog here.

Docker startup is one click once Docker is installed. Advanced sign-in still
requires the project's public connection details and an existing account; the
test account was provisioned through the disposable stack's administrative API.
An automatic account-creation or connection-details handoff is not established
by the one-click startup test.

The enterprise statistics plugin remains follow-on work. This branch supplies
the local service and authentication foundation, not an enterprise data model,
dashboard or production control plane.
