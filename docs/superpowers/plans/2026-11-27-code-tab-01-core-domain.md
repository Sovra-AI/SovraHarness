# Code Tab Sub-plan 1: Core Domain

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the pure, unit-tested rules every later Code tab sub-plan depends on:
permission modes, project-relative path patterns, path confinement, the permission
decision, checkpoints for rewind, and the Code tab session state.

**Architecture:** A new `pub mod code` in `sovra-core` with one focused file per concept.
Nothing here does IO, spawns tasks or knows about GPUI. Command matching reuses the
terminal's parser and "always allow" rules (`sovra_core::terminal::{analyse, AllowRule,
TerminalPolicy}`) rather than writing a second shell parser. Protocol wiring
(`Command::Code` / `Event::Code`) is sub-plan 2; this plan only defines the types.

**Tech Stack:** Rust 1.99.1 (edition 2024), `serde` (already allowed in core). No new
dependencies: core may only use `blake3, serde, serde_json, sha2, thiserror,
async-trait, url` (`xtask/src/deps.rs`, `CORE_ALLOWED_EXTERNAL`).

**Roadmap:** [2026-11-27-code-tab-roadmap.md](2026-11-27-code-tab-roadmap.md)

---

## Ground rules for this plan

- Branch: `feat/code-tab` (see the roadmap's *Before sub-plan 1*).
- The `PostToolUse` hook runs rustfmt and clippy on every edit. Fix what it reports,
  never loosen lints. Clippy is `pedantic`; `unwrap()` is denied outside tests
  (`expect` is fine in tests).
- Tests live next to the code in `#[cfg(test)] mod tests`.
- Every commit starts with a gitmoji and updates `CHANGELOG.md` under `## [Unreleased]`.
  Task 1 adds the Code tab bullet; later tasks extend it.
- No co-author trailers on commits.

## File structure

| File | Responsibility |
|------|----------------|
| `crates/sovra-core/src/code/mod.rs` (create) | Module doc, re-exports, `CodeSessionSummary`, `CodeCommand`, `CodeEvent`, `CodeState` and its reducer |
| `crates/sovra-core/src/code/mode.rs` (create) | `PermissionMode`: order, labels, availability, next-mode cycling |
| `crates/sovra-core/src/code/glob.rs` (create) | `PathPattern`: project-relative glob (`*`, `?`, `**`) |
| `crates/sovra-core/src/code/path.rs` (create) | `ProjectPath` and `resolve`: lexical confinement to the project root |
| `crates/sovra-core/src/code/permissions.rs` (create) | `PermissionRule`, `RuleTarget`, `RuleEffect`, `ToolAction`, `CheckContext`, `Decision`, `decide` |
| `crates/sovra-core/src/code/checkpoints.rs` (create) | `Before`, `Checkpoint`, `CheckpointLog` |
| `crates/sovra-core/src/lib.rs` (modify) | `pub mod code;` |
| `CHANGELOG.md` (modify) | Unreleased entry |

---

### Task 1: Module skeleton and `PermissionMode`

**Files:**
- Create: `crates/sovra-core/src/code/mod.rs`
- Create: `crates/sovra-core/src/code/mode.rs`
- Modify: `crates/sovra-core/src/lib.rs` (after `pub mod chat_history;`, keeping alphabetical order: `pub mod code;` goes between `mod citations;` and `pub mod coding;`)
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Create the module root**

`crates/sovra-core/src/code/mod.rs`:

```rust
//! The developer Code tab: permission modes and rules, path confinement, checkpoints
//! and session state. Pure rules only; the runtime does the file, process and git IO,
//! and the UI renders. Unlike the rest of Sovra, the Code tab is for developers, so its
//! copy may use developer terms (diff, commit, worktree, sandbox).

mod mode;

pub use mode::PermissionMode;
```

- [ ] **Step 2: Register the module**

In `crates/sovra-core/src/lib.rs`, insert between `mod citations;` and `pub mod coding;`:

```rust
pub mod code;
```

- [ ] **Step 3: Write the failing tests**

`crates/sovra-core/src/code/mode.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::PermissionMode;

    #[test]
    fn bypass_is_only_available_with_a_sandbox() {
        assert!(!PermissionMode::Bypass.available(false));
        assert!(PermissionMode::Bypass.available(true));
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
        ] {
            assert!(mode.available(false), "{mode:?}");
        }
    }

    #[test]
    fn next_cycles_and_skips_bypass_without_a_sandbox() {
        assert_eq!(PermissionMode::Manual.next(false), PermissionMode::AcceptEdits);
        assert_eq!(PermissionMode::AcceptEdits.next(false), PermissionMode::Plan);
        assert_eq!(PermissionMode::Plan.next(false), PermissionMode::Auto);
        assert_eq!(PermissionMode::Auto.next(false), PermissionMode::Manual);
        assert_eq!(PermissionMode::Auto.next(true), PermissionMode::Bypass);
        assert_eq!(PermissionMode::Bypass.next(true), PermissionMode::Manual);
    }

    #[test]
    fn a_saved_bypass_session_reopens_in_manual_without_a_sandbox() {
        assert_eq!(PermissionMode::Bypass.effective(false), PermissionMode::Manual);
        assert_eq!(PermissionMode::Bypass.effective(true), PermissionMode::Bypass);
        assert_eq!(PermissionMode::Plan.effective(false), PermissionMode::Plan);
    }

    #[test]
    fn labels_match_the_mode_menu() {
        let labels: Vec<_> = PermissionMode::ALL.iter().map(|mode| mode.label()).collect();
        assert_eq!(
            labels,
            ["Manual", "Accept edits", "Plan", "Auto", "Bypass permissions"]
        );
    }
}
```

- [ ] **Step 4: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::mode`
Expected: FAIL to compile with `cannot find type PermissionMode in this scope`.

- [ ] **Step 5: Implement `PermissionMode`**

Put this above the `#[cfg(test)]` block in `crates/sovra-core/src/code/mode.rs`:

