---
name: keep-docs-current
description: >
  Keep Sovra's docs matched to the code after every behavior change. Use on
  any task that adds, changes, or removes what the app does, including UI,
  security, signing, storage, and commands. Update the guides a person would
  read, delete sentences that describe the old behavior, and do not finish
  while a doc still contradicts the code.
---

# Keep the docs matched to the code

The written guides are part of the change. A code edit that leaves the old
sentence in place is not finished. Shared policy is
[AGENTS.md](../../../AGENTS.md) → *Docs stay true to the code*. This skill is
the procedure. Do not keep a second copy of the rule in a tool-specific file.

## When to use

Use it for every change that adds, changes, or removes behavior a person or
another agent could observe. That includes screens, buttons, focus, defaults,
permissions, network rules, signing, storage, and commands.

Skip it only for a change that cannot be seen outside the function that holds
it: a private rename, a comment, or a test that does not change behavior.
Say that exception in the change summary.

## What to update

In the same change as the code:

1. `CHANGELOG.md` under `## [Unreleased]`, or a new `changelog.d/<topic>.md`
   file. Say what a person can now do, in plain words.
2. The guide in `docs/` that a person would open for this task. Name the
   control they press and what happens next, including empty, success, and
   failure when those changed.
3. `README.md` when a download, install step, or top-level workflow changed.
4. `SECURITY.md` and `docs/security-assessment.md` when the change is a trust
   boundary: who can read data, what is signed, what runs unsandboxed, what
   leaves the computer, or what a confirmation allows.
5. `AGENTS.md` only when the rule for future agents changed.

## Remove what is no longer true

Search the docs you touched, and the guides that mention the same feature, for
the old behavior. Delete or rewrite those sentences. Do not leave both the old
claim and the new one. Do not write "used to" unless the sentence is clearly
historical and the current behavior is stated next to it.

A sentence that names a control the code does not implement is wrong. A
sentence that omits a behavior the code now has is also wrong.

## Check before you finish

Re-read each edited doc against the function or screen you changed. Then run
`cargo xtask check-docs` when links, headings, or the README sales page
changed. If disk or the build queue blocks that command, say so and still
quote the sentences you checked.
