# Code Tab Sub-plan 2: Protocol and Session Service

This implements stage 2 of the [full roadmap](2026-11-27-code-tab-roadmap.md).
The full release still includes stages 3–14; a working session service is not a
finished Code tab.

## Design

`Command::Code` / `Event::Code` connect the existing pure domain to an owned,
ordered runtime worker. `WorkspaceState` folds its events independently of chat.
The composition root supplies `data_dir/code/` through `CodeConfig`.

Session metadata lives in versioned, bounded JSON, written atomically with private
permissions and an OS-held single-writer lock. A mutation is acknowledged only
after persistence succeeds. Corrupt or future-version data is preserved and
reported, never replaced with an empty session list. Shutdown drains accepted
metadata operations. All filesystem work runs off runtime workers and the UI.

Opening a project validates and canonicalizes a real absolute directory. Each
new session gets a random identity so parallel sessions in one project remain
possible. Resume revalidates the folder, refreshes project instructions and moves
the session to the top. Archive preserves data; resume can restore it. Rename
rejects blank, multiline or oversized titles. Until stage 6 supplies an active
sandbox, Bypass cannot be selected and saved Bypass sessions reopen in Manual.

Project instructions are bounded UTF-8 `AGENTS.md` and `CLAUDE.md` files loaded
from the nearest enclosing git root down to the chosen folder, ancestor first.
Without a git root, only the chosen folder is read. Git worktrees (`.git` files)
are recognized. Symlinks and special files are refused, with a useful error.
Instructions are project content, never authority to change the app's permissions.

## Implementation and evidence

- [x] Add resume, rename and instruction events with pure reducer regressions.
- [x] Wire the exhaustive protocol and workspace reducer.
- [x] Add the ordered service, private storage and composition-root configuration.
- [x] Test via `Client`: open/restart/resume, rename, archive/restore, permission
  fallback, invalid folders, failed writes, corruption, version checks and locking.
- [x] Test instruction precedence, git/worktree boundaries, UTF-8/size limits and
  symlink/special-file refusal.
- [x] Run `cargo xtask ci` and record any failures without claiming completion.

Stage 3 registers the new Code workspace on Skills when its real navigation
action exists; no inert entry is exposed before that page can be opened.

## Current verification

The focused Code run passed 55 tests. The cancellation regression also passed:
blocking saves retain their writer lock after the awaiting task is cancelled.
Session-name normalization and generated-name rules now live in core with
additional Unicode and control-character tests. The full workspace gate passed
on 2026-11-27: 1,640 tests passed, 17 skipped, and all xtask gates passed. That
run covers the session foundation before stage 3's UI and draft/model additions;
those changes require a fresh gate. Live Development-mode verification belongs
to stage 3, where the first Code-page controls are added. The full Code release
still requires all remaining roadmap stages.

The initial metadata book is bounded to 512 sessions and 4 MiB. Stage 11 must
review storage pagination alongside persisted transcripts so archived history
does not become a lifetime limit on creating new work.
