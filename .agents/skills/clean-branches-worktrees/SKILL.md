---
name: clean-branches-worktrees
description: >
  Decides which local git worktrees and branches in this repository are
  finished, and removes only those. Use when asked to clean, prune, or delete
  worktrees or branches, or to see which checkouts are leftover after a merged
  pull request. Do not use for the current checkout, the primary checkout,
  main, open pull requests, dirty trees, or branches whose commits are not on
  the base branch.
---

# Clean finished branches and worktrees

Look through every worktree and every local branch of **this** repository.
Remove one only when its work is already on the base branch and the checkout
has nothing uncommitted. The classifier is the decision. If it disagrees with
a guess, the classifier wins and nothing is deleted.

This is for the git checkouts of this repository. It does not walk other
projects, and it does not delete branches on GitHub.

## When to use

Use it when someone asks to clean, prune, tidy, or delete branches or
worktrees, or asks which checkouts are finished. Also use it when they ask
what a merged pull request left behind.

Do not use it to free a path for a new task. Unrelated checkouts stay, even
when a folder name would be convenient. Do not start a sweep during an
unrelated task.

Your own task's worktree is not swept. Remove it as soon as its PR opens or its
work is on `main`, by
[Clean up after the PR opens](../../../AGENTS.md#clean-up-after-the-pr-opens).
This sweep still keeps other sessions' open pull requests, because another
agent may still be working in them.

## Decide

From any checkout of this repository:

```sh
git fetch --prune origin
sh .agents/skills/clean-branches-worktrees/scripts/classify.sh
```

If the fetch fails, say so and run the classifier anyway. Pull-request proof
then depends on what is already local. `classify.sh` prints TSV and deletes
nothing. It reads `gh pr list` for this repository. `--prs FILE` is for the
fixture test, not for a real cleanup.

| First column | Meaning |
| --- | --- |
| `REMOVE` | Safe to remove. A worktree row names the path. A branch row's fourth column is `d` or `D`. |
| `PRUNE` | The directory is already gone. `git worktree prune` only drops git's registration. |
| `KEEP` | Leave it. The last column says why. |
| `WARN` | Pull requests could not be read. Squash merges stay. Ancestor proof can still remove a branch. |

`D` means GitHub merged the pull request and the local commit is that pull
request, but `git branch -d` cannot see a squash or rebase. `d` means every
commit is already an ancestor of the base branch. Never choose `-D` yourself.

A merged pull request whose local branch has newer commits is `KEEP`. A closed
pull request that was not merged is `KEEP`. An open pull request is `KEEP`.
No pull request is `REMOVE` only when every commit is already on the base
branch.

## Remove

Show the `REMOVE` and `PRUNE` rows first.

- If they asked what is finished, stop after the table.
- If they asked to clean or delete, their request covers those rows only.
  Then run the commands below. Leave every `KEEP` row.

Order is mandatory. A branch stays checked out until its worktree is gone.

```sh
git worktree remove -- "$path"
git worktree prune -v
git branch -d -- "$name"
git branch -D -- "$name"
```

Use `git worktree remove` only for a `REMOVE` worktree row, with no `--force`.
Run `git worktree prune -v` only when a `PRUNE` row exists, and run it before
deleting branches. Use `git branch -d` when the flag is `d`, and `git branch -D`
when the flag is `D`. One flag, the one printed.

If a command fails, stop that path or branch and report the git error. Do not
retry with `--force` or the other flag. Do not `git clean`, `git reset`,
`git push --delete`, or remove the primary checkout.

Ignored build output does not count as uncommitted work. `git status` used by
the classifier omits it, and `git worktree remove` still refuses real
uncommitted files without `--force`.

## Report

Afterward, list what was removed, what was kept and why, and any command that
failed. Say if the fetch or `gh` was unavailable.

## Excuses that are not reasons to delete

| Excuse | What to do |
| --- | --- |
| `git branch --merged` already shows it | That list misses squash merges and still includes checkouts with uncommitted work. Use the classifier. |
| The only leftovers are ignored build files, so `--force` is fine | `--force` also deletes uncommitted work. If remove refuses, stop. |
| The branch is old | Age is not proof. Keep it when the classifier says `KEEP`. |
| The folder name is needed for a new worktree | Leave it. Pick another path. |
| The remote branch should go too | This skill removes local checkouts only. |
| The classifier is cautious, delete it anyway | A wrong delete is worse than a leftover directory. Report it and stop. |

Check the fixture after a change to the classifier:

```sh
sh .agents/skills/clean-branches-worktrees/scripts/test-classify.sh
```