```rust
//! How much a Code session may do without asking.

use serde::{Deserialize, Serialize};

/// A Code session's baseline for permission checks. Rules refine it, and deny rules
/// apply in every mode. Ordered as the mode menu and the cycle shortcut show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PermissionMode {
    /// Asks before every edit and every command that isn't read-only.
    #[default]
    Manual,
    /// Applies edits inside the project without asking; changing commands still ask.
    AcceptEdits,
    /// Explores and proposes a plan. Edits are refused until the plan is approved.
    Plan,
    /// Edits and runs sandboxed commands without asking; risky or unsandboxed work asks.
    Auto,
    /// Never asks except for ask and deny rules. Only offered while the sandbox is active.
    Bypass,
}

impl PermissionMode {
    pub const ALL: [Self; 5] = [
        Self::Manual,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::Bypass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan",
            Self::Auto => "Auto",
            Self::Bypass => "Bypass permissions",
        }
    }

    /// Whether the mode may be chosen. Bypass without a sandbox would let commands
    /// touch the whole computer unasked.
    pub fn available(self, sandboxed: bool) -> bool {
        self != Self::Bypass || sandboxed
    }

    /// The mode a saved session actually runs in. A session saved in Bypass reopens
    /// in Manual when the sandbox is no longer active.
    pub fn effective(self, sandboxed: bool) -> Self {
        if self.available(sandboxed) {
            self
        } else {
            Self::Manual
        }
    }

    /// The next mode for the cycle shortcut, skipping modes that aren't available.
    pub fn next(self, sandboxed: bool) -> Self {
        let start = Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0);
        (1..=Self::ALL.len())
            .map(|step| Self::ALL[(start + step) % Self::ALL.len()])
            .find(|mode| mode.available(sandboxed))
            .unwrap_or(Self::Manual)
    }
}
```

- [ ] **Step 6: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code::mode`
Expected: PASS (4 tests).

- [ ] **Step 7: Add the changelog entry**

Under `## [Unreleased]` in `CHANGELOG.md`, in the `### Added` list (create the heading
if it is missing), add:

```markdown
- Code tab (in progress): developer permission modes (Manual, Accept edits, Plan, Auto,
  Bypass permissions; Bypass only while sandboxed).
```

- [ ] **Step 8: Commit**

```bash
git add crates/sovra-core/src/code/mod.rs crates/sovra-core/src/code/mode.rs crates/sovra-core/src/lib.rs CHANGELOG.md
git commit -m "✨ feat(code): add Code tab permission modes"
```

---

### Task 2: `PathPattern`, project-relative globs

**Files:**
- Create: `crates/sovra-core/src/code/glob.rs`
- Modify: `crates/sovra-core/src/code/mod.rs`
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**

`crates/sovra-core/src/code/glob.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::PathPattern;

    fn pattern(text: &str) -> PathPattern {
        PathPattern::new(text).expect("valid pattern")
    }

    #[test]
    fn star_stays_inside_one_folder() {
        let rust = pattern("src/*.rs");
        assert!(rust.matches("src/lib.rs"));
        assert!(!rust.matches("src/code/mod.rs"));
        assert!(!rust.matches("lib.rs"));
    }

    #[test]
    fn double_star_crosses_any_number_of_folders_including_none() {
        let env = pattern("**/*.env");
        assert!(env.matches(".env"));
        assert!(env.matches("config/prod/.env"));
        assert!(!env.matches("config/env.txt"));
        assert!(pattern("**").matches("any/depth/file.txt"));
    }

    #[test]
    fn question_mark_is_exactly_one_character() {
        let three = pattern("a?c");
        assert!(three.matches("abc"));
        assert!(!three.matches("ac"));
        assert!(!three.matches("abbc"));
    }

    #[test]
    fn rejects_absolute_parent_and_empty_patterns() {
        for bad in ["", "  ", "/etc/*", "../outside", "a//b", "src/../x"] {
            assert_eq!(PathPattern::new(bad), None, "{bad:?}");
        }
        assert_eq!(pattern("./src/**").as_str(), "src/**");
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::glob`
Expected: FAIL to compile (`file not found for module` until Step 3 registers it, then
`cannot find type PathPattern`).

- [ ] **Step 3: Register the module**

In `crates/sovra-core/src/code/mod.rs`, change the module list and re-exports to:

```rust
mod glob;
mod mode;

pub use glob::PathPattern;
pub use mode::PermissionMode;
```

- [ ] **Step 4: Implement `PathPattern`**

Above the tests in `crates/sovra-core/src/code/glob.rs`:

```rust
//! Project-relative path patterns for permission rules.

use serde::{Deserialize, Serialize};

/// A `/`-separated glob relative to the project root. `*` and `?` stay inside one
/// folder; a whole `**` segment matches any number of folders, including none. Patterns
/// can never name anything outside the project, so a rule can't widen confinement.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PathPattern(String);

impl PathPattern {
    /// A pattern from user text; `None` when empty, absolute, or using `..`.
    pub fn new(pattern: &str) -> Option<Self> {
        let trimmed = pattern.trim();
        let trimmed = trimmed.strip_prefix("./").unwrap_or(trimmed);
        let valid = !trimmed.is_empty()
            && !trimmed.starts_with('/')
            && trimmed
                .split('/')
                .all(|segment| !segment.is_empty() && segment != "..");
        valid.then(|| Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `relative` (a `/`-separated project-relative path) matches.
    pub fn matches(&self, relative: &str) -> bool {
        let pattern: Vec<&str> = self.0.split('/').collect();
        let path: Vec<&str> = relative.split('/').collect();
        segments_match(&pattern, &path)
    }
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((first, rest)) => path.split_first().is_some_and(|(segment, remaining)| {
            segment_matches(first, segment) && segments_match(rest, remaining)
        }),
    }
}

/// `*` and `?` matching inside one segment, by tracking which text prefixes the
/// pattern so far can match. Linear in pattern × text, no backtracking blow-up.
fn segment_matches(pattern: &str, text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let mut reachable = vec![false; text.len() + 1];
    reachable[0] = true;
    for symbol in pattern.chars() {
        let mut next = vec![false; text.len() + 1];
        for (at, _) in reachable.iter().enumerate().filter(|(_, hit)| **hit) {
            match symbol {
                '*' => next[at..].fill(true),
                '?' if at < text.len() => next[at + 1] = true,
                literal if text.get(at) == Some(&literal) => next[at + 1] = true,
                _ => {}
            }
        }
        reachable = next;
    }
    reachable[text.len()]
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code::glob`
Expected: PASS (4 tests).

- [ ] **Step 6: Extend the changelog bullet**

Append to the Code tab bullet in `CHANGELOG.md`: ` Path rules use project-relative globs (`*`, `?`, `**`).`

- [ ] **Step 7: Commit**

```bash
git add crates/sovra-core/src/code/glob.rs crates/sovra-core/src/code/mod.rs CHANGELOG.md
git commit -m "✨ feat(code): add project-relative path patterns"
```

