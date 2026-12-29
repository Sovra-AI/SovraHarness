---
name: sovra-release
description: Run local checks, record the correct source version in the README and manifests, and push tested Sovra source to main. Users build from source while binary releases are paused.
---

# Record and push a Sovra source version

Use this skill when the user asks to land a tested Sovra change on `main`. Sovra is distributed from source for now. Do not publish binary installers, update feeds, or GitHub releases.

For owner-tested desktop PRs first compare trees per Desktop PR handoff in
AGENTS.md. For an identical result skip repeat CI,
development launches and mobile tests on the merge machine. Apply the version
step only if still needed. For a generated version-only follow-up run
`scripts/pr-ci version-checks` if the two checks are outstanding. Code
edits require testing on the development machine.

## Check the candidate

1. Read `AGENTS.md` and `docs/releasing.md`. Continue in the task worktree, based on current `origin/main`, preserving other worktrees and user changes.
2. For new work or changed code, run `cargo xtask ci` on the exact source candidate. For changed user-facing behavior, also launch `cargo xtask dev` and verify the actual journey through Development MCP.
3. Choose the version level from the change: PATCH (1) for backward-compatible fixes, MINOR (4) for new compatible features, MAJOR (2) for breaking changes. A major version requires the owner's decision.
4. Review `scripts/pr-ci release LEVEL --dry-run` with LEVEL set to patch, minor or major. In the clean linked task worktree queue `scripts/pr-ci prepare-version LEVEL` once. It runs `cargo xtask release` at that level, then `cargo xtask check-release` and `cargo xtask check-docs` in one slot. On Windows prefix the wrapper with `py -3`. Never edit version fields or headings by hand.

## Verify and land

1. Verify both checks succeeded. On failure inspect the worktree and correct the cause. If the version was generated, rerun `scripts/pr-ci version-checks` without generating another version. For new work or changed code run CI on the exact version candidate per AGENTS.md.
2. Commit the version metadata separately with `🔖 release: SovraHarness X.Y.Z`, including `Cargo.toml`, `Cargo.lock`, `README.md`, `CHANGELOG.md` and `changelog.d/`.
3. Update and verify the source version on SovraSite as directed in AGENTS.md. When the user asked to land the work, push the tested source and version commits to `main` as a fast-forward. Never force push.
4. Keep binary publishing paused. Users build from the repository's source instructions. Do not create GitHub releases, tags, installers, update feeds or site deployments.

## Confirm the source handoff

Verify the target branch contains the source and version commits. Report the version, commit, local CI and live MCP results. Do not claim binary downloads or update feeds were published.
