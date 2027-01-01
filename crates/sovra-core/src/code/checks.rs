//! The last test, build or lint run of a session, read from what Sovra already
//! has: the command a step ran and the tail of output it kept.
//!
//! [`detect`] says whether a command is such a run, from the program it starts and
//! not from a word it mentions. [`summary`] reads the counts a known tool prints
//! (`14 passed, 2 failed`), one small reader per tool family. [`last_check`] finds
//! the latest run in a conversation and says whether a file changed after it.
//! Nothing here runs anything or asks a model.

mod summary;

use serde::{Deserialize, Serialize};

use super::turns::{CallKind, CallState, CodeCall, CodeEntry, CodeTranscript};

pub use summary::{Reading, reading, summary};

/// What a command checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CheckKind {
    Test,
    Build,
    Lint,
}

impl CheckKind {
    /// The word for it beside its result.
    pub fn label(self) -> &'static str {
        match self {
            Self::Test => "Tests",
            Self::Build => "Build",
            Self::Lint => "Lint",
        }
    }

    /// A command that does several of these is named for the one that says most.
    fn weight(self) -> u8 {
        match self {
            Self::Test => 3,
            Self::Lint => 2,
            Self::Build => 1,
        }
    }
}

/// How deep `sh -c "…"` is followed.
const MAX_NESTING: usize = 2;
/// The most of a command the check line repeats.
const MAX_COMMAND_CHARS: usize = 60;
/// Said beside a check that ran before the session's last file change.
pub const STALE: &str = "Not run since the last edit";

/// Whether `command` is a test, build or lint run, from the program each part of
/// it starts. `cat tests/login.rs` and `git commit -m "fix cargo test"` are not.
pub fn detect(command: &str) -> Option<CheckKind> {
    detect_at(command, 0)
}

fn detect_at(command: &str, depth: usize) -> Option<CheckKind> {
    segments(command)
        .iter()
        .filter_map(|words| segment_kind(words, depth))
        .max_by_key(|kind| kind.weight())
}

/// One simple command: the words between `&&`, `;`, `|` and line ends.
fn segment_kind(words: &[String], depth: usize) -> Option<CheckKind> {
    let (name, args) = program(words)?;
    if matches!(name, "sh" | "bash" | "zsh" | "dash" | "fish") {
        if depth >= MAX_NESTING {
            return None;
        }
        // `bash -lc "cargo test"`: the script is the word after the flag with a `c`.
        let flag = args
            .iter()
            .position(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains('c'))?;
        return detect_at(args.get(flag + 1)?, depth + 1);
    }
    classify(name, args)
}

/// The program a simple command starts and its arguments, past what only sets
/// the scene: `FOO=1`, `sudo`, `env`, `npx`, `uv run`, `python -m`.
fn program(words: &[String]) -> Option<(&str, &[String])> {
    let mut rest = words;
    // Each pass drops at least one word, so this ends.
    loop {
        let (first, after) = rest.split_first()?;
        if is_assignment(first) {
            rest = after;
            continue;
        }
        let name = base_name(first);
        let next = after.first().map(String::as_str);
        rest = match (name, next) {
            (
                "sudo" | "time" | "nice" | "nohup" | "command" | "exec" | "env" | "caffeinate"
                | "npx" | "bunx" | "pnpx" | "dotenv" | "xvfb-run",
                _,
            ) => skip_flags(after),
            ("timeout", _) => skip_flags(after).get(1..)?,
            ("uv" | "poetry" | "pipenv" | "pdm" | "hatch" | "rye", Some("run"))
            | ("npm" | "pnpm" | "yarn" | "bun", Some("exec" | "dlx" | "x"))
            | ("bundle", Some("exec")) => skip_flags(after.get(1..)?),
            ("python" | "python3" | "py", Some("-m")) => after.get(1..)?,
            _ => return Some((name, after)),
        };
    }
}

fn skip_flags(words: &[String]) -> &[String] {
    let flags = words
        .iter()
        .take_while(|word| word.starts_with('-'))
        .count();
    &words[flags..]
}

/// `NAME=value` before a command.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `./node_modules/.bin/jest` → `jest`.
fn base_name(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".cmd"))
        .unwrap_or(name)
}

/// Switches that make a tool tell about itself or list what it would do, and
/// run nothing: `tsc --version`, `xcodebuild -list`, `pytest --collect-only`.
const ONLY_TELLS: [&str; 13] = [
    "--version",
    "-version",
    "-V",
    "--help",
    "-help",
    "-h",
    "--list",
    "-list",
    "--listTests",
    "-showBuildSettings",
    "--collect-only",
    "--co",
    "--init",
];

