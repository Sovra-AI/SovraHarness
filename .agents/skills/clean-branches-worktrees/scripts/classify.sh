#!/bin/sh
# Classify local worktrees and branches that are safe to remove.
# Prints TSV. Does not delete anything.
#
# A squash or rebase merge is not an ancestor of the base branch, so
# `git branch --merged` and `git branch -d` miss pull requests that GitHub
# already merged. The D flag is only for that proof. Callers must not invent
# their own -D.
set -eu

usage() {
  printf '%s\n' "Usage: classify.sh [--prs FILE]" >&2
  printf '%s\n' "FILE is TSV: number, STATE, head ref, head oid, url" >&2
  printf '%s\n' "STATE is OPEN, MERGED, or CLOSED. Without --prs, reads gh." >&2
}

prs_file=
while [ $# -gt 0 ]; do
  case $1 in
    --prs)
      [ $# -ge 2 ] || { usage; exit 2; }
      prs_file=$2
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage
      exit 2
      ;;
  esac
done

if ! git rev-parse --show-toplevel >/dev/null 2>&1; then
  printf '%s\n' "classify.sh: not inside a git repository" >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

base_ref=
if git show-ref --verify --quiet refs/remotes/origin/HEAD; then
  base_ref=$(git symbolic-ref --quiet refs/remotes/origin/HEAD || true)
fi
if [ -z "$base_ref" ]; then
  for candidate in origin/main origin/master main master; do
    if git rev-parse --verify --quiet "$candidate" >/dev/null 2>&1; then
      base_ref=$candidate
      break
    fi
  done
fi
if [ -z "$base_ref" ]; then
  printf '%s\n' "classify.sh: cannot find a base branch (origin/main, origin/master, main, or master)" >&2
  exit 1
fi
BASE_SHA=$(git rev-parse --verify "${base_ref}^{commit}")
case $base_ref in
  refs/remotes/*) BASE_NAME=${base_ref#refs/remotes/} ;;
  *) BASE_NAME=$base_ref ;;
esac
base_short=${BASE_NAME##*/}
export BASE_SHA BASE_NAME

here=$(cd "$(git rev-parse --show-toplevel)" && pwd -P)

warn=
if [ -n "$prs_file" ]; then
  if [ ! -f "$prs_file" ]; then
    printf 'classify.sh: pull request file not found: %s\n' "$prs_file" >&2
    exit 1
  fi
  cp "$prs_file" "$tmp/prs.tsv"
else
  if ! command -v gh >/dev/null 2>&1; then
    warn="gh is not installed; squash and rebase merges stay until pull requests can be read"
    : >"$tmp/prs.tsv"
  elif ! gh pr list --state all --limit 500 \
    --json number,state,headRefName,headRefOid,url \
    --jq '.[] | [.number, .state, .headRefName, .headRefOid, .url] | @tsv' \
    >"$tmp/prs.tsv" 2>"$tmp/gh.err"; then
    warn="could not read pull requests from gh; squash and rebase merges stay"
    : >"$tmp/prs.tsv"
  fi
fi
PRS_FILE=$tmp/prs.tsv
export PRS_FILE

if [ -n "$warn" ]; then
  printf 'WARN\tpull-requests\t-\t-\t%s\n' "$warn"
fi

