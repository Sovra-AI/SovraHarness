---
name: sovra-release
description: Run local checks, record the correct source version in the README and manifests, and push tested Sovra source to main. Users build from source while binary releases are paused.
---

# Record and push a Sovra source version

Use this skill when the user asks to land a tested Sovra change on `main`. Sovra is distributed from source for now. Do not publish binary installers, update feeds, or GitHub releases.

## Check the candidate

<<<<<<< HEAD
1. Read the repository's `AGENTS.md` and `docs/releasing.md`. Work from a clean task worktree on a branch based on the current `origin/main`; preserve other worktrees and user changes.
2. Read the version from `[workspace.package]` in `Cargo.toml`, fetch tags, and compare it with the latest published, non-draft GitHub Release. Never infer the published version from the changelog or a tag alone.
3. If the current version already has a complete public release, verify it and stop. Never reuse, move, delete, or overwrite a published version or tag. If the version is prepared but unpublished, continue with that version; do not bump it again.
4. For a new release, use `cargo xtask release --dry-run` to inspect the proposed change, then `cargo xtask release [patch|minor|major]` when the user's intent and the changes determine the bump. Never edit `Cargo.toml`, `Cargo.lock`, or release headings by hand. A major version needs the owner's decision.
5. Whenever the app version changes, manually update the source-version value in the Harness root `README.md` and SovraSite's `i18n/site.json` (`sourceAppVersion`). Run SovraSite `npm run build` and verify the generated localized pages. Keep this source version visibly separate from the latest downloadable release; the existing release badge and download links continue to describe the published release.
6. Keep GitHub Actions disabled unless the user explicitly changes that instruction. Do not start or enable CI workflows. Check the local toolchain and available target platforms before building. A local build produces only the current platform; it is not a complete multi-platform release.
7. Read `RELEASE_ASSETS` and signature-verification steps in `.github/workflows/release.yml` to identify the complete release requirements. Never claim local unsigned binaries satisfy signed release assets. Never ask the user to paste credentials into chat.
||||||| parent of 5db0ce30 (🔧 chore(release): switch to source versioning)
1. Read the repository's `AGENTS.md` and `docs/releasing.md`. Work from a clean task worktree on a branch based on the current `origin/main`; preserve other worktrees and user changes.
2. Read the version from `[workspace.package]` in `Cargo.toml`, fetch tags, and compare it with the latest published, non-draft GitHub Release. Never infer the published version from the changelog or a tag alone.
3. If the current version already has a complete public release, verify it and stop. Never reuse, move, delete, or overwrite a published version or tag. If the version is prepared but unpublished, continue with that version; do not bump it again.
4. For a new release, use `cargo xtask release --dry-run` to inspect the proposed change, then `cargo xtask release [patch|minor|major]` when the user's intent and the changes determine the bump. Never edit `Cargo.toml`, `Cargo.lock`, or release headings by hand. A major version needs the owner's decision.
5. Keep GitHub Actions disabled unless the user explicitly changes that instruction. Do not start or enable CI workflows. Check the local toolchain and available target platforms before building. A local build produces only the current platform; it is not a complete multi-platform release.
6. Read `RELEASE_ASSETS` and signature-verification steps in `.github/workflows/release.yml` to identify the complete release requirements. Never claim local unsigned binaries satisfy signed release assets. Never ask the user to paste credentials into chat.
=======
1. Read `AGENTS.md` and `docs/releasing.md`. Continue in the task worktree, based on current `origin/main`, preserving other worktrees and user changes.
2. Run `cargo xtask ci` on the exact source candidate. For changed user-facing behavior, also launch `cargo xtask dev` and verify the actual journey through Development MCP. Do not use GitHub Actions as a test path.
3. Choose the version level from the change: PATCH (1) for backward-compatible fixes, MINOR (4) for new compatible features, MAJOR (2) for breaking changes. A major version requires the owner's decision.
4. Run `cargo xtask release --dry-run`, then `cargo xtask release [patch|minor|major]`. This updates `Cargo.toml`, `Cargo.lock`, the README source version and `CHANGELOG.md` together. Never edit version fields or headings by hand.
>>>>>>> 5db0ce30 (🔧 chore(release): switch to source versioning)

## Verify and land

1. Run `cargo xtask check-release` and `cargo xtask check-docs` after preparing the version. Rerun local CI if any source code changed after the passing run.
2. Commit the version metadata separately with `🔖 release: SovraHarness X.Y.Z`, including `Cargo.toml`, `Cargo.lock`, `README.md`, `CHANGELOG.md` and `changelog.d/`.
3. When the user asked to land the work, push the tested source and version commits to `main` as a fast-forward. Never force push.
4. Keep GitHub Actions and binary publishing paused. Users build from the repository's source instructions. Do not create GitHub releases, tags, installers, update feeds or site deployments.

## Confirm the source handoff

Verify the target branch contains the source and version commits. Report the version, commit, local CI and live MCP results. Do not claim binary downloads or update feeds were published.