/// The command only asks a tool about itself. `-V` is "say more" to the two
/// tools named, which still run.
fn only_tells(name: &str, args: &[String]) -> bool {
    args.iter().any(|arg| {
        ONLY_TELLS.contains(&arg.as_str())
            && !(arg == "-V" && matches!(name, "ctest" | "mvn" | "mvnw"))
    })
}

fn classify(name: &str, args: &[String]) -> Option<CheckKind> {
    use CheckKind::{Build, Lint, Test};
    if only_tells(name, args) {
        return None;
    }
    // What is named, without the switches (`--release`) and cargo's `+nightly`.
    let named: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| !arg.starts_with('-') && !arg.starts_with('+') && !is_assignment(arg))
        .collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let first = named.first().copied();
    let second = named.get(1).copied();
    match name {
        "cargo" => match first? {
            "test" | "t" => Some(Test),
            "nextest" => matches!(second, Some("run" | "r")).then_some(Test),
            "clippy" => Some(Lint),
            "fmt" => has("--check").then_some(Lint),
            "build" | "b" | "check" | "c" => Some(Build),
            _ => None,
        },
        "npm" | "pnpm" | "yarn" | "bun" => match first? {
            "test" | "t" | "tst" => Some(Test),
            "run" | "run-script" => script(second?),
            "build" if name == "bun" => Some(Build),
            // `yarn lint`, `pnpm build`: a script named without `run`.
            other if name != "npm" => script(other),
            _ => None,
        },
        "pytest" | "py.test" | "tox" | "nox" | "unittest" | "jest" | "vitest" | "mocha" | "ava"
        | "jasmine" | "rspec" | "phpunit" | "pest" | "ctest" | "bats" | "elm-test" => Some(Test),
        "python" | "python3" | "py" => {
            // Django's `python manage.py test`.
            (first.is_some_and(|file| base_name(file) == "manage.py") && second == Some("test"))
                .then_some(Test)
        }
        "playwright" => (first? == "test").then_some(Test),
        "cypress" => (first? == "run").then_some(Test),
        "go" => match first? {
            "test" => Some(Test),
            "build" | "install" => Some(Build),
            "vet" => Some(Lint),
            _ => None,
        },
        "make" | "gmake" | "just" | "rake" | "task" => named
            .iter()
            .filter_map(|target| match *target {
                "check" | "spec" => Some(Test),
                "all" => Some(Build),
                other => script(other),
            })
            .max_by_key(|kind| kind.weight()),
        "swift" | "dotnet" | "bazel" | "buck2" | "stack" | "cabal" | "sbt" | "flutter" | "dart"
        | "mix" | "composer" | "zig" => match first? {
            "test" => Some(Test),
            "build" if name == "zig" && second == Some("test") => Some(Test),
            "build" | "compile" | "publish" => Some(Build),
            "analyze" | "credo" => Some(Lint),
            "format" if name == "dotnet" => has("--verify-no-changes").then_some(Lint),
            _ => None,
        },
        "xcodebuild" => Some(
            if named
                .iter()
                .any(|action| action.starts_with("test") || *action == "build-for-testing")
            {
                Test
            } else {
                Build
            },
        ),
        "gradle" | "gradlew" => named
            .iter()
            .filter_map(|task| gradle_task(task))
            .max_by_key(|kind| kind.weight()),
        "mvn" | "mvnw" => named
            .iter()
            .filter_map(|goal| match *goal {
                // Every phase from `test` on runs the tests.
                "test" | "verify" | "integration-test" | "package" | "install" => Some(Test),
                "compile" => Some(Build),
                _ => None,
            })
            .max_by_key(|kind| kind.weight()),
        "deno" => match first? {
            "test" => Some(Test),
            "lint" | "check" => Some(Lint),
            _ => None,
        },
        "cmake" => has("--build").then_some(Build),
        "tsc" | "vue-tsc" => Some(if has("--noEmit") { Lint } else { Build }),
        "ruff" => match first {
            // `ruff format` rewrites files; only `--check` is a check.
            Some("format") => (has("--check") || has("--diff")).then_some(Lint),
            _ => Some(Lint),
        },
        "biome" => matches!(first?, "check" | "lint" | "ci").then_some(Lint),
        "eslint" | "mypy" | "pyright" | "flake8" | "pylint" | "stylelint" | "shellcheck"
        | "golangci-lint" | "staticcheck" | "rubocop" | "swiftlint" | "ktlint" | "oxlint"
        | "svelte-check" | "phpstan" | "bandit" | "hadolint" | "markdownlint" | "yamllint" => {
            Some(Lint)
        }
        // Formatters change files unless told only to look.
        "prettier" | "black" | "isort" | "rustfmt" => {
            (has("--check") || has("--check-only")).then_some(Lint)
        }
        _ => None,
    }
}

