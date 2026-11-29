# Code Tab Sub-plan 8: Git, Worktrees and Parallel Sessions

This implements stage 8 of the [full roadmap](2026-11-27-code-tab-roadmap.md).
Git support is not a finished Code tab; stages 6, 7 and 9–14 remain.

## Design

Git runs as the `git` program, never a linked library: `git2`'s HTTPS transport
pulls in OpenSSL, which is banned. `sovra-runtime/src/code/git.rs` passes arguments
straight to `git -C <folder>` (no shell, so file and branch names cannot inject
commands), sets `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=true`, `GIT_OPTIONAL_LOCKS=0`
and `LC_ALL=C`, bounds output to 4 MiB per stream, and ends the whole process group
(hooks included) on timeout or drop: 30 s for reads, 120 s for commit and checkout.

Parsing and rules are pure in `sovra-core/src/code/git.rs`: `git status
--porcelain=v2 --branch -z` (branch, upstream, ahead/behind, staged/unstaged/
untracked/conflicted files, renames with their original path, capped at 1000
files), `git worktree list --porcelain -z`, `git check-ref-format --branch` rules
plus a length bound (and `.lock` in any case, for case-insensitive disks), commit
message bounds, and worktree placement.

Each session has at most one git action at a time, run as an owned task so a slow
commit hook never blocks the Code command loop. Every action ends with a fresh
status; status also refreshes when a session opens or resumes and after each turn.
`SessionGit` in `CodeState` keeps per-session status, the last commit and the last
failure; archiving drops it.

A new worktree is a new branch from HEAD checked out at
`<main repository>/.sovra/worktrees/<branch with / → ->`, always under the *main*
worktree even when started from a linked one. `.sovra/.gitignore` containing `*`
keeps Sovra's folder out of the project's status without editing the user's
`.gitignore`. The new session opens the same sub-folder the source session used,
and copies its mode, model and board.

## Implementation and evidence

- [x] Pure parsing and rules with unit tests (`code::git::tests`, 7 tests).
- [x] `CodeCommand::{GitRefresh, GitCommit, GitSwitch, NewWorktree}`,
  `CodeEvent::{Git, Committed, GitFailed}`, `SessionGit` reducer regression.
- [x] Runtime runner tested against real temporary repositories: not a repository,
  status/commit/switch round trip, refused empty commits and bad branch names,
  nested worktrees, a branch already checked out elsewhere.
- [x] `Client`-driven test: opening status, commit, failed empty commit, a
  worktree session with the copied title and mode on its own branch.
- [x] Git strip in the session header (`code_view/git.rs`): branch, ↑/↓, a capped
  scrolling list of changed files, Commit/Branch/New worktree forms, refresh,
  failures as alerts. Headless test at 640×420, 2560×1440 and 200%, both themes.
- [x] Skills page card mentions saving work with git and a second copy.
- [x] **Remove worktree…** for Sovra-made worktrees: asks first, runs `git worktree
  remove` (never `--force`) from the main repository, keeps the branch, archives
  the session; refused while anything is uncommitted or untracked. Tests: runtime
  refusal/removal/branch kept, `Client` archive, UI cancel and confirm.
- [x] A running status refresh is cancelled, not waited for, when the developer
  starts a git action.
- [x] Session list shows a working indicator (and ", working" in its accessible
  name) for sessions with a running turn, and each session's branch.
- [ ] Split view: two sessions side by side at Large width and above.
- [ ] Live check through Development-mode MCP once the app builds again.
