//! A project's own page, live beside the conversation: what **Run** starts for a web
//! project, where its page is, and what may be shown there.
//!
//! Pure rules only. The runtime starts the program in one of the session's terminals,
//! asks the address whether it answers and says what it found; the page itself is drawn
//! by the UI in a web view that knows nothing of Sovra.
//!
//! An address is only ever this computer: `localhost`, `127.0.0.1` or `[::1]`, over
//! `http` or `https`, with a port. What a program prints is read as untrusted text.

mod output;

use serde_json::Value;
use url::{Host, Url};

pub use output::{OutputReader, addresses_in};

use super::{FolderEntry, run::manifest, visible::visible};

/// The longest address read from what a program prints, or handed to a browser.
pub const MAX_ADDRESS_BYTES: usize = 2048;
/// The most of `package.json` read to find its scripts.
pub const MAX_PACKAGE_JSON_BYTES: usize = 1024 * 1024;
/// Most characters shown of what a script runs.
const MAX_SCRIPT_CHARS: usize = 160;
/// How many of the last lines a failure keeps.
pub const FAILURE_LINES: usize = 12;

// ---------------------------------------------------------------------------
// Where a page is
// ---------------------------------------------------------------------------

/// The address of a page on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PageAddress {
    /// Normalised, and always this computer.
    url: String,
    host: &'static str,
    port: u16,
    secure: bool,
}

impl PageAddress {
    /// Reads one whole address. `None` for anything that is not a page on this
    /// computer: another host, a look-alike (`localhost.example.com`), a name and
    /// password in front of the host, another scheme, or no port.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_ADDRESS_BYTES || text.chars().any(char::is_control) {
            return None;
        }
        // The port must be written out: the URL reader drops the usual ones.
        let (scheme, rest) = text.split_once("://")?;
        let secure = if scheme.eq_ignore_ascii_case("https") {
            true
        } else if scheme.eq_ignore_ascii_case("http") {
            false
        } else {
            return None;
        };
        let authority = rest.split(['/', '?', '#', '\\']).next()?;
        let (_, port) = authority.rsplit_once(':')?;
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let mut url = Url::parse(text).ok()?;
        if !url.username().is_empty() || url.password().is_some() || authority.contains('@') {
            return None;
        }
        let port = url.port_or_known_default().filter(|port| *port != 0)?;
        let host = loopback(&url)?;
        url.set_host(Some(host)).ok()?;
        Some(Self {
            url: url.into(),
            host,
            port,
            secure,
        })
    }

    /// A page Sovra itself serves on `port`.
    pub fn served(port: u16) -> Option<Self> {
        Self::parse(&format!("http://127.0.0.1:{port}/"))
    }

    /// What a browser is given.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// `localhost:5173`: what a person reads. Never the rest of the address, which can
    /// hold a key.
    pub fn shown(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn host(&self) -> &'static str {
        self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn secure(&self) -> bool {
        self.secure
    }

    /// `localhost:9000/admin?all=1`: the whole address, cut when it is very long. For
    /// the person about to open a page somebody else named.
    pub fn shown_whole(&self) -> String {
        const MOST: usize = 160;
        let path = self.path().unwrap_or_default();
        let mut whole: String = path.chars().take(MOST).collect();
        if whole.len() < path.len() {
            whole.push('…');
        }
        format!("{}{whole}", self.shown())
    }

    /// What follows the server in the address, such as `/admin?all=1`. `None` for the
    /// server's first page.
    pub fn path(&self) -> Option<&str> {
        let after = self.url.find("://").map_or(0, |at| at + 3);
        let path = self.url[after..]
            .find('/')
            .map_or("", |at| &self.url[after + at..]);
        (!matches!(path, "" | "/")).then_some(path)
    }

    /// The first page of the same server. This is all that is asked of an address that
    /// was only named: opening a path can do something, and text alone may not choose
    /// one.
    #[must_use]
    pub fn first_page(&self) -> Self {
        let end = self.url.len() - self.path().map_or(0, str::len);
        Self {
            url: format!("{}/", self.url[..end].trim_end_matches('/')),
            ..self.clone()
        }
    }

    /// Whether both are pages of one server: `http://localhost:8080/` and
    /// `http://[::1]:8080/help`.
    pub fn same_server(&self, other: &Self) -> bool {
        self.port == other.port && self.secure == other.secure
    }
}

/// The host as it is asked for, when it is this computer. "Every address"
/// (`0.0.0.0`, `[::]`) is what a server listens on, not somewhere to go.
fn loopback(url: &Url) -> Option<&'static str> {
    match url.host()? {
        Host::Domain("localhost") => Some("localhost"),
        Host::Ipv4(ip) if ip == std::net::Ipv4Addr::LOCALHOST => Some("127.0.0.1"),
        Host::Ipv6(ip) if ip == std::net::Ipv6Addr::LOCALHOST => Some("[::1]"),
        Host::Ipv4(ip) if ip.is_unspecified() => Some("localhost"),
        Host::Ipv6(ip) if ip.is_unspecified() => Some("localhost"),
        Host::Domain(_) | Host::Ipv4(_) | Host::Ipv6(_) => None,
    }
}