/// What a package script or a make target does, from its name: `test:unit`,
/// `build`, `lint-fix`, `type-check`.
fn script(name: &str) -> Option<CheckKind> {
    let lower = name.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split([':', '-', '_', '.']).collect();
    let any = |words: &[&str]| parts.iter().any(|part| words.contains(part));
    let joined = parts.concat();
    if any(&["test", "tests", "spec", "e2e"]) {
        Some(CheckKind::Test)
    } else if any(&["lint", "eslint", "clippy", "tsc"])
        || joined.contains("typecheck")
        || joined.contains("checktypes")
    {
        Some(CheckKind::Lint)
    } else if any(&["build"]) {
        Some(CheckKind::Build)
    } else {
        None
    }
}

/// `:app:testDebugUnitTest`, `check`, `lintDebug`, `assembleRelease`.
fn gradle_task(task: &str) -> Option<CheckKind> {
    let name = task.rsplit(':').next().unwrap_or(task);
    if name == "check" || name.starts_with("test") || name.ends_with("Test") {
        Some(CheckKind::Test)
    } else if name.starts_with("lint") || name.starts_with("ktlint") || name.starts_with("detekt") {
        Some(CheckKind::Lint)
    } else if name == "build" || name.starts_with("assemble") || name.starts_with("compile") {
        Some(CheckKind::Build)
    } else {
        None
    }
}

/// The simple commands of a shell line, each as its words with the quotes taken
/// off. Enough of a shell's rules to tell the program a command starts from a
/// word inside a quoted message; nothing is expanded or run.
fn segments(command: &str) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    // Here-documents opened on this line: their text starts on the next.
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') if c == '\'' => quote = None,
            Some('\'') => word.get_or_insert_default().push(c),
            Some(_) => match c {
                '"' => quote = None,
                '\\' => {
                    if let Some(next) = chars.next() {
                        word.get_or_insert_default().push(next);
                    }
                }
                _ => word.get_or_insert_default().push(c),
            },
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    word.get_or_insert_default();
                }
                '\\' => match chars.next() {
                    // A line carried on.
                    Some('\n') | None => {}
                    Some(next) => word.get_or_insert_default().push(next),
                },
                '#' if word.is_none() => {
                    // A comment runs to the end of its line.
                    while chars.next_if(|next| *next != '\n').is_some() {}
                }
                // `2>&1` and `&>out` send output somewhere: not the end of a command.
                '>' => {
                    let word = word.get_or_insert_default();
                    word.push(c);
                    if let Some(and) = chars.next_if_eq(&'&') {
                        word.push(and);
                    }
                }
                '&' if chars.peek() == Some(&'>') => word.get_or_insert_default().push(c),
                '<' if chars.peek() == Some(&'<') => {
                    chars.next();
                    if chars.next_if_eq(&'<').is_some() {
                        // `<<< word` hands one word to the command: an argument.
                        word.get_or_insert_default().push_str("<<<");
                    } else {
                        words.extend(word.take());
                        heredocs.extend(Heredoc::opened(&mut chars));
                    }
                }
                '\n' | ';' | '|' | '&' | '(' | ')' => {
                    words.extend(word.take());
                    if !words.is_empty() {
                        all.push(std::mem::take(&mut words));
                    }
                    if c == '\n' {
                        // What a here-document holds is text for the command, not
                        // commands: `cat > ci.sh <<EOF` runs no `cargo test`.
                        for heredoc in heredocs.drain(..) {
                            heredoc.skip(&mut chars);
                        }
                    }
                }
                c if c.is_whitespace() => words.extend(word.take()),
                _ => word.get_or_insert_default().push(c),
            },
        }
    }
    words.extend(word);
    if !words.is_empty() {
        all.push(words);
    }
    all
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// `<<EOF` or `<<-EOF`: text for a command, up to a line that is only the word.
struct Heredoc {
    end: String,
    /// `<<-`: tabs before each line, the last included, do not count.
    tabs: bool,
}

