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
branch ownership and worktree lifecycle. A finished checkout is removed only
by the rule in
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
Each worktree has its own build folder and dev slots, but two apps must not share a data
folder: give a test launch its own `SOVRA_DATA_DIR`. Follow [Launch and rebuild](#launch-and-rebuild) and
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

The first `cargo xtask build`, `dev`, `run` or `ci --full` in a checkout downloads the small model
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
file watcher, save-triggered rebuild, or automatic relaunch. Close the running
session and rerun the command after source changes. Do not start `cargo watch`
or a competing reload loop.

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

Each slot holds its own OS lock. Stop both windows before reclaiming the build cache.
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
builds use the OS keychain. Keys are not copied between stores.

Other workspace data normally shares the same app-data root. A development launch
is not automatically an isolated test workspace. To use one:

```sh
SOVRA_DATA_DIR=/absolute/path/to/sovra-test-data cargo xtask dev
```

The override is honored only in debug builds with `SOVRA_DEV=1`; the dev launcher
sets that flag. The `--second` slot ignores it. Keep test data and credentials outside the checkout. See
[Configuration](configuration.md) for storage paths and backup limitations.

## Shared development Mac

On the shared Mac, follow the `shared-mac` skill and the machine's agent rules.
Check memory and disk with `~/.agents/bin/heavy status`, then queue builds,
tests, benchmarks and launches, one heavy job per agent:

```sh
~/.agents/bin/heavy run --who codex:docs-check -- cargo xtask check-docs
```

All tests run locally through the harness built-in MCP server, including on this
machine. GitHub is not a fallback test path.

Use a name that identifies your tool and task. Do not bypass the queue or
remove another session's caches. Stop only the apps and background jobs
you started when finished. These machine-specific commands are not required
on an ordinary contributor's computer. All tests still run locally through the
harness built-in MCP server. GitHub is not a fallback test path.

## Checks

All tests run locally through the harness built-in MCP server. Launch with
`cargo xtask dev` so Development mode is on, then connect
`sovra --development-mcp` as described in [Development MCP](development-mcp.md).
GitHub is not a fallback test path. Test every case of a change in the
build you made: [Test the build you made](../AGENTS.md#test-the-build-you-made-all-agents).

| Command | Purpose |
| --- | --- |
| `cargo xtask ci` | Code checks for every change: formatting, layering, styles, docs, release files, dependencies and Clippy. Builds no app, plugin or test executable, runs no tests, and prints how long each step took |
| `sovra --development-mcp` | Test the running build through the harness built-in MCP server |
| `cargo xtask ci --full` | The code checks, then the `plugin.wasm` rebuild and every automated test. Run it before a release |
| `cargo xtask check-docs` | Documentation link and diagram checks |
| `cargo xtask check-deps` | Allowed crate dependencies and ownership |
| `cargo xtask check-styles` | Native styling boundaries |
| `cargo xtask fix` | Apply formatting and Clippy fixes; review the diff afterward |
| `cargo xtask fetch-embedder` | Download and verify the built-in search helper's model; needed for `sovra-embed`'s reference tests |
| `cargo nextest run -p <crate> <test name>` | Run the automated tests you changed; leave out the name for the whole crate |
| `cargo bench -p sovra-core --bench search` | Time the search hot paths; see [Performance](performance.md) |

For behavior changes, inspect and exercise the native app using the harness
built-in MCP server, as required by [AGENTS.md](../AGENTS.md). GitHub is not a
fallback test path. Installing a package on macOS, Windows, or Linux is a
separate check from those tests.

The desktop app's integration tests are modules of one executable,
`crates/sovra-app/tests/suite/`. Add a new file there as a module in `main.rs`: a file
directly under `tests/` links the whole app again. Run one module with
`cargo nextest run -p sovra-app -E 'test(/^two_computers::/)'`.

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

Local account creation accepts a name, optionally paired email/password, and
Google sign-in with a configured desktop OAuth client. **Continue as guest**
stores a session only, with no account. That visit cannot accept or end a
company decision. The runtime persists account/session records through
`MemoryStore`; passwords use Argon2id hashes.
Signing out clears the session without deleting the account or workspace data.
Local accounts are not separate encrypted data stores or company SSO.

Google client precedence is saved setup, startup environment, then build-time
values. See [Google](google.md). Sign-in persistence errors are logged rather
than propagated as failed sign-in events, so a successful visible sign-in does
not by itself guarantee the session survives restart.

Implementation: `sovra-core::auth`, `sovra-providers::auth`,
`sovra-runtime::auth`, and the store's auth-record adapter.

## Two Sovra computers on one machine

To test groups locally, launch `SOVRA_GROUP_REACH=local cargo xtask dev` in one
terminal and `SOVRA_GROUP_REACH=local cargo xtask dev --second` in another.
Start a group in one window and join from the other. Each has its own identity,
data and Development MCP endpoint.
It does not establish two-device Internet connectivity or production relay availability.