---

### Task 3: `ProjectPath` and `resolve`, lexical confinement

**Files:**
- Create: `crates/sovra-core/src/code/path.rs`
- Modify: `crates/sovra-core/src/code/mod.rs`
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**

`crates/sovra-core/src/code/path.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::{ProjectPath, resolve};

    fn inside(path: &str) -> ProjectPath {
        ProjectPath::Inside(path.to_owned())
    }

    fn outside(path: &str) -> ProjectPath {
        ProjectPath::Outside(path.to_owned())
    }

    #[test]
    fn relative_paths_land_inside() {
        assert_eq!(resolve("/work/app", "src/main.rs"), inside("src/main.rs"));
    }

    #[test]
    fn dot_segments_are_normalised() {
        assert_eq!(resolve("/work/app", "./src/../Cargo.toml"), inside("Cargo.toml"));
        assert_eq!(resolve("/work/app", "."), inside(""));
    }

    #[test]
    fn escaping_with_parent_segments_is_outside() {
        assert_eq!(resolve("/work/app", "../secrets.txt"), outside("/work/secrets.txt"));
        assert_eq!(resolve("/work/app", "src/../../x"), outside("/work/x"));
    }

    #[test]
    fn absolute_paths_are_judged_against_the_root() {
        assert_eq!(resolve("/work/app", "/work/app/a.txt"), inside("a.txt"));
        assert_eq!(
            resolve("/work/app", "/work/application/a.txt"),
            outside("/work/application/a.txt")
        );
    }

    #[test]
    fn windows_paths_use_either_slash_and_any_drive_letter_case() {
        assert_eq!(
            resolve(r"C:\work\app", r"c:\work\app\src\lib.rs"),
            inside("src/lib.rs")
        );
        assert_eq!(resolve(r"C:\work\app", r"D:\other"), outside("d:/other"));
    }

    #[test]
    fn a_relative_root_puts_everything_outside() {
        assert_eq!(resolve("work/app", "a.txt"), outside("a.txt"));
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::path`
Expected: FAIL to compile (`cannot find type ProjectPath`).

- [ ] **Step 3: Register the module**

In `crates/sovra-core/src/code/mod.rs`:

```rust
mod glob;
mod mode;
mod path;

pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
```

- [ ] **Step 4: Implement `resolve`**

Above the tests in `crates/sovra-core/src/code/path.rs`:

```rust
//! Whether a path a tool names stays inside the project, judged without the disk.

/// Where a requested path lands relative to the project root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectPath {
    /// Inside the project, as a `/`-separated relative path (`""` is the root).
    Inside(String),
    /// Outside the project, as the normalised absolute path (or the raw request when
    /// the root itself isn't absolute).
    Outside(String),
}

/// Resolves `requested` (relative to `root`, or absolute) lexically. Symlinks are the
/// adapter's job: it canonicalises a path that exists and calls this again on the
/// result before acting, so a link can't smuggle an edit out of the project.
pub fn resolve(root: &str, requested: &str) -> ProjectPath {
    let Some(root) = Absolute::parse(root) else {
        // Fail closed: without an absolute root nothing counts as inside.
        return ProjectPath::Outside(requested.to_owned());
    };
    let requested = requested.replace('\\', "/");
    let target = Absolute::parse(&requested).unwrap_or_else(|| {
        let mut joined = root.clone();
        push_segments(&mut joined.segments, &requested);
        joined
    });
    if target.prefix == root.prefix && target.segments.starts_with(&root.segments) {
        ProjectPath::Inside(target.segments[root.segments.len()..].join("/"))
    } else {
        ProjectPath::Outside(format!("{}{}", target.prefix, target.segments.join("/")))
    }
}

/// A normalised absolute path: `/` or a lower-case `x:/` prefix, then segments.
#[derive(Debug, Clone)]
struct Absolute {
    prefix: String,
    segments: Vec<String>,
}

impl Absolute {
    fn parse(path: &str) -> Option<Self> {
        let path = path.replace('\\', "/");
        let (prefix, rest) = if let Some(rest) = path.strip_prefix('/') {
            ("/".to_owned(), rest)
        } else {
            let (letter, rest) = drive(&path)?;
            (format!("{}:/", letter.to_ascii_lowercase()), rest)
        };
        let mut segments = Vec::new();
        push_segments(&mut segments, rest);
        Some(Self { prefix, segments })
    }
}

/// `C:` or `C:/…`; returns the letter and what follows the drive.
fn drive(path: &str) -> Option<(char, &str)> {
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let is_drive = chars.next() == Some(':') && matches!(chars.next(), Some('/') | None);
    // The first two characters are ASCII, so byte index 2 is a char boundary.
    is_drive.then(|| (letter, &path[2..]))
}

fn push_segments(segments: &mut Vec<String>, rest: &str) {
    for segment in rest.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other.to_owned()),
        }
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code::path`
Expected: PASS (6 tests).

- [ ] **Step 6: Extend the changelog bullet**

Append: ` Paths outside the project folder are detected without touching the disk.`

- [ ] **Step 7: Commit**

```bash
git add crates/sovra-core/src/code/path.rs crates/sovra-core/src/code/mod.rs CHANGELOG.md
git commit -m "✨ feat(code): confine tool paths to the project folder"
```

---

### Task 4: Permission rules and `decide`

**Files:**
- Create: `crates/sovra-core/src/code/permissions.rs`
- Modify: `crates/sovra-core/src/code/mod.rs`
- Modify: `CHANGELOG.md`

Semantics, in order. These match Claude Code's documented precedence: deny rules win in
every mode, ask rules beat allow rules.

1. Any matching **deny** rule → `Deny(Rule)`.
2. An edit in **Plan** mode → `Deny(PlanMode)`.
3. Any matching **ask** rule → `Ask(Rule)`.
4. Any matching **allow** rule → `Allow`. A command needs every part covered, using the
   terminal's `TerminalPolicy::evaluate`.
5. Otherwise the **mode baseline**:
   - Reads inside the project are allowed.
   - Anything outside the project asks, in every mode.
   - Edits inside ask in Manual and are allowed in Accept edits, Auto and Bypass.
   - Read-only commands run.
   - Other commands ask in Manual, Accept edits and Plan. Auto and Bypass ask when
     unsandboxed, and Auto also asks for serious risks; otherwise they run.
   - Connected (MCP) tools that only read are allowed; changing ones ask unless in Bypass.
   - Network asks unless in Bypass.