/// What to do when the page wants to go somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Visit {
    /// On this computer: it opens in the pane.
    Here,
    /// Somewhere else on the web. It never opens in the pane; the person can choose
    /// to open it in their own browser.
    Outside(OutsideLink),
    /// Not a page: a file, a script, another program's address.
    Refused,
}

/// A web address outside this computer that the page asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideLink {
    pub url: String,
    /// The site's name as the browser resolves it: an international name in its
    /// encoded form, so a look-alike letter shows.
    pub site: String,
}

/// Where the page in the pane may go.
pub fn visit(address: &str) -> Visit {
    // What an empty page and an inline frame report.
    if matches!(address, "about:blank" | "about:srcdoc") {
        return Visit::Here;
    }
    if address.len() > MAX_ADDRESS_BYTES * 4 {
        return Visit::Refused;
    }
    // A page made by the page itself keeps the address of the one that made it.
    let inner = address.strip_prefix("blob:");
    let Ok(url) = Url::parse(inner.unwrap_or(address)) else {
        return Visit::Refused;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Visit::Refused;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Visit::Refused;
    }
    // "Every address" is not one a page goes to; browsers treat it specially.
    let everywhere = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_unspecified(),
        Some(Host::Domain(_)) | None => false,
    };
    if everywhere {
        return Visit::Refused;
    }
    if loopback(&url).is_some() {
        return Visit::Here;
    }
    match url.host_str() {
        Some(site) if inner.is_none() && url.as_str().len() <= MAX_ADDRESS_BYTES => {
            Visit::Outside(OutsideLink {
                site: site.to_owned(),
                url: url.as_str().to_owned(),
            })
        }
        _ => Visit::Refused,
    }
}

// ---------------------------------------------------------------------------
// What Run starts
// ---------------------------------------------------------------------------

/// What pressing **Run** does by itself, without asking a helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPlan {
    /// A command in a terminal of the session.
    Script(ScriptPlan),
    /// The folder holds a plain page. Sovra serves its files itself, only to this
    /// computer; no program of the project starts.
    Page,
}

/// A script of `package.json`, with the package manager the project uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptPlan {
    /// The whole command, exactly as it is run: `npm install && npm run dev`.
    pub command: String,
    /// What the script itself runs, as `package.json` has it. Hidden characters are
    /// written out and a long one is cut.
    pub script: String,
    /// Whether the command first installs the project's parts.
    pub installs: bool,
}

/// Between getting the project's parts and running its script.
const INSTALL_FIRST: &str = " install && ";

impl RunPlan {
    /// The same start once the project's parts are there. `None` when it gets none.
    pub fn installed(&self) -> Option<Self> {
        let Self::Script(script) = self else {
            return None;
        };
        let (_, run) = script
            .command
            .split_once(INSTALL_FIRST)
            .filter(|_| script.installs)?;
        Some(Self::Script(ScriptPlan {
            command: run.to_owned(),
            script: script.script.clone(),
            installs: false,
        }))
    }

    /// Whether somebody who read this has read all that `now` does: it is the same, or
    /// what is left of it because the parts are there already.
    pub fn covers(&self, now: &Self) -> bool {
        self == now || self.installed().as_ref() == Some(now)
    }

    /// What a person reads before they press Run, and in the terminal.
    pub fn command(&self) -> Option<&str> {
        match self {
            Self::Script(script) => Some(&script.command),
            Self::Page => None,
        }
    }
}

/// A package manager. Its name is the command.
fn package_manager(files: &[&str], package: &Value) -> &'static str {
    const LOCKFILES: &[(&str, &str)] = &[
        ("package-lock.json", "npm"),
        ("npm-shrinkwrap.json", "npm"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
    ];
    let mut found: Vec<&'static str> = LOCKFILES
        .iter()
        .filter(|(file, _)| files.contains(file))
        .map(|(_, manager)| *manager)
        .collect();
    found.dedup();
    if let [only] = found[..] {
        return only;
    }
    // None, or several left behind by different tools: the project may say.
    let named = package
        .get("packageManager")
        .and_then(Value::as_str)
        .and_then(|text| text.split('@').next())
        .unwrap_or_default();
    ["npm", "pnpm", "yarn", "bun"]
        .into_iter()
        .find(|manager| *manager == named)
        .or_else(|| found.first().copied())
        .unwrap_or("npm")
}

