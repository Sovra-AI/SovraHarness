# Building and releasing installers

When a release is due and how to cut one: [When to release](#when-to-release) and
[Cut a release](#cut-a-release). Agents: the short form is in
[AGENTS.md](../AGENTS.md#versioning-and-releases-all-agents).
Use [`/sovra-release`](../.agents/skills/sovra-release/SKILL.md) in Codex,
Claude Code, or Grok Build for the complete release and live-download checks.

Sovra uses the Velopack 1.2.161 CLI for native installers and update feeds. The
Rust startup library is pinned separately to 1.3.39-g8d2844f because the stable
1.2 library requires vulnerable ZIP dependencies. Its install-hook implementation
is unchanged. The app handles install hooks at startup, and installed copies read
the published feed, download a new version in the background and restart into it
when the person clicks **Update** ([Notifications and updates](notifications.md)).
Publishing a release is therefore what puts it in front of every installed copy.

## Build a local installer

Install the .NET SDK required by the packaging workflow (.NET 8), then:

```sh
dotnet tool install -g vpk --version 1.2.161
cargo xtask dist
```

Ensure `vpk` is on `PATH`, or set `SOVRA_VPK` to its executable. The command checks
the exact CLI version before building. It builds the host platform with
`--release --locked`, stages only the app binary, and requires exactly one
nonempty native installer. Local packaging uses `--skip-updates`.

Windows packaging, both locally and in the release workflow, declares
`--framework webview2,vcredist145-x64` (with `vcredist145-arm64` for local ARM64
packages). Keep both prerequisites in one comma-separated argument. Velopack
checks for Microsoft Edge WebView2 Runtime and
offers to download and install it when missing, independently of signing.
That first installation needs Internet access. A downloaded standalone
`sovra.exe` bypasses this installer check.

Outputs are in `target/dist/<runtime>-<process-id>/`; staging is in
`target/pack/<runtime>-<process-id>/`. Unlike ordinary builds, this command
explicitly uses the checkout's `target/`, even if `CARGO_TARGET_DIR` is set.

| Host | Installer | Local architecture mappings |
| --- | --- | --- |
| macOS | `.pkg` | ARM64, x86-64 |
| Windows | `.exe` | ARM64, x86-64 |
| Linux | `.AppImage` | ARM64, x86-64 |

These mappings are not proof that every architecture has been release-tested.
A version bump on `main`, or a matching `vX.Y.Z` tag, builds macOS `sovra` on
the owner's Mac and Windows `sovra.exe` on `windows-latest` with
`cargo build --release --locked --package sovra-app`, then uploads a platform
only after its signature check. Linux stays in the local packaging table, but
the official release does not upload it: this repository has no Linux signing
secret. That workflow does not provide the full local architecture matrix.
Build each installer on its target OS.

### Windows runtime prerequisite

The Windows executable imports `VCRUNTIME140.dll`, which is supplied by the
Microsoft Visual C++ Redistributable rather than Windows itself. Both packaging
paths declare Velopack's `vcredist145` prerequisite for the target architecture:
`vcredist145-x64` for the published Windows package, and x64 or ARM64 in `cargo xtask dist`. This is the
Visual Studio 2026 runtime family used by `windows-latest`; the pinned Velopack
CLI supports it. Setup downloads it from Microsoft and installs it before
running the app's installation hooks. Missing-runtime setup needs internet
access and may require administrator approval or a restart. Keep Velopack's
confirmation and failure handling intact.

The portable ZIP and standalone `sovra.exe` do not run setup. Install the
[Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)
for the app's architecture before using those downloads. Prefer the main
Windows setup download for first use.

The Release workflow reads the generated package manifest and fails if its
Visual C++ or WebView2 prerequisite is missing. A successful launch on a developer runner
alone cannot establish that setup works without the runtime already installed.
Before distribution, exercise both the runtime-present and runtime-missing
installation paths on disposable Windows machines. See
[Velopack bootstrapping](https://docs.velopack.io/packaging/bootstrapping).

## Versioning

Sovra follows [Semantic Versioning](https://semver.org/). There is one version:
`version` under `[workspace.package]` in the root `Cargo.toml`. Every crate, the
installers and the update feeds take it from there.

- **It names the prepared or released version.** `cargo xtask release` records it.
  Work in between is recorded as entry files in [`changelog.d/`](../changelog.d/README.md)
  or under **Unreleased** in the [changelog](../CHANGELOG.md),
  which follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
- **Version levels:**
  - MAJOR (2): Incompatible or breaking changes.
  - MINOR (4): New, backward-compatible features.
  - PATCH (1): Backward-compatible bug fixes.
  The numbers in parentheses are part of these rules. They are not step sizes, and
  they are not an instruction to set the version to 2.4.1.
- **Every new merge should at least be a patch.** Cut it with `cargo xtask release`
  as soon as that merge is on `main`, before the next one merges. A bug fix is a
  patch. A new backward-compatible feature is a minor. An incompatible or breaking
  change is a major. Do not batch merges, do not limit the day to one release, and
  do not leave the version unchanged. The same levels apply before 1.0.0.
- **A version is published once.** A tag or a published release is never moved,
  replaced or reused. A bad release is followed by a patch release. The publishing
  workflow refuses to replace public assets, including an incomplete public release. GitHub
  [release immutability](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases)
  and tag rulesets provide additional protection when enabled; do not assume
  repository settings have been configured.
- Plain `X.Y.Z` only: no pre-release or build suffix, and never the branch name.

`cargo xtask check-release` fails when
`Cargo.toml`, `Cargo.lock` and the newest version in `CHANGELOG.md` disagree.
All tests run locally through the harness built-in MCP server
(Development mode, `sovra --development-mcp`,
[Development MCP](development-mcp.md)). GitHub is not a fallback test path.

## When to release

Changes on `main` reach download users only when a release is published. Readiness
requires finished changes and passing checks, not just elapsed time.

| Situation | What to do |
| --- | --- |
| A change has just merged | Cut that merge's release now. Every new merge should at least be a patch |
| A backward-compatible bug fix has just merged | PATCH (1): Backward-compatible bug fixes. |
| A new backward-compatible feature has just merged | MINOR (4): New, backward-compatible features. |
| An incompatible or breaking change has just merged | MAJOR (2): Incompatible or breaking changes. |
| A merged change was not released and has waited 7 days | The daily job prepares a release pull request |
| Changes have waited 14 days | Review the delay and resolve blockers; failing local tests still block publication |

The daily schedule is a backstop for a missed release. It runs once per UTC day.
Merging several pull requests in one day still means several releases that day.
Set repository variable `RELEASE_HOLD=true` to hold automatic preparation during
an incident or freeze.

### Persistent release watcher

[release-due.yml](../.github/workflows/release-due.yml) checks daily at 05:17 UTC
(12:17 Asia/Bangkok), or on manual dispatch. GitHub can delay scheduled runs.
It runs `cargo xtask release-watch`, which verifies:

- The checkout is the current `main` SHA. Tests for that revision were run locally through the harness built-in MCP server. GitHub is not a fallback test path.
- The recorded version is the latest published stable release, all files in the
  packaging inventory exist, and all three Velopack feeds name that version.
- The published tag is an ancestor, the proposed tag is unused, and no draft,
  release build or release pull request is already in progress.
- There are unreleased changes, the actual publication date makes them due, and
  the version level follows the MAJOR (2), MINOR (4) and PATCH (1) rules above.

Unavailable evidence stops preparation. A changelog heading or tag alone never
proves publication. Offline `cargo xtask release-status` is advisory and says
publication has not been checked. It uses changelog dates; the watcher uses
GitHub's actual publication date.

When ready, the workflow rechecks after acquiring a runner, creates its own
worktree, and uses `cargo xtask release` to prepare exactly the manifest,
lockfile and changelog on `automation/release-X.Y.Z`. It opens one pull request.
It never merges or publishes. Review the new revision by running all tests
locally through the harness built-in MCP server, and check installation evidence,
before merging. GitHub is not a fallback test path.

To activate it, merge this workflow into `main` and enable **Settings → Actions
→ General → Workflow permissions → Allow GitHub Actions to create and approve
pull requests**. No workflow approves a PR, and no personal access token is
required. Keep default workflow permissions read-only; the preparation job
requests its own limited write permissions. If the organization disables PR
creation, a repository setting cannot override it: an organization owner must
allow it under **Organization settings → Actions → General → Workflow
permissions** ([GitHub's organization policy](https://docs.github.com/en/organizations/managing-organization-settings/disabling-or-limiting-github-actions-for-your-organization)).
Readiness checks still work while that permission is blocked, but automated PR
preparation is not active until it is allowed. Tests for the prepared revision
run locally through the harness built-in MCP server. GitHub is not a fallback
test path. Check the first manual run and its summary before relying on the
schedule. A failed API call is a failed workflow, not a successful check.

## Cut a release

Before merging a release pull request, run all tests locally through the harness
built-in MCP server (Development mode, `sovra --development-mcp`,
[Development MCP](development-mcp.md)). GitHub is not a fallback test path.
Package the host platform with `cargo xtask dist` when you need an installer to
try. A passing test is not a substitute for installing the package. Each
executable also gets a bounded headless startup check that exits before opening
user data or credentials. Only a push to `main` or a matching version tag can
publish.

1. Work in a [worktree](development.md#agent-worktrees) on its own branch
   (`release/X.Y.Z`) at the tip of `origin/main`, after all tests have run locally
   through the harness built-in MCP server.
2. Run `cargo xtask release` for the merge that just landed. Choose the level from
   the rules above. Every new merge should at least be a patch. Pass `--dry-run`
   to look first. It sets the
   version in `Cargo.toml` and `Cargo.lock`, folds the entry files waiting in
   [`changelog.d/`](../changelog.d/README.md) into **Unreleased** (deleting them),
   moves everything under **Unreleased** to `## [X.Y.Z] — date` (today in UTC) and moves the compare
   links at the end of the changelog. It refuses when nothing is waiting or the
   working tree has other changes: a release is its own commit.
3. Read the new changelog section once. It becomes the release page on GitHub,
   so it should make sense to someone deciding whether to download.
4. Commit exactly those files and push to `main` as a fast-forward. The
   push is the decision to publish: an agent makes it when asked to release or
   to land its work on `main`, and otherwise hands the commit over ready to push.
   On local `main`, after the changes are merged, `cargo xtask ship` runs the
   local gates, makes this commit, and pushes it.

   ```sh
   git add Cargo.toml Cargo.lock CHANGELOG.md changelog.d
   git commit -m "🔖 release: SovraHarness X.Y.Z"
   git push origin HEAD:main
   ```

   Or, from a clean local `main` that is not behind GitHub:

   ```sh
   cargo xtask ship
   ```

5. Verify the published files and feeds;
   `cargo xtask release-watch` checks online evidence. An empty **Unreleased**
   section alone does not prove that publishing succeeded.
6. Before pointing many people at a release, install-test the packages on their
   target systems (normal startup, credential storage, Development mode starting
   off) and verify the signatures, as described under [Signing](#signing).

Never edit the version by hand, bump it in a commit that does other things, or
bump it without publishing.

## What the push does

A push to `main` that updates the downloadable executables publishes them.
[release.yml](../.github/workflows/release.yml) reads the package version from
`Cargo.toml` (never the branch name `main`) and compares it with the previous
push. When it changed, packaging builds the three release executables and
publishes only if the packages pass. Tests for that revision were already run
locally through the harness built-in MCP server. The tag is tied to the commit that built the
packages. Later commits with the same version skip packaging when that public
release is already complete, while an earlier Release run is still working, or
when GitHub cannot say whether it was published. A later push builds a missing
or unfinished release when no earlier run is still working on it. A matching
`vX.Y.Z` tag runs the same workflow when the tag equals `v` plus that package
version. A complete public release is never published again. Missing releases and
unfinished drafts may be retried. An incomplete public release requires a new
version; its existing assets are never replaced. Every new merge should at
least be a patch, so a merge does not stay on the previous version. Do not
publish the same version twice.

Before building, each platform runs `cargo xtask fetch-embedder` for the model
behind the built-in search helper, and the build has `SOVRA_REQUIRE_EMBEDDER=1`
set, so a release without that model fails instead of shipping. `cargo xtask dist`
does the same locally. The model adds about 32 MB to each executable.

The workflow builds with the lockfile (`cargo build --release --locked --package sovra-app`)
on the owner's Mac (`sovra`), `windows-latest` (`sovra.exe`), and `ubuntu-24.04`
(`sovra`), packages each platform, then uploads the three channels into a draft. Once every executable, installer,
feed, and full update package is attached, it publishes the GitHub Release.
Its page shows that version's section of the changelog. The website uses that public
release directly. macOS and Windows installers upload only after their signatures
pass; because Linux has no signing secret, no official Linux installer is uploaded.
The release is published only after the required verified platform assets are present.
The Mac that builds `sovra` is registered once, on that Mac, at
[the repository's runner page](https://github.com/Sovra-AI/SovraHarness/settings/actions/runners/new).
Choose macOS, leave the default labels (`self-hosted`, `macOS`), and install
Rust there. The machine has to be awake when a version is pushed. Pull requests
never run on it. Windows stays on GitHub's free `windows-latest` runner.

One budget has to sit just above what this month has already spent, or GitHub
refuses to start any job, including the free ones. Set **Sovra AI · Actions**
at [Budgets and alerts](https://github.com/organizations/Sovra-AI/settings/billing/budgets)
with **Stop usage when budget limit is reached** on. Do not use a GitHub-hosted
Mac runner. Those are billed even for a public repository.

Installed copies find the new version within about six hours of publication
([Notifications and updates](notifications.md)); try a package against a local feed
first with `SOVRA_UPDATE_FEED`.

## Signing

Official installers are uploaded only after the signature check passes. A
missing signing secret skips that platform's upload and does not block the
platforms that passed. A successful packaging command is not enough on its own.

- macOS uses the build and installer certificates, P12/keychain passwords,
  Apple ID/app-specific password/team, and signing identity named in the workflow.
  Entitlements are in `packaging/macos/sovra.entitlements`.
- Windows signing expects Azure OIDC credentials and a provisioned
  `packaging/windows/artifact-signing.json`. That JSON file is not included in
  this checkout. The workflow does not generate it; supply the configuration
  required by `--azureTrustedSignFile` before enabling Windows signing.

Keep credentials in the release secret store, never in the checkout, package
staging folder or documentation. The exact secret names and signing arguments
live in the workflow header and packaging step.

## Release limitations

Linux packages currently stage the executable without bundling WebKitGTK 4.1
or its helper processes. The corresponding system runtime must be installed
before launching either the executable or AppImage; a missing shared library
can prevent startup before Sovra can explain the problem. Plugin workspaces
also require X11. The [Ubuntu 24.04 setup steps](getting-started.md#linux-ubuntu-2404-setup)
list the runtime packages and AppImage launch commands. Release QA must check
these prerequisites on a runtime-only system as well as normal FUSE launch;
installing the development dependencies is not proof of the user installation path.
Distribution packaging and Wayland support are tracked in
the [roadmap](roadmap.md).

Google OAuth scopes and verification have their own [release requirements](google.md#scopes-and-google-verification-release-blocker).
Group Internet reach currently uses development relay infrastructure; see
[Groups](groups.md). Neither installer
creation nor a generated update feed proves those rollout requirements are met.

See [SECURITY.md](../SECURITY.md) for reporting and secret handling, and
[configuration](configuration.md) for backup limitations before upgrades.
