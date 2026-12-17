---
name: finish-a-sovra-change
description: Use when a change to SovraHarness is written and needs to pass every check, update the changelog and be committed, or when asking whether a Sovra change is done.
metadata:
  sovra-title: Finish a change to Sovra
  sovra-example: I've finished my change to Sovra, help me get it ready to commit
---

# Finish a change to Sovra

A change is done only when its code checks pass and you have tested it for real in the
build you made. All tests run locally through the harness built-in MCP server
(`sovra --development-mcp`). GitHub is not a fallback test path. Never call it finished
without running those tests, and if they fail, show the failure.

1. **Tidy.** Run `cargo xtask fix` for formatting and clippy suggestions. Fix
   anything left by hand.
2. **Check the code** with `cargo xtask ci`. It is quick because it builds no binaries
   and runs no tests. Then run the automated tests you added or changed. Fix the
   code, never the rules.
3. **Test the build you made.** Follow "Test the build you made" in `AGENTS.md`: launch
   this worktree's build with its own `SOVRA_DATA_DIR`, attach its own bridge, list the
   cases and test every case with the real controls. Wait for the result, not just
   accepted input. Fix, rebuild and repeat until each one passes. Report every case, and
   name any you could not run. `cargo xtask ci --full` is only for a release.
4. **Update `CHANGELOG.md`** under `## [Unreleased]`: a short bold summary and
   one or two plain sentences on what changed for the person using Sovra. Update
   `README.md` and the guide in `docs/` when a feature or workflow changes, and
   list open work only in `docs/roadmap.md`.
5. **Skills page.** A new helper, tool or capability needs its entry in
   `crates/sovra-core/src/skills/builtin.rs` (see `add-a-sovra-feature`).
6. **Commit with a gitmoji first,** for example `✨ feat(plugins): …`,
   `🐛 fix(ui): …` or `📝 docs: …`. Never commit secrets, `.env` files or
   machine-specific settings.
7. **Every new merge should at least be a patch.** Follow `docs/releasing.md`:
   - MAJOR (2): Incompatible or breaking changes.
   - MINOR (4): New, backward-compatible features.
   - PATCH (1): Backward-compatible bug fixes.
   The numbers in parentheses are part of these rules. They are not step sizes,
   and they are not an instruction to set the version to 2.4.1. `cargo xtask release`
   updates the source version in `Cargo.toml`, `Cargo.lock`, `README.md` and
   `CHANGELOG.md`. Run `cargo xtask ci --full` before that version commit. Do not leave a merge on the previous version.
