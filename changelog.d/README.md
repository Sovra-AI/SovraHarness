# Waiting changelog entries

Each change records its changelog entry as its own file here, for example
`changelog.d/phone-wakes-still-paired.md`:

```markdown
- **A phone stays paired after the computer sleeps.** Waking the computer
  reconnects the phone by itself; there is nothing to pair again.
```

One file per pull request, named after its topic. It holds one or more list
items written for someone deciding whether to download, in the same style as
[CHANGELOG.md](../CHANGELOG.md). No headings and no link definitions. Write links
relative to the repository root, since the entry ends up in `CHANGELOG.md`.

Why files instead of editing `CHANGELOG.md`: every pull request used to add
lines at the top of **Unreleased**, so any two open pull requests conflicted
there and each merge forced the others to rebase. Separate files never conflict.

`cargo xtask release` moves every file's entries under the new version in
`CHANGELOG.md` and deletes the files in the release commit.
`cargo xtask release-status` counts them as waiting, `cargo xtask check-release`
(part of `cargo xtask ci`) checks their form, and the **Changelog** check on a
pull request accepts a new file here as well as an edit to `CHANGELOG.md`.