# Unit separator keeps empty fields. Tab is IFS whitespace, so `read` would
# drop an empty branch and shift the flags that follow it.
FS=$(printf '\037')
# path, norm, head, branch, detached, locked, missing, primary, current, dirty, prunable
: >"$tmp/worktrees.tsv"
git worktree list --porcelain >"$tmp/porcelain"
path= head= branch= detached=0 locked=0 prunable=0
count=0
flush_worktree() {
  if [ -z "$path" ]; then
    return 0
  fi
  count=$((count + 1))
  if [ -d "$path" ]; then
    norm=$(cd "$path" && pwd -P)
    missing=0
  else
    norm=$path
    missing=1
  fi
  if [ "$count" -eq 1 ]; then
    primary=1
  else
    primary=0
  fi
  if [ "$norm" = "$here" ]; then
    current=1
  else
    current=0
  fi
  dirty=0
  if [ "$missing" -eq 0 ]; then
    status=$(git -C "$path" status --porcelain --untracked-files=normal 2>/dev/null) || status="?"
    if [ "$status" = "?" ] || [ -n "$status" ]; then
      dirty=1
    fi
  fi
  if [ -z "$branch" ]; then
    branch=-
  fi
  printf '%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\n' \
    "$path" "$norm" "$head" "$branch" "$detached" "$locked" "$missing" \
    "$primary" "$current" "$dirty" "$prunable" >>"$tmp/worktrees.tsv"
}
while IFS= read -r line || [ -n "$line" ]; do
  case $line in
    worktree\ *)
      flush_worktree
      path=${line#worktree }
      head=
      branch=
      detached=0
      locked=0
      prunable=0
      ;;
    HEAD\ *)
      head=${line#HEAD }
      ;;
    branch\ *)
      branch=${line#branch }
      branch=${branch#refs/heads/}
      ;;
    detached)
      detached=1
      ;;
    locked*)
      locked=1
      ;;
    prunable)
      prunable=1
      ;;
    bare)
      ;;
    "")
      ;;
  esac
done <"$tmp/porcelain"
flush_worktree