An unreadable command (for example longer than `MAX_ANALYSED_COMMAND_BYTES`) can't be
checked against deny or ask rules, so whenever such rules exist it asks.

- [ ] **Step 1: Write the failing tests**

`crates/sovra-core/src/code/permissions.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::{
        AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
        ToolAction, decide,
    };
    use crate::code::{PathPattern, PermissionMode, ProjectPath};
    use crate::terminal::{AllowRule, HostOs, MAX_ANALYSED_COMMAND_BYTES};

    fn context(mode: PermissionMode) -> CheckContext {
        CheckContext {
            mode,
            sandboxed: true,
            os: HostOs::Linux,
        }
    }

    fn unsandboxed(mode: PermissionMode) -> CheckContext {
        CheckContext {
            sandboxed: false,
            ..context(mode)
        }
    }

    fn inside(path: &str) -> ProjectPath {
        ProjectPath::Inside(path.to_owned())
    }

    fn edit_rule(effect: RuleEffect, pattern: &str) -> PermissionRule {
        PermissionRule {
            effect,
            target: RuleTarget::Edit(PathPattern::new(pattern).expect("valid pattern")),
        }
    }

    fn command_rule(effect: RuleEffect, words: &[&str]) -> PermissionRule {
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        PermissionRule {
            effect,
            target: RuleTarget::Command(AllowRule::new(words).expect("words")),
        }
    }

    fn command(text: &str) -> ToolAction {
        ToolAction::Command {
            command: text.to_owned(),
        }
    }

    fn connected(tool: &str, read_only: bool) -> ToolAction {
        ToolAction::Connected {
            service_id: "pi-kitchen".to_owned(),
            tool: tool.to_owned(),
            read_only,
        }
    }

    #[test]
    fn reading_inside_the_project_never_asks() {
        for mode in PermissionMode::ALL {
            let action = ToolAction::Read(inside("src/lib.rs"));
            assert_eq!(decide(&[], &action, context(mode)), Decision::Allow, "{mode:?}");
        }
    }

    #[test]
    fn anything_outside_the_project_asks_in_every_mode() {
        let outside = || ProjectPath::Outside("/etc/hosts".to_owned());
        for mode in PermissionMode::ALL {
            assert_eq!(
                decide(&[], &ToolAction::Read(outside()), context(mode)),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Auto,
            PermissionMode::Bypass,
        ] {
            assert_eq!(
                decide(&[], &ToolAction::Edit(outside()), context(mode)),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn edits_follow_the_mode() {
        let action = ToolAction::Edit(inside("src/lib.rs"));
        let decision = |mode| decide(&[], &action, context(mode));
        assert_eq!(decision(PermissionMode::Manual), Decision::Ask(AskReason::Mode));
        assert_eq!(decision(PermissionMode::AcceptEdits), Decision::Allow);
        assert_eq!(decision(PermissionMode::Plan), Decision::Deny(DenyReason::PlanMode));
        assert_eq!(decision(PermissionMode::Auto), Decision::Allow);
        assert_eq!(decision(PermissionMode::Bypass), Decision::Allow);
    }

    #[test]
    fn deny_rules_win_in_every_mode() {
        let rules = [
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Deny, "**/.env"),
        ];
        for mode in PermissionMode::ALL {
            let action = ToolAction::Edit(inside("config/.env"));
            assert_eq!(
                decide(&rules, &action, context(mode)),
                Decision::Deny(DenyReason::Rule),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn ask_rules_beat_allow_rules_and_allow_rules_beat_the_mode() {
        let rules = [
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Ask, "Cargo.toml"),
        ];
        assert_eq!(
            decide(&rules, &ToolAction::Edit(inside("Cargo.toml")), context(PermissionMode::Bypass)),
            Decision::Ask(AskReason::Rule)
        );
        assert_eq!(
            decide(&rules, &ToolAction::Edit(inside("src/lib.rs")), context(PermissionMode::Manual)),
            Decision::Allow
        );
    }

    #[test]
    fn read_only_commands_run_without_asking() {
        for mode in PermissionMode::ALL {
            assert_eq!(decide(&[], &command("ls -la"), unsandboxed(mode)), Decision::Allow);
        }
    }

    #[test]
    fn changing_commands_ask_in_careful_modes() {
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
        ] {
            assert_eq!(
                decide(&[], &command("npm install"), context(mode)),
                Decision::Ask(AskReason::Mode),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn auto_runs_sandboxed_commands_but_asks_when_unsandboxed_or_risky() {
        assert_eq!(
            decide(&[], &command("npm install"), context(PermissionMode::Auto)),
            Decision::Allow
        );
        assert_eq!(
            decide(&[], &command("npm install"), unsandboxed(PermissionMode::Auto)),
            Decision::Ask(AskReason::Unsandboxed)
        );
        assert_eq!(
            decide(&[], &command("rm -rf build"), context(PermissionMode::Auto)),
            Decision::Ask(AskReason::Risky)
        );
        assert_eq!(
            decide(&[], &command("rm -rf build"), context(PermissionMode::Bypass)),
            Decision::Allow
        );
    }

    #[test]
    fn command_allow_rules_cover_longer_commands_with_the_same_first_words() {
        let rules = [command_rule(RuleEffect::Allow, &["npm", "test"])];
        assert_eq!(
            decide(&rules, &command("npm test --watch"), context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(
            decide(&rules, &command("npm install"), context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn a_denied_command_anywhere_in_a_chain_is_denied() {
        let rules = [command_rule(RuleEffect::Deny, &["git", "push"])];
        assert_eq!(
            decide(
                &rules,
                &command("git add . && git push origin main"),
                context(PermissionMode::Bypass)
            ),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn unreadable_commands_ask_when_deny_rules_exist() {
        let rules = [command_rule(RuleEffect::Deny, &["git", "push"])];
        let long = "x".repeat(MAX_ANALYSED_COMMAND_BYTES + 1);
        assert_eq!(
            decide(&rules, &command(&long), context(PermissionMode::Bypass)),
            Decision::Ask(AskReason::Rule)
        );
    }

    #[test]
    fn connected_tools_read_freely_and_ask_to_act() {
        assert_eq!(
            decide(&[], &connected("read_pin", true), context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(
            decide(&[], &connected("set_pin", false), context(PermissionMode::Auto)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&[], &connected("set_pin", false), context(PermissionMode::Bypass)),
            Decision::Allow
        );
        let allow_one = [PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: Some("set_pin".to_owned()),
            },
        }];
        assert_eq!(
            decide(&allow_one, &connected("set_pin", false), context(PermissionMode::Manual)),
            Decision::Allow
        );
        let deny_service = [PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: None,
            },
        }];
        assert_eq!(
            decide(&deny_service, &connected("read_pin", true), context(PermissionMode::Manual)),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn network_asks_unless_bypassed_or_allowed_per_host() {
        let action = ToolAction::Network {
            host: "crates.io".to_owned(),
        };
        assert_eq!(
            decide(&[], &action, context(PermissionMode::Auto)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(decide(&[], &action, context(PermissionMode::Bypass)), Decision::Allow);
        let rules = [PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Network {
                host: "crates.io".to_owned(),
            },
        }];
        assert_eq!(decide(&rules, &action, context(PermissionMode::Manual)), Decision::Allow);
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::permissions`
Expected: FAIL to compile (`cannot find function decide`).

