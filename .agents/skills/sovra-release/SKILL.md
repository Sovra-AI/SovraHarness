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
5. Inspect `.github/workflows/release.yml` before enabling or starting Actions. The repository must be public, and every runner must be a standard GitHub-hosted runner. Do not run larger or self-hosted runners, paid signing services, or workflows that use paid services. GitHub standard runners are free for public repositories; check current official billing docs if that policy may have changed.
6. Read the workflow's `RELEASE_ASSETS` and signature-verification steps. Confirm every signing secret needed for those required assets exists by listing secret names only. If any required signing configuration is missing, stop before starting a release build: the workflow will refuse to upload those official assets. Never ask the user to paste credentials into chat; explain which secret names they must configure in GitHub Settings. Keep Actions caches within their default 10 GB eviction limit, and keep release build artifacts only as long as needed.

## Verify once, then publish

1. Run `cargo xtask setup` if pinned development tools are missing. Run `cargo xtask ci` on the exact release candidate and resolve failures before publishing. Do not start a second build/test workflow for the same commit when the required release workflow already verifies it.
2. Use the repository's release workflow for its native macOS, Windows, and Linux builds. It publishes only the signature-verified assets listed in `RELEASE_ASSETS`; do not claim an unsigned or omitted platform is available. Do not publish `cargo xtask dist` output as a complete release by itself; it builds only the current host and skips update feeds.
3. A prepared release commit is its own commit. Push it to `main` only when the user asked to land or release it. If its version is already on `main`, do not create another release commit.
4. If Actions are disabled, first verify the repository is public and the release workflow uses only free standard runners and no paid external signing. When the user explicitly asks to release, enable Actions only for this verified public-repository flow, then start the matching release workflow once. Do not enable Actions for private repositories or paid runners without asking.
5. Wait for the workflow to finish. Require green verification and a published release containing every required nonempty asset from `RELEASE_ASSETS` in `release.yml`. If GitHub says the account is locked due to a billing issue and no runner started, stop without retrying; ask the owner to resolve the account issue in GitHub billing. If a build fails, leave any draft unpublished and report the exact failing job. Resume the same unpublished draft after fixing the cause; never replace a public release.

## Confirm it is live

1. Verify GitHub's **latest** release tag and every required asset. Confirm the README links still use `releases/latest/download/`.
2. `SovraSite` reads the latest complete GitHub release automatically. Its Worker checks every five minutes; allow up to seven minutes, then verify `https://sovra.ae/release.json` reports the new tag and the homepage displays that version. Check the macOS, Windows, and Linux download links return successfully.
3. If GitHub is current but the site is not, wait for the Worker interval, then report the exact stale endpoint. Do not edit or deploy the website just to change its version; releases are meant to update it automatically.

## Keep builds lean and free

- Reuse the release workflow's platform matrix and build caches. Build each platform once; avoid extra local release builds when the workflow is already building the exact commit.
- Keep the existing release profile and compile flags unless before/after benchmarks on the same machine show a safe improvement. Do not change build settings based on guesswork.
- Do not upload release binaries to long-lived Actions artifacts. Use short retention for temporary handoff artifacts; GitHub Release assets are the durable download source.
- Never print, copy, or commit OAuth, signing, or GitHub token values. Report the worktree, version, commit, workflow result, assets, and live site check at the end.
