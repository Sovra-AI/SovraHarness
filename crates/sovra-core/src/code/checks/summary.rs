//! What a test, build or lint run printed, as a few words: one small reader per
//! tool family, each for the summary line that tool prints at its end. The output
//! is a bounded tail, so a reader counts what it can see and never guesses.

use super::CheckKind;

/// The counts read from a run's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// `14 passed, 2 failed`, `3 errors, 1 warning`, `no problems`.
    pub words: String,
    /// Whether the counts say it went well; `None` when they say nothing either way.
    pub passed: Option<bool>,
}

/// The few words for `output`, or `None` when no reader knows it.
pub fn summary(kind: CheckKind, output: &str) -> Option<String> {
    reading(kind, output).map(|read| read.words)
}

/// The words and whether they mean it went well.
pub fn reading(kind: CheckKind, output: &str) -> Option<Reading> {
    let lines = lines(output);
    let readers: &[Reader] = match kind {
        CheckKind::Test => &[
            cargo_test,
            nextest,
            jest,
            vitest,
            pytest,
            go_test,
            unittest,
            mocha,
            bun_test,
            tap,
            deno,
            xctest,
            swift_testing,
            gradle,
            maven,
            dotnet,
            rspec,
            phpunit,
            // Tests that never started because the code did not build.
            cargo_did_not_build,
        ],
        CheckKind::Build | CheckKind::Lint => &[
            cargo_problems,
            eslint,
            pyright,
            found_errors,
            no_issues,
            golangci,
        ],
    };
    readers.iter().find_map(|reader| reader(&lines))
}

type Reader = fn(&[Line]) -> Option<Reading>;

/// One line of output, without colours, and its words.
struct Line {
    text: String,
    words: Vec<String>,
}

impl Line {
    fn new(text: &str) -> Self {
        let words = text
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(c, ',' | ';' | '|' | '(' | ')' | '[' | ']' | '=' | ':')
            })
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            text: text.to_owned(),
            words,
        }
    }

    fn trimmed(&self) -> &str {
        self.text.trim()
    }

    /// The number written just before `label`: `14 passed`. The label alone
    /// (`FAILED. 14 passed; 1 failed`) is passed over.
    fn before(&self, label: &str) -> Option<usize> {
        self.words.windows(2).find_map(|pair| {
            pair[1]
                .trim_end_matches(['.', '!'])
                .eq_ignore_ascii_case(label)
                .then(|| number(&pair[0]))
                .flatten()
        })
    }

    /// The number written just after `label`: `Failures: 2`, `failures=2`.
    fn after(&self, label: &str) -> Option<usize> {
        self.words.windows(2).find_map(|pair| {
            pair[0]
                .eq_ignore_ascii_case(label)
                .then(|| number(pair[1].trim_end_matches('.')))
                .flatten()
        })
    }

    fn before_any(&self, labels: &[&str]) -> Option<usize> {
        labels.iter().find_map(|label| self.before(label))
    }

    fn word(&self, at: usize) -> Option<&str> {
        self.words.get(at).map(String::as_str)
    }
}

/// No run has more tests than this; a larger number is not a count, and keeping
/// to it means adding the counts of every line cannot overflow.
const MAX_COUNT: usize = 10_000_000;

fn number(word: &str) -> Option<usize> {
    word.parse().ok().filter(|count| *count <= MAX_COUNT)
}

/// The output's lines as a person reads them: no colour codes, and of a line a
/// progress bar redrew, only what it showed last.
fn lines(output: &str) -> Vec<Line> {
    without_escapes(output)
        .split('\n')
        .map(|line| {
            let line = line.trim_end_matches('\r');
            Line::new(line.rsplit('\r').next().unwrap_or(line))
        })
        .collect()
}

/// `text` without terminal escape sequences (colours, cursor moves, titles).
fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            // `ESC [ … letter`.
            Some('[') => {
                for next in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
            }
            // `ESC ] … BEL` or `ESC ] … ESC \`.
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            Some(_) | None => {}
        }
    }
    plain
}

#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    passed: usize,
    failed: usize,
    skipped: usize,
}