/// What **Run** starts by itself in a folder: `entries` is the listing of the project
/// folder and `package_json` the text of that file. `None` when the project is of
/// another kind, or has no script Sovra knows how to start; the helper is asked then.
pub fn run_plan(entries: &[FolderEntry], package_json: Option<&str>) -> Option<RunPlan> {
    // The first manifest decides, so a Rust project that also has a package.json is
    // still built with cargo, by the helper.
    let (manifest, _) = manifest(entries)?;
    let web = manifest == "package.json";
    if !web && manifest != "index.html" {
        return None;
    }
    let files: Vec<&str> = entries
        .iter()
        .filter(|entry| !entry.is_folder)
        .map(|entry| entry.path.as_str())
        .collect();
    let has = |name: &str| entries.iter().any(|entry| entry.path == name);
    let script = package_json
        .filter(|text| web && text.len() <= MAX_PACKAGE_JSON_BYTES)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|package| {
            let (name, script) = ["dev", "start", "serve"].into_iter().find_map(|name| {
                let script = package.get("scripts")?.get(name)?.as_str()?.trim();
                (!script.is_empty()).then(|| (name, script.to_owned()))
            })?;
            let manager = package_manager(&files, &package);
            // A linked `node_modules` is listed as a file, and Yarn can keep the
            // project's parts in a file of its own instead.
            let installs = !has("node_modules") && !has(".pnp.cjs");
            let run = format!("{manager} run {name}");
            Some(ScriptPlan {
                command: if installs {
                    format!("{manager}{INSTALL_FIRST}{run}")
                } else {
                    run
                },
                script: one_line(&script, MAX_SCRIPT_CHARS),
                installs,
            })
        });
    match script {
        Some(script) => Some(RunPlan::Script(script)),
        None if files.contains(&"index.html") => Some(RunPlan::Page),
        None => None,
    }
}

/// `text` on one line with nothing hidden in it, cut at `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = visible(&flat);
    if shown.chars().count() <= max {
        return shown.into_owned();
    }
    let mut cut: String = shown.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

// ---------------------------------------------------------------------------
// How it goes
// ---------------------------------------------------------------------------

/// Commands for a session's live page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveCommand {
    /// Starts what the person just read. `plan` is what was on the button: when it does
    /// not cover what the project would start now ([`RunPlan::covers`]), nothing starts
    /// and the new command is shown first.
    /// Answers with [`super::CodeEvent::LiveOutput`].
    Start {
        session_id: String,
        plan: RunPlan,
        cols: u16,
        rows: u16,
    },
    /// Ends what Sovra started, with everything that belongs to it.
    Stop { session_id: String },
}

/// Who started what answers at the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedBy {
    /// Sovra, because the person pressed Run. Sovra can stop it.
    Sovra,
    /// A helper, or the person in a terminal of the session. Sovra only found it.
    Someone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivePhase {
    /// The program runs, and no page has answered yet.
    Starting {
        /// The last thing it printed.
        last_line: String,
        /// It has been going for a long time without a page.
        slow: bool,
    },
    Running {
        address: PageAddress,
    },
    /// It ended, or no longer answers, without that being a mistake.
    Stopped {
        why: Stopped,
    },
    Failed(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The person pressed Stop, or closed its terminal.
    ByPerson,
    /// The program ended by itself and reported no problem.
    Finished,
    /// The page was there and no longer answers.
    NoAnswer,
}

/// Why a start did not work, for someone who does not read programs' messages, with
/// the last lines for someone who does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: String,
    pub lines: Vec<String>,
}

/// One start, or one page found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRun {
    /// Different for each start of a session, so the page tells a new one apart.
    pub number: u64,
    pub started_by: StartedBy,
    /// What was started; `None` for a page Sovra serves itself or only found.
    pub command: Option<String>,
    /// The terminal it runs in, when it is one of the session's.
    pub console: Option<u32>,
    pub phase: LivePhase,
}

impl LiveRun {
    pub fn address(&self) -> Option<&PageAddress> {
        match &self.phase {
            LivePhase::Running { address } => Some(address),
            LivePhase::Starting { .. } | LivePhase::Stopped { .. } | LivePhase::Failed(_) => None,
        }
    }

    /// Whether its page may open without the person choosing that address. Pressing Run
    /// covers whatever that command prints. Of an address somebody else named, only a
    /// server's first page opens by itself: the rest came from text nobody approved.
    pub fn opens_by_itself(&self) -> bool {
        self.address()
            .is_some_and(|address| self.started_by == StartedBy::Sovra || address.path().is_none())
    }

    /// Whether Stop has something to stop.
    pub fn can_stop(&self) -> bool {
        self.started_by == StartedBy::Sovra
            && match self.phase {
                LivePhase::Starting { .. } | LivePhase::Running { .. } => true,
                LivePhase::Stopped { .. } | LivePhase::Failed(_) => false,
            }
    }

