## What

<!-- One or two sentences. -->

## Why

<!-- The problem this solves. -->

## Validation

<!-- Commands run and results; include failures or unavailable checks. For UI
changes, describe Development MCP verification. Mark inapplicable items N/A. -->

## Checklist

- [ ] `cargo xtask ci` passed locally, or the `CI` check here is the full gate (disk under 15 GiB)
- [ ] Changelog entry added as `changelog.d/<topic>.md`, or the `skip-changelog` label for a docs/CI-only change
- [ ] `README.md` updated if a user-visible feature, tab, or command changed
- [ ] Version in `Cargo.toml` untouched (a release is its own commit: `cargo xtask release`)
- [ ] New specialist, tool, or capability is registered on the Skills page (`crates/sovra-core/src/skills/builtin.rs`)
- [ ] Tests cover the change (bug fix ⇒ regression test first)
- [ ] No secrets, keys, or machine-specific paths

<!-- `cargo xtask pr` pushes the branch, opens this pull request and lets it
merge itself (squash) when the required `CI` check passes. -->
