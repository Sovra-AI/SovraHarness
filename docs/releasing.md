# Source versions

Sovra is distributed from source for now. Users build Sovra from this
repository; binary installers, Velopack feeds and GitHub release publishing are
paused. Verify new work before opening the PR with `cargo xtask ci` and
Development MCP on the development machine. All tests run locally through the harness built-in MCP server. See the
[desktop PR handoff](../AGENTS.md#desktop-pr-handoff) before starting a build on
the merge machine.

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

## Check integration before publication

After committing your change, fetch main. From trusted main run
`python3 scripts/pr_merge_check.py <main-sha> <pr-head-sha>` with the full
commit IDs before starting CI and MCP. Exit 0 means you can test the head
as planned. For exit 2 inspect the merge delta, resolve conflicts and test
the combined candidate per [desktop handoff](../AGENTS.md#desktop-pr-handoff).
For exit 3 check whether the work already landed. Investigate other errors.
Recheck if main or the head changes before publication.

## Merge an owner-tested desktop PR

The owner completes CI and live verification before opening the PR on another
machine. On the merge machine, verify the reviewed head, base, approvals,
mergeability and required checks. Run `python3 scripts/pr_merge_check.py <main-sha> <pr-head-sha>`
from a trusted checkout. A matching tree means the merge introduces no
additional source changes. Recheck changed integration code before landing.
Merge with the expected head, verify the
result on main and sync the clean local branch. Skip repeated builds and
device tests. If conflict resolution or fixes change the code, flag it for
testing on the development machine. Keep the source version and site steps
below. For an outstanding version-only commit run check-release and check-docs
without repeating the full CI gate. After reviewing the release preview,
queue `scripts/pr-ci prepare-version LEVEL` to generate the version and run
both checks in one slot. Use patch, minor or major for LEVEL. The tools
cache is separate from any active desktop build cache. If generation already
succeeded and checks remain, use `scripts/pr-ci version-checks`. Report
where testing happened.

## Push a tested source version

1. Work in the task's linked worktree on a branch based on current `origin/main`.
2. Finish the feature or fix and update its changelog entry and the guides a
   user needs. For changed user-facing behavior, launch `cargo xtask dev` and
   test the real app through `sovra --development-mcp`.
3. Run `cargo xtask ci` locally on the exact source candidate.
4. Commit the tested source changes with Gitmoji commit messages. Include a
   changelog entry with every functionality change.
5. Review `scripts/pr-ci release LEVEL --dry-run`, then run
   `scripts/pr-ci prepare-version LEVEL` in the clean task worktree.
   On Windows use `py -3 scripts/pr-ci`. The wrapper calls
   `cargo xtask release` at the selected level. This updates
   `Cargo.toml`, `Cargo.lock`, the README source
   version and `CHANGELOG.md` together. It also folds any `changelog.d/` entries
   into the new version section. The version change is a separate commit.
6. Verify that the wrapper passed `cargo xtask check-release` and
   `cargo xtask check-docs`. Stop at any failure and inspect the changes.
   Run the full `cargo xtask ci` on the exact version candidate for new work
   or changed code. Commit the version files
   with `🔖 release: SovraHarness X.Y.Z`.
7. When the user asked to land the work, push the tested source and version
   commits to `main` as a fast-forward. Never force push. This push updates the
   source only; do not create a release tag, binary installer, update feed or
   GitHub release.

For new, locally tested work only, maintainers can use `cargo xtask ship patch`
from a clean worktree that contains `origin/main`. Choose the version level as
above. The command runs the local CI gate, records the source version and pushes
it to `main`. Add `--dry-run` to preview the bump. Then sync the source version
on SovraSite and rebuild its localized pages.

The README source version is visible to users and changes only through
`cargo xtask release`. No binary releases, update feeds, tags or GitHub releases
are published while source builds are the distribution method.
