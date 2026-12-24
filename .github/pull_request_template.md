## What

<!-- One or two sentences. -->

## Why

<!-- The problem this solves. -->

## Mobile integration

<!-- None, or link the dependent mobile PR and record the desktop commit it needs.
A mobile UI change alone never requires a new desktop build. -->

## Validation

<!-- All tests run locally through the harness built-in MCP server (sovra --development-mcp) before opening the PR. -->

<!-- Before expensive tests compare the proposed merge with the committed
head using scripts/pr_merge_check.py on trusted main. Record the tested
revision, commands, results and any failures or unavailable checks. For UI
changes, describe Development MCP verification. Mark inapplicable items N/A. -->

## Checklist

- [ ] CI and Development MCP completed on the development machine before opening this PR
- [ ] Changelog entry added as `changelog.d/<topic>.md`, or the `skip-changelog` label for a docs-only change
- [ ] `README.md` updated if a user-visible feature, tab, or command changed
- [ ] Version follows these levels. Every new merge should at least be a patch.
  - MAJOR (2): Incompatible or breaking changes.
  - MINOR (4): New, backward-compatible features.
  - PATCH (1): Backward-compatible bug fixes.
- [ ] New specialist, tool, or capability is registered on the Skills page (`crates/sovra-core/src/skills/builtin.rs`)
- [ ] Tests cover the change (bug fix ⇒ regression test first)
- [ ] No secrets, keys, or machine-specific paths

<!-- `cargo xtask pr` pushes the branch and opens this pull request. It leaves
the pull request open. Merge owner-tested desktop PRs without repeating tests. -->
