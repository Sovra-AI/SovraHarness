# Source versions

Sovra is distributed from source for now. Users build Sovra from this
repository; binary installers, Velopack feeds and GitHub release publishing are
paused. GitHub Actions is also paused. `cargo xtask ci` checks the code without
building binaries or running tests. `cargo xtask ci --full` adds the plugin build and
every automated test, and is the gate before a release.
All tests run locally through the harness built-in MCP server in Development
mode with `sovra --development-mcp`. GitHub is not a fallback test path.

The source version is shown near the top of the [README](../README.md). It is
kept in sync with `version` under `[workspace.package]` in the root
`Cargo.toml`, the workspace entries in `Cargo.lock`, and the newest version in
the [changelog](../CHANGELOG.md). `cargo xtask check-release` checks these
files together. Never edit a version field by hand.

## Choose the version

Sovra follows [Semantic Versioning](https://semver.org/):

- MAJOR (2): Incompatible or breaking changes.
- MINOR (4): New, backward-compatible features.
- PATCH (1): Backward-compatible bug fixes.

The numbers in parentheses are part of these rules. They are not step sizes,
and they are not an instruction to set the version to 2.4.1. A bug fix is a
patch, a new compatible feature is a minor, and a breaking change is a major.
A major version requires the owner's decision. Every new merge should at least
be a patch. Every push to `main` should
include the correct version bump; do not batch several pushes into one bump.

Record user-facing notes under **Unreleased** in the changelog or in
[`changelog.d/`](../changelog.d/README.md). Run `cargo xtask release-status`
for an offline reminder about waiting changes; its first line does not decide
the version level for the current change.

## Push a tested source version

1. Work in the task's linked worktree on a branch based on current `origin/main`.
2. Finish the feature or fix and update its changelog entry and the guides a
   user needs. Launch the build you made and test every case in it through
   `sovra --development-mcp`, as described in
   [AGENTS.md](../AGENTS.md#test-the-build-you-made-all-agents).
3. Run `cargo xtask ci --full` locally on the exact source candidate. GitHub
   Actions is not a test path.
4. Commit the tested source changes with Gitmoji commit messages. Include a
   changelog entry with every functionality change.
5. Run `cargo xtask release --dry-run` to review the proposed version, then
   `cargo xtask release patch`, `minor`, or `major` using the level that matches
   the change. This updates `Cargo.toml`, `Cargo.lock`, the README source
   version and `CHANGELOG.md` together. It also folds any `changelog.d/` entries
   into the new version section. The version change is a separate commit.
6. Run `cargo xtask ci` on the exact version candidate. Only version files changed
   since the full gate, so the code checks are enough. Commit the version files
   with `🔖 release: SovraHarness X.Y.Z`.
7. When the user asked to land the work, push the tested source and version
   commits to `main` as a fast-forward. Never force push. This push updates the
   source only; do not create a release tag, binary installer, update feed or
   GitHub release.

After the Development MCP checks, maintainers can use `cargo xtask ship patch`
from a clean worktree that contains `origin/main`. Choose the version level as
above. The command runs `cargo xtask ci --full`, records the source version and pushes
it to `main`. Add `--dry-run` to preview the bump. Then sync the source version
on SovraSite and rebuild its localized pages.

The README source version is visible to users and changes only through
`cargo xtask release`. No binary releases, update feeds, tags or GitHub releases
are published while source builds are the distribution method.
