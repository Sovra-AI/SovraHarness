# Knowledge matching — where this branch is

The chat title is **Knowledge matchingBetter**. The request that named this agent said "Knowledge machineBetter". This is that session.

Pick this up on another computer with:

```sh
git fetch origin
git checkout feat/knowledge-matching-better-20261213
```

This branch is `origin/main` at `0fe49829` plus this note. It does not change the app.

## Where it is

Claude session `da9081ce-5880-485c-ab0e-63e6125ca4f0` (title set 2026-12-11) wrote no code. The model replies are "Credit balance is too low".

The goal that was set, in the words stored on the session:

> The folder search currently looks only for exact matching words rather than searching by meaning, and the folders are not fully covered yet — so a file saved under another name (like "Resume" or "Profile") could easily be missed. The only file excerpts returned were two copies of a technical audit document. Fix this as a top priority, merge it to main, and push it. The Knowledge page is too complex for this project's simplicity. Finish that, merge to main, push, and bump the version.

Meaning search for folders is already on `main`, in pull request **#82** (`1ed08806`, "find folder contents by meaning and simplify search"), including a fix so short queries embed the source wording and a repeatable folder-search migration. [The Knowledge guide](../knowledge.md) now says folder search mixes matching words with meaning search, using the helper built into Sovra, and that word matches still work while meaning search is preparing.

The page is still six sections: Search your knowledge, Files, Relationships & categories, About you, People, and Guide, plus the optional map. That layout is what shipped with #82. This session never opened the app to see whether a CV saved under another name is found, or whether the page is simple enough.

## What is left

1. In the running app, search a folder by meaning for a file whose name does not contain the words you type (the CV / "Resume" case). Confirm the audit PDF is not the only hit, and that folders you care about are actually indexed.
2. If that search fails, fix it on this branch. The named session did not start a fix.
3. If six sections is still too much, simplify the page. No design for a smaller page was written.
4. The version was not bumped. A downloadable release is its own commit from `cargo xtask release` on a `release/X.Y.Z` branch at the tip of `main`, not a change to mix into this note. #82 is already on `main`, so there is no unpushed Knowledge feature on this branch to publish.
