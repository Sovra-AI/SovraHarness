# OpenCode agent — where this branch is

Pick this up on another computer with:

```sh
git fetch origin
git checkout feat/opencode-agent-20261213
```

This branch is `origin/main` plus three commits that are not on `main`, plus this note and the changelog fragment those commits were missing.

## Where it is

The Claude session titled **OpenCode** (`ba73f1ee-c2f7-4cb4-9b9c-ca57acad4a1a`) worked in `.claude/worktrees/opencode-parity`. That worktree is gone. Its last question, "is this finished or is it old and obsolete", never got an answer: the session stopped on "Credit balance is too low".

An earlier stop-hook in that session said Phases 3–10 were unbuilt. That note is stale. On `main`, [the 8 December plan](../superpowers/plans/2026-12-08-opencode-parity-plan.md) has Phases 1–10 checked, and the comparison lives in [the parity page](../opencode-feature-parity.md). Pull request #66 and later Code commits are already on `main`.

What is **not** on `main` is the follow-up that the plan had deferred, committed from Claude session `session_01JPH3Sso9JewhabWWwZQ8tA` in `.claude/worktrees/opencode-terminal-mcp` (that checkout's title is OpenCodeResume):

1. `c6db453d` — services' resources and prompts in Code (OpenCode E03)
2. `a1522a48` — a terminal pane, the person's own shell (OpenCode U01), and a `p521` bump for RUSTSEC-2026-0662
3. `ca6d6288` — terminal focus, lints, and phone fixtures for Terminal

The old worktree still has uncommitted phone-fixture JSON. The only change in those files is regenerated element ids. Those edits are not on this branch.

## What is left

Nobody has run `cargo xtask ci` on these three commits for this handoff, and this handoff did not open the app. Do that before treating Terminal or service resources as done.

After that, [the parity page](../opencode-feature-parity.md) still lists these as missing or only partly done. This branch does not implement them:

- `skill://` reads
- Background subagents, follow-up by session id, and browsing a child session
- A `cd` tool (a command can still set its own folder)
- Model tools for renaming a session, worktrees, and models
- Search across past Code sessions, a timeline, and `/sessions`
- A command palette, fuzzy file ranking (find-file is a substring match), and a notice when a turn ends
- `policies` in config (it is refused)
- Token speed (retry countdown is there)
- Approved access outside the project folder (the capability root still blocks it)
- OpenCode's HTTP server, SSE feed, and SDK

Update the parity page when a row is actually finished. The page on this branch still describes the terminal and MCP resources as deferred, which is no longer true of the code.
