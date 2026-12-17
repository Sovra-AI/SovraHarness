## What

<!-- One or two sentences. -->

## Why

<!-- The problem this solves. -->

## Validation

<!-- Commands run and results; include failures or unavailable checks. For UI
changes, describe Development MCP verification. Mark inapplicable items N/A. -->

## Checklist

- [ ] `cargo xtask ci` passes
- [ ] Launched the build you made from this branch and tested every case in it; each case and its result is listed under Validation
- [ ] All tests run locally through the harness built-in MCP server (Development mode, `sovra --development-mcp`). GitHub is not a fallback test path.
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
the pull request open. All tests run locally through the harness built-in MCP
server (`sovra --development-mcp`). GitHub is not a fallback test path. -->
