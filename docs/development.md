# Native development

Build and launch Sovra from a source checkout. Install Git and Rust through
rustup first; [rust-toolchain.toml](../rust-toolchain.toml) selects the toolchain.
Commands below run from the repository root. Environment-variable examples use
POSIX shell syntax; in PowerShell, set variables with `$env:NAME = "value"` before
running the command.

## Agent worktrees

Every coding agent edits in a separate Git worktree for its task, following
[AGENTS.md](../AGENTS.md#worktree-first-every-coding-environment). Keep that file
as the shared source for product philosophy, UX judgment, skills and shortcuts,
worktree policy, architecture, testing, commits and changelog requirements.
Crate-specific instructions stay in nested `AGENTS.md`
files. The small entry files below direct tools to those rules.

### Start in an isolated checkout

For **Codex desktop**, start the chat in **Worktree**, or use the supported
worktree creation/handoff for an existing chat. Verify the resulting path before
editing: the chat or editor can still point at the original checkout. A managed
worktree can use detached HEAD; it does not need a branch until you publish the
work. See [Codex worktrees](https://learn.chatgpt.com/docs/environments/git-worktrees).

For **Claude Code**, start a new task from the repository with:

```sh
claude --worktree my-task
```

When continuing a task, launch Claude inside that task's existing worktree.
This repository keeps its `CLAUDE.md` import for compatibility across versions.
See [Claude worktrees](https://code.claude.com/docs/en/common-workflows#run-parallel-sessions-with-worktrees).

For **Codex CLI, IDE agents and other tools**, use their worktree feature when
available, or create one with Git before starting the agent. From the primary
checkout, this example starts a new task from the remote `main`:

```sh
git status --short --branch
git worktree list
git fetch origin &&
  git worktree add -b chore/my-task ../SovraHarnessRust-my-task origin/main &&
  cd ../SovraHarnessRust-my-task &&
  codex
```

The chained commands stop if setup fails. Replace the final `codex` command with
your tool's launcher when using another environment.

Choose a unique path and branch for the task. `origin/main` must be the intended
base; fork contributors use the appropriate upstream remote, and existing tasks
continue their own branch. If a fetch fails, inspect the available local revision
and report which base you used. Do not force an occupied branch or reuse another
session's folder. Open the new folder as the editor workspace too; changing an
integrated terminal's directory does not redirect the editor's file tools.
Git's [worktree documentation](https://git-scm.com/docs/git-worktree) describes
branch ownership and worktree lifecycle.

### Remove the worktree once the PR is open

Finished work goes to `main` or an open PR. As soon as it is there, the agent
removes its own worktree with its `target/` build cache, its other build output
and the local branch, then ends with `ALL CLEAN AND SAFE TO DELETE`. The steps
and safety checks are in
[AGENTS.md](../AGENTS.md#clean-up-after-the-pr-opens). Shared caches, such as
the primary checkout's `target/` and `~/.cargo`, stay. To change the PR later,
fetch its branch into a new worktree and build again. Other sessions'
finished checkouts are removed only by the rule in
[AGENTS.md](../AGENTS.md#clean-finished-worktrees-and-branches).

### Verify before editing

Run the preflight commands in `AGENTS.md` from the actual task directory. The
absolute `--git-dir` and `--git-common-dir` paths must differ: the former belongs
to this linked worktree, while the latter is shared repository metadata. Equal
paths mean the primary checkout, even if it is on a topic branch. Inspect the
status and worktree list to confirm this task owns the checkout. A linked
worktree on `main` or `master` still needs its own topic branch before edits.

Use that verified path as the working directory for commands, edits and checks.
Read its instruction files again after changing worktrees. Keep unrelated local
changes where they are; a new Git worktree starts from a commit and does not
automatically carry uncommitted work. Do not copy secrets, local MCP descriptors
or credential stores. Fetch the built-in search model through xtask as usual.

Worktrees share Git refs and may share build caches, ports and application data.
They do not allow a second native dev session or cache cleanup while another
session is running. Follow [Launch and rebuild](#launch-and-rebuild) and
[Development data and credentials](#development-data-and-credentials).

### How coding environments load the shared rules

When a change adds, changes, or removes something a person can see or do, update
the guide they would read and delete the sentence that describes the old
behavior in the same change. The rule is
[Docs stay true to the code](../AGENTS.md#docs-stay-true-to-the-code-all-agents).
The steps are
[keep-docs-current](../.agents/skills/keep-docs-current/SKILL.md).

| Environment | Repository entry point | What to check |
| --- | --- | --- |
| Codex desktop, CLI and IDE | Root and scoped `AGENTS.md` | Start a fresh session after changing startup instructions; inspect any `AGENTS.override.md` that could replace them. [Codex instructions](https://learn.chatgpt.com/docs/agent-configuration/agents-md). |
| Claude Code | [CLAUDE.md](../CLAUDE.md) imports `@AGENTS.md` | Keep the import; read nested `AGENTS.md` files explicitly when they are not loaded. [Claude memory](https://code.claude.com/docs/en/memory#share-one-file-with-other-coding-tools). |
| Cursor / Grok Build | `AGENTS.md` and the always-applied [.cursor/rules/repository.mdc](../.cursor/rules/repository.mdc) entry | Keep the rule enabled. The entry points at shared policy instead of duplicating it. [Rules](https://cursor.com/docs/context/rules). |
| Gemini CLI | [GEMINI.md](../GEMINI.md) imports `@./AGENTS.md` | Use `/memory show` to inspect loaded instructions. Read nested `AGENTS.md` files explicitly. [Gemini context](https://geminicli.com/docs/cli/gemini-md/). |
| GitHub Copilot | [.github/copilot-instructions.md](../.github/copilot-instructions.md) directs it to `AGENTS.md`; some surfaces load `AGENTS.md` directly | Custom-instruction support differs by IDE and feature. Confirm repository instructions are enabled and the shared file is read. [Support matrix](https://docs.github.com/en/copilot/reference/custom-instructions-support). |
| OpenCode | `AGENTS.md` | Keep project instruction discovery enabled. [OpenCode instructions](https://opencode.ai/docs/instructions). |
| Antigravity | Root `AGENTS.md` | Read nested crate instructions explicitly; discovery below the workspace differs from Codex. [Antigravity rules](https://antigravity.google/docs/rules/). |
| Cline | `AGENTS.md` | Keep it enabled in the Rules panel. [Cline rules](https://docs.cline.bot/customization/cline-rules). |
| Windsurf / Devin Local | `AGENTS.md` | Confirm the shared file appears in the environment's loaded rules. [Customizations](https://docs.windsurf.com/windsurf/cascade/agents-md). |

For a different environment or an older version, configure its documented startup
instructions to read the repository's `AGENTS.md`, then open the task worktree.
Do not create another full copy of the engineering rules. If the environment
cannot load the file or target the worktree, resolve that before allowing edits.

### Scope and enforcement

These are repository instructions, not a machine-wide setting or filesystem
restriction. There is no single Markdown filename or configuration switch that
forces every coding tool to create a worktree. The file tells agents what to do;
the tool's worktree launcher and the Git preflight establish where they work.
An environment that ignores instructions needs its own enforced launcher or
write restrictions. This repository's existing post-edit hooks check edited
files; they do not enforce worktree isolation.

Keep the instruction files tracked so new worktrees inherit them. Existing
branches must incorporate the revision containing the rules, and sessions must
reload instructions before relying on changes. A new worktree based on an older
commit has that commit's older rules. Unmerged edits in one worktree do not
configure the primary checkout or other projects. Personal rules for other
repositories belong in each tool's supported user-level configuration.

## One-time setup

| Platform | Build prerequisites |
| --- | --- |
| Linux | Run `./scripts/install-linux-deps.sh` to install the native system packages |
| macOS | Install Xcode command-line tools |
| Windows | Install Visual Studio C++ build tools and Windows SDK; use the MSVC Rust target |

```sh
cargo xtask setup
cargo xtask dev
```

The first `cargo xtask build`, `dev`, `run` or `ci` in a checkout downloads the small model
behind the built-in search helper (129 MB, pinned and SHA-256 checked, kept as a
32 MB file under `crates/sovra-embed/assets/model/`, never committed). With no
network the build goes on without it and says so; run
`cargo xtask fetch-embedder` later. A plain `cargo build` does not fetch it.

Setup installs the pinned check/test tools. `just` is optional and delegates to
xtask. Development launches use Python and `uv` to prepare the
[sign-in plugin](advanced-sign-in.md). The app itself needs no Node.js or
Python runtime. Generated frontend builds and
optional evaluation scripts have separate prerequisites in their guides.
Packaging needs additional tools; see [Releasing](releasing.md).

## Build without launching

With `just` installed, run `just build` for the current OS, or use the recipe for
your machine:

| Platform | Command |
| --- | --- |
| macOS | `just build-mac` |
| Linux | `just build-linux` |
| Windows | `just build-windows` |

Each recipe builds the current checkout with the committed Cargo lockfile and
prints the executable's path. It normally lands at `target/release/sovra`
(`sovra.exe` on Windows). Add `--debug` to reuse the development build profile.
Without `just`, use `cargo xtask build native`. Each platform recipe runs on
that platform using its native toolchain. For an installer, use `cargo xtask dist`.

## Launch and rebuild

`just dev` (or `cargo xtask dev`) builds and launches **once**, with `SOVRA_DEV=1`. On macOS it
creates a locally signed **Sovra Development.app** in `target/dev` and opens it
through LaunchServices. Microphone permission therefore belongs to Sovra
Development, separately from the installed app and your terminal. Its log is
`target/dev/app.log`, also forwarded to the launching terminal. Ctrl-C closes
the owned development app. There is no
file watcher, save-triggered rebuild, or automatic relaunch. Rerun the command after
source changes. Do not start `cargo watch`
or a competing reload loop.

The top bar shows the agent’s session name beside the current page and the
tool that opened the window on the **Development mode** button. Click it to
see **Agent session**, the Sovra process ID, **Goal** and **What to test**.
**Done** returns to your work. **Settings** takes you to the controls for
turning off access.

For example, a Codex session named `WindowReview` launches this way.
On Chat, the bar shows **Chat · WindowReview** and **Development mode · Codex**.

```sh
SOVRA_DEV_AGENT=codex SOVRA_DEV_SESSION=WindowReview \
  SOVRA_DEV_GOAL='Show who opened Sovra.' \
  SOVRA_DEV_TEST='Check that the session name matches the top bar.' cargo xtask dev --second
```

The [launch instructions](../AGENTS.md#manual-development-launch-all-agents)
explain where to find the current session name in Claude Code, Codex, Grok
and Agy. The launcher supplies the name and both notes. Sovra displays up to
140 characters of each. Anyone viewing the window can see these details.
Leave out private information. If the session has no verified name, omit it.
The goal stays separate. Manual launches can omit all four variables.

Showing an existing window keeps the details from launch. A rename appears
on the next new launch with the updated name. Turning Development mode off
hides the session name and button. Release builds ignore all four variables
and retain direct access to Settings.

Closing the window leaves that build running while agents or other work run in it
([what carries on](coding-agents.md#close-the-window-and-agents-carry-on)).
When the earlier build is still running, `cargo xtask dev` builds nothing: it shows
that window and says that it is the earlier build. To start the new one, run
`cargo xtask dev --replace` (with `--second` for the second slot). It builds first, so
a compile error leaves the earlier build and its agents alone, then asks that copy to
save and stop, and starts the new one. It never stops a Sovra that this slot did not
start. An installed Sovra or another worktree's build on the same data is left running:
the command opens that Sovra's window, says which program it is, and ends.

On Linux and macOS, SIGTERM and SIGINT (Ctrl-C) save and stop Sovra in order, for at
most 45 seconds. Closing the terminal (SIGHUP) does not stop it. On macOS
`cargo xtask dev` passes on only Ctrl-C.

On Linux, start from a terminal in an active X11 or Wayland desktop session.
If tmux retained an old display after reconnecting or logging in, start a new
tmux session from that desktop and rerun `just dev`. If the display disconnects
while Sovra runs, reconnect to the desktop before launching it again. From a
headless shell, `just build-linux --debug` builds without opening a window.

To open a second development window, run `just dev --second` (or `cargo xtask dev --second`). Both windows
reuse the build cache. The second has its own persistent SovraHarnessSecondDevelopment
app-data directory, credentials, phone pairings and Development MCP endpoint. On macOS
its bundle and log live under `target/dev/second/`. Its **Copy connection command**
includes `--development-mcp --second`. Use that command to inspect the second window.

Each slot holds its own OS lock. Stop both copies before reclaiming the build cache.
The operating system releases it when the owner exits; do not delete the file
to bypass a running session. Inspect build and runtime output in the launching
terminal. A failed build leaves Cargo’s diagnostic visible and stops before launch. Daily application logs also live under the [app data root](configuration.md).

`cargo xtask run` starts a debug build without setting the development flag.
Development mode's automatic startup requires a debug build and `SOVRA_DEV=1`.
Ordinary launches start control off unless the flag was explicitly inherited;
release builds ignore it. Use [Development MCP](development-mcp.md) to attach a
client to the existing native window.

## Development data and credentials

A debug development launch stores connection keys in separate plaintext files
under `<app data>/dev-credentials/`, with owner-only permissions on Unix. Release
builds use the OS keychain. Keys are not copied between stores. `SOVRA_DEV=1`
also disables the OS-keychain auto-unlock option for opt-in local data
encryption so plaintext `dev-credentials/` is never used for vault keys.

Other workspace data normally shares the same app-data root. A development launch
is not automatically an isolated test workspace. To use one:

```sh
SOVRA_DATA_DIR=/absolute/path/to/sovra-test-data cargo xtask dev
```

The override is honored only in debug builds with `SOVRA_DEV=1`; the dev launcher
sets that flag. Keep test data and credentials outside the checkout. See
[Configuration](configuration.md) for storage paths and backup limitations.

## Shared development Mac

On the shared Mac, follow the `shared-mac` skill and the machine's agent rules.
Check memory and disk with `~/.agents/bin/heavy status`, then queue builds,
tests, benchmarks and launches, one heavy job per agent:

```sh
~/.agents/bin/heavy run --who codex:docs-check -- cargo xtask check-docs
```

Run the checks on the development machine before opening the PR. The merge
machine skips repeated checks for owner-tested desktop PRs.

Use a name that identifies your tool and task. Do not bypass the queue or
remove another session's caches. Stop only the apps and background jobs
you started when finished. These machine-specific commands are not required
on an ordinary contributor's computer. All tests still run locally through the
harness built-in MCP server.

## Checks

`cargo xtask ci` tests multicast setup failures, silent networks, direct
requests and joining by invitation. Run `cargo xtask check-nearby` separately
on a multicast-capable LAN to verify real announcements, hint filtering and
two-computer pairing. This needs nextest and local network permission. Both
fixtures must be found and pass. Report failed live checks separately.
Unfiltered `cargo nextest run --workspace --tests` runs both suites together.

Use the canonical path of the temporary home in session history tests.
The readers reject symlinks, including system aliases such as macOS `/var`.

All tests run locally through the harness built-in MCP server. Launch with
`cargo xtask dev` so Development mode is on, then connect
`sovra --development-mcp` as described in [Development MCP](development-mcp.md).

| Command | Purpose |
| --- | --- |
| `sovra --development-mcp` | Run all tests locally through the harness built-in MCP server |
| `cargo xtask check-docs` | Documentation link and diagram checks |
| `cargo xtask check-deps` | Allowed crate dependencies and ownership |
| `cargo xtask check-styles` | Native styling boundaries |
| `cargo xtask check-tests` | Every `tests/*.rs` file is a module of its crate's one test binary |
| `cargo xtask fix` | Apply formatting and Clippy fixes; review the diff afterward |
| `cargo xtask fetch-embedder` | Download and verify the built-in search helper's model; needed for `sovra-embed`'s reference tests |
| `cargo nextest run -p <crate>` | Test one crate |
| `cargo nextest run -p <crate> --test integration <file>::` | Run one integration-test file of `sovra-core`, `sovra-runtime`, `sovra-ui` or `sovra-app` |
| `cargo bench -p sovra-core --bench search` | Time the search hot paths; see [Performance](performance.md) |

For behavior changes, inspect and exercise the native app using the harness
built-in MCP server, as required by [AGENTS.md](../AGENTS.md). Installing a package on macOS, Windows, or Linux is a
separate check from those tests.

### One test binary per crate

`sovra-core`, `sovra-runtime`, `sovra-ui` and `sovra-app` set `autotests = false`
and build a single integration-test binary from `tests/integration.rs`; every
other `tests/*.rs` file is a module of it. Cargo used to link a separate
executable for each of those 46 files, each carrying the whole dependency graph
(80–220 MB apiece). Linking them dominated `cargo xtask ci` time and disk. A
new test file needs a `mod <name>;` line in `tests/integration.rs`;
`cargo xtask check-tests`, the edit hook and CI fail until it has one. Test
names now start with the file's module (`styling::…`, `two_computers::…`), so
`--exact` filters need that prefix.

### Lean gate and `--full`

Run `cargo xtask ci` on the development machine before opening a PR.
For an owner-tested PR use the [desktop PR handoff](../AGENTS.md#desktop-pr-handoff) first.
The development gate runs every check:
formatting, Clippy on every target (examples and benchmarks included), layering,
test layout, styles, docs, plugin, release, deny, shear and the tests. It builds
lean so it fits in under 10 GB of disk on a shared Mac:

- no incremental cache (`CARGO_INCREMENTAL=0`); a one-off build never reuses it,
  and it was most of what a test build added to `target/`;
- no debug info for Sovra's own crates. Dependencies are built without it anyway,
  so their artifacts are shared with `cargo xtask dev` instead of built twice;
- tests pass `--tests`, so the example programs are type-checked by Clippy but
  not linked.

The run ends with a line such as `disk: target/ 0.0 GB -> 8.1 GB (+8.1 GB); 9.4 GB
free`. `cargo xtask ci --full` is the complete gate: tests also link the
examples, and Sovra's crates keep their debug info and incremental cache. Run it
when a change touches examples or build settings and there is room on the disk.

## Monitoring the build cache

The dev launcher reports the effective Cargo target size, including
`CARGO_TARGET_DIR`, against an advisory 30 GiB budget. Set
`SOVRA_TARGET_BUDGET_GIB` to change the warning threshold. It does not clean
while building or automatically delete output.

Stop dev sessions and other Cargo commands before reclaiming cache:

```sh
cargo xtask clean-cache
cargo xtask clean-cache reclaim --dry-run
cargo xtask clean-cache reclaim
```

`just clear-cache` and `just free-cache` are aliases for reclaim. Inspect the
command's output before deleting caches. Optional `--cargo-home` also reclaims
recreatable registry/cache/source directories; it does not remove credentials or
installed Cargo binaries. Cache cleanup does not reset the app's data.

Build profiles live in [Cargo.toml](../Cargo.toml), and the job limit in
[.cargo/config.toml](../.cargo/config.toml). Different feature combinations and
profiles can produce additional dependency artifacts; do not clean after every edit.

## Sign-in integration status

Local account creation accepts a name, optionally paired email/password (with
live password-strength feedback and confirmation), optional opt-in local data
encryption (`SVE1`), and Google sign-in with a configured desktop OAuth client.
**Continue as guest** stores a session only, with no account. That visit cannot
accept or end a company decision. The runtime persists account/session records
through `MemoryStore`; passwords use Argon2id hashes, and local password
sign-in, password changes, account deletion, and vault unlock enforce
exponential backoff after 3 consecutive failed attempts
(`1s → 2s → 4s → 8s → 15s`). Native Google sign-in refuses to silently merge
into an existing local password account with the same email.

Signing out (explicitly from **Settings → Account & security**, replacing
one-click sidebar logout) clears the session and sensitive UI state without
deleting the account or workspace data. Startup does not load workspace data or
allow paired-phone remote control while locked or signed out. Local accounts
share one workspace profile per OS user and are not company SSO; opt-in local
data encryption (`SVE1`) encrypts the profile's covered stores at rest (see
[Login and local encryption](login-and-server-alpha.md)).

Google client precedence is saved setup, startup environment, then build-time
values. See [Google](google.md). Sign-in persistence errors are propagated as
failed sign-in events (only the guest fallback can continue for the current run
without persisting an account), and failed sign-ins do not wipe an active Alpha
stats server session.

Implementation: `sovra-core::auth`, `sovra-core::vault`, `sovra-providers::auth`,
`sovra-providers::vault`, `sovra-runtime::auth`, `sovra-runtime::vault`,
`sovra-store-surreal::encrypted`, and the store's auth-record adapter.

## Two Sovra computers on one machine

To test groups locally, launch `SOVRA_GROUP_REACH=local cargo xtask dev` in one
terminal and `SOVRA_GROUP_REACH=local cargo xtask dev --second` in another.
Start a group in one window and join from the other. Each has its own identity,
data and Development MCP endpoint.
It does not establish two-device Internet connectivity or production relay availability.

## PR setup and timing

Install all six skills from trusted Harness main on each computer with
`python3 scripts/install_pr_watchers.py` or `py -3 scripts/install_pr_watchers.py`
on Windows. Reopen the coding client. The installer links the managed copies
when supported and uses independent copies otherwise. It preserves an existing
custom do-pr skill. Rerun after updating main to refresh installed copies.
Append `--release-only` to refresh just sovra-release across the same clients.
No service starts during installation. The watchers use Python 3.9+, Git and
authenticated GitHub CLI. Run each from its matching clean main checkout.
iOS builds need a Mac with Xcode. Android PR builds need the Android SDK
and NDK, JDK 17+, the pinned Rust transport and Bash. Use Git for Windows
on Windows. In the reviewed Android checkout run `python3 scripts/pr-ci --preflight`
or `py -3 scripts/pr-ci --preflight` before queueing the single emulator build.

The watcher syncs main and checks GitHub immediately. While idle it uses
conditional requests every 30 seconds or slower when GitHub asks. It exits
on a single ready PR. The active coding agent follows the target repository’s
do-pr skill. Run `python3 scripts/pr_watch.py harness status` while paused
(substitute `android` or `ios` in that checkout) to see elapsed and remaining
seconds. The 30-minute target begins at pickup. Report any earlier waiting
time separately. A missed target never approves or discards a PR. After
cleanup, resume verifies the merge commit on both GitHub and local main and
reports time through verification before looking for another PR.

## Desktop builds for mobile PRs

Follow [Desktop dependency](../AGENTS.md#desktop-dependency). A mobile UI
change uses its own device checks. A running, verified main harness may serve
multiple authorized integration checks. Coordinate exclusive interaction and
preserve shared data. The phone repositories verify the published dependency
with `scripts/pr_dependency.py --verify -`. Build mobile before launching
a new long-running companion. Reuse one authorized build for both phones
when they require the same revision. A running dev launcher holds its queue
slot until the app closes.

## Timed local PR checks on a shared Mac

For an owner-tested PR, follow the [desktop handoff](../AGENTS.md#desktop-pr-handoff)
before requesting a build slot. A matching merge tree needs no repeat build,
CI or live run. When a version is due, review `scripts/pr-ci release LEVEL --dry-run`
and queue `scripts/pr-ci prepare-version LEVEL` in a clean, linked task worktree.
Choose patch, minor or major. Generation, check-release and check-docs share one
queue slot. The first failure stops the command. If the version is already
generated and checks are outstanding, use `scripts/pr-ci version-checks`.
Neither command commits or pushes. Follow [the source version guide](releasing.md)
for CI on new work and for site updates.

For new work or a changed integration in a reviewed, trusted checkout, queue `scripts/pr-ci` through
`~/.agents/bin/heavy run --who codex:desktop-ci -- scripts/pr-ci`.
It runs the complete lean gate. Formatting and repository checks precede
workspace compilation. Each step reports elapsed time even on failure.
Queue `scripts/pr-ci dev --second` separately for live verification.
Use the same wrapper for release-status, check-docs, check-release and
`scripts/pr-ci release patch|minor|major [--dry-run]`. These small tasks
share a separate `desktop-tools` cache so a live app cannot lock them out.
The shared Mac queue still applies. On Windows use `py -3 scripts/pr-ci`.
On Linux the caches live in the XDG cache directory, on Windows in local app data.

The wrapper uses Python 3 and reserves the same Cargo target for CI and dev
at `~/Library/Caches/Sovra/PR/desktop`. A busy lock fails immediately.
Use this directory exclusively through the wrapper. For a private cache set
an absolute CARGO_TARGET_DIR. Keep untrusted changes out of shared caches.
The wrapper defaults to four concurrent nextest processes. Set
`NEXTEST_TEST_THREADS` to adjust for host capacity. Running a search fixture
on every core at once can exceed its deadline.
The wrapper keeps lean profile settings consistent and always runs Cargo
against the current checkout. Do not reuse test results from an earlier tree.