- [ ] **Step 3: Register the module**

In `crates/sovra-core/src/code/mod.rs`:

```rust
mod glob;
mod mode;
mod path;
mod permissions;

pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
    ToolAction, decide,
};
```

- [ ] **Step 4: Implement `decide`**

Above the tests in `crates/sovra-core/src/code/permissions.rs`:

```rust
//! The permission check every Code tool call passes before it runs.

use serde::{Deserialize, Serialize};

use super::{PathPattern, PermissionMode, ProjectPath};
use crate::terminal::{
    AllowRule, AutoApproval, HostOs, Risk, SimpleCommand, TerminalPolicy, Verdict, analyse,
    program_name,
};

/// What a rule does when it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleEffect {
    Allow,
    Ask,
    Deny,
}

/// What a rule applies to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleTarget {
    Read(PathPattern),
    Edit(PathPattern),
    /// Commands by their first words, as the terminal's "always allow" rules match.
    Command(AllowRule),
    /// One tool of a connected service, or all of its tools when `tool` is `None`.
    Connected {
        service_id: String,
        tool: Option<String>,
    },
    /// Network access from sandboxed commands to one host.
    Network { host: String },
}

/// A saved permission rule. Order doesn't change the outcome: deny beats ask beats allow.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PermissionRule {
    pub effect: RuleEffect,
    pub target: RuleTarget,
}

/// Something the helper wants to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolAction {
    Read(ProjectPath),
    Edit(ProjectPath),
    Command {
        command: String,
    },
    Connected {
        service_id: String,
        tool: String,
        /// From the service's tool annotations; unannotated tools count as changing.
        read_only: bool,
    },
    Network {
        host: String,
    },
}

/// The session facts a check depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckContext {
    pub mode: PermissionMode,
    /// Whether the OS sandbox is active for this session's commands.
    pub sandboxed: bool,
    pub os: HostOs,
}

/// Why the person is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskReason {
    /// The permission mode asks for this kind of action.
    Mode,
    /// An ask rule matched, or a command was too unclear to check against the rules.
    Rule,
    /// The path is outside the project folder.
    OutsideProject,
    /// Commands would run without the OS sandbox.
    Unsandboxed,
    /// Auto mode found a serious risk (deleting files, admin rights, …).
    Risky,
}

/// Why the action is refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    Rule,
    /// Plan mode doesn't edit until the plan is approved.
    PlanMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask(AskReason),
    Deny(DenyReason),
}

/// Decides whether `action` runs now, asks first, or is refused.
pub fn decide(rules: &[PermissionRule], action: &ToolAction, context: CheckContext) -> Decision {
    let effects = matching_effects(rules, action, context.os);
    if effects.contains(&RuleEffect::Deny) {
        return Decision::Deny(DenyReason::Rule);
    }
    if matches!(action, ToolAction::Edit(_)) && context.mode == PermissionMode::Plan {
        return Decision::Deny(DenyReason::PlanMode);
    }
    if effects.contains(&RuleEffect::Ask) {
        return Decision::Ask(AskReason::Rule);
    }
    if effects.contains(&RuleEffect::Allow) {
        return Decision::Allow;
    }
    baseline(action, context)
}

fn matching_effects(rules: &[PermissionRule], action: &ToolAction, os: HostOs) -> Vec<RuleEffect> {
    match action {
        ToolAction::Command { command } => command_effects(rules, command, os),
        ToolAction::Read(path) | ToolAction::Edit(path) => {
            let ProjectPath::Inside(relative) = path else {
                // Patterns are project-relative, so nothing outside can match.
                return Vec::new();
            };
            rules
                .iter()
                .filter(|rule| match (&rule.target, action) {
                    (RuleTarget::Read(pattern), ToolAction::Read(_))
                    | (RuleTarget::Edit(pattern), ToolAction::Edit(_)) => pattern.matches(relative),
                    _ => false,
                })
                .map(|rule| rule.effect)
                .collect()
        }
        ToolAction::Connected {
            service_id, tool, ..
        } => rules
            .iter()
            .filter(|rule| {
                matches!(&rule.target, RuleTarget::Connected { service_id: id, tool: rule_tool }
                    if id == service_id && rule_tool.as_ref().is_none_or(|name| name == tool))
            })
            .map(|rule| rule.effect)
            .collect(),
        ToolAction::Network { host } => rules
            .iter()
            .filter(|rule| matches!(&rule.target, RuleTarget::Network { host: rule_host } if rule_host == host))
            .map(|rule| rule.effect)
            .collect(),
    }
}

fn command_effects(rules: &[PermissionRule], command: &str, os: HostOs) -> Vec<RuleEffect> {
    let analysis = analyse(command);
    let mut effects = Vec::new();
    let mut allow = Vec::new();
    for rule in rules {
        let RuleTarget::Command(words) = &rule.target else {
            continue;
        };
        match rule.effect {
            RuleEffect::Allow => allow.push(words.clone()),
            RuleEffect::Ask | RuleEffect::Deny if !analysis.is_clear() => {
                effects.push(RuleEffect::Ask);
            }
            effect @ (RuleEffect::Ask | RuleEffect::Deny) => {
                if analysis.commands.iter().any(|part| mentions(words, part, os)) {
                    effects.push(effect);
                }
            }
        }
    }
    if !allow.is_empty() {
        let policy = TerminalPolicy {
            enabled: true,
            rules: allow,
        };
        if matches!(policy.evaluate(command, os), Verdict::Run(AutoApproval::Rules(_))) {
            effects.push(RuleEffect::Allow);
        }
    }
    effects
}

/// Deny and ask rules match on words alone. Unlike "always allow" matching, they also
/// catch commands that would always ask, so `git push` can't slip past a deny rule.
fn mentions(rule: &AllowRule, command: &SimpleCommand, os: HostOs) -> bool {
    command.words.len() >= rule.words.len()
        && rule
            .words
            .iter()
            .zip(&command.words)
            .enumerate()
            .all(|(index, (expected, word))| {
                if index == 0 && os == HostOs::Windows {
                    program_name(expected) == program_name(&word.text)
                } else {
                    *expected == word.text
                }
            })
}

fn baseline(action: &ToolAction, context: CheckContext) -> Decision {
    let bypass = context.mode == PermissionMode::Bypass && context.sandboxed;
    match action {
        ToolAction::Read(ProjectPath::Inside(_)) => Decision::Allow,
        ToolAction::Read(ProjectPath::Outside(_)) | ToolAction::Edit(ProjectPath::Outside(_)) => {
            Decision::Ask(AskReason::OutsideProject)
        }
        ToolAction::Edit(ProjectPath::Inside(_)) => match context.mode {
            PermissionMode::Manual => Decision::Ask(AskReason::Mode),
            PermissionMode::Plan => Decision::Deny(DenyReason::PlanMode),
            PermissionMode::AcceptEdits | PermissionMode::Auto | PermissionMode::Bypass => {
                Decision::Allow
            }
        },
        ToolAction::Command { command } => command_baseline(command, context),
        ToolAction::Connected {
            read_only: true, ..
        } => Decision::Allow,
        ToolAction::Connected {
            read_only: false, ..
        }
        | ToolAction::Network { .. } => {
            if bypass {
                Decision::Allow
            } else {
                Decision::Ask(AskReason::Mode)
            }
        }
    }
}

fn command_baseline(command: &str, context: CheckContext) -> Decision {
    let policy = TerminalPolicy {
        enabled: true,
        rules: Vec::new(),
    };
    let prompt = match policy.evaluate(command, context.os) {
        Verdict::Run(_) => return Decision::Allow,
        Verdict::Ask(prompt) => prompt,
    };
    match context.mode {
        PermissionMode::Manual | PermissionMode::AcceptEdits | PermissionMode::Plan => {
            Decision::Ask(AskReason::Mode)
        }
        PermissionMode::Auto | PermissionMode::Bypass if !context.sandboxed => {
            Decision::Ask(AskReason::Unsandboxed)
        }
        PermissionMode::Auto if prompt.risks.iter().copied().any(Risk::is_serious) => {
            Decision::Ask(AskReason::Risky)
        }
        PermissionMode::Auto | PermissionMode::Bypass => Decision::Allow,
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code::permissions`
Expected: PASS (13 tests). If `npm install` or `ls -la` classify differently than
expected, read `crates/sovra-core/src/terminal/classify.rs` (`READ_ONLY`, `risks`) and
change the **test command** to one with the intended classification. Never change the
terminal classifier to fit this test.