impl Tally {
    fn read(self) -> Reading {
        let mut parts = Vec::new();
        if self.passed > 0 || self.failed > 0 {
            parts.push(format!("{} passed", self.passed));
        }
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", self.skipped));
        }
        if self.passed == 0 && self.failed == 0 {
            parts.insert(0, "no tests ran".to_owned());
        }
        Reading {
            words: parts.join(", "),
            passed: (self.passed > 0 || self.failed > 0).then_some(self.failed == 0),
        }
    }

    /// From a total and what did not pass.
    fn of_total(total: usize, failed: usize, skipped: usize) -> Self {
        Self {
            passed: total.saturating_sub(failed).saturating_sub(skipped),
            failed,
            skipped,
        }
    }
}

fn problems(errors: usize, warnings: usize) -> Reading {
    let count = |n: usize, word: &str| {
        if n == 1 {
            format!("1 {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    let words = match (errors, warnings) {
        (0, 0) => "no problems".to_owned(),
        (errors, 0) => count(errors, "error"),
        (0, warnings) => count(warnings, "warning"),
        (errors, warnings) => format!("{}, {}", count(errors, "error"), count(warnings, "warning")),
    };
    Reading {
        words,
        passed: Some(errors == 0),
    }
}

/// The last line `want` holds for.
fn last(lines: &[Line], want: impl Fn(&Line) -> bool) -> Option<&Line> {
    lines.iter().rev().find(|line| want(line))
}

/// `test result: ok. 14 passed; 0 failed; 1 ignored; 0 measured; 3 filtered out;
/// finished in 0.52s`, once for every test program: added up.
fn cargo_test(lines: &[Line]) -> Option<Reading> {
    let mut tally = Tally::default();
    let mut seen = false;
    for line in lines {
        if !line.trimmed().starts_with("test result:") {
            continue;
        }
        seen = true;
        tally.passed += line.before("passed").unwrap_or(0);
        tally.failed += line.before("failed").unwrap_or(0);
        tally.skipped += line.before("ignored").unwrap_or(0);
    }
    seen.then(|| tally.read())
}

/// `Summary [ 0.052s] 14 tests run: 12 passed (1 flaky), 2 failed, 1 skipped`.
fn nextest(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.text.contains("tests run:") || line.text.contains("test run:")
    })?;
    let timed_out = line
        .words
        .windows(3)
        .find(|three| three[1] == "timed" && three[2] == "out")
        .and_then(|three| number(&three[0]))
        .unwrap_or(0);
    Some(
        Tally {
            passed: line.before("passed").unwrap_or(0),
            failed: line.before("failed").unwrap_or(0) + timed_out,
            skipped: line.before("skipped").unwrap_or(0),
        }
        .read(),
    )
}

/// `Tests:       2 failed, 1 skipped, 14 passed, 17 total`.
fn jest(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.trimmed().starts_with("Tests:") && line.before("total").is_some()
    })?;
    Some(
        Tally {
            passed: line.before("passed").unwrap_or(0),
            failed: line.before("failed").unwrap_or(0),
            skipped: line.before("skipped").unwrap_or(0) + line.before("todo").unwrap_or(0),
        }
        .read(),
    )
}

/// ` Tests  2 failed | 14 passed | 1 skipped (17)`; not the `Test Files` line.
fn vitest(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.word(0) == Some("Tests")
            && !line.trimmed().starts_with("Tests:")
            && (line.before("passed").is_some() || line.before("failed").is_some())
    })?;
    Some(
        Tally {
            passed: line.before("passed").unwrap_or(0),
            failed: line.before("failed").unwrap_or(0),
            skipped: line.before("skipped").unwrap_or(0) + line.before("todo").unwrap_or(0),
        }
        .read(),
    )
}

/// `==== 2 failed, 14 passed, 1 skipped, 3 warnings in 0.52s ====`, or the same
/// without the rule in quiet mode, or `no tests ran in 0.01s`.
fn pytest(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        let text = line
            .text
            .trim_matches(|c: char| c == '=' || c.is_whitespace());
        let counted = text.starts_with(|c: char| c.is_ascii_digit())
            && [
                "passed",
                "failed",
                "error",
                "errors",
                "skipped",
                "deselected",
            ]
            .iter()
            .any(|label| line.before(label).is_some());
        (counted || text.starts_with("no tests ran")) && ends_with_a_time(line)
    })?;
    Some(
        Tally {
            passed: line.before("passed").unwrap_or(0),
            failed: line.before("failed").unwrap_or(0)
                + line.before_any(&["errors", "error"]).unwrap_or(0),
            skipped: line.before("skipped").unwrap_or(0),
        }
        .read(),
    )
}

