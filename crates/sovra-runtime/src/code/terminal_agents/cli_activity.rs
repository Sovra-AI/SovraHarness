//! Local session indexes. These formats are provider-owned, versioned hints.
//! A stale or missing record cannot create an approval channel. Only structured
//! names and a vocabulary of tool categories reach the desktop.
mod hierarchy;
mod remembered;
mod turns;
use super::{
    databases::{Answers, database},
    folders::{Folders, Names, within},
};
use nix::unistd::Uid;
pub(super) use remembered::Remembered;
use remembered::names;
use rusqlite::Connection;
use serde::Deserialize;
use sovra_core::code::{
    ConfigVariables,
    terminal_agents::{Agent, Entry, Provider},
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read as _, Seek as _, SeekFrom},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::UNIX_EPOCH,
};

pub(super) fn conversation(
    agent: &Agent,
    home: &Path,
    claude_dir: Option<&Path>,
    variables: &ConfigVariables,
) -> Vec<Entry> {
    turns::read(agent, home, claude_dir, variables).unwrap_or_default()
}

fn base(home: &Path, variables: &ConfigVariables, key: &str, default: &str) -> PathBuf {
    variables
        .get(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(default))
}

pub(super) fn collect(
    home: &Path,
    variables: &ConfigVariables,
    projects: &Folders,
    live: &mut [Agent],
) -> Vec<Agent> {
    if projects.names().is_empty() {
        return Vec::new();
    }
    let dir = |key, default| base(home, variables, key, default);
    let mut sessions = Vec::new();
    claude(
        &dir("CLAUDE_CONFIG_DIR", ".claude"),
        projects,
        live,
        &mut sessions,
    );
    grok(&dir("GROK_HOME", ".grok"), projects, live, &mut sessions);
    codex(&dir("CODEX_HOME", ".codex"), projects, live, &mut sessions);
    for row in sessions.iter_mut().chain(live) {
        // What a title says is checked with the other labels, once all are found.
        if let Some(title) = &row.title
            && (!clean_title(title) || title.len() > 256 * 1024)
        {
            row.title = None;
        }
    }
    sessions
}

fn clean_title(title: &str) -> bool {
    let trimmed = title.trim();
    !trimmed.is_empty() && !trimmed.starts_with('<')
}

fn owned(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == Uid::effective().as_raw() && if directory { m.is_dir() } else { m.is_file() }
    })
}