prove() {
  tip=$1
  name=$2
  if [ -z "$tip" ] || [ -z "$name" ]; then
    printf 'keep\t-\tbranch tip is missing\n'
    return 0
  fi
  open=$(BRANCH="$name" awk -F '\t' '
    toupper($2) == "OPEN" && $3 == ENVIRON["BRANCH"] { print $1; exit }
  ' "$PRS_FILE")
  if [ -n "$open" ]; then
    printf 'keep\t-\topen pull request #%s\n' "$open"
    return 0
  fi
  merged=$(BRANCH="$name" TIP="$tip" awk -F '\t' '
    BEGIN { bestn = -1 }
    toupper($2) == "MERGED" && $3 == ENVIRON["BRANCH"] {
      n = $1 + 0
      if ($4 == ENVIRON["TIP"]) { exact = $0 }
      if (n > bestn) { best = $0; bestn = n }
    }
    END {
      if (exact != "") print exact
      else if (best != "") print best
    }
  ' "$PRS_FILE")
  if [ -n "$merged" ]; then
    num=$(printf '%s\n' "$merged" | awk -F '\t' '{ print $1 }')
    oid=$(printf '%s\n' "$merged" | awk -F '\t' '{ print $4 }')
    if ! git cat-file -e "${oid}^{commit}" >/dev/null 2>&1; then
      printf 'keep\t-\tmerged pull request #%s points at %s, which is not in this repository\n' "$num" "$oid"
      return 0
    fi
    contained=0
    if git merge-base --is-ancestor "$tip" "$BASE_SHA"; then
      contained=1
    fi
    if [ "$tip" = "$oid" ]; then
      if [ "$contained" -eq 1 ]; then
        printf 'proven\td\tmerged pull request #%s matches this commit, and it is already on %s\n' "$num" "$BASE_NAME"
      else
        printf 'proven\tD\tmerged pull request #%s matches this commit; a squash or rebase merge is not visible to git branch -d\n' "$num"
      fi
      return 0
    fi
    if [ "$contained" -eq 1 ]; then
      printf 'proven\td\tmerged pull request #%s; every commit is already on %s\n' "$num" "$BASE_NAME"
      return 0
    fi
    if git merge-base --is-ancestor "$tip" "$oid"; then
      printf 'proven\tD\tmerged pull request #%s includes this branch, and that pull request is not an ancestor of %s\n' "$num" "$BASE_NAME"
      return 0
    fi
    extra=$(git log --format=%h "${oid}..${tip}" --not "$BASE_SHA" | tr '\n' ' ' | sed 's/ *$//')
    if [ -z "$extra" ]; then
      printf 'proven\tD\tmerged pull request #%s; this branch adds nothing outside that pull request and %s\n' "$num" "$BASE_NAME"
    else
      printf 'keep\t-\tmerged pull request #%s, but these commits are not in it or on %s: %s\n' "$num" "$BASE_NAME" "$extra"
    fi
    return 0
  fi
  if git merge-base --is-ancestor "$tip" "$BASE_SHA"; then
    printf 'proven\td\tevery commit is already on %s\n' "$BASE_NAME"
    return 0
  fi
  closed=$(BRANCH="$name" awk -F '\t' '
    BEGIN { bestn = -1 }
    toupper($2) == "CLOSED" && $3 == ENVIRON["BRANCH"] {
      n = $1 + 0
      if (n > bestn) { bestn = n; num = $1 }
    }
    END { if (bestn >= 0) print num }
  ' "$PRS_FILE")
  if [ -n "$closed" ]; then
    printf 'keep\t-\tpull request #%s is closed and was not merged\n' "$closed"
    return 0
  fi
  printf 'keep\t-\tno merged pull request, and this branch is not on %s\n' "$BASE_NAME"
}

protected() {
  case $1 in
    main|master|"$base_short") return 0 ;;
    *) return 1 ;;
  esac
}

# Worktree decisions: path, branch, action, reason
: >"$tmp/wt-action.tsv"
while IFS="$FS" read -r path norm head branch detached locked missing primary current dirty prunable; do
  [ -n "$path" ] || continue
  action=KEEP
  reason=
  if [ "$missing" = 1 ] || [ "$prunable" = 1 ]; then
    action=PRUNE
    reason="directory is gone; git worktree prune drops the registration only"
  elif [ "$primary" = 1 ]; then
    reason="primary checkout"
  elif [ "$current" = 1 ]; then
    reason="this is the checkout the command is running in"
  elif [ "$locked" = 1 ]; then
    reason="worktree is locked"
  elif [ "$dirty" = 1 ]; then
    reason="uncommitted or untracked files"
  elif [ "$detached" = 1 ]; then
    if git merge-base --is-ancestor "$head" "$BASE_SHA"; then
      action=REMOVE
      reason="detached checkout is already on ${BASE_NAME}"
    else
      reason="detached checkout is not on ${BASE_NAME}"
    fi
  elif protected "$branch"; then
    reason="protected branch ${branch}"
  else
    proof=$(prove "$head" "$branch")
    verdict=${proof%%$(printf '\t')*}
    rest=${proof#*$(printf '\t')}
    rest=${rest#*$(printf '\t')}
    if [ "$verdict" = "proven" ]; then
      action=REMOVE
    fi
    reason=$rest
  fi
  printf '%s\tworktree\t%s\t%s\t%s\n' "$action" "$path" "$branch" "$reason"
  printf '%s\037%s\037%s\037%s\n' "$path" "$branch" "$action" "$reason" >>"$tmp/wt-action.tsv"
done <"$tmp/worktrees.tsv"

git for-each-ref --format='%(objectname) %(refname:short)' refs/heads >"$tmp/branches.tsv"
while read -r tip name; do
  [ -n "$name" ] || continue
  if protected "$name"; then
    printf 'KEEP\tbranch\t%s\t-\tprotected branch\n' "$name"
    continue
  fi
  proof=$(prove "$tip" "$name")
  verdict=${proof%%$(printf '\t')*}
  flag=${proof#*$(printf '\t')}
  flag=${flag%%$(printf '\t')*}
  reason=${proof#*$(printf '\t')}
  reason=${reason#*$(printf '\t')}
  blocker=
  while IFS="$FS" read -r wpath wbranch waction wreason; do
    if [ "$wbranch" = "$name" ] && [ "$waction" = "KEEP" ]; then
      blocker=$wpath
      block_reason=$wreason
      break
    fi
  done <"$tmp/wt-action.tsv"
  if [ -n "$blocker" ]; then
    printf 'KEEP\tbranch\t%s\t-\tchecked out at %s, which is kept (%s)\n' "$name" "$blocker" "$block_reason"
    continue
  fi
  if [ "$verdict" = "proven" ]; then
    printf 'REMOVE\tbranch\t%s\t%s\t%s\n' "$name" "$flag" "$reason"
  else
    printf 'KEEP\tbranch\t%s\t-\t%s\n' "$name" "$reason"
  fi
done <"$tmp/branches.tsv"
