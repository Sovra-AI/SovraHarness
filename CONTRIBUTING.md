# Contributing to SovraHarness

Contributions from outside and inside Sovra are welcome: bug reports,
documentation, tests, and focused code changes. Search existing issues first;
for a substantial change, open an issue to discuss the approach before coding.
Follow our [Code of Conduct](CODE_OF_CONDUCT.md).

Report security issues through [SECURITY.md](SECURITY.md), not public issues.

Source on the default branch `main` is under **Sovra's Sustainable Use License**
(see [LICENSE](LICENSE)). The model is fair-code: source-available, and free
to use and extend for your own internal business purposes or for
non-commercial or personal use, with the limits in that license. It is not an OSI open-source license.
Files named `.ee.` or kept in a directory whose name contains `.ee` are under
[LICENSE_EE.md](LICENSE_EE.md) instead.

The canonical engineering rules live in [AGENTS.md](AGENTS.md) (plus a short
`AGENTS.md` per crate) and apply to humans and coding agents alike. This file
covers the workflow around them; it does not duplicate them.

Start with the [product philosophy](AGENTS.md#product-philosophy-effortless-for-people-with-no-technical-knowledge):
make tasks easy for someone with no technical knowledge, think through the whole
experience, recommend better approaches when warranted, and expose capabilities
through Skills and their `/<skill>` shortcuts.

## Getting started

Fork the repository on GitHub if you do not have write access, clone your fork,
and create a branch from the upstream `main`. Coding agents must work in a
separate worktree for the task, following the
[worktree setup](docs/development.md#agent-worktrees) before editing. Open that
worktree in your coding environment. Run the following commands from that
checkout after installing your [platform prerequisites](docs/development.md#one-time-setup).

```sh
# Rust via https://rustup.rs — the pinned toolchain (1.99.1) installs on first build
# Linux only: ./scripts/install-linux-deps.sh
cargo xtask setup   # once: install pinned development tools
cargo xtask dev     # one-shot debug build + launch; re-run yourself to reload
```

Read before writing code:

- [docs/architecture.md](docs/architecture.md) — why the layering is what it is
- [docs/development.md](docs/development.md) — the one-shot dev session
- [docs/styling.md](docs/styling.md) — the native design system (required for UI work)
- [docs/README.md](docs/README.md) — documentation map
- [docs/documentation.md](docs/documentation.md) — writing and verifying documentation
- [docs/roadmap.md](docs/roadmap.md) — the only list of work that is still open

## Best practices

- **Definition of done:** `cargo xtask ci` passes locally. CI runs the same
  gates; don't lean on it to find what you could have caught first.
- **Decide in core, IO in adapters, render in UI.** New capabilities flow
  end-to-end: `Command`/`Event` variants in `sovra-core`, handling in
  `sovra-runtime`, a pure reducer in `sovra-core`, rendering in `sovra-ui`.
- **Fix the code, never the rules.** `[workspace.lints]`, `clippy.toml`,
  `deny.toml`, and `xtask/src/deps.rs` are not to be loosened to make a
  check pass. If a rule is genuinely wrong, raise it with reasoning.
- **Bug fix ⇒ regression test first.** Pure logic gets unit tests next to
  the code; runtime behavior is driven through `Client` and asserted on
  `Event`s; UI uses headless GPUI tests with `Client::loopback()`.
- **Dependencies** are declared once in root `[workspace.dependencies]`.
  No OpenSSL (rustls only), no git dependencies, no wildcard versions;
  remove unused deps (cargo-shear fails CI).
- **Secrets never land in the repo or logs.** Installed/release API keys use
  the OS keychain. Debug `SOVRA_DEV=1` uses separate owner-only development
  files outside the checkout; see [SECURITY.md](SECURITY.md).

## Branches, commits, and review

Several people work on this repository. Day-to-day work goes through pull
requests so CI, changelog, and review happen before `main` moves.

1. Branch from the latest upstream `main`. Keep the branch short-lived and focused.
   Name it `feat/<topic>`, `fix/<topic>`, `docs/<topic>`, or `chore/<topic>`.
2. Prefer small, reviewable commits. Prefix every commit message with a
   gitmoji and conventional scope (`✨ feat(ui): …`, `🐛 fix(runtime): …`,
   `📝 docs: …`). No attribution or co-author trailers.
3. **Mandatory Changelog & README rule:** Every change that adds, changes,
   fixes, or removes behaviour adds a changelog entry: a new
   `changelog.d/<topic>.md` file ([format](changelog.d/README.md)), which never
   conflicts with other pull requests, or an edit under **Unreleased** in
   [CHANGELOG.md](CHANGELOG.md). Update [README.md](README.md) whenever
   user-visible features, tabs, or commands change. CI fails the pull request
   without an entry; add the `skip-changelog` label only for a docs-only or
   CI-only change that has nothing to record.
4. Open the pull request with `cargo xtask pr` (`--draft` for work in progress,
   `--skip-changelog` for docs/CI-only work). It checks for the changelog entry,
   pushes, opens the pull request against `main` titled after the first commit,
   and turns on auto-merge. From a fork, open it on GitHub and fill in the
   template. Record the checks run and any failures.
5. The pull request's fast gates (Lint, Compile, Nearby, Workflows, Changelog)
   report in minutes. Once they pass, auto-merge puts it in the **merge queue**,
   which tests up to five queued pull requests together on top of `main` with the
   full macOS suite, one run per batch instead of one per pull request. A batch
   that fails is split so the broken pull request leaves the queue and the rest
   merge. The squash title is the PR title (gitmoji prefix, same style as
   commits), and the branch is deleted on merge. Label a pull request `full-ci`
   to run the macOS suite on it before it queues (from its next push). If GitHub reports a conflict,
   rebase and push again; auto-merge stays on.

Do not force-push `main`. Do not commit to `main` on your laptop except for
an agreed hotfix; even then, prefer a pull request so CI still runs.

A new specialist, tool, or user-facing capability must be registered on the
**Skills** page (`crates/sovra-core/src/skills/builtin.rs`) with a
plain-English title, description, and example prompt.

## GitHub Actions

`.github/workflows/ci.yml` runs on every pull request and every push to
`main`:

| Job         | Runner        | What it proves                                      |
| ----------- | ------------- | --------------------------------------------------- |
| Lint        | Ubuntu        | fmt, layering, styles, docs, `plugin.wasm`, version and changelog agree, deny, shear, clippy |
| Test        | macOS         | `cargo nextest` including headless GPUI UI tests. Merge queue, `main` and manual runs; a pull request only with the `full-ci` label |
| Nearby      | Ubuntu        | Same-room code tests (macOS 15 runners block local multicast) |
| Compile     | Windows       | `cargo check --workspace --locked --all-targets`    |
| Workflows   | Ubuntu        | actionlint and zizmor over `.github`                |
| Changelog   | Ubuntu        | A `changelog.d/` entry or `CHANGELOG.md` edit (pull requests only) |
| **CI**      | Ubuntu        | Aggregator — required check for branch protection |

Documentation-only pull requests keep Lint (including documentation checks and
Clippy), Workflows and the CI aggregator, but skip Test, Nearby and Compile.
The change detector treats Markdown, `docs/`, `LICENSES/` and `.github/` changes
as documentation-only, except `.github/workflows/ci.yml`. Pushes to `main`,
manual runs and release validation run the platform jobs too.

A new push on a pull request cancels the previous run for that PR, and a newer
manual run (`gh workflow run ci.yml --ref <branch>`) cancels the older one for
the same branch. Pushes to `main` and the Release workflow's CI are never
cancelled, so a green result on `main` is trustworthy.

The two test jobs use the `macos-ci` and `nearby` profiles in
`.config/nextest.toml`. Both run every test after a failure, so one run names
every broken test, and both stop a test that is still running after five
minutes and report it by name.

GitHub sometimes has no macOS runner free. The job then ends after fifteen
minutes with "The job was not acquired by Runner of type hosted even after
multiple attempts" and no step has run. `.github/workflows/rerun-stranded.yml`
reruns such a run, up to twice. It acts on that message only; a job that ran
and failed stays red.

Before changing a workflow, run the same two checks as the Workflows job:
`uvx --from actionlint-py actionlint` and `uvx zizmor --offline .github`.

`.github/workflows/release.yml` runs on every push to `main` and on a
`vX.Y.Z` tag that matches the package version. The package version comes from
the root `Cargo.toml`. It is never the branch name `main`. When the version
changed, the release runs the CI jobs above on that revision while the
packages build, and publishes only if they pass.

Dependabot opens weekly grouped PRs for GitHub Actions and Rust patch
updates, for versions at least a week old. `gpui-kit` is ignored; bump it in a
dedicated PR after reading that version's source. SurrealDB major versions are
ignored too: the move to 4.x is a migration with its own licence review.

Runner availability, billing limits and private-repository protection depend on
this organisation's current GitHub plan and settings. Check those settings when
jobs cannot acquire a runner; the workflow files do not prove the account's plan.

## Branch protection

The repository ruleset **main: CI must pass** (Settings → Rules) protects `main`:

- Pull requests merge through the **merge queue** (squash, batches of up to
  five, a five-minute wait to fill a batch). The **CI** aggregator must pass on
  the pull request (fast gates) and again on the queued batch (the full suite),
  so `main` only receives combinations that were tested together. Nobody needs to
  rebase a pull request just because `main` moved; the queue tests it on top.
  The push to `main` runs CI once more, which keeps the build cache warm and is
  what a release checks.
- Force pushes and deleting `main` are blocked.
- Repository and organisation admins may bypass it. That keeps the release step
  (`git push origin HEAD:main` of the commit `cargo xtask release` prepared) working;
  do not use the bypass for ordinary changes.

The repository allows only squash merges, turns on auto-merge, and deletes a
branch once its pull request merges, so `cargo xtask pr` (or `gh pr merge --auto
--squash`, which joins the queue) leaves nothing to come back for. Review is not required by the ruleset;
`.github/CODEOWNERS` still requests the default reviewers.

## Releasing

A push to `main` that updates the downloadable executables bumps `version` in
the root `Cargo.toml` above the version already published on the GitHub Release
and Velopack feed, and moves the waiting changelog entries (`changelog.d/` and **Unreleased**) under that
same version in the same change. The package version is a semantic version,
never the branch name `main`. `.github/workflows/release.yml` then
release-builds the three executables — macOS `sovra` on `macos-15`, Windows
`sovra.exe` on `windows-latest`, and Linux `sovra` on `ubuntu-24.04` — with
`cargo build --release --locked --package sovra-app`, and publishes them on
that existing feed. A matching `vX.Y.Z` tag runs the same workflow when the tag
equals that package version. Signing is skipped when its secrets are absent.
Installed copies find and offer the new version by themselves; see
[Notifications and updates](docs/notifications.md).
Do not bump the version on a push
that does not publish executables, and do not publish the same version twice.

A release is its own commit, prepared by `cargo xtask release` (version,
lockfile and changelog together) and never by hand. Ordinary changes leave the
version alone. Every merged pull request that has changelog notes gets its own
release before the next pull request merges: `patch` for a fix, `minor` for a
feature, removal, or behavior change, and `major` for a breaking change. Do not
batch those pull requests and do not wait a day between them. A missed release
is **due** once the notes have waited 7 days and **overdue** after 14 days:
`cargo xtask release-status` and the last lines of `cargo xtask ci` say so, and
`.github/workflows/release-due.yml` prepares a release PR when online
publication and CI checks pass. It never merges or publishes; the workflow must
be on `main` and Actions PR creation enabled.
Never move published tags or replace published assets; fix a bad release with
a new version. Offline status alone does not establish publication. Follow the [release guide](docs/releasing.md):
[Versioning](docs/releasing.md#versioning),
[When to release](docs/releasing.md#when-to-release) and
[Cut a release](docs/releasing.md#cut-a-release).
