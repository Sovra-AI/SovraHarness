#!/bin/sh
# Fixture repository for classify.sh. No network and no GitHub.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
classify=$root/classify.sh
base=$(mktemp -d)
trap 'rm -rf "$base"' EXIT INT TERM

repo=$base/repo
mkdir -p "$repo"
git -C "$repo" init -b main >/dev/null
git -C "$repo" config user.email test@example.com
git -C "$repo" config user.name Test
echo base >"$repo/a.txt"
git -C "$repo" add a.txt
git -C "$repo" commit -m init >/dev/null

git -C "$repo" checkout -b feature >/dev/null
echo feature >"$repo/feature.txt"
git -C "$repo" add feature.txt
git -C "$repo" commit -m feature >/dev/null
git -C "$repo" checkout main >/dev/null
git -C "$repo" merge --no-ff --no-edit feature >/dev/null

git -C "$repo" checkout -b wip >/dev/null
echo wip >"$repo/wip.txt"
git -C "$repo" add wip.txt
git -C "$repo" commit -m wip >/dev/null
git -C "$repo" checkout main >/dev/null

git -C "$repo" checkout -b squash >/dev/null
echo squash >"$repo/squash.txt"
git -C "$repo" add squash.txt
git -C "$repo" commit -m squash >/dev/null
squash_oid=$(git -C "$repo" rev-parse HEAD)
git -C "$repo" checkout main >/dev/null

git -C "$repo" checkout -b ahead >/dev/null
echo one >"$repo/one.txt"
git -C "$repo" add one.txt
git -C "$repo" commit -m one >/dev/null
ahead_first=$(git -C "$repo" rev-parse HEAD)
echo two >"$repo/two.txt"
git -C "$repo" add two.txt
git -C "$repo" commit -m two >/dev/null
git -C "$repo" checkout main >/dev/null

git -C "$repo" checkout -b review >/dev/null
echo review >"$repo/review.txt"
git -C "$repo" add review.txt
git -C "$repo" commit -m review >/dev/null
git -C "$repo" checkout main >/dev/null

git -C "$repo" checkout -b landed >/dev/null
echo landed >"$repo/landed.txt"
git -C "$repo" add landed.txt
git -C "$repo" commit -m landed >/dev/null
git -C "$repo" checkout main >/dev/null
git -C "$repo" merge --no-ff --no-edit landed >/dev/null

git -C "$repo" checkout -b dropped >/dev/null
echo dropped >"$repo/dropped.txt"
git -C "$repo" add dropped.txt
git -C "$repo" commit -m dropped >/dev/null
git -C "$repo" checkout main >/dev/null

git -C "$repo" branch oldlocal main
git -C "$repo" branch gone main

git -C "$repo" worktree add "$base/wt-feature" feature >/dev/null
git -C "$repo" worktree add "$base/wt-wip" wip >/dev/null
echo dirty >"$base/wt-wip/dirty.txt"
git -C "$repo" worktree add "$base/wt-squash" squash >/dev/null
git -C "$repo" worktree add --detach "$base/wt-detach" main >/dev/null
git -C "$repo" worktree add "$base/wt-gone" gone >/dev/null
rm -rf "$base/wt-gone"

prs=$base/prs.tsv
{
  printf '4\tMERGED\tsquash\t%s\thttps://example.test/4\n' "$squash_oid"
  printf '5\tMERGED\tahead\t%s\thttps://example.test/5\n' "$ahead_first"
  printf '6\tOPEN\treview\tabc\thttps://example.test/6\n'
  printf '7\tOPEN\tlanded\tdef\thttps://example.test/7\n'
  printf '8\tCLOSED\tdropped\tghi\thttps://example.test/8\n'
} >"$prs"

out=$base/out.tsv
(
  cd "$repo"
  sh "$classify" --prs "$prs"
) >"$out"
phys=$(cd "$base" && pwd -P)

fail=0
expect() {
  if grep -F -x "$1" "$out" >/dev/null; then
    return 0
  fi
  printf 'missing: %s\n' "$1" >&2
  fail=1
}
forbid() {
  if grep -F "$1" "$out" >/dev/null; then
    printf 'forbidden: %s\n' "$1" >&2
    fail=1
  fi
}

ahead_extra=$(git -C "$repo" log --format=%h "${ahead_first}..ahead" --not main | tr '\n' ' ' | sed 's/ *$//')
expect "REMOVE	worktree	$phys/wt-feature	feature	every commit is already on main"
expect "REMOVE	branch	feature	d	every commit is already on main"
expect "KEEP	worktree	$phys/wt-wip	wip	uncommitted or untracked files"
expect "KEEP	branch	wip	-	checked out at $phys/wt-wip, which is kept (uncommitted or untracked files)"
expect "REMOVE	worktree	$phys/wt-squash	squash	merged pull request #4 matches this commit; a squash or rebase merge is not visible to git branch -d"
expect "REMOVE	branch	squash	D	merged pull request #4 matches this commit; a squash or rebase merge is not visible to git branch -d"
expect "KEEP	branch	ahead	-	merged pull request #5, but these commits are not in it or on main: $ahead_extra"
expect "KEEP	branch	review	-	open pull request #6"
expect "KEEP	branch	landed	-	open pull request #7"
expect "KEEP	branch	dropped	-	pull request #8 is closed and was not merged"
expect "REMOVE	branch	oldlocal	d	every commit is already on main"
expect "PRUNE	worktree	$phys/wt-gone	gone	directory is gone; git worktree prune drops the registration only"
expect "REMOVE	branch	gone	d	every commit is already on main"
expect "KEEP	branch	main	-	protected branch"
expect "KEEP	worktree	$phys/repo	main	primary checkout"
expect "REMOVE	worktree	$phys/wt-detach	-	detached checkout is already on main"

forbid "$(printf 'REMOVE\tbranch\twip\t')"
forbid "$(printf 'REMOVE\tbranch\tmain\t')"
forbid "$(printf 'REMOVE\tbranch\tahead\t')"
forbid "$(printf 'REMOVE\tbranch\treview\t')"
forbid "$(printf 'REMOVE\tbranch\tlanded\t')"
forbid "$(printf 'REMOVE\tbranch\tdropped\t')"
forbid "$(printf 'REMOVE\tworktree\t%s/wt-wip\t' "$phys")"

from_current=$base/from-current.tsv
(
  cd "$base/wt-squash"
  sh "$classify" --prs "$prs"
) >"$from_current"
if ! grep -F -x "KEEP	worktree	$phys/wt-squash	squash	this is the checkout the command is running in" "$from_current" >/dev/null; then
  printf '%s\n' "missing keep for the current squash worktree" >&2
  fail=1
fi
if ! grep -F "KEEP	branch	squash	-" "$from_current" >/dev/null; then
  printf '%s\n' "missing keep for the branch checked out in the current worktree" >&2
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  printf '%s\n' "---- classify output ----" >&2
  cat "$out" >&2
  printf '%s\n' "---- from current worktree ----" >&2
  cat "$from_current" >&2
  exit 1
fi
printf '%s\n' "classify.sh fixture passed"