/// `… in 0.52s`, perhaps with `(0:01:02)` after it.
fn ends_with_a_time(line: &Line) -> bool {
    line.words.windows(2).any(|pair| {
        pair[0] == "in"
            && pair[1]
                .strip_suffix('s')
                .is_some_and(|number| number.parse::<f64>().is_ok())
    })
}

/// `go test`: with `-v` every test says `--- PASS:`; without it only the
/// packages are counted (`ok <package> 0.012s`, `FAIL <package> 0.5s`).
fn go_test(lines: &[Line]) -> Option<Reading> {
    let top = |mark: &str| {
        lines
            .iter()
            .filter(|line| line.text.starts_with(mark))
            .count()
    };
    let (passed, failed, skipped) = (top("--- PASS:"), top("--- FAIL:"), top("--- SKIP:"));
    let is_time = |word: &str| {
        word == "cached"
            || word
                .strip_suffix('s')
                .is_some_and(|number| number.parse::<f64>().is_ok())
    };
    let packages_ok = lines
        .iter()
        .filter(|line| {
            line.text.starts_with("ok")
                && line.word(0) == Some("ok")
                && line.word(2).is_some_and(is_time)
        })
        .count();
    let packages_failed = lines
        .iter()
        .filter(|line| {
            // `FAIL <package> 0.5s` and `FAIL <package> [build failed]`; not the
            // lone `FAIL` under them, and not another tool's `FAIL: name`.
            line.text
                .strip_prefix("FAIL")
                .is_some_and(|rest| rest.starts_with([' ', '\t']))
                && line
                    .word(2)
                    .is_some_and(|word| is_time(word) || matches!(word, "build" | "setup"))
        })
        .count();
    if passed > 0 {
        return Some(
            Tally {
                passed,
                failed,
                skipped,
            }
            .read(),
        );
    }
    if packages_ok + packages_failed == 0 {
        return None;
    }
    let packages = |n: usize| if n == 1 { "package" } else { "packages" };
    let words = if packages_failed > 0 {
        format!(
            "{packages_ok} {} passed, {packages_failed} failed",
            packages(packages_ok)
        )
    } else {
        format!("{packages_ok} {} passed", packages(packages_ok))
    };
    Some(Reading {
        words,
        passed: Some(packages_failed == 0),
    })
}

/// Python's `unittest`: `Ran 14 tests in 0.052s`, then `OK` or
/// `FAILED (failures=2, errors=1, skipped=1)`.
fn unittest(lines: &[Line]) -> Option<Reading> {
    let ran = last(lines, |line| {
        line.word(0) == Some("Ran")
            && matches!(line.word(2), Some("test" | "tests"))
            && line.word(3) == Some("in")
    })?;
    let total = ran.after("Ran")?;
    let end = last(lines, |line| {
        matches!(line.word(0), Some("OK" | "FAILED")) && line.text.starts_with(['O', 'F'])
    });
    let count = |label: &str| end.and_then(|line| line.after(label)).unwrap_or(0);
    Some(Tally::of_total(total, count("failures") + count("errors"), count("skipped")).read())
}

/// Mocha: `14 passing (52ms)`, `2 failing`, `1 pending`, each on its own line.
fn mocha(lines: &[Line]) -> Option<Reading> {
    let count = |label: &str| {
        last(lines, |line| {
            line.word(1) == Some(label) && line.word(0).is_some_and(|n| number(n).is_some())
        })
        .and_then(|line| line.before(label))
    };
    let (passing, failing) = (count("passing"), count("failing"));
    if passing.is_none() && failing.is_none() {
        return None;
    }
    Some(
        Tally {
            passed: passing.unwrap_or(0),
            failed: failing.unwrap_or(0),
            skipped: count("pending").unwrap_or(0),
        }
        .read(),
    )
}

/// Bun: ` 14 pass`, ` 2 fail`, ` 1 skip`, then `Ran 16 tests across 3 files.`
fn bun_test(lines: &[Line]) -> Option<Reading> {
    last(lines, |line| {
        line.word(0) == Some("Ran") && line.word(3) == Some("across")
    })?;
    let count = |label: &str| {
        last(lines, |line| {
            line.words.len() == 2 && line.word(1) == Some(label)
        })
        .and_then(|line| line.before(label))
        .unwrap_or(0)
    };
    Some(
        Tally {
            passed: count("pass"),
            failed: count("fail"),
            skipped: count("skip") + count("todo"),
        }
        .read(),
    )
}

