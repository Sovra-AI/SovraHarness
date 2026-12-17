//! Source versioning. One place computes the next semantic version and keeps
//! Cargo, README and changelog metadata together. The policy is in `docs/releasing.md`.

use std::fmt;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail, ensure};

mod watch;
pub(crate) use watch::watch;

/// Retained for the dormant online release watcher.
const DUE_AFTER_DAYS: i64 = 7;
/// Retained for the dormant online release watcher.
const OVERDUE_AFTER_DAYS: i64 = 14;

const REPOSITORY: &str = "https://github.com/Sovra-AI/SovraHarness";
const UNRELEASED: &str = "## [Unreleased]";
const UNRELEASED_LINK: &str = "[Unreleased]: ";
/// Entries can also wait here, one file per change, so changes never edit
/// the same lines of `CHANGELOG.md` and never conflict over it. `release` folds
/// them under the new version and removes the files in the same commit.
const FRAGMENTS: &str = "changelog.d";
/// The folder's own explanation, which is never an entry.
const FRAGMENTS_README: &str = "README.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    /// Plain `X.Y.Z` only: the installers and update feeds carry no pre-release
    /// or build suffix.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut next = || {
            let part = parts.next()?;
            let plain = !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            plain.then(|| part.parse().ok()).flatten()
        };
        let version = Self {
            major: next()?,
            minor: next()?,
            patch: next()?,
        };
        parts.next().is_none().then_some(version)
    }

    fn bump(self, level: Level) -> Self {
        match level {
            Level::Patch => Self {
                patch: self.patch + 1,
                ..self
            },
            Level::Minor => Self {
                minor: self.minor + 1,
                patch: 0,
                ..self
            },
            Level::Major => Self {
                major: self.major + 1,
                minor: 0,
                patch: 0,
            },
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Patch,
    Minor,
    Major,
}

impl Level {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "patch" => Some(Self::Patch),
            "minor" => Some(Self::Minor),
            "major" => Some(Self::Major),
            _ => None,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Patch => "patch",
            Self::Minor => "minor",
            Self::Major => "major",
        }
    }
}

/// A calendar day in UTC, which is also how GitHub dates a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    year: i64,
    month: i64,
    day: i64,
}

