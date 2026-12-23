#!/usr/bin/env python3
"""Compare a proposed merge to the owner-tested desktop head without a build."""
import argparse
import re
import subprocess
import sys


def git(*args):
    return subprocess.check_output(["git", "--no-replace-objects", *args], timeout=60).decode().strip()


def compare(base, head):
    for revision in (base, head):
        if not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", revision):
            raise ValueError("Use full commit IDs from the freshly fetched main and PR head.")
        if git("rev-parse", "--verify", revision + "^{commit}") != revision:
            raise ValueError("Expected a commit.")
    ancestor = git("merge-base", base, head)
    if ancestor == head:
        return 3, "The head is already in main. Verify the PR state."
    tested = git("rev-parse", head + "^{tree}")
    if ancestor == base:
        result = tested
    else:
        # Git computes the actual merge including renames without changing the checkout.
        merged = subprocess.run(["git", "--no-replace-objects", "merge-tree", "--write-tree",
                                 base, head], stdout=subprocess.PIPE, timeout=60)
        if merged.returncode == 1:
            return 2, "Merge conflict. Resolve and verify the combined candidate."
        merged.check_returncode()
        result = merged.stdout.splitlines()[0].decode()
    if result != tested:
        return 2, f"Integration changes the tested tree. Verify the combined candidate {result}."
    return 0, f"Same tree as the PR head {tested}. Confirm owner testing and merge requirements."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", help="fresh main commit ID")
    parser.add_argument("head", help="reviewed and owner-tested PR commit ID")
    args = parser.parse_args()
    try:
        code, message = compare(args.base, args.head)
    except (ValueError, OSError, subprocess.SubprocessError, IndexError) as exc:
        sys.exit(f"Cannot verify merge. Check the repository and fetched revisions. {exc}")
    print(message)
    return code


if __name__ == "__main__":
    sys.exit(main())