/// Node's own runner and TAP: `# tests 16`, `# pass 14`, `# fail 2`,
/// `# skipped 1`, with `ℹ` for `#` in Node's default report.
fn tap(lines: &[Line]) -> Option<Reading> {
    let count = |label: &str| {
        last(lines, |line| {
            matches!(line.word(0), Some("#" | "ℹ")) && line.word(1) == Some(label)
        })
        .and_then(|line| line.after(label))
    };
    count("tests")?;
    Some(
        Tally {
            passed: count("pass")?,
            failed: count("fail").unwrap_or(0),
            skipped: count("skipped").or_else(|| count("skip")).unwrap_or(0),
        }
        .read(),
    )
}

/// Deno: `ok | 14 passed | 0 failed (52ms)`, `FAILED | 12 passed | 2 failed (1s)`.
fn deno(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        matches!(line.word(0), Some("ok" | "FAILED"))
            && line.text.contains(" | ")
            && line.before("passed").is_some()
            && line.before("failed").is_some()
    })?;
    Some(
        Tally {
            passed: line.before("passed").unwrap_or(0),
            failed: line.before("failed").unwrap_or(0),
            skipped: line.before("ignored").unwrap_or(0),
        }
        .read(),
    )
}

/// `XCTest`: `Executed 14 tests, with 1 test skipped and 2 failures (0 unexpected)
/// in 0.5 (0.6) seconds`. The last such line is the one for everything.
fn xctest(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.word(0) == Some("Executed") && line.text.contains(" with ")
    })?;
    let total = line.after("Executed")?;
    let failed = line.before_any(&["failures", "failure"])?;
    let skipped = line
        .words
        .windows(3)
        .find(|three| three[2] == "skipped")
        .and_then(|three| number(&three[0]))
        .unwrap_or(0);
    Some(Tally::of_total(total, failed, skipped).read())
}

/// Swift Testing: `Test run with 14 tests passed after 0.5 seconds.`, or
/// `… failed after 0.5 seconds with 2 issues.`, which does not say how many failed.
fn swift_testing(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| line.text.contains("Test run with "))?;
    let total = line.after("with")?;
    if line.before_any(&["tests", "test"]) == Some(total) && line.text.contains(" passed ") {
        return Some(Tally::of_total(total, 0, 0).read());
    }
    let issues = line.before_any(&["issues", "issue"])?;
    let count = |n: usize, word: &str| {
        if n == 1 {
            format!("1 {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    Some(Reading {
        words: format!("{} ran, {}", count(total, "test"), count(issues, "problem")),
        passed: Some(false),
    })
}

/// Gradle: `14 tests completed, 2 failed, 1 skipped`. It prints this only when a
/// test failed.
fn gradle(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| line.text.contains("tests completed"))?;
    let total = line.before("tests")?;
    Some(
        Tally::of_total(
            total,
            line.before("failed").unwrap_or(0),
            line.before("skipped").unwrap_or(0),
        )
        .read(),
    )
}

/// Maven: `Tests run: 14, Failures: 2, Errors: 0, Skipped: 1`. The last such
/// line is the one under `Results:`.
fn maven(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.text.contains("Tests run:") && line.text.contains("Failures:")
    })?;
    let total = line.after("run")?;
    Some(
        Tally::of_total(
            total,
            line.after("Failures").unwrap_or(0) + line.after("Errors").unwrap_or(0),
            line.after("Skipped").unwrap_or(0),
        )
        .read(),
    )
}

/// `dotnet test`: `Passed!  - Failed: 0, Passed: 14, Skipped: 1, Total: 15`, once
/// for every test project: added up.
fn dotnet(lines: &[Line]) -> Option<Reading> {
    let mut tally = Tally::default();
    let mut seen = false;
    for line in lines {
        if !(line.text.contains("Failed:") && line.text.contains("Total:")) {
            continue;
        }
        seen = true;
        tally.passed += line.after("Passed").unwrap_or(0);
        tally.failed += line.after("Failed").unwrap_or(0);
        tally.skipped += line.after("Skipped").unwrap_or(0);
    }
    seen.then(|| tally.read())
}

