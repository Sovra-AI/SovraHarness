---
name: sovra-release
description: Run local checks, record the correct source version in the README and manifests, and push tested Sovra source to main. Users build from source while binary releases are paused.
---

# Record and push a Sovra source version

Use this skill when the user asks to land a tested Sovra change on `main`. Sovra is distributed from source for now. Do not publish binary installers, update feeds, or GitHub releases.

## Check the candidate

1. Read `AGENTS.md` and `docs/releasing.md`. Continue in the task worktree, based on current `origin/main`, preserving other worktrees and user changes.
2. Launch the build you made and test every case in it through Development MCP, following "Test the build you made" in `AGENTS.md`. Then run `cargo xtask ci --full` on the exact source candidate. Do not use GitHub Actions as a test path.
3. Choose the version level from the change: PATCH (1) for backward-compatible fixes, MINOR (4) for new compatible features, MAJOR (2) for breaking changes. A major version requires the owner's decision.
4. Run `cargo xtask release --dry-run`, then `cargo xtask release [patch|minor|major]`. This updates `Cargo.toml`, `Cargo.lock`, the README source version and `CHANGELOG.md` together. Never edit version fields or headings by hand.

## Verify and land

1. Run `cargo xtask ci` after preparing the version. Rerun `cargo xtask ci --full` and the live test if any source code changed after the passing run.
2. Commit the version metadata separately with `🔖 release: SovraHarness X.Y.Z`, including `Cargo.toml`, `Cargo.lock`, `README.md`, `CHANGELOG.md` and `changelog.d/`.
3. When the user asked to land the work, push the tested source and version commits to `main` as a fast-forward. Never force push.
4. Keep GitHub Actions and binary publishing paused. Users build from the repository's source instructions. Do not create GitHub releases, tags, installers, update feeds or site deployments.

## Confirm the source handoff

Verify the target branch contains the source and version commits. Report the version, commit, `cargo xtask ci --full` result and the result of each live MCP case. Do not claim binary downloads or update feeds were published.
