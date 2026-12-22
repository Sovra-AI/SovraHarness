//! Look for a person's running terminal tools. Process metadata is a hint about
//! ownership and location, never authority to send input. No command lines,
//! prompts, environments, or terminal contents go to the board.
use sovra_core::code::terminal_agents::{Agent, Provider};
use std::path::Path;

#[cfg(any(target_os = "linux", target_os = "macos", test))]
use {
    sovra_core::code::GitWorktree,
    std::{
        collections::{BTreeMap, BTreeSet},
        path::PathBuf,
        time::Duration,
    },
};

#[cfg(target_os = "linux")]
pub(super) fn terminal_ancestor(pid: u32) -> Option<Agent> {
    linux::ancestor(pid)
}

#[cfg(target_os = "linux")]
pub(super) fn codex_daemon_ancestor(pid: u32) -> bool {
    linux::daemon(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) async fn scan(_projects: &[String], _claude_dir: Option<&Path>) -> Vec<Agent> {
    Vec::new()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) async fn scan(projects: &[String], claude_dir: Option<&Path>) -> Vec<Agent> {
    use super::super::git;
    use futures::{StreamExt as _, stream};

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
        let agents = linux::all(config.as_deref());
        #[cfg(target_os = "macos")]
        let agents = {
            drop(config);
            Vec::<Agent>::new()
        };
        (projects, agents)
    })
    .await;
    let Ok((projects, agents)) = canonical else {
        return Vec::new();
    };
    #[cfg(target_os = "macos")]
    let agents = {
        drop(agents);
        mac::all().await
    };
    // One query per distinct working folder, even if it has many terminals.
    // Never execute Git in a path taken from its own output.
    let folders = agents
        .iter()
        .map(|a| a.folder.clone())
        .collect::<BTreeSet<_>>();
    let lists = stream::iter(folders)
        .map(|folder| async move {
            let trees = match git::git_env(
                Path::new(&folder),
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
                Ok((true, data, _)) => GitWorktree::parse_list(&data),
                _ => Vec::new(),
            };
            (folder, trees)
        })
        .buffer_unordered(4)
        .collect::<BTreeMap<_, _>>()
        .await;
    agents
        .into_iter()
        .filter_map(|mut agent| {
            let (project, tree) = matching(&agent.folder, &projects, lists.get(&agent.folder)?)?;
            project.clone_into(&mut agent.project);
            if let Some(tree) = tree {
                agent.worktree_root = Some(tree.path.clone());
                agent.branch.clone_from(&tree.branch);
            }
            Some(agent)
        })
        .collect()
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn matching<'a>(
    folder: &str,
    projects: &'a [(PathBuf, String)],
    trees: &'a [GitWorktree],
) -> Option<(&'a str, Option<&'a GitWorktree>)> {
    let folder = Path::new(folder);
    let tree = trees
        .iter()
        .filter(|t| !t.prunable && folder.starts_with(&t.path))
        .max_by_key(|t| t.path.len());
    let project_at = |p: &Path| {
        projects
            .iter()
            .filter(|(path, _)| p.starts_with(path))
            .max_by_key(|(path, _)| path.components().count())
            .map(|(_, name)| name.as_str())
    };
    // Prefer a project opened directly at this checkout. A project inside a
    // repository maps to the same subdirectory of each linked worktree.
    let project = project_at(folder).or_else(|| {
        let suffix = folder.strip_prefix(&tree?.path).ok()?;
        trees
            .iter()
            .filter(|t| !t.prunable)
            .find_map(|t| project_at(&Path::new(&t.path).join(suffix)))
    })?;
    Some((project, tree))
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
        "opencode" => Some(Provider::OpenCode),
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
            | (
                Provider::Grok,
                Some("agent" | "leader" | "dashboard" | "worker" | "wrap")
            )
            | (
                Provider::Antigravity,
                Some("agentview" | "server" | "remote-control")
            )
    ) {
        return None;
    }
    if rest
        .iter()
        .any(|arg| match arg.split('=').next().unwrap_or_default() {
            "--print" | "--headless" | "--bg-pty-host" | "--bg-spare" | "--non-interactive"
            | "--output-format" | "--input-format" | "--version" | "--help" | "--stdio"
            | "--acp" => true,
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

#[cfg(target_os = "linux")]
mod linux {
    use super::{Agent, Path, PathBuf, Provider, interactive, native, runtime};
    use nix::unistd::Uid;
    use serde::Deserialize;
    use std::{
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

    fn valid_terminal(path: &Path) -> bool {
        let Some(name) = path.to_str() else {
            return false;
        };
        name.strip_prefix("/dev/pts/")
            .or_else(|| name.strip_prefix("/dev/tty"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    fn read_agent(pid: u32, config: Option<&Path>) -> Option<Agent> {
        let base = path(pid);
        let identity = stat(pid)?;
        let exe = fs::read_link(base.join("exe")).ok()?;
        if !runtime(&exe) && native(&exe).is_none() {
            return None;
        }
        let terminal = fs::read_link(base.join("fd/0")).ok()?;
        if !valid_terminal(&terminal) {
            return None;
        }
        let provider = arguments(pid, |args| interactive(&exe, args))??;
        let folder = fs::read_link(base.join("cwd")).ok()?;
        let folder = folder.to_str()?;
        if !folder.starts_with('/')
            || folder.ends_with(" (deleted)")
            || folder.chars().any(char::is_control)
            || ancestors(pid).any(sovra)
        {
            return None;
        }
        let started = identity.1;
        let mut agent = Agent {
            id: format!("terminal-{pid}-{started}"),
            pid,
            provider,
            folder: folder.to_owned(),
            project: folder.to_owned(),
            terminal: Some(terminal.to_str()?.to_owned()),
            ..Agent::default()
        };
        if provider == Provider::Claude
            && let Some(dir) = config
        {
            claude(&mut agent, started, dir);
        }
        (stat(pid) == Some(identity)).then_some(agent)
    }

    pub(super) fn ancestor(pid: u32) -> Option<Agent> {
        // A shared Codex server's parent is just the first terminal that
        // launched it. A hook behind it must use the unambiguous cwd match.
        ancestors(pid)
            .take_while(|at| !app_server(*at) && (*at == pid || !sovra(*at)))
            .find_map(|at| read_agent(at, None))
    }

    pub(super) fn all(config: Option<&Path>) -> Vec<Agent> {
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut tools = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| read_agent(pid, config))
            .take(256)
            .collect::<Vec<_>>();
        // Some package managers keep a Node parent alive on the same tty as
        // the agent binary. The binary must be the card (and the hook owner).
        let mut wrappers = std::collections::BTreeSet::new();
        for child in &tools {
            for parent in ancestors(child.pid).skip(1) {
                if tools.iter().any(|a| {
                    a.pid == parent && a.provider == child.provider && a.terminal == child.terminal
                }) {
                    wrappers.insert(parent);
                }
            }
        }
        tools.retain(|a| !wrappers.contains(&a.pid));
        tools.sort_by_key(|a| a.pid);
        tools
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Session {
        pid: u32,
        proc_start: String,
        cwd: String,
        status: Option<String>,
        job_id: Option<String>,
    }

    // Only live, same-owner records tied to the exact process; an old session
    // file after PID reuse must never offer "Open Claude" for a different job.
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
        agent.activity = match session.status.as_deref() {
            Some("idle") => Some("Idle".into()),
            Some("running" | "active" | "busy" | "working") => Some("Working".into()),
            Some("waiting" | "needs_input" | "blocked") => Some("Waiting in terminal".into()),
            _ => None,
        };
        agent.claude_job = session.job_id.filter(|id| {
            id.len() == 8
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && fs::symlink_metadata(config.join("jobs").join(id))
                    .is_ok_and(|m| m.is_dir() && m.uid() == Uid::current().as_raw())
        });
    }

    fn session(pid: u32, config: &Path) -> Option<Session> {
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
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Agent, BTreeMap, Duration, Path, interactive, native, runtime};
    use std::process::Stdio;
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
    fn direct_and_nested_worktree_matches_do_not_capture_siblings() {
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
            ("claude", vec!["--bg-spare"], None),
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
            ("agy", vec!["agentview"], None),
            ("agy", vec!["acp"], None),
            ("gemini", vec!["--acp"], None),
            ("grok", vec!["--single", "hello"], None),
            ("grok", vec!["agent", "leader"], None),
            ("grok", vec!["dashboard"], None),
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