/// `RSpec`: `14 examples, 2 failures, 1 pending`.
fn rspec(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.before_any(&["examples", "example"]).is_some()
            && line.before_any(&["failures", "failure"]).is_some()
    })?;
    Some(
        Tally::of_total(
            line.before_any(&["examples", "example"])?,
            line.before_any(&["failures", "failure"])?,
            line.before("pending").unwrap_or(0),
        )
        .read(),
    )
}

/// `PHPUnit`: `OK (14 tests, 30 assertions)`, or
/// `Tests: 14, Assertions: 30, Failures: 2, Skipped: 1.`
fn phpunit(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.before("assertions").is_some() || line.after("Assertions").is_some()
    })?;
    if line.word(0) == Some("OK") {
        return Some(Tally::of_total(line.before_any(&["tests", "test"])?, 0, 0).read());
    }
    Some(
        Tally::of_total(
            line.after("Tests")?,
            line.after("Failures").unwrap_or(0) + line.after("Errors").unwrap_or(0),
            line.after("Skipped").unwrap_or(0) + line.after("Incomplete").unwrap_or(0),
        )
        .read(),
    )
}

/// What cargo says of a build: its errors and warnings for every crate, added up.
/// `None` when nothing in the output is cargo's.
fn cargo_counts(lines: &[Line]) -> Option<(usize, usize)> {
    let (mut errors, mut warnings, mut seen) = (0, 0, false);
    for line in lines {
        let text = line.trimmed();
        if text.starts_with("error: could not compile") {
            seen = true;
            // `due to 3 previous errors; 2 warnings emitted`, or `due to previous
            // error` from an older cargo. The warnings have their own line.
            errors += line.before("previous").unwrap_or(1).max(1);
        } else if text.starts_with("warning:") && text.contains(" generated ") {
            seen = true;
            warnings += line.before_any(&["warnings", "warning"]).unwrap_or(0);
        } else if text.starts_with("Finished ") && text.contains(" in ") {
            // Built with nothing to say.
            seen = true;
        }
    }
    seen.then_some((errors, warnings))
}

fn cargo_problems(lines: &[Line]) -> Option<Reading> {
    let (errors, warnings) = cargo_counts(lines)?;
    Some(problems(errors, warnings))
}

fn cargo_did_not_build(lines: &[Line]) -> Option<Reading> {
    let (errors, _) = cargo_counts(lines)?;
    (errors > 0).then(|| Reading {
        words: format!("did not build: {}", problems(errors, 0).words),
        passed: Some(false),
    })
}

/// `ESLint`: `✖ 5 problems (3 errors, 2 warnings)`.
fn eslint(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.before_any(&["problems", "problem"]).is_some()
            && line.before_any(&["errors", "error"]).is_some()
    })?;
    Some(problems(
        line.before_any(&["errors", "error"])?,
        line.before_any(&["warnings", "warning"]).unwrap_or(0),
    ))
}

/// Pyright: `3 errors, 1 warning, 0 informations`.
fn pyright(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.before_any(&["informations", "information"]).is_some()
    })?;
    Some(problems(
        line.before_any(&["errors", "error"])?,
        line.before_any(&["warnings", "warning"]).unwrap_or(0),
    ))
}

/// `Found 3 errors in 2 files.` (tsc, mypy), `Found 3 errors.` (ruff, Biome).
fn found_errors(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.word(0) == Some("Found") && line.word(2).is_some_and(|word| word.starts_with("error"))
    })?;
    Some(problems(line.after("Found")?, 0))
}

/// `Success: no issues found in 10 source files` (mypy), `All checks passed!`
/// (ruff), `0 errors, 0 warnings` is read by the tools' own readers.
fn no_issues(lines: &[Line]) -> Option<Reading> {
    last(lines, |line| {
        let text = line.trimmed();
        text.starts_with("Success: no issues found") || text == "All checks passed!"
    })
    .map(|_| problems(0, 0))
}

/// `golangci-lint`: `3 issues:`.
fn golangci(lines: &[Line]) -> Option<Reading> {
    let line = last(lines, |line| {
        line.words.len() == 2 && matches!(line.word(1), Some("issues" | "issue"))
    })?;
    let issues = line.before_any(&["issues", "issue"])?;
    Some(Reading {
        words: if issues == 1 {
            "1 problem".to_owned()
        } else {
            format!("{issues} problems")
        },
        passed: Some(issues == 0),
    })
}
