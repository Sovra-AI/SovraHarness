//! Look for a person's running terminal tools. Process metadata is a hint about
//! ownership and location, never authority to send input. No command lines,
//! prompts, environments, or terminal contents go to the board.
use sovra_core::code::ConfigVariables;
use sovra_core::code::terminal_agents::{Agent, Provider};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(any(target_os = "linux", target_os = "macos", test))]
use {
    super::labels::Known,
    sovra_core::code::GitWorktree,
    std::{
        collections::{BTreeSet, HashMap},
        sync::LazyLock,
    },
};

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod worktrees;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use worktrees::Trees;

/// No terminal tools are looked for here, so there are no lists to keep.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[derive(Clone, Default)]
pub(super) struct Trees;

#[cfg(target_os = "linux")]
pub(super) fn terminal_ancestor(pid: u32) -> Option<Agent> {
    linux::ancestor(pid)
}

#[cfg(target_os = "linux")]
pub(super) fn codex_daemon_ancestor(pid: u32) -> bool {
    linux::daemon(pid)
}

#[cfg(target_os = "linux")]
pub(super) fn antigravity_daemon_ancestor(pid: u32) -> bool {
    linux::antigravity_daemon_ancestor(pid)
}

#[cfg(target_os = "linux")]
pub(super) fn is_codex_exe(exe: &Path) -> bool {
    native(exe) == Some(Provider::Codex)
}