impl Heredoc {
    /// Reads what follows `<<`: the word that ends the text, its quotes taken off.
    /// `None` when there is no word, which no shell accepts.
    fn opened(chars: &mut Chars<'_>) -> Option<Self> {
        let tabs = chars.next_if_eq(&'-').is_some();
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        let mut end = String::new();
        let mut quote: Option<char> = None;
        while let Some(c) = chars.peek().copied() {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() && matches!(c, '\'' | '"') {
                quote = Some(c);
            } else if quote.is_none()
                && (c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '<' | '>'))
            {
                break;
            } else if quote.is_none() && c == '\\' {
                chars.next();
                end.extend(chars.peek().copied());
            } else {
                end.push(c);
            }
            chars.next();
        }
        (!end.is_empty()).then_some(Self { end, tabs })
    }

    /// Passes over the text, its last line included; all that is left when the
    /// text is never ended.
    fn skip(&self, chars: &mut Chars<'_>) {
        loop {
            let mut line = String::new();
            let mut ended = false;
            for c in chars.by_ref() {
                if c == '\n' {
                    ended = true;
                    break;
                }
                line.push(c);
            }
            let line = line.strip_suffix('\r').unwrap_or(&line);
            let line = if self.tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if line == self.end || !ended {
                return;
            }
        }
    }
}

/// The last check a session ran, as its row says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckLine {
    pub kind: CheckKind,
    /// The command, on one line and not too long.
    pub command: String,
    /// `14 passed, 2 failed`, or `Ran cargo test · exit 0` when the output holds
    /// no counts Sovra can read.
    pub words: String,
    /// Whether it went well. A step that failed did not, whatever was counted.
    /// Otherwise the counts say; with no counts to read (`words` then says how
    /// the step ended) a step that ended well went well. `None` when the output
    /// was read and says neither, as when no test ran: that is not a pass.
    pub passed: Option<bool>,
    /// A step changed a file after it ([`STALE`]).
    pub stale: bool,
}

/// The latest test, build or lint command that ran to its end in `transcript`.
/// A command that was refused, declined or is still running is not a result.
pub fn last_check(transcript: &CodeTranscript) -> Option<CheckLine> {
    let mut edited_since = false;
    for entry in transcript.entries.iter().rev() {
        let CodeEntry::Call(call) = entry else {
            continue;
        };
        match (call.kind, call.state) {
            (CallKind::Change, CallState::Done) => edited_since = true,
            (CallKind::Command, CallState::Done | CallState::Failed) => {
                if let Some(line) = check_line(call, edited_since) {
                    return Some(line);
                }
            }
            _ => {}
        }
    }
    None
}

fn check_line(call: &CodeCall, stale: bool) -> Option<CheckLine> {
    let (kind, command) = command_in(&call.summary)?;
    let read = reading(kind, &call.output);
    let failed = call.state == CallState::Failed;
    // The step's own end wins over counts: tests can pass and the command still fail.
    let passed = match (failed, &read) {
        (true, _) => Some(false),
        (false, Some(read)) => read.passed,
        // Nothing to read: the step ending well is all there is to go by.
        (false, None) => Some(true),
    };
    let command = one_line(command);
    let words = read.map_or_else(
        || {
            let ended = call
                .result_hint()
                .unwrap_or_else(|| call.state.label().to_owned());
            format!("Ran {command} · {}", one_line(&ended))
        },
        |read| read.words,
    );
    Some(CheckLine {
        kind,
        command,
        words,
        passed,
        stale,
    })
}

/// The command a step's one-line summary holds, when it is a check: `Run cargo
/// test`, `Run in the background npm test`, `Run the tests: cargo test`, each
/// perhaps after a sub-helper's name (`Explore · `).
fn command_in(summary: &str) -> Option<(CheckKind, &str)> {
    let summary = match summary.split_once(" · ") {
        Some((helper, step)) if !helper.is_empty() && !helper.contains(' ') => step,
        _ => summary,
    };
    let command = summary
        .strip_prefix("Run in the background ")
        .or_else(|| summary.strip_prefix("Run "))
        .unwrap_or(summary);
    if let Some(kind) = detect(command) {
        return Some((kind, command));
    }
    // Sovra's own helper may say what the command is for first. Plain words only:
    // a colon inside a quoted message is not that.
    let (described, command) = summary.split_once(": ")?;
    let plain = !described.contains(['"', '\'', '`', '|', ';', '&', '$', '=', '/']);
    let kind = plain.then(|| detect(command)).flatten()?;
    Some((kind, command))
}

fn one_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(MAX_COMMAND_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