fn file(path: &Path) -> Option<File> {
    #[cfg(test)]
    super::testing::file_opened();
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let info = f.metadata().ok()?;
    (info.uid() == Uid::effective().as_raw() && info.is_file()).then_some(f)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Option<T> {
    file(path).and_then(|f| parse_json(f, limit))
}

fn parse_json<T: serde::de::DeserializeOwned>(f: File, limit: u64) -> Option<T> {
    if f.metadata().ok()?.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(limit).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn recent_lines(f: &mut File, count: u64) -> Option<Vec<u8>> {
    let from = f.metadata().ok()?.len().saturating_sub(count);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    f.take(count).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn identifier(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn timestamp(value: &str) -> Option<u64> {
    value
        .parse::<jiff::Timestamp>()
        .ok()?
        .as_second()
        .try_into()
        .ok()
}

fn session(provider: Provider, id: &str, folder: String) -> Agent {
    Agent {
        id: format!("session-{}-{id}", provider.program()),
        provider,
        folder,
        saved: true,
        session_id: Some(id.into()),
        activity: Some("Saved".into()),
        ..Agent::default()
    }
}

fn tool(name: &str) -> &'static str {
    match name {
        "Read" | "read_file" | "list_dir" | "hashline_read" => "Reading files",
        "Grep" | "Glob" | "grep" | "search" | "hashline_grep" => "Searching the project",
        "Edit" | "Write" | "fileChange" | "write_file" | "edit_file" | "apply_patch"
        | "search_replace" | "write" | "hashline_edit" | "StrReplace" | "Delete" => "Editing files",
        "Bash" | "commandExecution" | "run_terminal_command" | "Shell" => "Running a command",
        "WebSearch" | "WebFetch" | "webSearch" | "web_search" | "web_fetch" => "Searching the web",
        "Agent"
        | "Task"
        | "subAgentActivity"
        | "collabAgentToolCall"
        | "spawn_subagent"
        | "get_command_or_subagent_output"
        | "wait_commands_or_subagents"
        | "kill_command_or_subagent" => "Working with helpers",
        "monitor" => "Watching a command",
        "imageView" => "Viewing an image",
        "sleep" => "Waiting",
        "mcpToolCall" => "Using a connected tool",
        "reasoning" => "Thinking",
        "agentMessage" => "Writing a reply",
        "contextCompaction" => "Summarizing the conversation",
        "userMessage" => "Reading the request",
        _ => "Using a tool",
    }
}

// Claude's JSONL files can contain huge requests. Read just the ends, deserialize
// only named metadata fields and check the actual folder (path slugs collide).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeRecord {
    #[serde(rename = "type")]
    kind: String,
    session_id: String,
    cwd: Option<String>,
    git_branch: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    tools: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ClaudeRoster {
    workers: std::collections::BTreeMap<String, ClaudeWorker>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeWorker {
    pid: u32,
    proc_start: String,
    repl_pid: Option<u32>,
    repl_proc_start: Option<String>,
    session_id: String,
    cwd: String,
    dispatch: Option<ClaudeDispatch>,
}

#[derive(Deserialize)]
struct ClaudeDispatch {
    short: Option<String>,
    launch: Option<ClaudeLaunch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLaunch {
    transcript_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeSessionFile {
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeJobState {
    session_id: Option<String>,
    state: Option<String>,
    needs: Option<String>,
    name: Option<String>,
    intent: Option<String>,
    in_flight: Option<ClaudeInFlight>,
    fan: Option<Vec<ClaudeFanItem>>,
}

#[derive(Deserialize)]
struct ClaudeInFlight {
    tasks: Option<u64>,
    queued: Option<u64>,
    kinds: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeFanItem {
    id: Option<String>,
    kind: Option<String>,
    label: Option<String>,
    done_at: Option<serde_json::Value>,
}

struct ClaudeJobInfo {
    activity: &'static str,
    summary: Option<&'static str>,
    title: Option<String>,
    active_subagents: std::collections::BTreeMap<String, Option<String>>,
}

/// What is kept of a job's file, which can also hold the request itself.
struct ClaudeJob {
    session: Option<String>,
    blocked: bool,
    info: ClaudeJobInfo,
}

fn claude_job(path: &Path) -> Option<Arc<ClaudeJob>> {
    static JOBS: LazyLock<Remembered<Arc<ClaudeJob>>> = LazyLock::new(Remembered::default);
    JOBS.get(path, |f| {
        let mut state: ClaudeJobState = parse_json(f, 256 * 1024)?;
        Some(Arc::new(ClaudeJob {
            session: state.session_id.take(),
            blocked: state.state.as_deref() == Some("blocked"),
            info: claude_job_info(state),
        }))
    })
}

fn claude_job_info(state: ClaudeJobState) -> ClaudeJobInfo {
    let mut active_subagents = std::collections::BTreeMap::new();
    for item in state.fan.unwrap_or_default() {
        if item.kind.as_deref() == Some("agent")
            && item.done_at.is_none()
            && let Some(id) = item.id.filter(|s| hierarchy::claude_id(s))
        {
            let label = item.label.filter(|l| clean_title(l));
            active_subagents.insert(id, label);
        }
    }
    let in_flight = state.in_flight.unwrap_or(ClaudeInFlight {
        tasks: None,
        queued: None,
        kinds: None,
    });
    let tasks = in_flight.tasks.unwrap_or_default();
    let queued = in_flight.queued.unwrap_or_default();
    let kinds = in_flight.kinds.unwrap_or_default();
    let blocked = state.state.as_deref() == Some("blocked");
    let (activity, summary) = if blocked {
        let rate_limited = state
            .needs
            .as_deref()
            .is_some_and(|n| n.trim().to_ascii_lowercase().starts_with("rate limited"));
        (
            "Waiting for input",
            Some(if rate_limited {
                "Rate limited"
            } else {
                "Waiting for input"
            }),
        )
    } else if matches!(state.state.as_deref(), Some("working" | "running"))
        || tasks > 0
        || queued > 0
    {
        let sum = if kinds.iter().any(|k| k == "local_agent") {
            "Working with helpers"
        } else if kinds.iter().any(|k| k == "local_bash") {
            "Running a command"
        } else if tasks > 0 {
            "Running background tasks"
        } else {
            "Working on the request"
        };
        ("Working", Some(sum))
    } else if matches!(state.state.as_deref(), Some("idle" | "done")) {
        ("Idle", None)
    } else {
        ("Open", None)
    };
    let title = state
        .name
        .filter(|s| clean_title(s))
        .or_else(|| state.intent.filter(|s| clean_title(s)));
    ClaudeJobInfo {
        activity,
        summary,
        title,
        active_subagents,
    }
}

/// The job of a session that is open now.
fn claude_job_state(base: &Path, job_id: &str, expected_session: &str) -> Option<Arc<ClaudeJob>> {
    if job_id.len() != 8 || !job_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    claude_job(&base.join("jobs").join(job_id).join("state.json"))
        .filter(|job| job.session.as_deref() == Some(expected_session))
}

fn claude_blocked_jobs(base: &Path) -> std::collections::BTreeMap<String, Arc<ClaudeJob>> {
    let mut out = std::collections::BTreeMap::new();
    let jobs = base.join("jobs");
    for name in names(&jobs).iter().take(256) {
        let Some(job_id) = name
            .to_str()
            .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        let Some(job) = claude_job(&jobs.join(job_id).join("state.json")) else {
            continue;
        };
        if job.blocked
            && let Some(session) = job.session.clone().filter(|s| identifier(s))
        {
            out.insert(session, job);
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn proc_start_and_exe(pid: u32) -> Option<(u64, PathBuf)> {
    let base = PathBuf::from(format!("/proc/{pid}"));
    if fs::metadata(&base).ok()?.uid() != Uid::effective().as_raw() {
        return None;
    }
    let data = fs::read(base.join("stat")).ok()?;
    let mut fields = std::str::from_utf8(data.rsplit(|b| *b == b')').next()?)
        .ok()?
        .split_whitespace();
    let start = fields.nth(19)?.parse().ok()?;
    let exe = fs::read_link(base.join("exe")).ok()?;
    Some((start, exe))
}

#[cfg(target_os = "linux")]
fn is_claude_exe(exe: &Path) -> bool {
    let Some(name) = exe
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.trim_end_matches(" (deleted)"))
    else {
        return false;
    };
    name == "claude"
        || (exe.parent().is_some_and(|p| p.ends_with("claude/versions"))
            && name.starts_with(|c: char| c.is_ascii_digit()))
}

struct VerifiedClaudeWorker {
    pid: u32,
    cwd: String,
    transcript: Option<PathBuf>,
    job_id: Option<String>,
    session_status: Option<&'static str>,
    session_title: Option<String>,
}

fn claude_workers(
    base: &Path,
    projects: &Folders,
    verify_exe: bool,
) -> std::collections::BTreeMap<String, VerifiedClaudeWorker> {
    let mut result = std::collections::BTreeMap::new();
    let Some(roster): Option<ClaudeRoster> =
        read_json(&base.join("daemon/roster.json"), 512 * 1024)
    else {
        return result;
    };
    for worker in roster.workers.into_values() {
        if !identifier(&worker.session_id) {
            continue;
        }
        let (check_pid, check_start) = match (worker.repl_pid, worker.repl_proc_start.as_deref()) {
            (Some(rp), Some(rs)) => (rp, rs),
            _ => (worker.pid, worker.proc_start.as_str()),
        };
        let Ok(expected_start) = check_start.parse::<u64>() else {
            continue;
        };
        #[cfg(target_os = "linux")]
        let alive = proc_start_and_exe(check_pid).is_some_and(|(actual, exe)| {
            actual == expected_start && (!verify_exe || is_claude_exe(&exe))
        });
        #[cfg(not(target_os = "linux"))]
        let alive = {
            let _ = (expected_start, verify_exe);
            false
        };
        if !alive {
            continue;
        }
        let session_file: Option<ClaudeSessionFile> = read_json(
            &base.join("sessions").join(format!("{check_pid}.json")),
            32768,
        )
        .filter(|s: &ClaudeSessionFile| {
            s.pid == check_pid
                && s.proc_start == check_start
                && s.session_id.as_deref() == Some(worker.session_id.as_str())
        });
        let cwd = session_file
            .as_ref()
            .map_or(worker.cwd.as_str(), |s| s.cwd.as_str());
        if !projects.hold(cwd) {
            continue;
        }
        let session_status = session_file
            .as_ref()
            .and_then(|s| match s.status.as_deref() {
                Some("busy" | "running" | "active" | "working") => Some("Working"),
                Some("waiting" | "needs_input" | "blocked") => Some("Waiting for input"),
                Some("idle") => Some("Idle"),
                _ => None,
            });
        let session_title = session_file.as_ref().and_then(|s| {
            s.name.clone().filter(|t| clean_title(t)).or_else(|| {
                s.former_names.as_ref().and_then(|list| {
                    list.iter()
                        .rev()
                        .map(|n| n.name.clone())
                        .find(|t| clean_title(t))
                })
            })
        });
        let job_id = session_file
            .as_ref()
            .and_then(|s| s.job_id.clone())
            .or_else(|| worker.dispatch.as_ref().and_then(|d| d.short.clone()));
        let transcript = worker
            .dispatch
            .and_then(|d| d.launch)
            .and_then(|l| l.transcript_path)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && owned(p, false));
        result.insert(
            worker.session_id,
            VerifiedClaudeWorker {
                pid: check_pid,
                cwd: cwd.to_owned(),
                transcript,
                job_id,
                session_status,
                session_title,
            },
        );
    }
    result
}

#[derive(Deserialize)]
struct ClaudeTail {
    #[serde(rename = "type")]
    kind: String,
    operation: Option<String>,
    message: Option<ClaudeTailMessage>,
}

#[derive(Deserialize)]
struct ClaudeTailMessage {
    stop_reason: Option<String>,
}

fn claude_live_activity(path: &Path) -> &'static str {
    static LAST: LazyLock<Remembered<&'static str>> = LazyLock::new(Remembered::default);
    LAST.get(path, |mut f| {
        Some(claude_last_step(&recent_lines(&mut f, 65536)?))
    })
    .unwrap_or("Open")
}

fn claude_last_step(bytes: &[u8]) -> &'static str {
    let mut removed_queue = false;
    for line in bytes.split(|b| *b == b'\n').rev() {
        let Ok(entry) = serde_json::from_slice::<ClaudeTail>(line) else {
            continue;
        };
        match entry.kind.as_str() {
            "queue-operation" => match entry.operation.as_deref() {
                Some("remove") => removed_queue = true,
                Some("enqueue") if !removed_queue => return "Working",
                _ => {}
            },
            "call-started" | "api-request" | "user" | "tool_result" => return "Working",
            "assistant" => {
                return match entry.message.and_then(|m| m.stop_reason).as_deref() {
                    Some("tool_use") => "Working",
                    Some("end_turn") => "Idle",
                    _ => "Open",
                };
            }
            _ => {}
        }
    }
    "Open"
}

fn claude_record(path: &Path, projects: &Folders) -> Option<Agent> {
    static READ: LazyLock<Remembered<Agent>> = LazyLock::new(Remembered::default);
    let id = path.file_stem()?.to_str()?;
    if !identifier(id) {
        return None;
    }
    // Which projects are open is no part of what the file says.
    READ.get(path, |f| claude_session(f, id))
        .filter(|row| projects.hold(&row.folder))
}

fn claude_session(mut f: File, id: &str) -> Option<Agent> {
    let mut head = Vec::new();
    f.by_ref().take(32768).read_to_end(&mut head).ok()?;
    let tail = recent_lines(&mut f, 65536)?;
    let mut branch = None;
    let mut folder: Option<String> = None;
    let mut title = None;
    let mut generated = None;
    let mut action = None;
    for row in head
        .split(|b| *b == b'\n')
        .chain(tail.split(|b| *b == b'\n'))
    {
        let Ok(record) = serde_json::from_slice::<ClaudeRecord>(row) else {
            continue;
        };
        if record.session_id != id {
            continue;
        }
        if let Some(cwd) = record.cwd {
            // Sessions can move into a worktree mid-conversation; prefer latest cwd.
            folder = Some(cwd);
        }
        if record.git_branch.is_some() {
            branch = record.git_branch;
        }
        match record.kind.as_str() {
            "custom-title" => {
                if let Some(t) = record.custom_title.filter(|s| clean_title(s)) {
                    title = Some(t);
                }
            }
            "ai-title" => {
                if let Some(t) = record.ai_title.filter(|s| clean_title(s)) {
                    generated = Some(t);
                }
            }
            "tools-used" => {
                action = record
                    .tools
                    .as_ref()
                    .and_then(|tools| tools.last())
                    .map(|name| tool(name));
            }
            _ => {}
        }
    }
    let mut row = session(Provider::Claude, id, folder?);
    row.title = title.or(generated);
    row.branch = branch;
    row.summary = action.map(|a| format!("Recent activity · {a}"));
    row.updated_at = f
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|t| t.as_secs());
    Some(row)
}

fn claude(base: &Path, projects: &Folders, live: &mut [Agent], out: &mut Vec<Agent>) {
    let workers = claude_workers(base, projects, true);
    let blocked_jobs = claude_blocked_jobs(base);
    let mut seen = BTreeSet::new();
    let empty_subagents = std::collections::BTreeMap::new();
    let root = base.join("projects");
    if owned(&root, true) {
        let slugs = projects
            .names()
            .iter()
            .map(|p| p.replace(|c: char| !c.is_ascii_alphanumeric(), "-"))
            .collect::<Vec<_>>();
        let mut budget = 512;
        let mut helper_budget = 512;
        'scan: for dir in names(&root).iter().take(2048) {
            let name = dir.to_string_lossy();
            if !slugs.iter().any(|slug| name.starts_with(slug)) {
                continue;
            }
            let dir = root.join(dir);
            for file in names(&dir).iter().take(2048) {
                if Path::new(file).extension().is_none_or(|s| s != "jsonl") {
                    continue;
                }
                let path = dir.join(file);
                if budget == 0 {
                    break 'scan;
                }
                budget -= 1;
                let Some(mut row) = claude_record(&path, projects) else {
                    continue;
                };
                let mut active_job: Option<Arc<ClaudeJob>> = None;
                let mut verified_activity: Option<(&'static str, Option<&'static str>)> = None;
                if let Some(id) = row.session_id.as_deref() {
                    seen.insert(id.to_owned());
                    let live_job_id =
                        workers
                            .get(id)
                            .and_then(|w| w.job_id.as_deref())
                            .or_else(|| {
                                live.iter()
                                    .find(|a| {
                                        a.provider == Provider::Claude
                                            && a.session_id.as_deref() == Some(id)
                                    })
                                    .and_then(|a| a.claude_job.as_deref())
                            });
                    if let Some(worker) = workers.get(id) {
                        row.saved = false;
                        row.pid = worker.pid;
                        row.id = format!("terminal-{}-{}", worker.pid, id);
                        row.folder.clone_from(&worker.cwd);
                        if row.title.is_none() {
                            row.title.clone_from(&worker.session_title);
                        }
                        if let Some(job) =
                            live_job_id.and_then(|jid| claude_job_state(base, jid, id))
                        {
                            verified_activity = Some((job.info.activity, job.info.summary));
                            if row.title.is_none() {
                                row.title.clone_from(&job.info.title);
                            }
                            active_job = Some(job);
                        } else if let Some(status) = worker.session_status {
                            verified_activity = Some((status, None));
                        } else {
                            verified_activity = Some((claude_live_activity(&path), None));
                        }
                    } else if let Some(agent) = live.iter().find(|a| {
                        a.provider == Provider::Claude
                            && a.session_id.as_deref() == Some(id)
                            && a.folder == row.folder
                    }) {
                        if let Some(job) = agent
                            .claude_job
                            .as_deref()
                            .and_then(|jid| claude_job_state(base, jid, id))
                        {
                            verified_activity = Some((job.info.activity, job.info.summary));
                            if row.title.is_none() {
                                row.title.clone_from(&job.info.title);
                            }
                            active_job = Some(job);
                        } else if let Some(status) = agent.activity.as_deref() {
                            let mapped = match status {
                                "Working" => "Working",
                                "Waiting for input" => "Waiting for input",
                                "Idle" => "Idle",
                                _ => "Open",
                            };
                            verified_activity = Some((mapped, None));
                        }
                    } else if let Some(blocked) = blocked_jobs.get(id).map(|job| &job.info) {
                        row.activity = Some(blocked.activity.into());
                        row.summary = blocked.summary.map(str::to_owned);
                        if row.title.is_none() {
                            row.title.clone_from(&blocked.title);
                        }
                    }
                    if let Some((status, sum)) = verified_activity {
                        row.activity = Some(status.into());
                        if let Some(sum) = sum {
                            row.summary = Some(sum.into());
                        }
                    }
                }
                hierarchy::claude_helpers(
                    &path,
                    &row,
                    projects,
                    active_job
                        .as_ref()
                        .map_or(&empty_subagents, |job| &job.info.active_subagents),
                    &mut helper_budget,
                    out,
                );
                if let Some(agent) = live.iter_mut().find(|a| {
                    a.provider == Provider::Claude
                        && a.session_id == row.session_id
                        && a.folder == row.folder
                }) {
                    agent.title = row.title.or_else(|| agent.title.take());
                    agent.summary = row.summary.or_else(|| agent.summary.take());
                    agent.updated_at = row.updated_at;
                    if let Some((status, _)) = verified_activity {
                        agent.activity = Some(status.into());
                    }
                } else {
                    out.push(row);
                }
            }
        }
    }
    for (id, worker) in workers {
        if seen.contains(&id) {
            continue;
        }
        let mut row = worker
            .transcript
            .as_deref()
            .and_then(|p| claude_record(p, projects))
            .unwrap_or_else(|| session(Provider::Claude, &id, worker.cwd.clone()));
        row.saved = false;
        row.pid = worker.pid;
        row.id = format!("terminal-{}-{id}", worker.pid);
        row.folder = worker.cwd;
        if row.title.is_none() {
            row.title = worker.session_title;
        }
        let job = worker
            .job_id
            .as_deref()
            .and_then(|jid| claude_job_state(base, jid, &id));
        if let Some(job) = job {
            row.activity = Some(job.info.activity.into());
            if let Some(sum) = job.info.summary {
                row.summary = Some(sum.into());
            }
            if row.title.is_none() {
                row.title.clone_from(&job.info.title);
            }
        } else if let Some(status) = worker.session_status {
            row.activity = Some(status.into());
        } else {
            row.activity = Some(
                worker
                    .transcript
                    .as_deref()
                    .map_or("Open", claude_live_activity)
                    .into(),
            );
        }
        out.push(row);
    }
}

#[derive(Deserialize)]
struct ActiveGrok {
    session_id: String,
    pid: u32,
    pid_start: u64,
    cwd: String,
}

#[derive(Clone, Deserialize)]
struct GrokSummary {
    info: GrokInfo,
    head_branch: Option<String>,
    generated_title: Option<String>,
    session_summary: Option<String>,
    last_turn_summary: Option<String>,
    agent_name: Option<String>,
    updated_at: Option<String>,
    session_kind: Option<String>,
    parent_session_id: Option<String>,
}

pub(super) fn grok_dir_cwd(dir: &Path) -> Option<String> {
    static FOLDERS: LazyLock<Remembered<String>> = LazyLock::new(Remembered::default);
    let written = FOLDERS.get(&dir.join(".cwd"), |f| {
        let mut buf = String::new();
        f.take(4096).read_to_string(&mut buf).ok()?;
        let trimmed = buf.trim();
        trimmed.starts_with('/').then(|| trimmed.to_owned())
    });
    if written.is_some() {
        return written;
    }
    let name = dir.file_name()?.to_str()?;
    // Percent-decode %XX without turning literal '+' into spaces.
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The titles and last results the dashboard shows, by session.
type GrokTitles = std::collections::BTreeMap<String, (Option<String>, Option<String>)>;

fn grok_dashboard_titles(db: &Connection) -> GrokTitles {
    let mut out = GrokTitles::new();
    let Ok(mut stmt) = db.prepare(
        "SELECT session_id, substr(title,1,200), substr(last_turn_summary,1,200)
         FROM members WHERE kind='build' LIMIT 4096",
    ) else {
        return out;
    };
    let Ok(mut rows) = stmt.query([]) else {
        return out;
    };
    while let Ok(Some(row)) = rows.next() {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        if !identifier(&id) {
            continue;
        }
        let title = row.get::<_, String>(1).ok().filter(|s| clean_title(s));
        let summary = row.get::<_, String>(2).ok().filter(|s| clean_title(s));
        out.insert(id, (title, summary));
    }
    out
}

#[derive(Clone, Deserialize)]
struct GrokInfo {
    id: String,
    cwd: String,
}

#[derive(Deserialize)]
struct GrokEvent {
    #[serde(rename = "type")]
    kind: String,
    tool_name: Option<String>,
    outcome: Option<String>,
    phase: Option<String>,
    ts: Option<String>,
}

/// The last thing an open session did.
#[derive(Clone, Copy)]
struct GrokStep {
    status: &'static str,
    action: &'static str,
    at: Option<u64>,
}

fn grok_status(path: &Path, row: &mut Agent) {
    static LAST: LazyLock<Remembered<GrokStep>> = LazyLock::new(Remembered::default);
    row.activity = Some("Open".into());
    if let Some(step) = LAST.get(path, |mut f| grok_last_step(&recent_lines(&mut f, 32768)?)) {
        row.updated_at = row.updated_at.max(step.at);
        row.activity = Some(step.status.into());
        row.summary = Some(step.action.into());
    }
}

fn grok_last_step(bytes: &[u8]) -> Option<GrokStep> {
    for line in bytes.split(|b| *b == b'\n').rev() {
        let Ok(event) = serde_json::from_slice::<GrokEvent>(line) else {
            continue;
        };
        let (status, action) = match event.kind.as_str() {
            "turn_ended" => (
                "Idle",
                match event.outcome.as_deref() {
                    Some("completed") => "Last task completed",
                    Some("error" | "failed") => "Last task failed",
                    Some("cancelled" | "interrupted") => "Last task cancelled",
                    _ => "Last task ended",
                },
            ),
            "permission_requested" => ("Waiting for input", "Waiting for permission"),
            "goal_auto_paused" => ("Waiting for input", "Goal paused"),
            "phase_changed" => match event.phase.as_deref() {
                Some("permission_prompt") => ("Waiting for input", "Waiting for permission"),
                Some("streaming_text") => ("Working", "Writing a reply"),
                Some("streaming_reasoning") => ("Working", "Thinking"),
                Some("waiting_for_model") => ("Working", "Waiting for reply"),
                Some("tool_execution") => ("Working", "Using a tool"),
                _ => ("Working", "Working on the request"),
            },
            "turn_started" | "interjected" => ("Working", "Starting the request"),
            "first_token" | "loop_started" => ("Working", "Working on the request"),
            "tool_started" => (
                "Working",
                tool(event.tool_name.as_deref().unwrap_or_default()),
            ),
            "mcp_tool_call_started" => ("Working", "Using a tool"),
            "permission_resolved" | "tool_completed" | "mcp_tool_call_completed" => {
                ("Working", "Checking the result")
            }
            _ => continue,
        };
        return Some(GrokStep {
            status,
            action,
            at: event.ts.as_deref().and_then(timestamp),
        });
    }
    None
}

fn pick_grok_title(
    summary: &GrokSummary,
    dash: Option<&(Option<String>, Option<String>)>,
) -> Option<String> {
    let prompt = summary.session_summary.as_deref().map(str::trim);
    let distinct = |t: &str| prompt.is_none_or(|p| t.trim() != p);
    let dash_title = dash
        .and_then(|(t, _)| t.as_deref())
        .filter(|t| clean_title(t));
    let gen_title = summary
        .generated_title
        .as_deref()
        .filter(|t| clean_title(t));
    let dash_sum = dash
        .and_then(|(_, s)| s.as_deref())
        .filter(|t| clean_title(t));
    let turn_sum = summary
        .last_turn_summary
        .as_deref()
        .filter(|t| clean_title(t));
    if let Some(t) = dash_title.filter(|t| distinct(t)) {
        return Some(t.to_owned());
    }
    if let Some(t) = gen_title.filter(|t| distinct(t)) {
        return Some(t.to_owned());
    }
    if let Some(t) = dash_title.or(gen_title).or(turn_sum).or(dash_sum) {
        return Some(t.to_owned());
    }
    None
}

fn grok(base: &Path, projects: &Folders, live: &mut [Agent], out: &mut Vec<Agent>) {
    static SUMMARIES: LazyLock<Remembered<GrokSummary>> = LazyLock::new(Remembered::default);
    static TITLES: LazyLock<Answers<(), Arc<GrokTitles>>> = LazyLock::new(Answers::default);
    let root = base.join("sessions");
    if !owned(&root, true) {
        return;
    }
    let registry: Vec<ActiveGrok> =
        read_json(&base.join("active_sessions.json"), 512 * 1024).unwrap_or_default();
    let active_ids: BTreeSet<&str> = registry.iter().map(|a| a.session_id.as_str()).collect();
    let dashboard = TITLES
        .get(&base.join("dashboard/workspace.db"), &(), |db| {
            Arc::new(grok_dashboard_titles(db))
        })
        .unwrap_or_default();
    let mut budget = 2048;
    let mut seen = BTreeSet::new();
    let mut parents = hierarchy::Feeds::default();
    let mut meta_children = std::collections::BTreeMap::new();
    let start = out.len();
    for project in names(&root).iter().take(1024) {
        let project = root.join(project);
        let Some(cwd) = grok_dir_cwd(&project) else {
            continue;
        };
        if !projects.hold(&cwd) {
            continue;
        }
        let entries = names(&project);
        let mut entries = entries
            .iter()
            .filter_map(|name| name.to_str().filter(|id| identifier(id)))
            .collect::<Vec<_>>();
        // Scan active sessions first so the budget never starves a live card.
        entries.sort_by_key(|id| !active_ids.contains(id));
        for id in entries {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let id = id.to_owned();
            let path = project.join(&id);
            if !owned(&path, true) {
                continue;
            }
            let Some(summary) = SUMMARIES.get(&path.join("summary.json"), |f| parse_json(f, 32768))
            else {
                continue;
            };
            if summary.info.id != id || summary.info.cwd != cwd || !seen.insert(id.clone()) {
                continue;
            }
            let mut row = session(Provider::Grok, &id, summary.info.cwd.clone());
            row.is_subagent = summary
                .session_kind
                .as_deref()
                .is_some_and(|s| s.starts_with("subagent"));
            row.title = pick_grok_title(&summary, dashboard.get(&id));
            if row.is_subagent {
                row.parent_session_id = summary
                    .parent_session_id
                    .filter(|p| identifier(p) && p != &id);
                if row.title.is_none()
                    && let Some(name) = summary.agent_name.filter(|s| clean_title(s))
                {
                    row.title = Some(format!("Helper · {name}"));
                }
            }
            let any_child_running = hierarchy::grok_subagent_meta(&path, &id, &mut meta_children);
            if !row.is_subagent {
                parents.include(&path.join("updates.jsonl"), &id);
            }
            row.branch = summary.head_branch;
            row.updated_at = summary.updated_at.as_deref().and_then(timestamp);
            // Match active sessions by (pid, pid_start) without requiring the
            // process's initial cwd to equal the session's cwd.
            let matched = registry
                .iter()
                .filter(|a| a.session_id == id && a.cwd == row.folder)
                .find_map(|a| {
                    let fingerprint = format!("terminal-{}-{}", a.pid, a.pid_start);
                    if let Some(pos) = live
                        .iter()
                        .position(|l| l.provider == Provider::Grok && l.id == fingerprint)
                    {
                        return Some((a.pid, Some(pos)));
                    }
                    #[cfg(target_os = "linux")]
                    if proc_start_and_exe(a.pid).is_some_and(|(actual, exe)| {
                        actual == a.pid_start && super::discovery::is_grok_exe(&exe)
                    }) {
                        return Some((a.pid, None));
                    }
                    None
                });
            if let Some((pid, live_pos)) = matched {
                row.saved = false;
                row.pid = pid;
                row.id = format!("terminal-{pid}-{id}");
                grok_status(&path.join("events.jsonl"), &mut row);
                if any_child_running && row.activity.as_deref() == Some("Idle") {
                    row.activity = Some("Working".into());
                    row.summary = Some("Working with helpers".into());
                }
                if let Some(pos) = live_pos {
                    let agent = &mut live[pos];
                    row.terminal.clone_from(&agent.terminal);
                    if !row.is_subagent && agent.session_id.is_none() && agent.folder == row.folder
                    {
                        agent.title = row.title;
                        agent.updated_at = row.updated_at;
                        agent.session_id = row.session_id;
                        agent.summary = row.summary;
                        agent.activity = row.activity;
                        continue;
                    }
                }
            } else if any_child_running {
                row.activity = Some("Working".into());
                row.summary = Some("Working with helpers".into());
            } else if row.is_subagent {
                row.summary = Some("Helper session".into());
            }
            out.push(row);
        }
    }
    for row in &mut out[start..] {
        if let Some(id) = row.session_id.as_deref()
            && let Some(meta) = meta_children.get(id)
        {
            row.is_subagent = true;
            row.parent_session_id = Some(meta.parent.clone());
            if let Some(desc) = &meta.description {
                row.title = Some(desc.clone());
            }
            if meta.running {
                row.saved = false;
                row.pid = 0;
                row.activity = Some("Working".into());
                row.summary = Some("Working on helper task".into());
            }
        }
    }
    parents.apply(&mut out[start..]);
}

// A thread's history can still say inProgress after a crash. Require a live
// writer too. Inspect the lock table without taking a lock from the provider.
#[cfg(target_os = "linux")]
fn writers() -> BTreeSet<String> {
    let mut table = String::new();
    if File::open("/proc/locks")
        .and_then(|f| f.take(1024 * 1024).read_to_string(&mut table))
        .is_err()
    {
        return BTreeSet::new();
    }
    let mut owners = std::collections::BTreeMap::new();
    table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            if fields.nth(1)? != "FLOCK" || fields.nth(1)? != "WRITE" {
                return None;
            }
            let pid = fields.next()?.parse::<u32>().ok()?;
            let target = fields.next()?;
            let codex = owners.entry(pid).or_insert_with(|| {
                let root = PathBuf::from(format!("/proc/{pid}"));
                owned(&root, true)
                    && fs::read_link(root.join("exe"))
                        .is_ok_and(|exe| super::discovery::is_codex_exe(&exe))
            });
            (*codex).then(|| target.into())
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn loaded(base: &Path, id: &str, locks: &BTreeSet<String>) -> bool {
    use nix::sys::stat::{major, minor};
    let file = base.join("thread-writer-locks").join(format!("{id}.lock"));
    fs::symlink_metadata(file).is_ok_and(|m| {
        m.is_file()
            && m.uid() == Uid::effective().as_raw()
            && locks.contains(&format!(
                "{:02x}:{:02x}:{}",
                major(m.dev()),
                minor(m.dev()),
                m.ino()
            ))
    })
}

fn turn_status(db: &Connection, id: &str) -> Turn {
    // Never read item_json. It includes messages, arguments and output.
    // The second is for versions that do not count when an item changed.
    const NEWEST: [&str; 2] = [
        "SELECT t.status,
            (SELECT item_type FROM thread_items WHERE thread_id=t.thread_id AND turn_id=t.turn_id
             ORDER BY updated_at_ordinal DESC, rollout_ordinal DESC LIMIT 1)
         FROM thread_turns t WHERE t.thread_id=? ORDER BY t.rollout_ordinal DESC LIMIT 1",
        "SELECT t.status,
            (SELECT item_type FROM thread_items WHERE thread_id=t.thread_id AND turn_id=t.turn_id
             ORDER BY rollout_ordinal DESC LIMIT 1)
         FROM thread_turns t WHERE t.thread_id=? ORDER BY t.rollout_ordinal DESC LIMIT 1",
    ];
    for sql in NEWEST {
        // Asked for every thread, so SQLite reads the question only once.
        let found = db
            .prepare_cached(sql)
            .and_then(|mut query| query.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))));
        match found {
            Ok(turn) => return Some(turn),
            Err(rusqlite::Error::QueryReturnedNoRows) => return None,
            Err(_) => {}
        }
    }
    None
}

/// Each conversation of a project that is not archived, without what it is doing.
fn codex_threads(db: &Connection, projects: &Folders) -> Vec<Agent> {
    let mut records = Vec::new();
    let relationships = hierarchy::codex_parents(db);
    // "title" and "preview" can contain the literal first prompt. Only
    // consult the separate, named thread metadata and helper nicknames.
    let Ok(mut query) = db
        .prepare(
            "SELECT id,cwd,substr(name,1,200),substr(agent_nickname,1,80),updated_at,substr(git_branch,1,200),substr(agent_path,1,200)
             FROM threads WHERE archived=0 AND coalesce(originator,'')!='sovra'
             AND length(cwd)<=4096 AND length(id)=36 ORDER BY updated_at DESC LIMIT 2048",
        )
        .or_else(|_| {
            db.prepare(
                "SELECT id,cwd,substr(name,1,200),substr(agent_nickname,1,80),updated_at,substr(git_branch,1,200),NULL
                 FROM threads WHERE archived=0 AND coalesce(originator,'')!='sovra'
                 AND length(cwd)<=4096 AND length(id)=36 ORDER BY updated_at DESC LIMIT 2048",
            )
        })
    else {
        return records;
    };
    let Ok(mut rows) = query.query([]) else {
        return records;
    };
    while let Ok(Some(record)) = rows.next() {
        let (Ok(id), Ok(folder), Some(updated_at)) = (
            record.get::<_, String>(0),
            record.get::<_, String>(1),
            record
                .get::<_, i64>(4)
                .ok()
                .and_then(|v| u64::try_from(v).ok()),
        ) else {
            continue;
        };
        if !identifier(&id) || !projects.hold(&folder) {
            continue;
        }
        let mut row = session(Provider::Codex, &id, folder);
        row.updated_at = Some(updated_at);
        let nickname = record.get::<_, String>(3).ok();
        let role_slug = record
            .get::<_, String>(6)
            .ok()
            .and_then(|p| p.rsplit('/').next().map(|s| s.replace('_', " ")))
            .filter(|s| !s.trim().is_empty() && s != "root");
        row.title = record.get(2).ok().or_else(|| {
            nickname.as_ref().map(|name| match &role_slug {
                Some(slug) => format!("Helper · {name} ({slug})"),
                None => format!("Helper · {name}"),
            })
        });
        row.branch = record.get(5).ok();
        row.is_subagent = relationships.contains_key(&id) || nickname.is_some();
        row.parent_session_id = relationships.get(&id).cloned().flatten();
        records.push(row);
    }
    records
}

type Threads = Arc<Vec<Agent>>;
/// How the last turn of a conversation went, and the kind of its last step.
type Turn = Option<(String, Option<String>)>;

fn codex(base: &Path, projects: &Folders, live: &mut [Agent], out: &mut Vec<Agent>) {
    static THREADS: LazyLock<Answers<Names, Threads>> = LazyLock::new(Answers::default);
    static TURNS: LazyLock<Answers<Threads, Arc<Vec<Turn>>>> = LazyLock::new(Answers::default);
    let Some(threads) = THREADS.get(&base.join("state_5.sqlite"), projects.names(), |db| {
        Arc::new(codex_threads(db, projects))
    }) else {
        return;
    };
    #[cfg(target_os = "linux")]
    let writers = writers();
    // Open history after finishing state_5.sqlite so each file gets its own
    // 100 ms progress_handler deadline and slow history queries cannot drop rows.
    let turns = TURNS.get(&base.join("thread_history_1.sqlite"), &threads, |db| {
        let turn = |row: &Agent| turn_status(db, row.session_id.as_deref()?);
        Arc::new(threads.iter().map(turn).collect())
    });
    for (n, row) in threads.iter().enumerate() {
        let mut row = row.clone();
        let Some(id) = row.session_id.clone() else {
            continue;
        };
        let linked = live.iter_mut().find(|a| {
            a.provider == Provider::Codex
                && a.session_id.as_ref() == Some(&id)
                && a.folder == row.folder
        });
        #[cfg(target_os = "linux")]
        let open = linked.is_some() || loaded(base, &id, &writers);
        #[cfg(target_os = "macos")]
        let open = linked.is_some();
        row.saved = !open;
        let (state, item) = turns
            .as_ref()
            .and_then(|turns| turns.get(n)?.clone())
            .unwrap_or_default();
        let (status, summary) = match state.as_str() {
            // Long-running turns (builds, CI, subagent waits) often exceed 5 min
            // without touching threads.updated_at; require only live ownership.
            "inProgress" if open => ("Working", item.as_deref().map(tool)),
            "completed" => (
                if open { "Idle" } else { "Completed" },
                Some("Last task completed"),
            ),
            "failed" => (
                if open { "Idle" } else { "Failed" },
                Some("Last task failed"),
            ),
            "interrupted" => (
                if open { "Idle" } else { "Saved" },
                Some("Last task interrupted"),
            ),
            _ if open => ("Open", None),
            _ => ("Saved", None),
        };
        row.activity = Some(status.into());
        row.summary = summary.map(str::to_owned);
        if let Some(agent) = linked {
            agent.parent_session_id = row.parent_session_id;
            agent.is_subagent = row.is_subagent;
            agent.title = row.title;
            agent.updated_at = row.updated_at;
            agent.activity = row.activity;
            agent.summary = row.summary;
        } else {
            // A daemon may own many threads in one folder. A matching cwd
            // alone never proves which one a terminal currently displays.
            out.push(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "aaaaaaaa-1234-5678-9000-000000000001";
    const B: &str = "bbbbbbbb-1234-5678-9000-000000000002";

    #[test]
    fn claude_uses_real_folder_and_explicit_titles_without_copying_messages() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("projects/-repo");
        fs::create_dir_all(&folder).unwrap();
        let lines = [
            json!({"type":"user","sessionId":A,"cwd":"/repo","message":"private"}),
            json!({"type":"custom-title","sessionId":A,"customTitle":"Garden"}),
            json!({"type":"tools-used","sessionId":A,"tools":["Edit"]}),
            json!({"type":"ai-title","sessionId":A,"aiTitle":"Second choice"}),
            json!({"type":"custom-title","sessionId":B,"customTitle":"Wrong"}),
        ];
        fs::write(
            folder.join(format!("{A}.jsonl")),
            lines.map(|v| v.to_string()).join("\n"),
        )
        .unwrap();
        fs::write(
            folder.join(format!("{B}.jsonl")),
            json!({"type":"user","sessionId":B,"cwd":"/repo-extra"}).to_string(),
        )
        .unwrap();
        let mut live = [Agent {
            provider: Provider::Claude,
            session_id: Some(A.into()),
            folder: "/repo".into(),
            activity: Some("Idle".into()),
            ..Agent::default()
        }];
        let mut rows = Vec::new();
        claude(root.path(), &repo(), &mut live, &mut rows);
        assert_eq!(rows, Vec::<Agent>::new());
        assert_eq!(live[0].title.as_deref(), Some("Garden"));
        assert_eq!(live[0].activity.as_deref(), Some("Idle"));
        assert_eq!(
            live[0].summary.as_deref(),
            Some("Recent activity · Editing files")
        );
    }

    #[test]
    fn grok_sessions_on_one_terminal_remain_distinct_and_require_the_process_start_time() {
        let root = tempfile::tempdir().unwrap();
        for id in [A, B] {
            let folder = root.path().join("sessions/%2Frepo").join(id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("summary.json"),json!({"info":{"cwd":"/repo","id":id},"generated_title":"Review","session_summary":"private"}).to_string()).unwrap();
            fs::write(
                folder.join("events.jsonl"),
                json!({"type":"permission_requested","command":"private"}).to_string(),
            )
            .unwrap();
        }
        fs::write(
            root.path().join("active_sessions.json"),
            serde_json::to_vec(
                &[A, B].map(|id| json!({"session_id":id,"pid":5,"pid_start":45,"cwd":"/repo"})),
            )
            .unwrap(),
        )
        .unwrap();
        for start in [44, 45] {
            let mut client = [Agent {
                id: format!("terminal-5-{start}"),
                pid: 5,
                provider: Provider::Grok,
                folder: "/repo".into(),
                project: "project".into(),
                ..Agent::default()
            }];
            let mut rows = Vec::new();
            grok(root.path(), &repo(), &mut client, &mut rows);
            if start == 45 {
                assert_eq!(client[0].project, "project");
                assert_eq!(rows.len(), 1);
                assert_ne!(client[0].session_id, rows[0].session_id);
                rows.extend(client);
                assert!(rows.iter().all(|r| !r.saved
                    && r.activity.as_deref() == Some("Waiting for input")
                    && r.summary.as_deref() == Some("Waiting for permission")));
            } else {
                assert_eq!(rows.len(), 2);
                assert!(rows.iter().all(|r| r.saved && r.pid == 0));
            }
        }
    }

    #[test]
    fn codex_uses_name_instead_of_prompt_and_never_attaches_an_unowned_turn() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap();
        let db = Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id,cwd,name,agent_nickname,updated_at,git_branch,archived,originator,title);").unwrap();
        for (id, name, archived, folder) in [
            (A, Some("Review"), 0, "/repo"),
            (B, None, 0, "/repo"),
            (B, None, 1, "/repo"),
            (A, None, 0, "/repo-other"),
        ] {
            db.execute("INSERT INTO threads VALUES (?,?,?,NULL,unixepoch(),'feature',?,'codex-tui','private')",rusqlite::params![id,folder,name,archived]).unwrap();
        }
        let history = Connection::open(home.join("thread_history_1.sqlite")).unwrap();
        history.execute_batch("CREATE TABLE thread_turns(thread_id,turn_id,rollout_ordinal,status);
                               CREATE TABLE thread_items(thread_id,turn_id,rollout_ordinal,item_type);").unwrap();
        for id in [A, B] {
            history
                .execute("INSERT INTO thread_turns VALUES (?,1,1,'inProgress')", [id])
                .unwrap();
            history
                .execute("INSERT INTO thread_items VALUES (?,1,1,'webSearch')", [id])
                .unwrap();
        }
        let mut live = [Agent {
            provider: Provider::Codex,
            session_id: Some(A.into()),
            folder: "/repo".into(),
            ..Agent::default()
        }];
        let mut rows = Vec::new();
        codex(&home, &repo(), &mut live, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(live[0].title.as_deref(), Some("Review"));
        assert_eq!(live[0].summary.as_deref(), Some("Searching the web"));
        assert_eq!(live[0].activity.as_deref(), Some("Working"));
        assert!(rows[0].saved);
        assert!(rows[0].title.is_none());
        assert_eq!(rows[0].activity.as_deref(), Some("Saved"));
    }

    fn repo() -> Folders {
        Folders::new(vec!["/repo".into()])
    }

    fn read_turns(home: &Path, row: &Agent) -> Vec<Entry> {
        let mut scoped = row.clone();
        scoped.project = "/repo".into();
        conversation(
            &scoped,
            home,
            None,
            &ConfigVariables::new(std::collections::BTreeMap::new()),
        )
    }

    #[test]
    fn grok_parent_link_requires_an_explicit_spawn_and_internal_messages_stay_hidden() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join(".grok/sessions/%2Frepo");
        for id in [A, B] {
            let folder = project.join(id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("summary.json"),json!({"info":{"id":id,"cwd":"/repo"},"generated_title":"<system-reminder>internal", "session_kind":(id==B).then_some("subagent")}).to_string()).unwrap();
        }
        fs::write(project.join(A).join("updates.jsonl"),json!({"params":{"sessionId":A,"update":{"sessionUpdate":"subagent_spawned","parent_session_id":A,"child_session_id":B}}}).to_string()).unwrap();
        let lines = [
            json!({"type":"user","synthetic_reason":"internal","content":"private"}),
            json!({"type":"reasoning","content":"private"}),
            json!({"type":"user","content":[{"type":"text","text":"Please check"}]}),
            json!({"type":"assistant","content":"Looks good"}),
            json!({"type":"assistant","content":"password=private"}),
            json!({"type":"tool_result","content":"private"}),
        ];
        fs::write(
            project.join(A).join("chat_history.jsonl"),
            lines.map(|v| v.to_string()).join("\n"),
        )
        .unwrap();
        let rows = collect(
            root.path(),
            &ConfigVariables::new(std::collections::BTreeMap::new()),
            &repo(),
            &mut [],
        );
        let child = rows.iter().find(|r| r.is_subagent).unwrap();
        assert_eq!(child.parent_session_id.as_deref(), Some(A));
        let main = rows.iter().find(|r| !r.is_subagent).unwrap();
        assert!(main.title.is_none());
        let entries = read_turns(root.path(), main);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].role, "You");
        assert_eq!(entries[0].text, "Please check");
        assert_eq!(entries[1].text, "Looks good");
    }

    #[test]
    fn claude_helpers_require_matching_parent_folder_and_sidechain_id() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join(".claude/projects/-repo");
        let children = folder.join(A).join("subagents");
        fs::create_dir_all(&children).unwrap();
        fs::write(folder.join(format!("{A}.jsonl")),json!({"sessionId":A,"cwd":"/repo","type":"user","message":{"role":"user","content":"Hi"}}).to_string()).unwrap();
        let id = "abcd123456789";
        let lines=[A,B].map(|session|json!({
            "sessionId":session,"type":"assistant","agentId":id,"isSidechain":true,"cwd":"/repo",
            "message":{"role":"assistant","content":[{"type":"thinking","text":"private"},{"type":"text","text":"Hello"}]}
        }).to_string());
        fs::write(children.join(format!("agent-{id}.jsonl")), lines.join("\n")).unwrap();
        fs::write(children.join("agent-00000000.jsonl"), lines.join("\n")).unwrap();
        let mut rows = Vec::new();
        claude(&root.path().join(".claude"), &repo(), &mut [], &mut rows);
        assert_eq!(rows.len(), 2);
        let child = rows.iter().find(|r| r.is_subagent).unwrap();
        assert_eq!(child.parent_session_id.as_deref(), Some(A));
        let entries = read_turns(root.path(), child);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "Hello");
        assert_eq!(entries[0].role, "Claude Code");
    }

    #[test]
    fn codex_reads_recent_visible_turns_only_for_the_exact_thread_and_folder() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap();
        let folder = home.join(".codex");
        fs::create_dir_all(&folder).unwrap();
        let state = Connection::open(folder.join("state_5.sqlite")).unwrap();
        state
            .execute_batch(
                "CREATE TABLE threads(id,cwd,archived,originator);
                             CREATE TABLE thread_spawn_edges(parent_thread_id,child_thread_id);",
            )
            .unwrap();
        state
            .execute("INSERT INTO threads VALUES (?,'/repo',0,'codex-tui')", [A])
            .unwrap();
        state
            .execute("INSERT INTO thread_spawn_edges VALUES (?,?)", [A, B])
            .unwrap();
        assert_eq!(hierarchy::codex_parents(&state)[B].as_deref(), Some(A));
        let history = Connection::open(folder.join("thread_history_1.sqlite")).unwrap();
        history
            .execute_batch(
                "CREATE TABLE thread_items(thread_id,rollout_ordinal,item_type,item_json);",
            )
            .unwrap();
        for i in 0..42 {
            // Some providers omit phase on public replies from queued turns.
            let phase = if i == 41 { None } else { Some("final_answer") };
            let item = json!({"type":"agentMessage","phase":phase,"text":format!("Reply {i}")});
            history
                .execute(
                    "INSERT INTO thread_items VALUES (?,?,'agentMessage',?)",
                    rusqlite::params![A, i, item.to_string()],
                )
                .unwrap();
        }
        history.execute("INSERT INTO thread_items VALUES (?,42,'webSearch','private'), (?,43,'commandExecution','private')",[A,A]).unwrap();
        let mut row = session(Provider::Codex, A, "/repo".into());
        let entries = read_turns(&home, &row);
        assert_eq!(entries.len(), 40);
        assert_eq!(entries[0].text, "Reply 3");
        assert_eq!(entries[38].text, "Reply 41");
        assert_eq!(entries[39].text, "Running a command");
        let private = json!({"type":"agentMessage","phase":"analysis","text":"Hidden"});
        history
            .execute(
                "INSERT INTO thread_items VALUES (?,44,'agentMessage',?)",
                rusqlite::params![A, private.to_string()],
            )
            .unwrap();
        assert_eq!(read_turns(&home, &row), entries);
        row.folder = "/repo/other".into();
        assert_eq!(read_turns(&home, &row), Vec::<Entry>::new());
    }

    #[test]
    fn codex_keeps_all_state_rows_when_history_is_missing_and_applies_turn_statuses() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap();
        let db = Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id,cwd,name,agent_nickname,updated_at,git_branch,archived,originator,title);").unwrap();
        let c = "cccccccc-1234-5678-9000-000000000003";
        for (id, name) in [(A, Some("First")), (B, Some("Second")), (c, Some("Third"))] {
            db.execute(
                "INSERT INTO threads VALUES (?,?,?,NULL,unixepoch(),'main',0,'codex-tui','private')",
                rusqlite::params![id, "/repo", name],
            )
            .unwrap();
        }
        drop(db);

        // Missing thread_history_1.sqlite must still return every matching session row.
        let mut rows = Vec::new();
        codex(&home, &repo(), &mut [], &mut rows);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|r| r.saved && r.activity.as_deref() == Some("Saved"))
        );

        // With thread_history_1.sqlite present, statuses apply independently per row.
        let history = Connection::open(home.join("thread_history_1.sqlite")).unwrap();
        history
            .execute_batch(
                "CREATE TABLE thread_turns(thread_id,turn_id,rollout_ordinal,status);
                 CREATE TABLE thread_items(thread_id,turn_id,rollout_ordinal,item_type);",
            )
            .unwrap();
        history
            .execute("INSERT INTO thread_turns VALUES (?,1,1,'inProgress')", [A])
            .unwrap();
        history
            .execute(
                "INSERT INTO thread_items VALUES (?,1,1,'commandExecution')",
                [A],
            )
            .unwrap();
        history
            .execute("INSERT INTO thread_turns VALUES (?,1,1,'completed')", [B])
            .unwrap();
        drop(history);

        let mut live = [Agent {
            provider: Provider::Codex,
            session_id: Some(A.into()),
            folder: "/repo".into(),
            ..Agent::default()
        }];
        let mut rows = Vec::new();
        codex(&home, &repo(), &mut live, &mut rows);
        assert_eq!(live[0].activity.as_deref(), Some("Working"));
        assert_eq!(live[0].summary.as_deref(), Some("Running a command"));
        assert_eq!(rows.len(), 2);
        let second = rows
            .iter()
            .find(|r| r.session_id.as_deref() == Some(B))
            .unwrap();
        assert_eq!(second.activity.as_deref(), Some("Completed"));
        assert_eq!(second.summary.as_deref(), Some("Last task completed"));
        let third = rows
            .iter()
            .find(|r| r.session_id.as_deref() == Some(c))
            .unwrap();
        assert_eq!(third.activity.as_deref(), Some("Saved"));
    }

    #[test]
    fn claude_skips_xml_custom_titles_and_keeps_clean_ai_title() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("projects/-repo");
        fs::create_dir_all(&folder).unwrap();
        let lines = [
            json!({"type":"user","sessionId":A,"cwd":"/repo","message":"hi"}),
            json!({"type":"ai-title","sessionId":A,"aiTitle":"sovra folder browse"}),
            json!({"type":"custom-title","sessionId":A,"customTitle":"<cross-session-message from=\"uds:/tmp/x\">"}),
            json!({"type":"custom-title","sessionId":A,"customTitle":"<task-notification>"}),
        ];
        fs::write(
            folder.join(format!("{A}.jsonl")),
            lines.map(|v| v.to_string()).join("\n"),
        )
        .unwrap();
        let row = claude_record(&folder.join(format!("{A}.jsonl")), &repo()).unwrap();
        assert_eq!(row.title.as_deref(), Some("sovra folder browse"));
    }

    #[test]
    fn grok_skips_monitor_event_titles() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(".grok/sessions/%2Frepo").join(A);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("summary.json"),
            json!({"info":{"id":A,"cwd":"/repo"},"generated_title":"<monitor-event task_id=\"1\">"}).to_string(),
        )
        .unwrap();
        let rows = collect(
            root.path(),
            &ConfigVariables::new(std::collections::BTreeMap::new()),
            &repo(),
            &mut [],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn claude_roster_verifies_pid_start_time_and_rejects_mismatch() {
        let root = tempfile::tempdir().unwrap();
        let daemon = root.path().join("daemon");
        fs::create_dir_all(&daemon).unwrap();
        let pid = std::process::id();
        let (start, _) = proc_start_and_exe(pid).unwrap();
        fs::write(
            daemon.join("roster.json"),
            json!({
                "workers": {
                    "a": {"pid": pid, "procStart": start.to_string(), "sessionId": A, "cwd": "/repo"},
                    "b": {"pid": pid, "procStart": (start + 1).to_string(), "sessionId": B, "cwd": "/repo"}
                }
            })
            .to_string(),
        )
        .unwrap();
        let workers = claude_workers(root.path(), &repo(), false);
        assert!(workers.contains_key(A));
        assert!(!workers.contains_key(B));
    }

    #[test]
    fn claude_job_state_tracks_working_inflight_blocked_and_active_subagents() {
        let working = ClaudeJobState {
            session_id: Some(A.into()),
            state: Some("idle".into()),
            needs: None,
            name: Some("Workflow audit".into()),
            intent: None,
            in_flight: Some(ClaudeInFlight {
                tasks: Some(3),
                queued: Some(0),
                kinds: Some(vec!["local_agent".into(), "local_bash".into()]),
            }),
            fan: Some(vec![ClaudeFanItem {
                id: Some("a0a359078831f1d75".into()),
                kind: Some("agent".into()),
                label: Some("Faster panel".into()),
                done_at: None,
            }]),
        };
        let info = claude_job_info(working);
        assert_eq!(info.activity, "Working");
        assert_eq!(info.summary, Some("Working with helpers"));
        assert_eq!(info.title.as_deref(), Some("Workflow audit"));
        assert_eq!(
            info.active_subagents
                .get("a0a359078831f1d75")
                .and_then(|v| v.as_deref()),
            Some("Faster panel")
        );

        let blocked = ClaudeJobState {
            session_id: Some(B.into()),
            state: Some("blocked".into()),
            needs: Some("rate limited — wait and retry".into()),
            name: None,
            intent: None,
            in_flight: None,
            fan: None,
        };
        let info = claude_job_info(blocked);
        assert_eq!(info.activity, "Waiting for input");
        assert_eq!(info.summary, Some("Rate limited"));
    }

    #[test]
    fn grok_status_handles_turn_started_permission_prompt_and_cancelled() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("events.jsonl");
        let mut row = session(Provider::Grok, A, "/repo".into());

        fs::write(&file, json!({"type":"turn_started"}).to_string()).unwrap();
        grok_status(&file, &mut row);
        assert_eq!(row.activity.as_deref(), Some("Working"));

        fs::write(
            &file,
            json!({"type":"phase_changed","phase":"permission_prompt"}).to_string(),
        )
        .unwrap();
        grok_status(&file, &mut row);
        assert_eq!(row.activity.as_deref(), Some("Waiting for input"));

        fs::write(
            &file,
            json!({"type":"turn_ended","outcome":"cancelled"}).to_string(),
        )
        .unwrap();
        grok_status(&file, &mut row);
        assert_eq!(row.activity.as_deref(), Some("Idle"));
        assert_eq!(row.summary.as_deref(), Some("Last task cancelled"));
    }

    #[test]
    fn grok_title_prefers_dashboard_title_and_dir_cwd_preserves_plus() {
        let root = tempfile::tempdir().unwrap();
        let plus_dir = root.path().join("%2Frepo%2Fc++");
        fs::create_dir_all(&plus_dir).unwrap();
        assert_eq!(grok_dir_cwd(&plus_dir).as_deref(), Some("/repo/c++"));

        let hashed = root.path().join("slug-abcdef");
        fs::create_dir_all(&hashed).unwrap();
        fs::write(hashed.join(".cwd"), "/repo/very/long/path\n").unwrap();
        assert_eq!(
            grok_dir_cwd(&hashed).as_deref(),
            Some("/repo/very/long/path")
        );

        let summary = GrokSummary {
            info: GrokInfo {
                id: A.into(),
                cwd: "/repo".into(),
            },
            head_branch: None,
            generated_title: Some("add it so can write join mac".into()),
            session_summary: Some("add it so can write join mac".into()),
            last_turn_summary: Some("Fallback summary".into()),
            agent_name: None,
            updated_at: None,
            session_kind: None,
            parent_session_id: None,
        };
        let dash = (Some("SSH".into()), None);
        assert_eq!(
            pick_grok_title(&summary, Some(&dash)).as_deref(),
            Some("SSH")
        );
    }
}