- [ ] **Step 6: Extend the changelog bullet**

Append: ` Ordered allow/ask/deny rules for file reads and edits, commands, connected tools and network hosts; deny rules apply in every mode and anything outside the project asks.`

- [ ] **Step 7: Commit**

```bash
git add crates/sovra-core/src/code/permissions.rs crates/sovra-core/src/code/mod.rs CHANGELOG.md
git commit -m "✨ feat(code): add the Code tab permission check"
```

---

### Task 5: `CheckpointLog`, rewind planning

**Files:**
- Create: `crates/sovra-core/src/code/checkpoints.rs`
- Modify: `crates/sovra-core/src/code/mod.rs`
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**

`crates/sovra-core/src/code/checkpoints.rs`:

```rust
#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{Before, CheckpointLog};

    fn content(hash: &str) -> Before {
        Before::Content {
            hash: hash.to_owned(),
        }
    }

    #[test]
    fn only_the_first_edit_of_a_file_in_a_turn_is_kept() {
        let mut log = CheckpointLog::default();
        assert!(log.record(1, "a.rs", content("h1")));
        assert!(!log.record(1, "a.rs", content("h2")));
        assert_eq!(log.rewind_to(1), BTreeMap::from([("a.rs".to_owned(), content("h1"))]));
    }

    #[test]
    fn rewinding_restores_the_earliest_state_at_or_after_the_turn() {
        let mut log = CheckpointLog::default();
        log.record(1, "a.rs", content("h1"));
        log.record(2, "a.rs", content("h2"));
        log.record(2, "b.rs", Before::Missing);
        log.record(3, "c.rs", content("h3"));
        assert_eq!(
            log.rewind_to(2),
            BTreeMap::from([
                ("a.rs".to_owned(), content("h2")),
                ("b.rs".to_owned(), Before::Missing),
                ("c.rs".to_owned(), content("h3")),
            ])
        );
        assert_eq!(log.rewind_to(1)["a.rs"], content("h1"));
        assert!(log.rewind_to(4).is_empty());
    }

    #[test]
    fn truncate_forgets_rewound_turns() {
        let mut log = CheckpointLog::default();
        log.record(1, "a.rs", content("h1"));
        log.record(2, "a.rs", content("h2"));
        log.truncate(2);
        assert_eq!(log.turns().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn turns_stay_ordered_when_recorded_out_of_order() {
        let mut log = CheckpointLog::default();
        log.record(3, "a.rs", content("h3"));
        log.record(1, "a.rs", content("h1"));
        assert_eq!(log.turns().collect::<Vec<_>>(), [1, 3]);
        assert_eq!(log.rewind_to(1)["a.rs"], content("h1"));
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::checkpoints`
Expected: FAIL to compile (`cannot find type CheckpointLog`).

- [ ] **Step 3: Register the module**

In `crates/sovra-core/src/code/mod.rs`:

```rust
mod checkpoints;
mod glob;
mod mode;
mod path;
mod permissions;

pub use checkpoints::{Before, Checkpoint, CheckpointLog};
pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
    ToolAction, decide,
};
```

- [ ] **Step 4: Implement `CheckpointLog`**

Above the tests in `crates/sovra-core/src/code/checkpoints.rs`:

```rust
//! What rewind restores. The adapter stores file bytes by hash; this log only decides
//! which state each file returns to. Changes made by shell commands aren't recorded
//! here; sub-plan 6 snapshots the project before sandboxed commands run.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A file's state before the helper first changed it in a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Before {
    /// The file didn't exist; rewinding deletes it.
    Missing,
    /// The content's blake3 hash, a key into the adapter's snapshot store.
    Content { hash: String },
}

/// Every file first changed during one turn, keyed by project-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub turn: u32,
    pub files: BTreeMap<String, Before>,
}

/// Checkpoints ordered by turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointLog {
    checkpoints: Vec<Checkpoint>,
}

impl CheckpointLog {
    /// Records `path`'s state before an edit in `turn`. Only the first edit of a path
    /// in a turn counts, so a rewind returns to the start of that turn. Returns whether
    /// anything was recorded (the adapter only stores bytes when it was).
    pub fn record(&mut self, turn: u32, path: &str, before: Before) -> bool {
        let at = self.checkpoints.partition_point(|checkpoint| checkpoint.turn < turn);
        if self.checkpoints.get(at).is_none_or(|checkpoint| checkpoint.turn != turn) {
            self.checkpoints.insert(
                at,
                Checkpoint {
                    turn,
                    files: BTreeMap::new(),
                },
            );
        }
        let files = &mut self.checkpoints[at].files;
        if files.contains_key(path) {
            return false;
        }
        files.insert(path.to_owned(), before);
        true
    }

    /// What to restore so every file is as it was before `turn` began: for each path,
    /// the earliest state recorded at or after `turn`.
    pub fn rewind_to(&self, turn: u32) -> BTreeMap<String, Before> {
        let mut restore = BTreeMap::new();
        for checkpoint in self.checkpoints.iter().filter(|checkpoint| checkpoint.turn >= turn) {
            for (path, before) in &checkpoint.files {
                restore.entry(path.clone()).or_insert_with(|| before.clone());
            }
        }
        restore
    }

    /// Forgets `turn` and later, once a rewind to `turn` has been applied.
    pub fn truncate(&mut self, turn: u32) {
        self.checkpoints.retain(|checkpoint| checkpoint.turn < turn);
    }

    /// Turns that changed files, oldest first; the rewind menu lists these.
    pub fn turns(&self) -> impl Iterator<Item = u32> + '_ {
        self.checkpoints.iter().map(|checkpoint| checkpoint.turn)
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code::checkpoints`
Expected: PASS (4 tests).

- [ ] **Step 6: Extend the changelog bullet**

Append: ` Checkpoints record each file's state before the helper first changes it in a turn, so rewind can restore it.`

- [ ] **Step 7: Commit**

```bash
git add crates/sovra-core/src/code/checkpoints.rs crates/sovra-core/src/code/mod.rs CHANGELOG.md
git commit -m "✨ feat(code): plan rewinds from per-turn checkpoints"
```

---

### Task 6: Session types and the `CodeState` reducer

**Files:**
- Modify: `crates/sovra-core/src/code/mod.rs`
- Create: `crates/sovra-core/src/code/tests.rs`
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the failing tests**

`crates/sovra-core/src/code/tests.rs`:

```rust
use super::{CodeEvent, CodeSessionSummary, CodeState, PermissionMode};

fn session(id: &str, mode: PermissionMode) -> CodeSessionSummary {
    CodeSessionSummary {
        id: id.to_owned(),
        title: format!("Session {id}"),
        folder: format!("/work/{id}"),
        mode,
        archived: false,
    }
}

fn loaded(sessions: Vec<CodeSessionSummary>, sandboxed: bool) -> CodeState {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions,
        sandboxed,
    });
    state
}

#[test]
fn loading_activates_the_first_open_session() {
    let mut archived = session("a", PermissionMode::Manual);
    archived.archived = true;
    let state = loaded(vec![archived, session("b", PermissionMode::Manual)], true);
    assert!(state.loaded);
    assert_eq!(state.active.as_deref(), Some("b"));
}

#[test]
fn reloading_keeps_the_active_session_when_it_still_exists() {
    let mut state = loaded(
        vec![session("a", PermissionMode::Manual), session("b", PermissionMode::Manual)],
        true,
    );
    state.active = Some("b".to_owned());
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a", PermissionMode::Manual), session("b", PermissionMode::Manual)],
        sandboxed: true,
    });
    assert_eq!(state.active.as_deref(), Some("b"));
}

#[test]
fn a_bypass_session_drops_to_manual_when_the_sandbox_is_gone() {
    let state = loaded(vec![session("a", PermissionMode::Bypass)], false);
    assert_eq!(state.sessions[0].mode, PermissionMode::Manual);
}

#[test]
fn opening_puts_the_session_first_and_activates_it() {
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], true);
    state.apply(&CodeEvent::Opened(session("b", PermissionMode::Plan)));
    assert_eq!(state.sessions[0].id, "b");
    assert_eq!(state.active.as_deref(), Some("b"));
    state.apply(&CodeEvent::Opened(session("a", PermissionMode::Manual)));
    assert_eq!(state.sessions.len(), 2);
    assert_eq!(state.sessions[0].id, "a");
}

#[test]
fn mode_changes_apply_to_the_named_session_only() {
    let mut state = loaded(
        vec![session("a", PermissionMode::Manual), session("b", PermissionMode::Manual)],
        false,
    );
    state.apply(&CodeEvent::ModeChanged {
        session_id: "b".to_owned(),
        mode: PermissionMode::Plan,
    });
    assert_eq!(state.sessions[0].mode, PermissionMode::Manual);
    assert_eq!(state.sessions[1].mode, PermissionMode::Plan);
    state.apply(&CodeEvent::ModeChanged {
        session_id: "b".to_owned(),
        mode: PermissionMode::Bypass,
    });
    assert_eq!(state.sessions[1].mode, PermissionMode::Manual);
}

#[test]
fn archiving_the_active_session_moves_to_the_next_open_one() {
    let mut state = loaded(
        vec![session("a", PermissionMode::Manual), session("b", PermissionMode::Manual)],
        true,
    );
    assert_eq!(state.active.as_deref(), Some("a"));
    state.apply(&CodeEvent::Archived {
        session_id: "a".to_owned(),
    });
    assert!(state.sessions[0].archived);
    assert_eq!(state.active.as_deref(), Some("b"));
    state.apply(&CodeEvent::Archived {
        session_id: "b".to_owned(),
    });
    assert_eq!(state.active, None);
}

#[test]
fn errors_are_kept_until_the_next_successful_load() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Error("Couldn't read sessions".to_owned()));
    assert_eq!(state.error.as_deref(), Some("Couldn't read sessions"));
    state.apply(&CodeEvent::Loaded {
        sessions: Vec::new(),
        sandboxed: false,
    });
    assert_eq!(state.error, None);
}
```

