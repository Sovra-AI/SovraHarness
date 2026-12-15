# Waiting changelog entries

Each change records its changelog entry as its own file here, for example
`changelog.d/phone-wakes-still-paired.md`:

```markdown
- **A phone stays paired after the computer sleeps.** Waking the computer
  reconnects the phone by itself; there is nothing to pair again.
```

One file per change, named after its topic. It holds one or more list
items written for someone deciding whether to update their source, in the same style as
[CHANGELOG.md](../CHANGELOG.md). No headings and no link definitions. Write links
relative to the repository root, since the entry ends up in `CHANGELOG.md`.

Why files instead of editing `CHANGELOG.md`: concurrent changes do not conflict
over the same lines. Separate files keep each source change easy to review.

`cargo xtask release` moves every file's entries under the new version in
`CHANGELOG.md` and deletes the files in the release commit.
`cargo xtask release-status` counts them as waiting, `cargo xtask check-release`
(part of `cargo xtask ci`) checks their form, and `cargo xtask release` folds
them into the next source version.
