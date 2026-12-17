@AGENTS.md

## Claude Code specifics

- Start a new task with `claude --worktree <task-name>`, or launch Claude inside
  the task's existing worktree. Follow the worktree preflight in `AGENTS.md`.
- A `PostToolUse` hook (`.claude/settings.json`) runs `cargo xtask hook` after every edit: it
  rustfmts the file and runs clippy on its crate (or the layering check for `Cargo.toml`).
  When it reports errors, fix the code — never loosen the rules.
- Before you say a task is done, run `cargo xtask ci`, then launch your own build and test every
  case through Development MCP: "Test the build you made" in `AGENTS.md`. Sovra MCP servers
  already configured in Claude Code point at another checkout, so start the bridge yourself.
- Relevant skills: `rust-pro` for idiomatic Rust; `systematic-debugging` for failures.