At the bottom of `crates/sovra-core/src/code/mod.rs` add:

```rust
#[cfg(test)]
mod tests;
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo nextest run -p sovra-core code::tests`
Expected: FAIL to compile (`cannot find type CodeState in module super`).

- [ ] **Step 3: Implement the session types and reducer**

Replace `crates/sovra-core/src/code/mod.rs` with:

```rust
//! The developer Code tab: permission modes and rules, path confinement, checkpoints
//! and session state. Pure rules only; the runtime does the file, process and git IO,
//! and the UI renders. Unlike the rest of Sovra, the Code tab is for developers, so its
//! copy may use developer terms (diff, commit, worktree, sandbox).

mod checkpoints;
mod glob;
mod mode;
mod path;
mod permissions;

pub use checkpoints::{Before, Checkpoint, CheckpointLog};
pub use glob::PathPattern;
pub use mode::PermissionMode;
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
    ToolAction, decide,
};
use serde::{Deserialize, Serialize};

/// One Code session as the session sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSessionSummary {
    pub id: String,
    pub title: String,
    /// The project folder as an absolute path.
    pub folder: String,
    pub mode: PermissionMode,
    pub archived: bool,
}

/// Requests from the Code tab to the runtime. Wired into `Command` in sub-plan 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeCommand {
    Load,
    Open { folder: String },
    SetMode { session_id: String, mode: PermissionMode },
    Archive { session_id: String },
}

/// Runtime notifications for the Code tab. Wired into `Event` in sub-plan 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeEvent {
    Loaded {
        sessions: Vec<CodeSessionSummary>,
        /// Whether the OS sandbox is active on this computer.
        sandboxed: bool,
    },
    Opened(CodeSessionSummary),
    ModeChanged {
        session_id: String,
        mode: PermissionMode,
    },
    Archived {
        session_id: String,
    },
    Error(String),
}

/// The Code tab's sessions, folded from [`CodeEvent`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeState {
    /// Most recently opened first.
    pub sessions: Vec<CodeSessionSummary>,
    pub active: Option<String>,
    pub sandboxed: bool,
    pub loaded: bool,
    pub error: Option<String>,
}

impl CodeState {
    pub fn apply(&mut self, event: &CodeEvent) {
        match event {
            CodeEvent::Loaded {
                sessions,
                sandboxed,
            } => {
                self.sandboxed = *sandboxed;
                self.sessions = sessions
                    .iter()
                    .cloned()
                    .map(|mut session| {
                        session.mode = session.mode.effective(*sandboxed);
                        session
                    })
                    .collect();
                self.loaded = true;
                self.error = None;
                let keep = self
                    .active
                    .as_deref()
                    .is_some_and(|id| self.open_session(id).is_some());
                if !keep {
                    self.active = self.first_open();
                }
            }
            CodeEvent::Opened(session) => {
                self.sessions.retain(|existing| existing.id != session.id);
                let mut session = session.clone();
                session.mode = session.mode.effective(self.sandboxed);
                self.active = Some(session.id.clone());
                self.sessions.insert(0, session);
                self.error = None;
            }
            CodeEvent::ModeChanged { session_id, mode } => {
                let sandboxed = self.sandboxed;
                if let Some(session) = self.sessions.iter_mut().find(|session| session.id == *session_id) {
                    session.mode = mode.effective(sandboxed);
                }
            }
            CodeEvent::Archived { session_id } => {
                if let Some(session) = self.sessions.iter_mut().find(|session| session.id == *session_id) {
                    session.archived = true;
                }
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.active = self.first_open();
                }
            }
            CodeEvent::Error(message) => self.error = Some(message.clone()),
        }
    }

    /// The session the tab shows, when one is open.
    pub fn active_session(&self) -> Option<&CodeSessionSummary> {
        self.active.as_deref().and_then(|id| self.open_session(id))
    }

    fn open_session(&self, id: &str) -> Option<&CodeSessionSummary> {
        self.sessions
            .iter()
            .find(|session| session.id == id && !session.archived)
    }

    fn first_open(&self) -> Option<String> {
        self.sessions
            .iter()
            .find(|session| !session.archived)
            .map(|session| session.id.clone())
    }
}

#[cfg(test)]
mod tests;
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo nextest run -p sovra-core code`
Expected: PASS (all `code::` tests: 4 mode + 4 glob + 6 path + 13 permissions + 4 checkpoints + 7 state = 38).

- [ ] **Step 5: Extend the changelog bullet**

Append: ` Code sessions list, open, change mode and archive; a session saved in Bypass reopens in Manual when the sandbox isn't active.`

- [ ] **Step 6: Commit**

```bash
git add crates/sovra-core/src/code/mod.rs crates/sovra-core/src/code/tests.rs CHANGELOG.md
git commit -m "✨ feat(code): add Code tab session state"
```

---

### Task 7: Full gate

- [ ] **Step 1: Run every gate**

Run: `cargo xtask ci`
Expected: exits 0. `check-deps` passes because core gained no dependencies;
`cargo-shear` passes because nothing new was declared.

- [ ] **Step 2: If it fails, fix the code and re-run**

Report the exact failing output. Common cases:
- `unreachable_pub` on an item in a private submodule that isn't re-exported: re-export
  it from `code/mod.rs` or make it `pub(crate)`.
- A clippy pedantic finding: fix it as the lint suggests, without adding `#[allow]`.

- [ ] **Step 3: Commit any fixes**

```bash
git add -A crates/sovra-core CHANGELOG.md
git commit -m "🚨 fix(code): satisfy workspace lints for the Code tab domain"
```

Skip this step when Step 1 passed first time.

---

## Self-review (done while writing)

- **Spec coverage for this sub-plan:** modes (Task 1), path rules (Task 2), confinement
  (Task 3), deny > ask > allow with mode baselines, connected tools that read freely and
  ask to act, and per-host network rules (Task 4), checkpoints and rewind planning
  (Task 5), session list, mode and archive state (Task 6). Protocol wiring, persistence
  and UI are explicitly sub-plans 2–3.
- **Types used later:** `decide`, `ToolAction`, `CheckContext` (sub-plans 4, 6, 10, 12);
  `CheckpointLog`, `Before` (4, 5); `CodeCommand`, `CodeEvent`, `CodeState` (2, 3);
  `PermissionMode::{next, effective, label}` (3).