    /// The message put in the box by **Ask the helper to fix it**. The person reads
    /// it and presses Send. `None` unless the start failed.
    pub fn request_to_fix(&self) -> Option<String> {
        let LivePhase::Failed(failure) = &self.phase else {
            return None;
        };
        let what = self.command.as_deref().map_or_else(
            || "This project didn't start.".to_owned(),
            |command| format!("I pressed Run, which runs `{command}`, and it didn't work."),
        );
        let mut request = format!("{what} {}", failure.reason);
        if !failure.lines.is_empty() {
            // A fence longer than any in the output, so the output stays output.
            let longest = failure
                .lines
                .iter()
                .flat_map(|line| line.split(|c| c != '`').map(str::len))
                .max()
                .unwrap_or(0);
            let fence = "`".repeat(longest.max(2) + 1);
            request.push_str("\n\nThe last lines it printed:\n\n");
            request.push_str(&fence);
            request.push('\n');
            for line in &failure.lines {
                request.push_str(line);
                request.push('\n');
            }
            request.push_str(&fence);
        }
        request.push_str("\n\nPlease find out why and fix it, so that Run works.");
        Some(request)
    }
}

/// Everything a session's live page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveOutput {
    /// What Run would start; `None` when it asks the helper instead.
    pub plan: Option<RunPlan>,
    /// The latest start, or the page found last.
    pub run: Option<LiveRun>,
}

impl LiveOutput {
    /// The page that answers now.
    pub fn page(&self) -> Option<&PageAddress> {
        self.run.as_ref().and_then(LiveRun::address)
    }

    /// Whether something Sovra started is still going.
    pub fn busy(&self) -> bool {
        self.run.as_ref().is_some_and(LiveRun::can_stop)
    }
}

/// Why a start failed, in plain words, from its last lines. `opened` when its page was
/// there before.
pub fn failure(command: Option<&str>, lines: &[String], opened: bool) -> Failure {
    let kept = lines.len().saturating_sub(FAILURE_LINES);
    Failure {
        reason: reason(command, lines, opened),
        lines: lines[kept..].to_vec(),
    }
}

fn reason(command: Option<&str>, lines: &[String], opened: bool) -> String {
    let manager = command.and_then(|command| command.split(' ').next());
    // The newest message is the one that stopped it.
    for line in lines.iter().rev() {
        if let Some(program) = missing_program(line) {
            return if Some(program) == manager {
                format!(
                    "Sovra couldn't find {program}, the program that starts this project. It may not be installed on this computer."
                )
            } else {
                format!("A program this project needs ({program}) isn't installed.")
            };
        }
    }
    let text = lines.join("\n").to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let plain = if says(&["eaddrinuse", "address already in use", "already in use"]) {
        "Another program on this computer already uses the address this project wants."
    } else if says(&["no space left", "file watchers reached"]) {
        "This computer has run out of room for the project's files."
    } else if says(&[
        "enotfound",
        "eai_again",
        "econnreset",
        "etimedout",
        "enetunreach",
        "network request failed",
    ]) {
        "The project's parts couldn't be downloaded. Check the internet connection."
    } else if says(&[
        "ebadengine",
        "unsupported engine",
        "node.js version",
        "requires node",
        "incompatible with this version of node",
    ]) {
        "This project needs a different version of Node.js than this computer has."
    } else if says(&["eresolve", "etarget", "e404", "err_pnpm_"]) {
        "Some of the project's parts couldn't be installed together."
    } else if says(&["eacces", "eperm", "permission denied"]) {
        "This computer didn't let the project use one of its files."
    } else if says(&[
        "cannot find module",
        "cannot find package",
        "err_module_not_found",
        "module not found",
        "failed to resolve import",
    ]) {
        "A part this project needs is missing."
    } else if says(&[
        "syntaxerror",
        "failed to compile",
        "error ts",
        "parse error",
    ]) {
        "There is a mistake in the project's code."
    } else if opened {
        "It stopped working while its page was open."
    } else {
        "It stopped before a page opened."
    };
    plain.to_owned()
}

/// `vite` in `sh: 1: vite: not found`, `zsh: command not found: vite` and
/// `'vite' is not recognized as an internal or external command`.
fn missing_program(line: &str) -> Option<&str> {
    let named = |name: &str| {
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.@/+".contains(&byte))
    };
    let line = line.trim();
    let name = if let Some((_, name)) = line.split_once("command not found: ") {
        name
    } else if let Some((before, _)) = line.split_once(" is not recognized as an internal") {
        before.trim_matches(['\'', '"'])
    } else {
        let before = line
            .strip_suffix(": command not found")
            .or_else(|| line.strip_suffix(": not found"))?;
        before.rsplit(": ").next()?
    };
    let name = name.trim();
    named(name).then_some(name)
}

#[cfg(test)]
mod tests;
