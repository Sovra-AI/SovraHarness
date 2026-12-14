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

- **Definition of done:** all tests run locally through the harness built-in MCP
  server (Development mode, `sovra --development-mcp`,
  [Development MCP](docs/development-mcp.md)). GitHub is not a fallback test path.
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
  remove unused deps (cargo-shear fails the dependency check).
- **Secrets never land in the repo or logs.** Installed/release API keys use
  the OS keychain. Debug `SOVRA_DEV=1` uses separate owner-only development
  files outside the checkout; see [SECURITY.md](SECURITY.md).

## Branches, commits, and review

Several people work on this repository. Day-to-day work goes through pull
requests so local tests, the changelog, and review happen before `main` moves.
All tests run locally through the harness built-in MCP server. GitHub is not a
fallback test path.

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
   user-visible features, tabs, or commands change. A pull request needs that
   entry; add the `skip-changelog` label only for a docs-only change that has
   nothing to record. Skipping the changelog does not skip the version: every
   new merge should at least be a patch.
4. Open the pull request with `cargo xtask pr` (`--draft` for work in progress,
   `--skip-changelog` for a docs-only change with nothing to record). It checks
   for the changelog entry, pushes, and opens the pull request against `main`
   titled after the first commit. From a fork, open it on GitHub and fill in the
   template. Record the tests run locally through the harness built-in MCP server,
   and any failures.
5. Do not merge until those local tests have passed. GitHub is not a fallback
   test path. If GitHub reports a conflict, rebase and push again.

Do not force-push `main`. Do not commit to `main` on your laptop except for
an agreed hotfix; even then, run all tests locally through the harness built-in
MCP server first.

A new specialist, tool, or user-facing capability must be registered on the
**Skills** page (`crates/sovra-core/src/skills/builtin.rs`) with a
plain-English title, description, and example prompt.

## Tests

All tests run locally through the harness built-in MCP server. Launch the app
with `cargo xtask dev` so Development mode is on, then connect
`sovra --development-mcp` as described in
[Development MCP](docs/development-mcp.md). GitHub is not a fallback test path.
A change is not done until those local tests have run.

Dependabot opens weekly grouped pull requests for dependency patches, for
versions at least a week old. `gpui-kit` is ignored; bump it in a dedicated pull
request after reading that version's source. SurrealDB major versions are
ignored too: the move to 4.x is a migration with its own licence review.

## Merging

- Run all tests locally through the harness built-in MCP server before a merge.
  GitHub is not a fallback test path.
- Force pushes and deleting `main` stay blocked.
- The repository allows squash merges and deletes a branch once its pull request
  merges. Review is requested through `.github/CODEOWNERS`.
- Every new merge should at least be a patch. See [Releasing](#releasing).

## Releasing

A push to `main` that updates the downloadable executables carries `version` in
the root `Cargo.toml` above the version already published on the GitHub Release
and Velopack feed, and moves the waiting changelog entries (`changelog.d/` and **Unreleased**) under that
same version in the same change. The package version is a semantic version,
never the branch name `main`. The publish step release-builds the three
executables — macOS `sovra`, Windows `sovra.exe`, and Linux `sovra` — with
`cargo build --release --locked --package sovra-app`, and publishes them on
that existing feed. A matching `vX.Y.Z` tag publishes the same packages when the
tag equals that package version. Signing is skipped when its secrets are absent.
Installed copies find and offer the new version by themselves; see
[Notifications and updates](docs/notifications.md).
Do not publish the same version twice.

A release is its own commit, prepared by `cargo xtask release` (version,
lockfile and changelog together) and never by hand. Every new merge should at
least be a patch. The levels are:

- MAJOR (2): Incompatible or breaking changes.
- MINOR (4): New, backward-compatible features.
- PATCH (1): Backward-compatible bug fixes.

The numbers in parentheses are part of these rules. They are not step sizes, and
they are not an instruction to set the version to 2.4.1. Do not batch merges
into one version, and do not leave a merge on the previous version. A missed
release is **due** once the notes have waited 7 days and **overdue** after 14
days: `cargo xtask release-status` says so, and
`.github/workflows/release-due.yml` prepares a release pull request when online
publication checks pass. It never merges or publishes.
Never move published tags or replace published assets; fix a bad release with
a new version. Offline status alone does not establish publication. All tests
for the change run locally through the harness built-in MCP server before the
release commit. Follow the [release guide](docs/releasing.md):
[Versioning](docs/releasing.md#versioning),
[When to release](docs/releasing.md#when-to-release) and
[Cut a release](docs/releasing.md#cut-a-release).
