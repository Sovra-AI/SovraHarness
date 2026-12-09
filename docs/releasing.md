# Building and releasing installers

When a release is due and how to cut one: [When to release](#when-to-release) and
[Cut a release](#cut-a-release). Agents: the short form is in
[AGENTS.md](../AGENTS.md#versioning-and-releases-all-agents).

Sovra uses the Velopack 1.2.161 CLI for native installers and update feeds. The
Rust startup library is pinned separately to 1.3.39-g8d2844f because the stable
1.2 library requires vulnerable ZIP dependencies. Its install-hook implementation
is unchanged. The app handles install hooks at startup, but does not check for
or apply updates through an in-app update flow.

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

Outputs are in `target/dist/<runtime>-<process-id>/`; staging is in
`target/pack/<runtime>-<process-id>/`. Unlike ordinary builds, this command
explicitly uses the checkout's `target/`, even if `CARGO_TARGET_DIR` is set.

| Host | Installer | Local architecture mappings |
| --- | --- | --- |
| macOS | `.pkg` | ARM64, x86-64 |
| Windows | `.exe` | ARM64, x86-64 |
| Linux | `.AppImage` | ARM64, x86-64 |

These mappings are not proof that every architecture has been release-tested.
A version bump on `main`, or a matching `vX.Y.Z` tag, packages macOS `sovra` on
`macos-15`, Windows `sovra.exe` on `windows-latest`, and Linux `sovra` on
`ubuntu-24.04`, with `cargo build --release --locked --package sovra-app`.
That workflow does not provide the full local architecture matrix. Build each
installer on its target OS.

## Versioning

Sovra follows [Semantic Versioning](https://semver.org/). There is one version:
`version` under `[workspace.package]` in the root `Cargo.toml`. Every crate, the
installers and the update feeds take it from there.

- **It names the last release.** It changes only in a release commit. Work in
  between is recorded under **Unreleased** in the [changelog](../CHANGELOG.md),
  which follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
- **Before 1.0.0** (now): a release with a new feature, a removal or changed
  behaviour is a minor version (`0.9.0 → 0.10.0`). A release with only fixes is a
  patch (`0.9.0 → 0.9.1`). SemVer keeps `0.y.z` for fast-moving work and
  recommends a minor version for each such release.
- **1.0.0 and every major version after it** is the owner's decision, never an
  agent's or a tool's. From 1.0.0 on, a breaking change needs a major version.
- **A version is published once.** A tag or a published release is never moved,
  replaced or reused. A bad release is followed by a patch release. GitHub
  enforces this for the repository: published releases are
  [immutable](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases),
  and a ruleset stops `v*` tags being moved or deleted.
- Plain `X.Y.Z` only: no pre-release or build suffix, and never the branch name.

`cargo xtask check-release` (part of `cargo xtask ci` and the Lint job) fails when
`Cargo.toml`, `Cargo.lock` and the newest version in `CHANGELOG.md` disagree.

## When to release

Changes on `main` reach nobody until a release is cut, and nothing breaks when
nobody cuts one. That is how 0.9.0 stayed the only download for fifteen days
while 173 commits waited. Small, frequent releases are also the safer ones:
[DORA's research](https://dora.dev/capabilities/working-in-small-batches/) finds
that working in small batches predicts delivery performance and counters the
instability that fast AI-assisted change brings. So releases follow a rhythm
instead of waiting for someone to feel that it is time:

| Situation | What to do |
| --- | --- |
| A fix for something broken in the published download is on `main` | Release the same day |
| A finished feature is on a green `main` | Release whenever you like; there is nothing to wait for |
| Changes have waited 7 days since the last release | **Due.** Cut the release as part of the task in hand |
| Changes have waited 14 days | **Overdue.** Cut it before starting anything else |
| Nothing is under **Unreleased** | Nothing to release. Never bump the version for its own sake |

At most one release a day: each one builds three platforms for hours, and a
second push while one is building only queues.

Three things say when a release is due, so it cannot go unnoticed again:

- `cargo xtask release-status` prints the verdict, what is waiting and the next
  version. It needs no network.
- `cargo xtask ci` ends with the same lines, so everyone who runs the gate sees
  them. They inform and never fail the gate: the same commit must not pass one
  day and fail the next.
- [release-due.yml](../.github/workflows/release-due.yml) asks the same question
  on GitHub every day. While a release is due it keeps one open issue labelled
  `release-due`, assigned to the people in the `RELEASE_DUE_ASSIGNEES` repository
  variable, and closes it once the release is out. It never bumps or publishes.

## Cut a release

1. Work in a [worktree](development.md#agent-worktrees) on its own branch
   (`release/X.Y.Z`) at the tip of `origin/main`, whose CI run is green
   (`gh run list --workflow ci.yml --branch main --limit 1`). The release reruns
   CI on its own commit and publishes nothing if that fails, hours later.
2. Run `cargo xtask release`. It picks the version from the commits since the
   last release (any `feat` makes it minor, otherwise patch); pass `patch`,
   `minor` or `major` to choose, and `--dry-run` to look first. It sets the
   version in `Cargo.toml` and `Cargo.lock`, moves everything under
   **Unreleased** to `## [X.Y.Z] — date` (today in UTC) and moves the compare
   links at the end of the changelog. It refuses when nothing is waiting or the
   working tree has other changes: a release is its own commit.
3. Read the new changelog section once. It becomes the release page on GitHub,
   so it should make sense to someone deciding whether to download.
4. Commit exactly those three files and push to `main` as a fast-forward. The
   push is the decision to publish: an agent makes it when asked to release or
   to land its work on `main`, and otherwise hands the commit over ready to push.

   ```sh
   git add Cargo.toml Cargo.lock CHANGELOG.md
   git commit -m "🔖 release: SovraHarness X.Y.Z"
   git push origin HEAD:main
   ```

5. Watch the Release run (`gh run watch`). When it finishes,
   `cargo xtask release-status` says nothing is waiting and the `release-due`
   issue closes itself within a day.
6. Before pointing many people at a release, install-test the packages on their
   target systems (normal startup, credential storage, Development mode starting
   off) and verify the signatures, as described under [Signing](#signing).

Never edit the version by hand, bump it in a commit that does other things, or
bump it without publishing.

## What the push does

A push to `main` that updates the downloadable executables publishes them.
[release.yml](../.github/workflows/release.yml) reads the package version from
`Cargo.toml` (never the branch name `main`) and compares it with the previous
push. When it changed, the workflow runs the [CI](../.github/workflows/ci.yml)
jobs on that revision while it builds the three release executables, and
publishes only if they pass. The tag is tied to the commit that built the
packages. Later commits with the same version skip packaging. A matching
`vX.Y.Z` tag runs the same workflow when the tag equals `v` plus that package
version. A release that already has the macOS, Windows, and Linux executables is
not published again. A version whose release is missing or unfinished (an
earlier run failed) is built again by the next push. Do not bump the version on
a push that does not publish executables.

Before building, each platform runs `cargo xtask fetch-embedder` for the model
behind the built-in search helper, and the build has `SOVRA_REQUIRE_EMBEDDER=1`
set, so a release without that model fails instead of shipping. `cargo xtask dist`
does the same locally. The model adds about 32 MB to each executable.

The workflow builds with the lockfile (`cargo build --release --locked --package sovra-app`)
on `macos-15` (`sovra`), `windows-latest` (`sovra.exe`), and `ubuntu-24.04`
(`sovra`), packages each platform, then uploads the three channels into a draft. Once every executable, installer,
feed, and full update package is attached, it publishes the GitHub Release.
Its page shows that version's section of the changelog. The website uses that public
release directly. Signing still skips when its secrets are absent. In-app update
checking is not implemented. See the [roadmap](roadmap.md).

## Signing

Signing is conditional: jobs skip it when their configured signing secret is
absent. A successful packaging job therefore does not establish that the
installer is signed or notarized.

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

Google OAuth scopes and verification have their own [release requirements](google.md#scopes-and-google-verification-release-blocker).
Group Internet reach currently uses development relay infrastructure; see
[Groups](groups.md). Neither installer
creation nor a generated update feed proves those rollout requirements are met.

See [SECURITY.md](../SECURITY.md) for reporting and secret handling, and
[configuration](configuration.md) for backup limitations before upgrades.