#[cfg(target_os = "linux")]
pub(super) fn is_grok_exe(exe: &Path) -> bool {
    native(exe) == Some(Provider::Grok)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) async fn scan(
    _projects: &[String],
    _claude_dir: Option<&Path>,
    _home: PathBuf,
    _variables: Arc<ConfigVariables>,
    _trees: &Trees,
    _fresh: bool,
) -> Vec<Agent> {
    Vec::new()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) async fn scan(
    projects: &[String],
    claude_dir: Option<&Path>,
    home: PathBuf,
    variables: Arc<ConfigVariables>,
    known: &Trees,
    fresh: bool,
) -> Vec<Agent> {
    if projects.is_empty() {
        return Vec::new();
    }
    let projects = projects.to_owned();
    let config = claude_dir.map(Path::to_owned);
    let canonical = tokio::task::spawn_blocking(move || {
        let projects = projects
            .into_iter()
            .map(|name| {
                let path = std::fs::canonicalize(&name).unwrap_or_else(|_| PathBuf::from(&name));
                (path, name)
            })
            .collect::<Vec<_>>();
        #[cfg(target_os = "linux")]
        let (agents, servers) = linux::all(config.as_deref());
        #[cfg(target_os = "macos")]
        let (agents, servers) = {
            drop(config);
            (Vec::<Agent>::new(), Vec::new())
        };
        (projects, agents, servers)
    })
    .await;
    let Ok((projects, agents, servers)) = canonical else {
        return Vec::new();
    };
    #[cfg(target_os = "macos")]
    let agents = {
        drop(agents);
        mac::all().await
    };
    // Resolve repositories from known projects, never from provider-supplied
    // history paths. Include subfolders at the same location in linked trees.
    let scopes = scopes(&projects, known, fresh).await;
    let mut live = agents
        .into_iter()
        .filter_map(|a| scopes.attach(a))
        .collect::<Vec<_>>();
    // Each source can contribute to a running card and supply additional
    // sessions. A history index can be absent, locked or of a newer version.
    let fallback = live.clone();
    tokio::task::spawn_blocking(move || {
        let paths = super::folders::Folders::new(scopes.paths());
        let mut more = super::cli_activity::collect(&home, &variables, &paths, &mut live);
        more.extend(super::google_open::collect(
            &home, &variables, &paths, &servers, &mut live,
        ));
        live.extend(more.into_iter().filter_map(|agent| scopes.attach(agent)));
        finish(live)
    })
    .await
    .unwrap_or(fallback)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Scopes {
    // A direct project wins over a sibling at the same depth.
    roots: HashMap<PathBuf, String>,
    branches: HashMap<PathBuf, Option<String>>,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
impl Scopes {
    fn include(&mut self, folder: &Path, name: &str, trees: &[GitWorktree]) {
        self.roots.insert(folder.to_owned(), name.to_owned());
        let Some(tree) = trees
            .iter()
            .filter(|t| !t.prunable && folder.starts_with(&t.path))
            .max_by_key(|t| t.path.len())
        else {
            return;
        };
        let Ok(suffix) = folder.strip_prefix(&tree.path) else {
            return;
        };
        for item in trees.iter().filter(|t| !t.prunable) {
            let path = PathBuf::from(&item.path);
            // Joining nothing would add a slash, and the programs go by the exact name.
            let folder = if suffix.as_os_str().is_empty() {
                path.clone()
            } else {
                path.join(suffix)
            };
            self.roots.entry(folder).or_insert_with(|| name.to_owned());
            self.branches.insert(path, item.branch.clone());
        }
    }

    /// In the same order every time, so that a scan can tell that they are the same.
    fn paths(&self) -> Vec<String> {
        let mut paths = self
            .roots
            .keys()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect::<Vec<_>>();
        paths.sort_unstable();
        paths
    }

    fn attach(&self, mut agent: Agent) -> Option<Agent> {
        let path = Path::new(&agent.folder);
        if !path.is_absolute()
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            || agent.folder.chars().any(char::is_control)
        {
            return None;
        }
        let project = path.ancestors().find_map(|p| self.roots.get(p))?;
        project.clone_into(&mut agent.project);
        if let Some((root, branch)) = path
            .ancestors()
            .find_map(|p| self.branches.get_key_value(p))
        {
            agent.worktree_root = root.to_str().map(str::to_owned);
            // A historical session can refer to a different branch than the
            // one checked out today. Don't infer past activity from HEAD.
            if !agent.saved {
                agent.branch.clone_from(branch);
            }
        }
        Some(agent)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn finish(mut agents: Vec<Agent>) -> Vec<Agent> {
    static LABELS: LazyLock<Known> = LazyLock::new(Known::default);
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    agents.sort_by_key(|agent| (agent.saved, std::cmp::Reverse(agent.updated_at)));
    agents.retain(|agent| {
        if agent.id.is_empty() || !ids.insert(agent.id.clone()) {
            return false;
        }
        if let Some(id) = &agent.session_id {
            let unseen = seen.insert((agent.provider, id.clone()));
            // Each independent live process must remain addressable, even
            // when two clients are displaying the same provider session.
            if !unseen && !agent.can_receive_request() {
                return false;
            }
        }
        true
    });
    LABELS.check(&mut agents);
    agents
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn scopes(projects: &[(PathBuf, String)], known: &Trees, fresh: bool) -> Scopes {
    use super::super::git;
    use futures::{StreamExt as _, stream};
    use std::time::Duration;
    use worktrees::Look;
    let mut result = Scopes::default();
    for (folder, name) in projects {
        result.include(folder, name, &[]);
    }
    let mut wanted = Vec::new();
    for (folder, name) in projects {
        match known.recent(folder).filter(|_| !fresh) {
            Some(trees) => result.include(folder, name, &trees),
            None => wanted.push((folder.clone(), name.clone())),
        }
    }
    let mut queries = stream::iter(wanted)
        .map(|(folder, name)| async move {
            let (lists, at) = (known.clone(), folder.clone());
            let marks = match tokio::task::spawn_blocking(move || lists.look(&at, fresh)).await {
                Ok(Look::Same(trees)) => return (folder, name, trees),
                Ok(Look::Ask(marks)) => marks,
                Err(_) => None,
            };
            #[cfg(test)]
            super::testing::git_started();
            let (marks, trees) = match git::git_env(
                &folder,
                &[("GIT_ALLOW_PROTOCOL", ""), ("GIT_NO_LAZY_FETCH", "1")],
                &[
                    "-c",
                    "core.fsmonitor=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "worktree",
                    "list",
                    "--porcelain",
                    "-z",
                ],
                Duration::from_secs(2),
            )
            .await
            {
                Ok((true, data, _)) => (marks, GitWorktree::parse_list(&data)),
                Ok((false, _, error)) if git::turned_down(&error) => (marks, Vec::new()),
                // Stopped, refused or not installed: ask again soon.
                _ => (None, Vec::new()),
            };
            known.put(folder.clone(), marks, trees.clone());
            (folder, name, trees)
        })
        .buffered(4);
    // A stalled mount must not indefinitely block approvals for other projects.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Some((folder, name, trees))) =
        tokio::time::timeout_at(deadline, queries.next()).await
    {
        result.include(&folder, &name, &trees);
    }
    result
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn native(exe: &Path) -> Option<Provider> {
    let name = exe.file_name()?.to_str()?.trim_end_matches(" (deleted)");
    match name {
        "claude" => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        "grok" => Some(Provider::Grok),
        "agy" => Some(Provider::Antigravity),
        "gemini" => Some(Provider::Gemini),
        "opencode" | "opencode.exe" => Some(Provider::OpenCode),
        // Antigravity renames the running ELF during a self update.
        _ if name
            .strip_prefix("agy.")
            .and_then(|s| s.strip_suffix(".old"))
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(Provider::Antigravity)
        }
        _ if exe.parent().is_some_and(|p| p.ends_with("claude/versions"))
            && name.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            Some(Provider::Claude)
        }
        _ if name
            .strip_prefix("grok-")
            .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())) =>
        {
            Some(Provider::Grok)
        }
        _ if name.starts_with("codex-x86_64-") || name.starts_with("codex-aarch64-") => {
            Some(Provider::Codex)
        }
        _ => None,
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn runtime(exe: &Path) -> bool {
    matches!(
        exe.file_name().and_then(|n| n.to_str()),
        Some("node" | "nodejs" | "bun")
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn wrapped(script: &str) -> Option<Provider> {
    let path = Path::new(script);
    if path.ends_with("@anthropic-ai/claude-code/cli.js") {
        Some(Provider::Claude)
    } else if path.ends_with("@openai/codex/bin/codex.js") {
        Some(Provider::Codex)
    } else if path.ends_with("@google/gemini-cli/dist/index.js") {
        Some(Provider::Gemini)
    } else if path.ends_with("opencode-ai/bin/opencode") {
        Some(Provider::OpenCode)
    } else if path.parent()?.ends_with("bin") {
        native(path)
    } else {
        None
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn interactive(exe: &Path, args: &[&str]) -> Option<Provider> {
    let (provider, rest) = if runtime(exe) {
        let (script, rest) = args.split_first()?;
        (wrapped(script)?, rest)
    } else {
        (native(exe)?, args)
    };
    if matches!(
        rest.first().copied(),
        Some(
            "app-server"
                | "acp"
                | "mcp-server"
                | "mcp"
                | "exec"
                | "exec-server"
                | "serve"
                | "daemon"
                | "sdk"
                | "login"
                | "logout"
                | "agent-view"
                | "agents"
                | "attach"
                | "help"
                | "update"
                | "install"
                | "completion"
                | "doctor"
                | "plugin"
                | "plugins"
                | "config"
                | "upgrade"
                | "debug"
                | "status"
        )
    ) {
        return None;
    }
    if matches!(
        (provider, rest.first().copied()),
        (Provider::Codex, Some("e" | "review" | "sandbox" | "apply"))
            | (Provider::OpenCode, Some("run" | "web" | "auth"))
            | (Provider::Grok, Some("agent" | "leader" | "worker" | "wrap"))
            | (Provider::Antigravity, Some("server" | "remote-control"))
    ) {
        return None;
    }
    if rest
        .iter()
        .any(|arg| match arg.split('=').next().unwrap_or_default() {
            "--print" | "--headless" | "--bg-pty-host" | "--non-interactive"
            | "--output-format" | "--input-format" | "--version" | "--help" | "--stdio"
            | "--acp" => true,
            "--bg-spare" => provider != Provider::Claude,
            "-p" => provider != Provider::Codex,
            "--single" | "--prompt-file" | "--prompt-json" => provider == Provider::Grok,
            "--hub" => provider == Provider::Antigravity,
            "--prompt" => matches!(
                provider,
                Provider::Gemini | Provider::Antigravity | Provider::Grok
            ),
            _ => false,
        })
    {
        return None;
    }
    Some(provider)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn session_arg(provider: Provider, args: &[&str]) -> Option<String> {
    let mut rest = args.iter().copied().take_while(|arg| *arg != "--");
    match provider {
        Provider::OpenCode => {
            while let Some(arg) = rest.next() {
                let id = if matches!(arg, "-s" | "--session") {
                    rest.next()?
                } else if let Some(s) = arg.strip_prefix("--session=") {
                    s
                } else {
                    continue;
                };
                // An open session must not appear as a separate, resumable saved row.
                return crate::code::engine::delivery::valid_session_id(provider, id)
                    .then(|| id.to_owned());
            }
            None
        }
        Provider::Codex => {
            if rest.next()? != "resume" {
                return None;
            }
            for arg in rest {
                if arg == "--last" {
                    return None;
                }
                if arg.starts_with('-') {
                    continue;
                }
                return crate::code::engine::delivery::valid_session_id(provider, arg)
                    .then(|| arg.to_owned());
            }
            None
        }
        Provider::Antigravity => {
            while let Some(arg) = rest.next() {
                let id = if matches!(arg, "--conversation" | "--resume" | "-r") {
                    rest.next()?
                } else if let Some(s) = arg
                    .strip_prefix("--conversation=")
                    .or_else(|| arg.strip_prefix("--resume="))
                {
                    s
                } else {
                    continue;
                };
                return crate::code::engine::delivery::valid_session_id(provider, id)
                    .then(|| id.to_owned());
            }
            None
        }
        _ => None,
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Agent, Path, PathBuf, Provider, interactive, native, runtime};
    use nix::unistd::Uid;
    use serde::Deserialize;
    use std::{
        collections::HashMap,
        fs,
        io::Read as _,
        os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    };

    fn path(pid: u32) -> PathBuf {
        PathBuf::from(format!("/proc/{pid}"))
    }

    // The title between parentheses can contain spaces, closing parentheses
    // and newlines. Count from the *last* closing parenthesis (field 2).
    fn stat(pid: u32) -> Option<(u32, u64)> {
        let base = path(pid);
        if fs::metadata(&base).ok()?.uid() != Uid::current().as_raw() {
            return None;
        }
        let data = fs::read(base.join("stat")).ok()?;
        let mut fields = std::str::from_utf8(data.rsplit(|b| *b == b')').next()?)
            .ok()?
            .split_whitespace();
        let parent = fields.nth(1)?.parse().ok()?;
        let start = fields.nth(17)?.parse().ok()?;
        Some((parent, start))
    }

    fn ancestors(pid: u32) -> impl Iterator<Item = u32> {
        std::iter::successors(Some(pid), |at| {
            stat(*at)
                .map(|(parent, _)| parent)
                .filter(|p| *p > 1 && *p != *at)
        })
        .take(64)
    }

    /// Whose child each process is, looked up once for all the tools of one scan:
    /// the same few shells and windows started most of them.
    #[derive(Default)]
    struct Family(HashMap<u32, (Option<u32>, bool)>);

    impl Family {
        /// The processes `pid` comes from, and itself, with whether each is Sovra.
        fn of(&mut self, pid: u32) -> impl Iterator<Item = (u32, bool)> {
            let mut next = Some(pid);
            std::iter::from_fn(move || {
                let at = next?;
                let (parent, ours) = *self
                    .0
                    .entry(at)
                    .or_insert_with(|| (ancestors(at).nth(1), sovra(at)));
                next = parent;
                Some((at, ours))
            })
            .take(64)
        }
    }

    fn sovra(pid: u32) -> bool {
        pid == std::process::id()
            || fs::read_link(path(pid).join("exe"))
                .ok()
                .and_then(|exe| {
                    exe.file_name()?
                        .to_str()
                        .map(|n| n.trim_end_matches(" (deleted)") == "sovra")
                })
                .unwrap_or(false)
    }

    // Only inspect a bounded argument prefix for a known tool or JS launcher.
    // No arguments are kept. The executable, not a mutable argv[0] or terminal
    // title, identifies a native tool.
    fn arguments<T>(pid: u32, check: impl FnOnce(&[&str]) -> T) -> Option<T> {
        let mut bytes = Vec::new();
        fs::File::open(path(pid).join("cmdline"))
            .ok()?
            .take(4096)
            .read_to_end(&mut bytes)
            .ok()?;
        let args = bytes
            .split(|b| *b == 0)
            .skip(1)
            .take(48)
            .map(|b| std::str::from_utf8(b).unwrap_or_default())
            .collect::<Vec<_>>();
        Some(check(&args))
    }

    fn app_server(pid: u32) -> bool {
        let Some(identity) = stat(pid) else {
            return false;
        };
        fs::read_link(path(pid).join("exe")).is_ok_and(|exe| native(&exe) == Some(Provider::Codex))
            && arguments(pid, |args| args.first() == Some(&"app-server")) == Some(true)
            && stat(pid) == Some(identity)
    }

    pub(super) fn daemon(pid: u32) -> bool {
        let mut found = false;
        for at in ancestors(pid) {
            if at != pid && sovra(at) {
                return false;
            }
            found |= app_server(at);
        }
        found
    }

    fn antigravity_server(pid: u32) -> bool {
        let Some(identity) = stat(pid) else {
            return false;
        };
        fs::read_link(path(pid).join("exe"))
            .is_ok_and(|exe| native(&exe) == Some(Provider::Antigravity))
            && arguments(pid, |args| {
                matches!(args.first().copied(), Some("server" | "remote-control"))
            }) == Some(true)
            && stat(pid) == Some(identity)
    }

    pub(super) fn antigravity_daemon_ancestor(pid: u32) -> bool {
        let mut found = false;
        for at in ancestors(pid) {
            if at != pid && sovra(at) {
                return false;
            }
            found |= antigravity_server(at);
        }
        found
    }

    fn valid_terminal(path: &Path) -> bool {
        let Some(name) = path.to_str() else {
            return false;
        };
        name.strip_prefix("/dev/pts/")
            .or_else(|| name.strip_prefix("/dev/tty"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    /// The program of a process that may be one of the tools.
    fn tool(pid: u32) -> Option<PathBuf> {
        fs::read_link(path(pid).join("exe"))
            .ok()
            .filter(|exe| runtime(exe) || native(exe).is_some())
    }

    fn read_agent(pid: u32, config: Option<&Path>, family: &mut Family) -> Option<Agent> {
        let base = path(pid);
        // Nearly every process is no tool at all, and one look says so.
        tool(pid)?;
        let identity = stat(pid)?;
        let exe = tool(pid)?;
        let terminal = fs::read_link(base.join("fd/0")).ok()?;
        if !valid_terminal(&terminal) {
            return None;
        }
        let (provider, session_id, is_bg_spare) = arguments(pid, |args| {
            let provider = interactive(&exe, args)?;
            let bg_spare = provider == Provider::Claude && args.contains(&"--bg-spare");
            Some((provider, super::session_arg(provider, args), bg_spare))
        })??;
        let folder = fs::read_link(base.join("cwd")).ok()?;
        let folder = folder.to_str()?;
        if !folder.starts_with('/')
            || folder.ends_with(" (deleted)")
            || folder.chars().any(char::is_control)
            || family.of(pid).any(|(_, ours)| ours)
        {
            return None;
        }
        let started = identity.1;
        let mut agent = Agent {
            id: format!("terminal-{pid}-{started}"),
            session_id,
            pid,
            provider,
            folder: folder.to_owned(),
            project: folder.to_owned(),
            terminal: Some(terminal.to_str()?.to_owned()),
            ..Agent::default()
        };
        if provider == Provider::Claude {
            if let Some(dir) = config {
                claude(&mut agent, started, dir);
            }
            // Unclaimed Claude background spares have no verified session record.
            if is_bg_spare && agent.session_id.is_none() {
                return None;
            }
        }
        (stat(pid) == Some(identity)).then_some(agent)
    }

    pub(super) fn ancestor(pid: u32) -> Option<Agent> {
        let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")));
        // A shared Codex/Antigravity server's parent is just the first terminal
        // that launched it. A hook behind it must bind by session ID or cwd.
        ancestors(pid)
            .take_while(|at| {
                !app_server(*at) && !antigravity_server(*at) && (*at == pid || !sovra(*at))
            })
            .find_map(|at| read_agent(at, claude_dir.as_deref(), &mut Family::default()))
    }

    /// The tools that run in a terminal, and Antigravity's servers, which have none.
    pub(super) fn all(config: Option<&Path>) -> (Vec<Agent>, Vec<u32>) {
        let mut servers = Vec::new();
        let mut family = Family::default();
        let Ok(entries) = fs::read_dir("/proc") else {
            return (Vec::new(), servers);
        };
        let mut tools = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                if native(&tool(pid)?) == Some(Provider::Antigravity) && antigravity_server(pid) {
                    if servers.len() < 32 && !family.of(pid).any(|(_, ours)| ours) {
                        servers.push(pid);
                    }
                    return None;
                }
                read_agent(pid, config, &mut family)
            })
            .take(256)
            .collect::<Vec<_>>();
        // Some package managers keep a Node parent alive on the same tty as
        // the agent binary. The binary must be the card (and the hook owner).
        let mut wrappers = std::collections::BTreeSet::new();
        for child in &tools {
            for (parent, _) in family.of(child.pid).skip(1) {
                if tools.iter().any(|a| {
                    a.pid == parent && a.provider == child.provider && a.terminal == child.terminal
                }) {
                    wrappers.insert(parent);
                }
            }
        }
        tools.retain(|a| !wrappers.contains(&a.pid));
        tools.sort_by_key(|a| a.pid);
        (tools, servers)
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ClaudeProcess {
        pid: u32,
        proc_start: String,
        cwd: String,
        status: Option<String>,
        job_id: Option<String>,
        session_id: Option<String>,
        name: Option<String>,
        former_names: Option<Vec<ClaudeFormerName>>,
    }

    #[derive(Deserialize)]
    struct ClaudeFormerName {
        name: String,
    }

    // Only live, same-owner records tied to the exact process; an old session
    // file after PID reuse must never supply the identity of an unrelated job.
    pub(super) fn claude(agent: &mut Agent, started: u64, config: &Path) {
        let Some(session) = session(agent.pid, config) else {
            return;
        };
        if session.pid != agent.pid
            || session.proc_start != started.to_string()
            || session.cwd != agent.folder
        {
            return;
        }
        agent.session_id = session.session_id.filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
        agent.activity = match session.status.as_deref() {
            Some("idle") => Some("Idle".into()),
            Some("running" | "active" | "busy" | "working") => Some("Working".into()),
            Some("waiting" | "needs_input" | "blocked") => Some("Waiting for input".into()),
            _ => None,
        };
        let clean = |s: &str| {
            let t = s.trim();
            !t.is_empty() && !t.starts_with('<')
        };
        if agent.title.is_none() {
            agent.title = session.name.filter(|s| clean(s)).or_else(|| {
                session
                    .former_names
                    .and_then(|list| list.into_iter().rev().map(|n| n.name).find(|s| clean(s)))
            });
        }
        agent.claude_job = session.job_id.filter(|id| {
            id.len() == 8
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && fs::symlink_metadata(config.join("jobs").join(id))
                    .is_ok_and(|m| m.is_dir() && m.uid() == Uid::current().as_raw())
        });
    }

    fn session(pid: u32, config: &Path) -> Option<ClaudeProcess> {
        let name = config.join("sessions").join(format!("{pid}.json"));
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(name)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.uid() != Uid::current().as_raw() {
            return None;
        }
        serde_json::from_reader(file.take(32768)).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_family_is_looked_up_once_and_says_who_a_process_comes_from() {
            let me = std::process::id();
            let right = ancestors(me).map(|at| (at, sovra(at))).collect::<Vec<_>>();
            assert_eq!(right[0], (me, true));
            let mut family = Family::default();
            for _ in 0..2 {
                assert_eq!(family.of(me).collect::<Vec<_>>(), right);
            }
            assert_eq!(family.0.len(), right.len());
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Agent, Path, interactive, native, runtime};
    use std::{collections::BTreeMap, process::Stdio, time::Duration};
    use tokio::io::AsyncReadExt as _;

    // Never use a shell or a project-provided executable. A blocked lsof must
    // not hold the next scan open. Read a bounded amount, even on large hosts.
    async fn query(program: &str, args: &[&str]) -> Option<String> {
        let run = async {
            let mut child = tokio::process::Command::new(program)
                .args(args)
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .ok()?;
            let mut data = Vec::new();
            child
                .stdout
                .take()?
                .take(1024 * 1024)
                .read_to_end(&mut data)
                .await
                .ok()?;
            if data.len() >= 1024 * 1024 {
                return None;
            }
            child.wait().await.ok()?;
            String::from_utf8(data).ok()
        };
        tokio::time::timeout(Duration::from_secs(2), run)
            .await
            .ok()?
    }

    struct Process<'a> {
        parent: u32,
        started: String,
        tty: &'a str,
        exe: &'a Path,
    }

    fn process(line: &str) -> Option<(u32, Process<'_>)> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let parent = fields.next()?.parse().ok()?;
        let started = fields.by_ref().take(5).collect::<Vec<_>>().join("-");
        let tty = fields.next()?;
        let exe = Path::new(fields.last()?);
        Some((
            pid,
            Process {
                parent,
                started,
                tty,
                exe,
            },
        ))
    }

    pub(super) async fn all() -> Vec<Agent> {
        let uid = nix::unistd::Uid::current().as_raw().to_string();
        let Some(rows) = query(
            "/bin/ps",
            &["-ww", "-U", &uid, "-o", "pid=,ppid=,lstart=,tty=,comm="],
        )
        .await
        else {
            return Vec::new();
        };
        let processes = rows.lines().filter_map(process).collect::<BTreeMap<_, _>>();
        let mut candidates = BTreeMap::new();
        for (&pid, p) in &processes {
            if !p.tty.starts_with("tty") || (native(p.exe).is_none() && !runtime(p.exe)) {
                continue;
            }
            let mut at = p.parent;
            let mut ours = false;
            for _ in 0..64 {
                let Some(parent) = processes.get(&at) else {
                    break;
                };
                if at == std::process::id() || parent.exe.ends_with("sovra") {
                    ours = true;
                    break;
                }
                at = parent.parent;
            }
            if !ours && candidates.len() < 128 {
                candidates.insert(pid, p);
            }
        }
        if candidates.is_empty() {
            return Vec::new();
        }
        let ids = candidates
            .keys()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let Some(args) = query("/bin/ps", &["-ww", "-p", &ids, "-o", "pid=,args="]).await else {
            return Vec::new();
        };
        let Some(paths) = query(
            "/usr/sbin/lsof",
            &["-nP", "-a", "-p", &ids, "-d", "cwd", "-Fpn0"],
        )
        .await
        else {
            return Vec::new();
        };
        let mut folders = BTreeMap::new();
        let mut current = None;
        for value in paths.split('\0') {
            let value = value.trim_start_matches('\n');
            if let Some(pid) = value.strip_prefix('p') {
                current = pid.parse::<u32>().ok();
            } else if let (Some(pid), Some(path)) = (current, value.strip_prefix('n'))
                && path.starts_with('/')
                && !path.chars().any(char::is_control)
            {
                folders.insert(pid, path);
            }
        }
        let mut agents = BTreeMap::new();
        for line in args.lines() {
            let mut parts = line.split_whitespace();
            let Some(pid) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
                continue;
            };
            let (Some(p), Some(folder)) = (candidates.get(&pid), folders.get(&pid)) else {
                continue;
            };
            let arguments = parts.skip(1).take(48).collect::<Vec<_>>();
            let Some(provider) = interactive(p.exe, &arguments) else {
                continue;
            };
            agents.insert(
                pid,
                Agent {
                    id: format!("terminal-{pid}-{}", p.started),
                    session_id: super::session_arg(provider, &arguments),
                    pid,
                    provider,
                    terminal: Some(format!("/dev/{}", p.tty)),
                    folder: (*folder).into(),
                    project: (*folder).into(),
                    ..Agent::default()
                },
            );
        }
        let wrappers = agents
            .iter()
            .filter_map(|(pid, agent)| {
                let parent = candidates.get(pid)?.parent;
                let outer = agents.get(&parent)?;
                (outer.provider == agent.provider && outer.terminal == agent.terminal)
                    .then_some(parent)
            })
            .collect::<Vec<_>>();
        for pid in wrappers {
            agents.remove(&pid);
        }
        agents.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_opencode_identifiers_are_retained() {
        let session = |args: &[&str]| session_arg(Provider::OpenCode, args);
        assert_eq!(session(&["--session=ses_1AB"]).as_deref(), Some("ses_1AB"));
        assert_eq!(session(&["-s", "ses_3"]).as_deref(), Some("ses_3"));
        assert_eq!(
            session(&["--session", "ses_live-42"]).as_deref(),
            Some("ses_live-42")
        );
        assert!(session(&["--session=ses_"]).is_none());
        assert!(session(&["--session", "ses_../../file"]).is_none());
        assert!(session(&["--", "--session=ses_123"]).is_none());
        assert!(session_arg(Provider::Grok, &["-s", "ses_123"]).is_none());
    }

    #[test]
    fn a_running_session_supersedes_its_history_without_merging_independent_clients() {
        let mut a = Agent {
            id: "saved".into(),
            saved: true,
            session_id: Some("xyz".into()),
            ..Agent::default()
        };
        let mut agents = vec![a.clone()];
        for pid in [2, 3] {
            a.saved = false;
            a.pid = pid;
            a.id = pid.to_string();
            agents.push(a.clone());
        }
        let visible = finish(agents);
        assert_eq!(visible.len(), 2);
        assert!(visible.iter().all(Agent::can_receive_request));
    }

    #[test]
    fn direct_and_nested_worktree_matches_do_not_capture_siblings() {
        fn matching<'a>(
            folder: &str,
            projects: &'a [(PathBuf, String)],
            trees: &'a [GitWorktree],
        ) -> Option<(&'a str, Option<&'a GitWorktree>)> {
            let mut scope = Scopes::default();
            for (path, name) in projects {
                scope.include(path, name, trees);
            }
            let row = scope.attach(Agent {
                folder: folder.to_owned(),
                ..Agent::default()
            })?;
            let name = projects
                .iter()
                .find(|(_, name)| name == &row.project)?
                .1
                .as_str();
            Some((
                name,
                trees
                    .iter()
                    .find(|tree| Some(&tree.path) == row.worktree_root.as_ref()),
            ))
        }
        let trees = GitWorktree::parse_list(
            "worktree /home/me/store\0branch refs/heads/main\0\0worktree /trees/fix\0branch refs/heads/fix/button\0\0",
        );
        let project = |path: &str| (PathBuf::from(path), path.to_owned());
        let projects = [project("/home/me/store"), project("/home/me/store/app")];
        assert!(matching("/home/me/storefront", &projects, &trees).is_none());
        assert!(matching("/trees/fix-other", &projects, &trees).is_none());
        assert_eq!(
            matching("/trees/fix/app/src", &projects, &trees),
            Some(("/home/me/store/app", Some(&trees[1])))
        );
        assert_eq!(
            matching("/trees/fix/web", &projects, &trees),
            Some(("/home/me/store", Some(&trees[1])))
        );
        assert!(matching("/trees/fix/web", &projects[1..], &trees).is_none());
        let projects = [project("/home/me/store"), project("/trees/fix")];
        assert_eq!(
            matching("/trees/fix/app", &projects, &trees),
            Some(("/trees/fix", Some(&trees[1])))
        );
        assert_eq!(
            matching("/trees/fix/app", &projects, &[]),
            Some(("/trees/fix", None))
        );
    }

    #[test]
    fn accepts_real_executables_and_wrappers_but_not_internal_tools() {
        for (exe, args, expected) in [
            ("codex", vec!["resume"], Some(Provider::Codex)),
            ("codex", vec!["app-server"], None),
            ("codex", vec!["exec", "build"], None),
            ("codex", vec!["mcp-server"], None),
            ("claude", vec!["--bg-spare"], Some(Provider::Claude)),
            ("claude", vec!["-p", "hello"], None),
            ("claude", vec!["--bg-pty-host"], None),
            (
                "/home/u/.local/share/claude/versions/2.1.355",
                vec!["--resume"],
                Some(Provider::Claude),
            ),
            (
                "node",
                vec!["/opt/node_modules/@anthropic-ai/claude-code/cli.js"],
                Some(Provider::Claude),
            ),
            (
                "node",
                vec!["/opt/node_modules/@openai/codex/bin/codex.js", "exec"],
                None,
            ),
            (
                "node",
                vec!["/opt/node_modules/@google/gemini-cli/dist/index.js"],
                Some(Provider::Gemini),
            ),
            ("node", vec!["/projects/gemini.js"], None),
            ("grok-1.0.116-linux-x86_64", vec![], Some(Provider::Grok)),
            ("agy", vec![], Some(Provider::Antigravity)),
            (
                "agy.1797964051981795738.old",
                vec![],
                Some(Provider::Antigravity),
            ),
            ("agy.not-a-version.old", vec![], None),
            ("opencode.exe", vec![], Some(Provider::OpenCode)),
            ("agy", vec!["agentview"], Some(Provider::Antigravity)),
            ("agy", vec!["acp"], None),
            ("gemini", vec!["--acp"], None),
            ("grok", vec!["--single", "hello"], None),
            ("grok", vec!["agent", "leader"], None),
            ("grok", vec!["dashboard"], Some(Provider::Grok)),
            ("opencode", vec!["serve"], None),
            ("opencode", vec![], Some(Provider::OpenCode)),
            ("grok-server", vec![], None),
            ("codex-code-mode", vec![], None),
        ] {
            assert_eq!(interactive(Path::new(exe), &args), expected, "{exe}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn claude_metadata_requires_live_pid_start_and_folder() {
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        fs::create_dir(base.join("sessions")).unwrap();
        fs::create_dir_all(base.join("jobs/abcdef12")).unwrap();
        let mut agent = Agent {
            pid: 42,
            folder: "/projects/a".into(),
            ..Agent::default()
        };
        let snapshot = |id: &str, started: &str| {
            fs::write(
                base.join("sessions/42.json"),
                serde_json::json!({
                   "pid":42, "cwd":"/projects/a", "procStart":started,
                   "jobId":id, "status":"idle", "name":"never copied"
                })
                .to_string(),
            )
            .unwrap();
        };
        snapshot("abcdef12", "132");
        linux::claude(&mut agent, 131, base);
        assert_eq!(agent.activity, None);
        assert_eq!(agent.claude_job, None);
        snapshot("../jobs/abcdef12", "131");
        linux::claude(&mut agent, 131, base);
        assert_eq!(agent.claude_job, None);
        snapshot("abcdef12", "131");
        agent.folder = "/projects/b".into();
        linux::claude(&mut agent, 131, base);
        assert_eq!(agent.claude_job, None);
        agent.folder = "/projects/a".into();
        linux::claude(&mut agent, 131, base);
        assert_eq!(agent.activity.as_deref(), Some("Idle"));
        assert_eq!(agent.claude_job.as_deref(), Some("abcdef12"));
    }
}
