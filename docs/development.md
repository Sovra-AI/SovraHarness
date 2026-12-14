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

The first `cargo xtask dev`, `run` or `ci` in a checkout downloads the small model
behind the built-in search helper (129 MB, pinned and SHA-256 checked, kept as a
32 MB file under `crates/sovra-embed/assets/model/`, never committed). With no
network the build goes on without it and says so; run
`cargo xtask fetch-embedder` later. A plain `cargo build` does not fetch it.

Setup installs the pinned check/test tools. `just` is optional and delegates to
xtask. The app needs no Node.js or Python runtime. Generated frontend builds and
optional evaluation scripts have separate prerequisites in their guides.
Packaging needs additional tools; see [Releasing](releasing.md).

## Launch and rebuild

`cargo xtask dev` builds and launches **once**, with `SOVRA_DEV=1`. On macOS it
creates a locally signed **Sovra Development.app** in `target/dev` and opens it
through LaunchServices. Microphone permission therefore belongs to Sovra
Development, separately from the installed app and your terminal. Its log is
`target/dev/app.log`, also forwarded to the launching terminal. Ctrl-C closes
the owned development app. There is no
file watcher, save-triggered rebuild, or automatic relaunch. Close the running
session and rerun the command after source changes. Do not start `cargo watch`
or a competing reload loop.

An OS-held lock at `target/dev/watch.lock` prevents concurrent dev sessions.
The operating system releases it when the owner exits; do not delete the file
to bypass a running session. Inspect build and runtime output in the launching
terminal. Daily application logs also live under the [app data root](configuration.md).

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
sets that flag. Keep test data and credentials outside the checkout. See
[Configuration](configuration.md) for storage paths and backup limitations.

## Shared development Mac

On the shared Mac, follow the `shared-mac` skill and the machine's agent rules.
Check memory and disk with `~/.agents/bin/heavy status`, then queue builds,
tests, benchmarks and launches, one heavy job per agent:

```sh
~/.agents/bin/heavy run --who codex:docs-check -- cargo xtask check-docs
~/.agents/bin/heavy run --who codex:full-gate -- cargo xtask ci
```

Use a name that identifies your tool and task. Do not bypass the queue or
remove another session's caches. Below 15 GiB free, arrange owner-approved
GitHub validation as described below. Stop only the apps and background jobs
you started when finished. These machine-specific commands are not required
on an ordinary contributor's computer.

## Checks

| Command | Purpose |
| --- | --- |
| `cargo xtask ci` | All required local gates |
| `cargo xtask check-docs` | Documentation link and diagram checks |
| `cargo xtask check-deps` | Allowed crate dependencies and ownership |
| `cargo xtask check-styles` | Native styling boundaries |
| `cargo xtask fix` | Apply formatting and Clippy fixes; review the diff afterward |
| `cargo xtask fetch-embedder` | Download and verify the built-in search helper's model; needed for `sovra-embed`'s reference tests |
| `cargo nextest run -p <crate>` | Test one crate |
| `cargo bench -p sovra-core --bench search` | Time the search hot paths; see [Performance](performance.md) |

When the owner approves moving the full gate off a resource-constrained development
machine, dispatch `ci.yml` with `full_gate=true` on the task branch. Its macOS job runs
`cargo xtask ci` with the existing `macos-ci` test profile; the companion Linux job
runs the multicast tests that hosted macOS cannot run. Native Development MCP
verification still happens on the running app.

For UI behavior changes, inspect and exercise the native app using Development
MCP as required by [AGENTS.md](../AGENTS.md). Headless tests complement that check.
A local pass does not prove macOS/Windows/Linux installer behavior; CI and release
verification have their own platform coverage.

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

Groups can be exercised with two isolated debug instances. The dev lock permits
one launcher, so use its built binary for the second instance:

1. Run `SOVRA_GROUP_REACH=local cargo xtask dev` for the first instance.
2. Launch a second instance from the same build with a separate data directory:

   ```sh
   SOVRA_DEV=1 SOVRA_GROUP_REACH=local \
   SOVRA_DATA_DIR=/absolute/path/to/sovra-second-data target/debug/sovra
   ```

   Adjust the binary path if using `CARGO_TARGET_DIR`; Windows uses `sovra.exe`.
3. Start a group in one instance and join it from the other.

Each instance has its own identity, data, and Development MCP endpoint. This
explicit multi-computer test is separate from the normal single-window workflow.
It does not establish two-device Internet connectivity or production relay availability.