impl Date {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let mut next = |width: usize| {
            let part = parts.next()?;
            (part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<i64>().ok())
                .flatten()
        };
        let date = Self {
            year: next(4)?,
            month: next(2)?,
            day: next(2)?,
        };
        // A day that does not exist (2026-02-31) does not survive the round trip.
        (parts.next().is_none() && Self::from_days(date.days()) == date).then_some(date)
    }

    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    const fn days(self) -> i64 {
        let year = if self.month <= 2 {
            self.year - 1
        } else {
            self.year
        };
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let shifted_month = if self.month > 2 {
            self.month - 3
        } else {
            self.month + 9
        };
        let day_of_year = (153 * shifted_month + 2) / 5 + self.day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The inverse of [`Date::days`] (`civil_from_days`).
    const fn from_days(days: i64) -> Self {
        let shifted = days + 719_468;
        let era = shifted.div_euclid(146_097);
        let day_of_era = shifted.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400;
        let year = if month <= 2 { year + 1 } else { year };
        Self { year, month, day }
    }

    fn today() -> anyhow::Result<Self> {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("the system clock is set before 1970")?
            .as_secs();
        let days = i64::try_from(seconds / 86_400).context("the system clock is out of range")?;
        Ok(Self::from_days(days))
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Released {
    version: Version,
    date: Date,
}

#[derive(Debug, PartialEq, Eq)]
struct Changelog {
    /// Top-level entries waiting under **Unreleased**.
    waiting: usize,
    /// Every released version, newest first, as the file lists them.
    releases: Vec<Released>,
}

impl Changelog {
    fn parse(text: &str) -> anyhow::Result<Self> {
        let mut waiting = 0;
        let mut releases: Vec<Released> = Vec::new();
        let mut seen_unreleased = false;
        for line in text.lines() {
            if line == UNRELEASED {
                ensure!(
                    !seen_unreleased && releases.is_empty(),
                    "CHANGELOG.md: `{UNRELEASED}` must appear once, above every version"
                );
                seen_unreleased = true;
            } else if let Some(heading) = line.strip_prefix("## ") {
                ensure!(
                    seen_unreleased,
                    "CHANGELOG.md: `{UNRELEASED}` must be the first section, found `{line}`"
                );
                let release = parse_release_heading(heading).with_context(|| {
                    format!(
                        "CHANGELOG.md: `{line}` is not a version heading like `## [1.2.3] — 2026-01-31`"
                    )
                })?;
                if let Some(newer) = releases.last() {
                    ensure!(
                        release.version < newer.version && release.date <= newer.date,
                        "CHANGELOG.md: `{line}` must be older than {} above it",
                        newer.version
                    );
                }
                releases.push(release);
            } else if seen_unreleased && releases.is_empty() && line.starts_with("- ") {
                waiting += 1;
            }
        }
        ensure!(
            seen_unreleased,
            "CHANGELOG.md has no `{UNRELEASED}` section"
        );
        ensure!(
            !releases.is_empty(),
            "CHANGELOG.md lists no released version"
        );
        Ok(Self { waiting, releases })
    }

    fn latest(&self) -> Released {
        // `parse` refuses a changelog with no release.
        self.releases[0]
    }
}

/// One waiting entry file in `changelog.d/`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fragment {
    name: String,
    text: String,
}

impl Fragment {
    /// Top-level entries, counted the way `Changelog::parse` counts them.
    fn entries(&self) -> usize {
        self.text
            .lines()
            .filter(|line| line.starts_with("- "))
            .count()
    }

    /// Each file holds one or more `- **Title.** words` entries and nothing that
    /// would break the changelog once folded in (a heading, a link definition).
    fn validate(&self) -> anyhow::Result<()> {
        let at = format!("{FRAGMENTS}/{}", self.name);
        ensure!(
            Path::new(&self.name)
                .extension()
                .is_some_and(|ext| ext == "md"),
            "{at}: name entry files `<topic>.md`"
        );
        let first = self.text.lines().find(|line| !line.trim().is_empty());
        ensure!(
            first.is_some_and(|line| line.starts_with("- ")),
            "{at}: start with a list entry like `- **What changed.** Why it matters.`"
        );
        ensure!(
            !self
                .text
                .lines()
                .any(|line| line.starts_with('#') || line.starts_with('[')),
            "{at}: entries are list items only, without headings or link definitions"
        );
        Ok(())
    }
}

/// Every entry file, sorted by name, so the folded order is stable.
fn fragments(root: &Path) -> anyhow::Result<Vec<Fragment>> {
    let folder = root.join(FRAGMENTS);
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(&folder).with_context(|| format!("read {FRAGMENTS}"))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == FRAGMENTS_README || name.starts_with('.') || !entry.file_type()?.is_file() {
            continue;
        }
        let text =
            fs::read_to_string(entry.path()).with_context(|| format!("read {FRAGMENTS}/{name}"))?;
        found.push(Fragment { name, text });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Appends the entry files to the end of **Unreleased**, after what is already
/// written there, separated by blank lines as the file's own entries are.
fn fold_fragments(text: &str, fragments: &[Fragment]) -> anyhow::Result<String> {
    if fragments.is_empty() {
        return Ok(text.to_string());
    }
    let marker = format!("\n{UNRELEASED}\n");
    let start = text
        .find(&marker)
        .map(|at| at + marker.len())
        .with_context(|| format!("CHANGELOG.md has no `{UNRELEASED}` section"))?;
    let end = text[start..]
        .find("\n## ")
        .map_or(text.len(), |at| start + at + 1);
    let existing = text[start..end].trim();
    let entries: Vec<&str> = std::iter::once(existing)
        .filter(|written| !written.is_empty())
        .chain(fragments.iter().map(|fragment| fragment.text.trim()))
        .collect();
    Ok(format!(
        "{}\n{}\n\n{}",
        &text[..start],
        entries.join("\n\n"),
        &text[end..]
    ))
}

/// `[1.2.3] — 2026-01-31`. The file uses an em dash; a hyphen is accepted too.
fn parse_release_heading(heading: &str) -> Option<Released> {
    let (version, rest) = heading.strip_prefix('[')?.split_once(']')?;
    let date = rest
        .strip_prefix(" — ")
        .or_else(|| rest.strip_prefix(" - "))?;
    Some(Released {
        version: Version::parse(version)?,
        date: Date::parse(date)?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    NothingWaiting,
    NotDue,
    Due,
    Overdue,
}

impl Verdict {
    const fn of(waiting: usize, days_since_release: i64) -> Self {
        if waiting == 0 {
            Self::NothingWaiting
        } else if days_since_release >= OVERDUE_AFTER_DAYS {
            Self::Overdue
        } else if days_since_release >= DUE_AFTER_DAYS {
            Self::Due
        } else {
            Self::NotDue
        }
    }

    const fn is_due(self) -> bool {
        matches!(self, Self::Due | Self::Overdue)
    }

    const fn slug(self) -> &'static str {
        match self {
            Self::NothingWaiting => "nothing-waiting",
            Self::NotDue => "not-due",
            Self::Due => "due",
            Self::Overdue => "overdue",
        }
    }
}

/// What has been committed since the last release, read from commit subjects
/// (`✨ feat(scope): …`, `🐛 fix: …`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct History {
    commits: usize,
    features: usize,
    fixes: usize,
    breaking: usize,
}

impl History {
    fn of_subjects(subjects: &str) -> Self {
        let mut history = Self::default();
        for subject in subjects.lines().filter(|line| !line.trim().is_empty()) {
            history.commits += 1;
            // Drop the gitmoji and anything else before the conventional type.
            let conventional = subject.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
            let prefix = conventional.split(':').next().unwrap_or_default();
            let kind = prefix
                .split(['(', '!'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            match kind.as_str() {
                "feat" => history.features += 1,
                "fix" | "perf" => history.fixes += 1,
                _ => {}
            }
            // A removed capability needs a minor release before 1.0 and an
            // owner's compatibility decision afterward, even without `!`.
            if kind == "remove" || prefix.ends_with('!') || subject.starts_with('💥') {
                history.breaking += 1;
            }
        }
        history
    }

    /// `None` when the checkout has no git history or does not have the tag (a
    /// shallow clone). The verdict does not depend on it.
    fn since(root: &Path, tag: &str) -> Option<Self> {
        let output = Command::new("git")
            .args(["log", "--format=%s%n%b%x1e", &format!("{tag}..HEAD")])
            .current_dir(root)
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| Self::of_messages(&String::from_utf8_lossy(&output.stdout)))
    }

    fn of_messages(messages: &str) -> Self {
        let mut result = Self::default();
        for message in messages
            .split('\u{1e}')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut lines = message.lines();
            let mut history = Self::of_subjects(lines.next().unwrap_or_default());
            if history.breaking == 0
                && lines.any(|line| {
                    line.starts_with("BREAKING CHANGE:") || line.starts_with("BREAKING-CHANGE:")
                })
            {
                history.breaking = 1;
            }
            result.commits += history.commits;
            result.features += history.features;
            result.fixes += history.fixes;
            result.breaking += history.breaking;
        }
        result
    }
}

/// Features make a minor release, fixes alone a patch. A major version is never
/// suggested: 1.0.0 and every major after it is the owner's decision.
fn suggested_level(history: Option<History>) -> Level {
    match history {
        Some(history) if history.features == 0 && history.breaking == 0 => Level::Patch,
        Some(_) | None => Level::Minor,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Status {
    published: Released,
    days_since_release: i64,
    waiting: usize,
    history: Option<History>,
    verdict: Verdict,
    level: Level,
    next: Version,
}

impl Status {
    fn of(changelog: &Changelog, today: Date, history: Option<History>) -> Self {
        let published = changelog.latest();
        let days_since_release = today.days() - published.date.days();
        let level = suggested_level(history);
        Self {
            published,
            days_since_release,
            waiting: changelog.waiting,
            history,
            verdict: Verdict::of(changelog.waiting, days_since_release),
            level,
            next: published.version.bump(level),
        }
    }

    fn read(root: &Path) -> anyhow::Result<Self> {
        let mut changelog = Changelog::parse(&read(root, "CHANGELOG.md")?)?;
        changelog.waiting += fragments(root)?
            .iter()
            .map(Fragment::entries)
            .sum::<usize>();
        let tag = format!("v{}", changelog.latest().version);
        Ok(Self::of(
            &changelog,
            Date::today()?,
            History::since(root, &tag),
        ))
    }

    fn render(&self) -> String {
        let Released { version, date } = self.published;
        let mut lines = vec![
            format!(
                "Source version status: {}",
                if self.waiting == 0 {
                    "up to date"
                } else {
                    "version bump needed"
                }
            ),
            format!(
                "  Recorded   {version} on {date} ({} ago)",
                days(self.days_since_release)
            ),
        ];
        let committed = self.history.map_or_else(String::new, |history| {
            format!(
                "; {} since v{version} ({} features, {} fixes)",
                plural(history.commits, "commit"),
                history.features,
                history.fixes
            )
        });
        lines.push(format!(
            "  Waiting    {} under Unreleased or in {FRAGMENTS}/{committed}",
            plural(self.waiting, "changelog entry")
        ));
        if self.verdict == Verdict::NothingWaiting {
            return lines.join("\n");
        }
        let reason = match (self.level, self.history) {
            (Level::Patch, _) => "patch: only fixes are waiting",
            (_, Some(_)) => "minor: features or behavior changes are waiting",
            (_, None) => "minor: the history since the last release could not be read",
        };
        lines.push(format!("  Next       {} ({reason})", self.next));
        if self
            .history
            .is_some_and(|history| history.breaking > 0 && version.major >= 1)
        {
            lines.push(
                "             A breaking change is waiting: a major version is the owner's \
                 decision (`cargo xtask release major`)."
                    .to_string(),
            );
        }
        lines.push(
            "  Do         Choose the semantic level and run `cargo xtask release` before \
             pushing source to main (docs/releasing.md)."
                .to_string(),
        );
        lines.join("\n")
    }

    /// `name=value` lines for a GitHub Actions step (`$GITHUB_OUTPUT`).
    fn outputs(&self) -> String {
        format!(
            "verdict={}\ndue={}\npublished={}\npublished_on={}\ndays={}\nwaiting={}\nnext={}\n",
            self.verdict.slug(),
            self.verdict.is_due(),
            self.published.version,
            self.published.date,
            self.days_since_release,
            self.waiting,
            self.next
        )
    }
}

fn days(count: i64) -> String {
    if count == 1 {
        "1 day".to_string()
    } else {
        format!("{count} days")
    }
}

fn plural(count: usize, noun: &str) -> String {
    match (count, noun.strip_suffix('y')) {
        (1, _) => format!("1 {noun}"),
        (_, Some(stem)) => format!("{count} {stem}ies"),
        (_, None) => format!("{count} {noun}s"),
    }
}

/// `cargo xtask release-status [--github-output]`.
pub(crate) fn status(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let github_output = match args {
        [] => false,
        [flag] if flag == "--github-output" => true,
        _ => bail!("usage: cargo xtask release-status [--github-output]"),
    };
    let status = Status::read(root)?;
    println!("{}", status.render());
    if github_output {
        let path = std::env::var_os("GITHUB_OUTPUT")
            .context("--github-output needs GITHUB_OUTPUT, which GitHub Actions sets")?;
        let mut outputs = fs::read_to_string(&path).unwrap_or_default();
        outputs.push_str(&status.outputs());
        fs::write(&path, outputs).context("write the step outputs")?;
    }
    Ok(())
}

/// The last lines of `cargo xtask ci`: every agent and person who runs the gate
/// sees whether a release is waiting. It informs; it never fails the gate, since
/// the same commit must not pass one day and fail the next.
pub(crate) fn remind(root: &Path) {
    match Status::read(root) {
        Ok(status) => println!("\n{}", status.render()),
        Err(error) => println!("\nRelease status: unavailable ({error:#})"),
    }
}

/// `cargo xtask check-release`: the package version, lockfile, README and
/// changelog describe the same source version.
pub(crate) fn check(root: &Path) -> anyhow::Result<()> {
    let version = consistent(root)?;
    let waiting = fragments(root)?;
    for fragment in &waiting {
        fragment.validate()?;
    }
    println!(
        "checked version {version}: Cargo.toml, Cargo.lock, README.md and CHANGELOG.md agree; {} in \
         {FRAGMENTS}/ well formed",
        plural(waiting.len(), "entry file")
    );
    Ok(())
}

fn consistent(root: &Path) -> anyhow::Result<Version> {
    let manifest_version = manifest_version(&read(root, "Cargo.toml")?)?;
    let changelog_text = read(root, "CHANGELOG.md")?;
    let changelog = Changelog::parse(&changelog_text)?;
    let latest = changelog.latest().version;
    ensure!(
        latest == manifest_version,
        "Cargo.toml is at {manifest_version} but the newest version in CHANGELOG.md is {latest}. \
         They move together: use `cargo xtask release` (docs/releasing.md)."
    );
    let readme_version = readme_version(&read(root, "README.md")?)?;
    ensure!(
        readme_version == manifest_version,
        "Cargo.toml is at {manifest_version} but README.md source version is {readme_version}. \
         They move together: use `cargo xtask release` (docs/releasing.md)."
    );
    let stale = stale_lock_packages(&read(root, "Cargo.lock")?, manifest_version);
    ensure!(
        stale.is_empty(),
        "Cargo.lock still has {} at another version than {manifest_version}. Use \
         `cargo xtask release`, which moves the lockfile with the version.",
        stale.join(", ")
    );
    let expected = unreleased_link(latest);
    ensure!(
        changelog_text.lines().any(|line| line == expected),
        "CHANGELOG.md needs the link line `{expected}` so **Unreleased** shows what has \
         landed since the last release."
    );
    Ok(manifest_version)
}

/// `cargo xtask release [patch|minor|major] [--dry-run]`: everything a release
/// commit contains, and nothing else.
pub(crate) fn prepare(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let mut level = None;
    let mut dry_run = false;
    for arg in args {
        match (arg.as_str(), Level::parse(arg)) {
            ("--dry-run", _) => dry_run = true,
            (_, Some(chosen)) if level.is_none() => level = Some(chosen),
            _ => bail!("usage: cargo xtask release [patch|minor|major] [--dry-run]"),
        }
    }
    consistent(root).context("the last release is not recorded consistently; fix that first")?;
    let status = Status::read(root)?;
    ensure!(
        status.waiting > 0,
        "nothing is waiting under `{UNRELEASED}` in CHANGELOG.md or in {FRAGMENTS}/, so there \
         is nothing to release"
    );
    let current = status.published.version;
    ensure!(
        !(current.major >= 1 && status.history.is_some_and(|history| history.breaking > 0))
            || level == Some(Level::Major),
        "a breaking change after 1.0 needs an explicitly approved major release"
    );
    let level = level.unwrap_or(status.level);
    let next = current.bump(level);
    let today = Date::today()?;

    println!("{}\n", status.render());
    println!("Releasing {next} ({}), dated {today} (UTC).", level.name());
    if dry_run {
        println!("Dry run: no file was changed.");
        return Ok(());
    }
    ensure!(
        working_tree_is_clean(root)?,
        "the working tree has other changes. A release is its own commit: commit or set \
         them aside first."
    );

    let manifest = set_manifest_version(&read(root, "Cargo.toml")?, current, next)?;
    let readme = set_readme_version(&read(root, "README.md")?, current, next)?;
    let (lock, moved) = set_lock_versions(&read(root, "Cargo.lock")?, current, next);
    ensure!(
        moved > 0,
        "Cargo.lock lists no workspace package at {current}"
    );
    let waiting = fragments(root)?;
    for fragment in &waiting {
        fragment.validate()?;
    }
    let folded = fold_fragments(&read(root, "CHANGELOG.md")?, &waiting)?;
    let changelog = cut_changelog(&folded, current, next, today)?;
    write(root, "Cargo.toml", &manifest)?;
    write(root, "README.md", &readme)?;
    write(root, "Cargo.lock", &lock)?;
    write(root, "CHANGELOG.md", &changelog)?;
    for fragment in &waiting {
        let path = format!("{FRAGMENTS}/{}", fragment.name);
        fs::remove_file(root.join(&path)).with_context(|| format!("remove {path}"))?;
    }
    consistent(root).context("the release edit left the files inconsistent")?;

    println!(
        "\nNext, from a `main` whose CI is green:\n  \
         git add Cargo.toml Cargo.lock README.md CHANGELOG.md {FRAGMENTS}\n  \
         git commit -m \"🔖 release: SovraHarness {next}\"\n  \
         git push origin HEAD:main\n\
         That push updates the source version for {next}; users build from source. \
         GitHub Actions and binary publishing are paused."
    );
    Ok(())
}

/// Why `cargo xtask ship` must stop before it runs tests or pushes.
fn ship_refusal(dirty: bool, behind: u32) -> Option<&'static str> {
    if dirty {
        return Some(
            "the working tree has uncommitted changes. Commit or set them aside, then ship.",
        );
    }
    if behind > 0 {
        return Some("This branch is behind origin/main. Integrate main before shipping.");
    }
    None
}

/// Ship only from a clean checkout that contains the GitHub main tip.
pub(crate) fn ship_preflight(root: &Path) -> anyhow::Result<()> {
    let dirty = !working_tree_is_clean(root)?;
    let fetch = Command::new("git")
        .args(["fetch", "--quiet", "origin", "main"])
        .current_dir(root)
        .status()
        .context("fetch origin/main")?;
    ensure!(fetch.success(), "could not fetch origin/main");
    let behind: u32 = git_line(root, &["rev-list", "--count", "HEAD..origin/main"])?
        .parse()
        .context("count commits local main is behind")?;
    if let Some(reason) = ship_refusal(dirty, behind) {
        bail!("{reason}");
    }
    Ok(())
}

/// Commit the release files `prepare` wrote and push them to `main`.
pub(crate) fn push_release_commit(root: &Path) -> anyhow::Result<()> {
    let version = manifest_version(&read(root, "Cargo.toml")?)?;
    git_status(
        root,
        &[
            "add",
            "Cargo.toml",
            "Cargo.lock",
            "README.md",
            "CHANGELOG.md",
            FRAGMENTS,
        ],
    )?;
    git_status(
        root,
        &[
            "commit",
            "-m",
            &format!("🔖 release: SovraHarness {version}"),
        ],
    )?;
    git_status(root, &["push", "origin", "HEAD:main"])?;
    println!("Pushed source version {version} to main.");
    Ok(())
}

fn git_line(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("run git {}", args.join(" ")))?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn git_status(root: &Path, args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .with_context(|| format!("run git {}", args.join(" ")))?;
    ensure!(status.success(), "git {} failed", args.join(" "));
    Ok(())
}

fn working_tree_is_clean(root: &Path) -> anyhow::Result<bool> {
    let output = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root)
        .output()
        .context("run git status")?;
    ensure!(
        output.status.success(),
        "git status failed in this checkout"
    );
    Ok(output.stdout.is_empty())
}

fn manifest_version(manifest: &str) -> anyhow::Result<Version> {
    let line = workspace_version_line(manifest)
        .context("Cargo.toml has no `version` under [workspace.package]")?;
    let text = line
        .trim_start_matches("version = ")
        .trim()
        .trim_matches('"');
    Version::parse(text).with_context(|| {
        format!("the package version must be a plain X.Y.Z semantic version, got `{text}`")
    })
}

fn workspace_version_line(manifest: &str) -> Option<&str> {
    manifest
        .lines()
        .skip_while(|line| *line != "[workspace.package]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find(|line| line.starts_with("version = "))
}

fn set_manifest_version(manifest: &str, from: Version, to: Version) -> anyhow::Result<String> {
    let line = workspace_version_line(manifest)
        .context("Cargo.toml has no `version` under [workspace.package]")?;
    ensure!(
        line == format!("version = \"{from}\""),
        "Cargo.toml: expected `version = \"{from}\"`, found `{line}`"
    );
    // Replace that exact line, wherever the same text may also appear.
    let start = line.as_ptr().addr() - manifest.as_ptr().addr();
    Ok(format!(
        "{}version = \"{to}\"{}",
        &manifest[..start],
        &manifest[start + line.len()..]
    ))
}

fn readme_version(readme: &str) -> anyhow::Result<Version> {
    const MARKER: &str = "<!-- sovra-source-version -->";
    let mut marker = readme.match_indices(MARKER);
    let (marker_start, _) = marker
        .next()
        .context("README.md has no `sovra-source-version` marker")?;
    ensure!(
        marker.next().is_none(),
        "README.md must have exactly one `sovra-source-version` marker"
    );
    let before = &readme[..marker_start];
    let strong_start = before
        .rfind("<strong>")
        .context("README.md source version must be inside a `<strong>` element")?
        + "<strong>".len();
    let text = before[strong_start..]
        .split_once("</strong>")
        .map(|(version, _)| version)
        .context("README.md source version has no closing `</strong>`")?;
    Version::parse(text)
        .with_context(|| format!("README.md source version must be plain X.Y.Z, got `{text}`"))
}

fn set_readme_version(readme: &str, from: Version, to: Version) -> anyhow::Result<String> {
    const MARKER: &str = "<!-- sovra-source-version -->";
    let current = readme_version(readme)?;
    ensure!(
        current == from,
        "README.md is at source version {current}, expected {from}"
    );
    let marker_start = readme
        .find(MARKER)
        .context("README.md has no `sovra-source-version` marker")?;
    let strong_start = readme[..marker_start]
        .rfind("<strong>")
        .context("README.md source version must be inside a `<strong>` element")?
        + "<strong>".len();
    let version_end = strong_start + from.to_string().len();
    Ok(format!(
        "{}{to}{}",
        &readme[..strong_start],
        &readme[version_end..]
    ))
}

#[cfg(test)]
mod readme_version_tests {
    use super::{readme_version, set_readme_version};
    use crate::release::Version;

    #[test]
    fn source_version_is_checked_and_bumped_in_the_readme() {
        let readme =
            "<p>Source version: <strong>0.18.7</strong> <!-- sovra-source-version --></p>\n";
        let current = Version::parse("0.18.7").unwrap();
        let next = Version::parse("0.18.8").unwrap();

        assert_eq!(readme_version(readme).unwrap(), current);
        assert_eq!(
            set_readme_version(readme, current, next).unwrap(),
            "<p>Source version: <strong>0.18.8</strong> <!-- sovra-source-version --></p>\n"
        );
        assert!(set_readme_version(readme, next, current).is_err());
        assert!(readme_version("no marker").is_err());
    }
}

/// A lockfile entry without a `source` is one of this workspace's own packages.
fn is_workspace_package(block: &str) -> bool {
    block.lines().any(|line| line == "[[package]]")
        && !block.lines().any(|line| line.starts_with("source = "))
}

fn stale_lock_packages(lock: &str, version: Version) -> Vec<String> {
    let expected = format!("version = \"{version}\"");
    lock.split("\n\n")
        .filter(|block| is_workspace_package(block))
        .filter(|block| !block.lines().any(|line| line == expected))
        .filter_map(|block| block.lines().find_map(|line| line.strip_prefix("name = ")))
        .map(|name| name.trim_matches('"').to_string())
        .collect()
}

fn set_lock_versions(lock: &str, from: Version, to: Version) -> (String, usize) {
    let old = format!("version = \"{from}\"");
    let new = format!("version = \"{to}\"");
    let mut moved = 0;
    let blocks: Vec<String> = lock
        .split("\n\n")
        .map(|block| {
            if is_workspace_package(block) && block.lines().any(|line| line == old) {
                moved += 1;
                block.replacen(&old, &new, 1)
            } else {
                block.to_string()
            }
        })
        .collect();
    (blocks.join("\n\n"), moved)
}

fn unreleased_link(latest: Version) -> String {
    format!("{UNRELEASED_LINK}{REPOSITORY}/compare/v{latest}...HEAD")
}

/// Everything under **Unreleased** becomes the new version, dated today, and
/// **Unreleased** starts empty again.
fn cut_changelog(text: &str, from: Version, to: Version, date: Date) -> anyhow::Result<String> {
    let marker = format!("\n{UNRELEASED}\n");
    ensure!(
        text.contains(&marker),
        "CHANGELOG.md has no `{UNRELEASED}` section"
    );
    let cut = text.replacen(
        &marker,
        &format!("\n{UNRELEASED}\n\n## [{to}] — {date}\n"),
        1,
    );
    let old_link = unreleased_link(from);
    ensure!(
        cut.lines().any(|line| line == old_link),
        "CHANGELOG.md has no `{old_link}` line to move forward"
    );
    Ok(cut.replacen(
        &old_link,
        &format!(
            "{}\n[{to}]: {REPOSITORY}/compare/v{from}...v{to}",
            unreleased_link(to)
        ),
        1,
    ))
}

fn read(root: &Path, relative: &str) -> anyhow::Result<String> {
    fs::read_to_string(root.join(relative)).with_context(|| format!("read {relative}"))
}

fn write(root: &Path, relative: &str, contents: &str) -> anyhow::Result<()> {
    fs::write(root.join(relative), contents).with_context(|| format!("write {relative}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn version(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// No workspace package left at another version.
    const NONE: [&str; 0] = [];

    fn date(text: &str) -> Date {
        Date::parse(text).expect("a real date")
    }

    const SAMPLE: &str = "\
# Changelog

Intro text.

## [Unreleased]

- **One thing.** Words
  that wrap.
- **Another thing.**

## [0.9.0] — 2026-11-24

- Old entry.

## [0.8.0] — 2026-11-19

- Older entry.

[Unreleased]: https://github.com/Sovra-AI/SovraHarness/compare/v0.9.0...HEAD
[0.9.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.8.0...v0.9.0
";

    #[test]
    fn versions_are_plain_semantic_versions() {
        assert_eq!(Version::parse("0.9.0"), Some(version(0, 9, 0)));
        assert_eq!(Version::parse("12.0.3"), Some(version(12, 0, 3)));
        for bad in [
            "main",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "v1.2.3",
            "1.02.3",
            "1.2.3-rc1",
            "",
            "1..3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(version(0, 10, 0) > version(0, 9, 9));
    }

    #[test]
    fn a_bump_resets_the_smaller_parts() {
        assert_eq!(version(0, 9, 3).bump(Level::Patch), version(0, 9, 4));
        assert_eq!(version(0, 9, 3).bump(Level::Minor), version(0, 10, 0));
        assert_eq!(version(0, 9, 3).bump(Level::Major), version(1, 0, 0));
        assert_eq!(version(0, 10, 0).to_string(), "0.10.0");
    }

    #[test]
    fn dates_count_real_days() {
        assert_eq!(date("1970-01-01").days(), 0);
        assert_eq!(date("2026-12-09").days() - date("2026-11-24").days(), 15);
        assert_eq!(date("2028-03-01").days() - date("2028-02-28").days(), 2);
        assert_eq!(
            Date::from_days(date("2026-12-31").days() + 1).to_string(),
            "2027-01-01"
        );
        for bad in [
            "2026-02-31",
            "2026-13-01",
            "26-01-01",
            "2026-1-1",
            "2026-01-01-01",
            "soon",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_changelog_gives_the_last_release_and_what_waits() {
        let changelog = Changelog::parse(SAMPLE).unwrap();
        assert_eq!(changelog.waiting, 2);
        assert_eq!(
            changelog.latest(),
            Released {
                version: version(0, 9, 0),
                date: date("2026-11-24")
            }
        );
        assert_eq!(changelog.releases.len(), 2);
    }

    #[test]
    fn a_changelog_out_of_order_or_malformed_is_refused() {
        for (broken, why) in [
            (SAMPLE.replace("## [Unreleased]\n", ""), "no Unreleased"),
            (
                SAMPLE.replace("## [0.8.0] — 2026-11-19", "## [0.9.1] — 2026-11-19"),
                "versions must descend",
            ),
            (
                SAMPLE.replace("## [0.8.0] — 2026-11-19", "## [0.8.0] — 2026-11-25"),
                "dates must not go forward",
            ),
            (
                SAMPLE.replace("## [0.9.0] — 2026-11-24", "## 0.9.0"),
                "heading format",
            ),
            (
                SAMPLE.replace("## [0.9.0] — 2026-11-24", "## [0.9.0] — 24 Nov"),
                "date format",
            ),
            (
                SAMPLE.replace("Intro text.", "## [0.9.5] — 2026-12-01"),
                "a version above Unreleased",
            ),
        ] {
            assert!(Changelog::parse(&broken).is_err(), "{why}");
        }
        // A hyphen in place of the em dash is still a version heading.
        Changelog::parse(&SAMPLE.replace(" — ", " - ")).unwrap();
    }

    #[test]
    fn waiting_changes_are_due_after_a_week_and_overdue_after_two() {
        assert_eq!(Verdict::of(0, 400), Verdict::NothingWaiting);
        assert_eq!(Verdict::of(3, 0), Verdict::NotDue);
        assert_eq!(Verdict::of(3, 6), Verdict::NotDue);
        assert_eq!(Verdict::of(1, 7), Verdict::Due);
        assert_eq!(Verdict::of(1, 13), Verdict::Due);
        assert_eq!(Verdict::of(1, 14), Verdict::Overdue);
        assert!(Verdict::Due.is_due() && Verdict::Overdue.is_due());
        assert!(!Verdict::NotDue.is_due() && !Verdict::NothingWaiting.is_due());
    }

    #[test]
    fn commit_subjects_say_what_kind_of_release_it_is() {
        let history = History::of_subjects(
            "✨ feat(code): a paired phone can read the Code page (#45)\n\
             🐛 fix(ui): spinner turns\n\
             ⚡️ perf(search): faster lookups\n\
             🔀 merge: bring origin/main under the search helper\n\
             Merge branch 'main'\n\
             📝 docs: fixture notes for the feat branch\n\
             feat!: drop the old storage format\n\
             💥 refactor(core): rename the protocol\n\n",
        );
        assert_eq!(
            history,
            History {
                commits: 8,
                features: 2,
                fixes: 2,
                breaking: 2
            }
        );
        assert_eq!(suggested_level(Some(history)), Level::Minor);
        let fixes_only = History::of_subjects("🐛 fix: one\n📝 docs: two\n");
        assert_eq!(suggested_level(Some(fixes_only)), Level::Patch);
        // Without history the safe pre-1.0 default is a minor release.
        assert_eq!(suggested_level(None), Level::Minor);
    }

    #[test]
    fn breaking_change_footers_are_not_missed_or_double_counted() {
        let history = History::of_messages(
            "🐛 fix: change storage\n\nBREAKING CHANGE: old records need migration\u{1e}\n\
             feat!: replace the protocol\nBREAKING-CHANGE: old clients need an update\u{1e}",
        );
        assert_eq!(history.commits, 2);
        assert_eq!(history.breaking, 2);
        assert_eq!(suggested_level(Some(history)), Level::Minor);
    }

    #[test]
    fn removal_only_batches_are_not_overlooked() {
        let history = History::of_subjects(
            "🔥 remove(ui): drop the My Personal AI inspector\n\
             🔥 remove(api)!: retire an old endpoint\n",
        );
        assert_eq!(history.commits, 2);
        assert_eq!(
            history.breaking, 2,
            "count removals once, even with a breaking marker"
        );
        assert_eq!(suggested_level(Some(history)), Level::Minor);
    }

    #[test]
    fn the_status_names_the_verdict_the_next_version_and_the_command() {
        let changelog = Changelog::parse(SAMPLE).unwrap();
        let history = History {
            commits: 173,
            features: 87,
            fixes: 38,
            breaking: 0,
        };
        let status = Status::of(&changelog, date("2026-12-09"), Some(history));
        assert_eq!(status.verdict, Verdict::Overdue);
        assert_eq!(status.next, version(0, 10, 0));
        let text = status.render();
        for needle in [
            "Source version status: version bump needed",
            "0.9.0 on 2026-11-24 (15 days ago)",
            "2 changelog entries under Unreleased",
            "173 commits since v0.9.0 (87 features, 38 fixes)",
            "0.10.0 (minor: features or behavior changes are waiting)",
            "`cargo xtask release`",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        assert_eq!(
            status.outputs(),
            "verdict=overdue\ndue=true\npublished=0.9.0\npublished_on=2026-11-24\ndays=15\n\
             waiting=2\nnext=0.10.0\n"
        );

        let fresh = Status::of(&changelog, date("2026-11-26"), None);
        assert_eq!(fresh.verdict, Verdict::NotDue);
        assert!(fresh.render().contains("Choose the semantic level"));
        assert_eq!(fresh.outputs().lines().nth(1), Some("due=false"));

        let empty = Changelog::parse(&SAMPLE.replace("- **", "**")).unwrap();
        let quiet = Status::of(&empty, date("2027-06-01"), None);
        assert_eq!(quiet.verdict, Verdict::NothingWaiting);
        assert!(!quiet.render().contains("Next"));
    }

    #[test]
    fn cutting_a_release_moves_unreleased_under_the_new_version() {
        let cut = cut_changelog(
            SAMPLE,
            version(0, 9, 0),
            version(0, 10, 0),
            date("2026-12-09"),
        )
        .unwrap();
        assert!(cut.contains(
            "## [Unreleased]\n\n## [0.10.0] — 2026-12-09\n\n- **One thing.** Words\n  that wrap.\n"
        ));
        assert!(cut.contains(
            "[Unreleased]: https://github.com/Sovra-AI/SovraHarness/compare/v0.10.0...HEAD\n\
             [0.10.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.9.0...v0.10.0\n\
             [0.9.0]: "
        ));
        let changelog = Changelog::parse(&cut).unwrap();
        assert_eq!(changelog.waiting, 0);
        assert_eq!(changelog.latest().version, version(0, 10, 0));
        assert_eq!(changelog.releases.len(), 3);
        // Nothing was lost or reordered: only the heading and one link line are new.
        assert_eq!(cut.lines().count(), SAMPLE.lines().count() + 3);
    }

    #[test]
    fn the_package_version_is_read_and_moved_only_in_the_workspace_table() {
        let manifest = "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\n\
                        version = \"0.9.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\n\
                        other = { version = \"0.9.0\" }\n";
        assert_eq!(manifest_version(manifest).unwrap(), version(0, 9, 0));
        let moved = set_manifest_version(manifest, version(0, 9, 0), version(0, 10, 0)).unwrap();
        assert!(moved.contains("[workspace.package]\nversion = \"0.10.0\"\n"));
        assert!(moved.contains("other = { version = \"0.9.0\" }"));
        assert!(set_manifest_version(manifest, version(0, 8, 0), version(0, 9, 0)).is_err());
        assert!(
            manifest_version(&manifest.replace("\"0.9.0\"\nedition", "\"main\"\nedition")).is_err()
        );
        assert!(manifest_version("[package]\nversion = \"1.0.0\"\n").is_err());
    }

    #[test]
    fn the_lockfile_moves_only_this_workspaces_packages() {
        let lock = "# generated\nversion = 4\n\n[[package]]\nname = \"anyhow\"\n\
                    version = \"0.9.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                    [[package]]\nname = \"sovra-core\"\nversion = \"0.9.0\"\ndependencies = [\n \"anyhow\",\n]\n\n\
                    [[package]]\nname = \"xtask\"\nversion = \"0.9.0\"\n";
        assert_eq!(stale_lock_packages(lock, version(0, 9, 0)), NONE);
        assert_eq!(
            stale_lock_packages(lock, version(0, 10, 0)),
            ["sovra-core", "xtask"]
        );
        let (moved, count) = set_lock_versions(lock, version(0, 9, 0), version(0, 10, 0));
        assert_eq!(count, 2);
        assert!(moved.contains("name = \"anyhow\"\nversion = \"0.9.0\"\nsource"));
        assert!(moved.contains("name = \"sovra-core\"\nversion = \"0.10.0\"\n"));
        assert!(moved.ends_with("name = \"xtask\"\nversion = \"0.10.0\"\n"));
        assert_eq!(stale_lock_packages(&moved, version(0, 10, 0)), NONE);
        assert_eq!(moved.len(), lock.len() + 2);
    }

    /// The checkout itself: the version, lockfile and changelog that ship agree.
    #[test]
    fn the_shipped_version_lockfile_and_changelog_agree() {
        let root = crate::root().expect("release test runs from the invoked workspace");
        consistent(&root).unwrap();
    }

    /// A release of the shipped files is consistent too, so the first real run of
    fn fragment(name: &str, text: &str) -> Fragment {
        Fragment {
            name: name.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn entry_files_fold_in_after_the_written_entries() {
        let text = "# Changelog\n\n## [Unreleased]\n\n- **Written.** Here.\n\n\
                    ## [0.1.0] — 2026-01-01\n\n- **Old.**\n";
        let folded = fold_fragments(
            text,
            &[
                fragment("a.md", "- **First.** One\n  wrapped.\n"),
                fragment("b.md", "\n- **Second.** Two.\n- **Third.**\n"),
            ],
        )
        .unwrap();
        assert_eq!(
            folded,
            "# Changelog\n\n## [Unreleased]\n\n- **Written.** Here.\n\n\
             - **First.** One\n  wrapped.\n\n- **Second.** Two.\n- **Third.**\n\n\
             ## [0.1.0] — 2026-01-01\n\n- **Old.**\n"
        );
        assert_eq!(Changelog::parse(&folded).unwrap().waiting, 4);
    }

    #[test]
    fn entry_files_fill_an_empty_unreleased_section() {
        let text = "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] — 2026-01-01\n";
        let folded = fold_fragments(text, &[fragment("a.md", "- **New.**\n")]).unwrap();
        assert_eq!(
            folded,
            "# Changelog\n\n## [Unreleased]\n\n- **New.**\n\n## [0.1.0] — 2026-01-01\n"
        );
        assert_eq!(fold_fragments(text, &[]).unwrap(), text);
    }

    #[test]
    fn entry_files_count_and_must_be_plain_entries() {
        assert_eq!(
            fragment("a.md", "- **One.**\n  more\n- **Two.**\n").entries(),
            2
        );
        assert!(fragment("a.md", "- **Fine.**\n").validate().is_ok());
        for (name, text) in [
            ("a.txt", "- **Wrong name.**\n"),
            ("a.md", ""),
            ("a.md", "Words without a list item.\n"),
            ("a.md", "- **Entry.**\n## [9.9.9] — 2030-01-01\n"),
            ("a.md", "- **Entry.**\n[link]: https://example.com\n"),
        ] {
            assert!(
                fragment(name, text).validate().is_err(),
                "{name}: {text:?} must be refused"
            );
        }
    }

    #[test]
    fn the_entry_folder_is_read_without_its_readme() {
        let root = std::env::temp_dir().join(format!("xtask-fragments-{}", std::process::id()));
        let folder = root.join(FRAGMENTS);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(FRAGMENTS_README), "# Explains\n").unwrap();
        fs::write(folder.join("b.md"), "- **B.**\n").unwrap();
        fs::write(folder.join("a.md"), "- **A.**\n").unwrap();
        fs::write(folder.join(".gitkeep"), "").unwrap();
        let names: Vec<String> = fragments(&root)
            .unwrap()
            .into_iter()
            .map(|fragment| fragment.name)
            .collect();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(names, ["a.md", "b.md"]);
        assert_eq!(fragments(&root).unwrap(), []);
    }

    /// `cargo xtask release` is not the first time its edits meet these files.
    #[test]
    fn releasing_the_shipped_files_keeps_them_consistent() {
        let root = crate::root().expect("release test runs from the invoked workspace");
        let current = manifest_version(&read(&root, "Cargo.toml").unwrap()).unwrap();
        let next = current.bump(Level::Minor);
        let manifest =
            set_manifest_version(&read(&root, "Cargo.toml").unwrap(), current, next).unwrap();
        assert_eq!(manifest_version(&manifest).unwrap(), next);
        let (lock, moved) = set_lock_versions(&read(&root, "Cargo.lock").unwrap(), current, next);
        assert!(moved > 20, "every workspace crate moves, moved {moved}");
        assert_eq!(stale_lock_packages(&lock, next), NONE);
        let before = read(&root, "CHANGELOG.md").unwrap();
        let waiting = Changelog::parse(&before).unwrap().waiting;
        let cut = cut_changelog(&before, current, next, date("2030-01-01")).unwrap();
        let readme = read(&root, "README.md").unwrap();
        let bumped_readme = set_readme_version(&readme, current, next).unwrap();
        let after = Changelog::parse(&cut).unwrap();
        assert_eq!(after.latest().version, next);
        assert_eq!(after.waiting, 0);
        assert!(cut.lines().any(|line| line == unreleased_link(next)));
        assert_eq!(readme_version(&bumped_readme).unwrap(), next);
        assert_eq!(cut.lines().count(), before.lines().count() + 3);
        assert!(waiting > 0 || cut.contains("## [Unreleased]\n\n## ["));
    }

    /// Ordinary checks must stay off the Mac runner. GitHub bills macos-15 as
    /// Actions macOS 3-core even on a public repository.
    #[test]
    fn ordinary_checks_do_not_use_the_billed_macos_runner() {
        let root = crate::root().expect("release test runs from the invoked workspace");
        let ci = read(&root, ".github/workflows/ci.yml").unwrap();
        for line in ci.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("runs-on:") {
                assert!(
                    !trimmed.contains("macos"),
                    "CI runs-on must stay on a free runner, found `{trimmed}`"
                );
            }
        }
        assert!(
            ci.contains("runs-on: ubuntu-24.04"),
            "the test suite runs on the free Linux runner"
        );
        assert!(
            ci.contains("--profile ci"),
            "the Linux suite uses the ci nextest profile"
        );
        assert!(
            !ci.contains("\n  push:\n"),
            "a push must not start CI; cargo xtask ship runs the tests locally"
        );
        assert!(
            !ci.contains("macos-ci"),
            "the old Mac profile must not be selected"
        );
        let rehearsal = read(&root, ".github/workflows/update-rehearsal.yml").unwrap();
        assert!(
            rehearsal.contains("runs-on: [self-hosted, macOS]"),
            "the update rehearsal runs on the owner's Mac"
        );
        assert!(
            !rehearsal.contains("pull_request:"),
            "a pull request must not start a job on the owner's Mac"
        );
        assert!(ship_refusal(true, 0).is_some());
        assert!(ship_refusal(false, 2).is_some());
        assert!(ship_refusal(false, 0).is_none());
        assert!(
            rehearsal.contains("retention-days: 1"),
            "rehearsal logs must not sit in artifact storage for 90 days"
        );
    }

    /// The local source versioning rules and dormant workflow state are wired.
    #[test]
    fn the_reminder_the_release_notes_and_the_rules_are_wired() {
        let root = crate::root().expect("release test runs from the invoked workspace");
        let reminder = read(&root, ".github/workflows/release-due.yml").unwrap();
        assert!(reminder.contains("cargo xtask release-watch --github-output"));
        assert!(reminder.contains("if: false"));
        assert!(!reminder.contains("schedule:"));
        assert!(reminder.contains("source versions are pushed directly to main"));
        assert!(
            reminder.contains("fetch-depth: 0"),
            "the tags say what landed since"
        );

        let ci = read(&root, ".github/workflows/ci.yml").unwrap();
        assert!(ci.contains("cargo xtask check-release"));

        // Binary releases are not started by pushing source or a tag.
        let release = read(&root, ".github/workflows/release.yml").unwrap();
        assert!(release.contains("Binary releases are paused"));
        assert!(!release.contains("branches: [main]"));

        let rules = read(&root, "AGENTS.md").unwrap();
        for needle in [
            "cargo xtask release-status",
            "cargo xtask release`",
            "docs/releasing.md",
        ] {
            assert!(rules.contains(needle), "AGENTS.md must name `{needle}`");
        }
        let guide = read(&root, "docs/releasing.md").unwrap();
        assert!(guide.contains("distributed from source"));
        assert!(guide.contains("README source version"));
    }

    /// The written rules name the built-in MCP server as the test path and the
    /// MAJOR / MINOR / PATCH lines as the version policy.
    #[test]
    fn local_mcp_tests_and_version_levels_are_the_written_rules() {
        let root = crate::root().expect("release test runs from the invoked workspace");
        let files = [
            "AGENTS.md",
            "CONTRIBUTING.md",
            "docs/releasing.md",
            "docs/development.md",
            "docs/architecture.md",
            "README.md",
            "skills/finish-a-sovra-change/SKILL.md",
            ".github/pull_request_template.md",
            "docs/development-mcp.md",
            "docs/documentation.md",
            "xtask/src/pr.rs",
            "xtask/src/main.rs",
        ];
        let forbidden = [
            "merge queue",
            "full-ci",
            "gh workflow run",
            "gh run list --workflow ci.yml",
        ];
        for relative in files {
            let text = read(&root, relative).unwrap();
            let lower = text.to_ascii_lowercase();
            let flat = lower.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                flat.contains("all tests run locally through the harness built-in mcp server"),
                "{relative} must require local tests through the built-in MCP server"
            );
            assert!(
                flat.contains("sovra --development-mcp"),
                "{relative} must name `sovra --development-mcp`"
            );
            assert!(
                flat.contains("github is not a fallback test path"),
                "{relative} must say GitHub is not a fallback test path"
            );
            for phrase in forbidden {
                assert!(
                    !lower.contains(phrase),
                    "{relative} still tells readers to use `{phrase}`"
                );
            }
        }

        // Every entry point sends agents to the same two gates: quick code checks, then
        // a real test of their own build. The full gate stays reserved for releases.
        let rules = read(&root, "AGENTS.md").unwrap();
        for needle in [
            "## Test the build you made (all agents)",
            "SOVRA_DATA_DIR=/absolute/scratch/folder cargo xtask dev",
            "SOVRA_DEV=1 SOVRA_DATA_DIR=/absolute/scratch/folder target/dev/sovra --development-mcp",
            "**`cargo xtask ci --full` is for releases.**",
        ] {
            assert!(rules.contains(needle), "AGENTS.md must keep `{needle}`");
        }
        for relative in [
            "AGENTS.md",
            "CLAUDE.md",
            "CONTRIBUTING.md",
            "docs/releasing.md",
            "docs/development.md",
            ".github/pull_request_template.md",
            ".agents/skills/sovra-release/SKILL.md",
            "skills/finish-a-sovra-change/SKILL.md",
            "xtask/src/pr.rs",
        ] {
            let lower = read(&root, relative).unwrap().to_ascii_lowercase();
            let flat = lower.split_whitespace().collect::<Vec<_>>().join(" ");
            for phrase in ["cargo xtask ci", "the build you made", "every case"] {
                assert!(
                    flat.contains(phrase),
                    "{relative} must tell agents `{phrase}`"
                );
            }
        }

        let levels = [
            "MAJOR (2): Incompatible or breaking changes.",
            "MINOR (4): New, backward-compatible features.",
            "PATCH (1): Backward-compatible bug fixes.",
        ];
        for relative in [
            "AGENTS.md",
            "docs/releasing.md",
            ".github/pull_request_template.md",
            "xtask/src/pr.rs",
        ] {
            let text = read(&root, relative).unwrap();
            let lower = text.to_ascii_lowercase();
            let flat = lower.split_whitespace().collect::<Vec<_>>().join(" ");
            for line in levels {
                assert!(
                    flat.contains(&line.to_ascii_lowercase()),
                    "{relative} missing `{line}`"
                );
            }
            assert!(
                flat.contains("every new merge should at least be a patch"),
                "{relative} must say every new merge should at least be a patch"
            );
            for phrase in [
                "ordinary commits never touch",
                "ordinary changes leave the version alone",
                "does not bump the version",
                "never choose it yourself",
            ] {
                assert!(
                    !lower.contains(phrase),
                    "{relative} still contradicts the version rules with `{phrase}`"
                );
            }
        }
    }
}
