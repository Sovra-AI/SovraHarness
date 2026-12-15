---
name: sovra-release
description: Prepare, verify, and publish a complete SovraHarness release so the GitHub downloads, in-app updates, README, and sovra.ae all point to the latest version. Use only when the user explicitly asks to release or publish Sovra.
---

# Release Sovra

Use this skill only after the user invokes `/sovra-release` or directly asks to publish a Sovra release. A release changes public downloads and cannot be silently undone.

## Check before building

1. Read the repository's `AGENTS.md` and `docs/releasing.md`. Work from a clean task worktree on a branch based on the current `origin/main`; preserve other worktrees and user changes.
2. Read the version from `[workspace.package]` in `Cargo.toml`, fetch tags, and compare it with the latest published, non-draft GitHub Release. Never infer the published version from the changelog or a tag alone.
3. If the current version already has a complete public release, verify it and stop. Never reuse, move, delete, or overwrite a published version or tag. If the version is prepared but unpublished, continue with that version; do not bump it again.
4. For a new release, use `cargo xtask release --dry-run` to inspect the proposed change, then `cargo xtask release [patch|minor|major]` when the user's intent and the changes determine the bump. Never edit `Cargo.toml`, `Cargo.lock`, or release headings by hand. A major version needs the owner's decision.
5. Whenever the app version changes, manually update the source-version value in the Harness root `README.md` and SovraSite's `i18n/site.json` (`sourceAppVersion`). Run SovraSite `npm run build` and verify the generated localized pages. Keep this source version visibly separate from the latest downloadable release; the existing release badge and download links continue to describe the published release.
6. Keep GitHub Actions disabled unless the user explicitly changes that instruction. Do not start or enable CI workflows. Check the local toolchain and available target platforms before building. A local build produces only the current platform; it is not a complete multi-platform release.
7. Read `RELEASE_ASSETS` and signature-verification steps in `.github/workflows/release.yml` to identify the complete release requirements. Never claim local unsigned binaries satisfy signed release assets. Never ask the user to paste credentials into chat.

## Verify once, then publish

1. Run `cargo xtask setup` if pinned development tools are missing. Run `cargo xtask ci` on the exact release candidate and resolve failures before publishing.
2. Build with the repository's documented release commands for each required native platform. If any required platform or signing capability is unavailable, stop before publishing; do not publish a partial release or claim a host-only `cargo xtask dist` is complete.
3. A prepared release commit is its own commit. Push it to `main` only when the user asked to land or release it. If its version is already on `main`, do not create another release commit.
4. Keep Actions disabled. Do not trigger a workflow or publish unless every required binary and signature has been built and verified locally. Leave any incomplete release unpublished and report the missing platform or signing requirement. Never replace a public release.

## Confirm it is live

1. Verify GitHub's **latest** release tag and every required asset. Confirm the README links still use `releases/latest/download/`.
2. `SovraSite` reads the latest complete GitHub release automatically. Its Worker checks every five minutes; allow up to seven minutes, then verify `https://sovra.ae/release.json` reports the new tag and the homepage displays that version. Check the macOS, Windows, and Linux download links return successfully.
3. If GitHub is current but the site is not, wait for the Worker interval, then report the exact stale endpoint. Do not edit or deploy the website just to change its version; releases are meant to update it automatically.

## Keep builds lean and free

- Reuse the documented native build targets and build each platform once.
- Keep the existing release profile and compile flags unless before/after benchmarks on the same machine show a safe improvement. Do not change build settings based on guesswork.
- GitHub Release assets are the durable download source; publish only a complete, verified release.
- Never print, copy, or commit OAuth, signing, or GitHub token values. Report the worktree, version, commit, workflow result, assets, and live site check at the end.
