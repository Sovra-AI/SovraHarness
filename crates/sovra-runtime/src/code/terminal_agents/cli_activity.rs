//! Local session indexes. These formats are provider-owned, versioned hints.
//! A stale or missing record cannot create an approval channel. Only structured
//! names and a vocabulary of tool categories reach the desktop.
mod hierarchy;
mod remembered;
mod turns;
use super::google_open::{database, matches_project as in_project};
use nix::unistd::Uid;
use remembered::Remembered;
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
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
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
    projects: &[String],
    live: &mut [Agent],
) -> Vec<Agent> {
    if projects.is_empty() {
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
        if let Some(title) = &row.title
            && Entry::checked("Activity", title).is_none()
        {
            row.title = None;
        }
    }
    sessions
}

fn owned(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == Uid::effective().as_raw() && if directory { m.is_dir() } else { m.is_file() }
    })
}

fn file(path: &Path) -> Option<File> {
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
        "Read" | "read_file" | "list_dir" => "Reading files",
        "Grep" | "Glob" | "grep" | "search" => "Searching the project",
        "Edit" | "Write" | "fileChange" | "write_file" | "edit_file" | "apply_patch" => {
            "Editing files"
        }
        "Bash" | "commandExecution" | "run_terminal_command" => "Running a command",
        "WebSearch" | "WebFetch" | "webSearch" | "web_search" => "Searching the web",
        "Agent" | "Task" | "subAgentActivity" | "collabAgentToolCall" => "Working with helpers",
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

fn claude_record(path: &Path, projects: &[String]) -> Option<Agent> {
    static READ: LazyLock<Remembered<Agent>> = LazyLock::new(Remembered::default);
    let id = path.file_stem()?.to_str()?;
    if !identifier(id) {
        return None;
    }
    // Which projects are open is no part of what the file says.
    READ.get(path, |f| claude_session(f, id))
        .filter(|row| in_project(&row.folder, projects))
}

fn claude_session(mut f: File, id: &str) -> Option<Agent> {
    let mut head = Vec::new();
    f.by_ref().take(32768).read_to_end(&mut head).ok()?;
    let tail = recent_lines(&mut f, 8192)?;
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
        if folder.is_none() {
            folder = record.cwd;
        }
        if record.git_branch.is_some() {
            branch = record.git_branch;
        }
        match record.kind.as_str() {
            "custom-title" => title = record.custom_title,
            "ai-title" => generated = record.ai_title,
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

fn claude(base: &Path, projects: &[String], live: &mut [Agent], out: &mut Vec<Agent>) {
    let root = base.join("projects");
    if !owned(&root, true) {
        return;
    }
    let names = projects
        .iter()
        .map(|p| p.replace(|c: char| !c.is_ascii_alphanumeric(), "-"))
        .collect::<Vec<_>>();
    let mut budget = 512;
    let mut helper_budget = 512;
    for dir in fs::read_dir(root)
        .into_iter()
        .flatten()
        .take(2048)
        .flatten()
    {
        if !names
            .iter()
            .any(|p| dir.file_name().to_string_lossy().starts_with(p))
            || !owned(&dir.path(), true)
        {
            continue;
        }
        for entry in fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .take(2048)
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_none_or(|s| s != "jsonl") {
                continue;
            }
            if budget == 0 {
                return;
            }
            budget -= 1;
            let Some(row) = claude_record(&path, projects) else {
                continue;
            };
            hierarchy::claude_helpers(&path, &row, &mut helper_budget, out);
            if let Some(agent) = live.iter_mut().find(|a| {
                a.provider == Provider::Claude
                    && a.session_id == row.session_id
                    && a.folder == row.folder
            }) {
                agent.title = row.title.or_else(|| agent.title.take());
                agent.summary = row.summary;
                agent.updated_at = row.updated_at;
            } else {
                out.push(row);
            }
        }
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
    updated_at: Option<String>,
    session_kind: Option<String>,
    parent_session_id: Option<String>,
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

fn grok_status(path: &Path, row: &mut Agent) {
    row.activity = Some("Open".into());
    let Some(bytes) = file(path).and_then(|mut f| recent_lines(&mut f, 16384)) else {
        return;
    };
    for line in bytes.split(|b| *b == b'\n').rev() {
        let Ok(event) = serde_json::from_slice::<GrokEvent>(line) else {
            continue;
        };
        let (status, action) = match event.kind.as_str() {
            "turn_ended" => (
                "Idle",
                match event.outcome.as_deref() {
                    Some("completed") => "Last task completed",
                    Some("failed") => "Last task failed",
                    _ => "Last task ended",
                },
            ),
            "permission_requested" => ("Waiting for input", "Waiting for permission"),
            "phase_changed" if event.phase.as_deref() == Some("streaming_text") => {
                ("Working", "Writing a reply")
            }
            "phase_changed" | "first_token" | "loop_started" => {
                ("Working", "Working on the request")
            }
            "tool_started" => (
                "Working",
                tool(event.tool_name.as_deref().unwrap_or_default()),
            ),
            "permission_resolved" | "tool_completed" => ("Working", "Checking the result"),
            _ => continue,
        };
        row.updated_at = row.updated_at.max(event.ts.as_deref().and_then(timestamp));
        row.activity = Some(status.into());
        row.summary = Some(action.into());
        break;
    }
}

fn grok(base: &Path, projects: &[String], live: &mut [Agent], out: &mut Vec<Agent>) {
    static SUMMARIES: LazyLock<Remembered<GrokSummary>> = LazyLock::new(Remembered::default);
    let root = base.join("sessions");
    if !owned(&root, true) {
        return;
    }
    let registry: Vec<ActiveGrok> =
        read_json(&base.join("active_sessions.json"), 512 * 1024).unwrap_or_default();
    let mut budget = 2048;
    let mut seen = BTreeSet::new();
    let mut parents = hierarchy::Feeds::default();
    let start = out.len();
    for project in fs::read_dir(root)
        .into_iter()
        .flatten()
        .take(1024)
        .flatten()
    {
        let key = project.file_name();
        let Some((cwd, _)) = url::form_urlencoded::parse(key.as_encoded_bytes()).next() else {
            continue;
        };
        if !in_project(&cwd, projects) || !owned(&project.path(), true) {
            continue;
        }
        for entry in fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .take(4096)
            .flatten()
        {
            if budget == 0 {
                return;
            }
            budget -= 1;
            let Some(id) = entry
                .file_name()
                .to_str()
                .filter(|s| identifier(s))
                .map(str::to_owned)
            else {
                continue;
            };
            let path = entry.path();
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
            let mut row = session(Provider::Grok, &id, summary.info.cwd);
            row.title = summary.generated_title;
            row.is_subagent = summary
                .session_kind
                .as_deref()
                .is_some_and(|s| s.starts_with("subagent"));
            if row.is_subagent {
                row.parent_session_id = summary
                    .parent_session_id
                    .filter(|p| identifier(p) && p != &id);
            } else {
                parents.include(path.join("updates.jsonl"), &id);
            }
            row.branch = summary.head_branch;
            row.updated_at = summary.updated_at.as_deref().and_then(timestamp);
            let owner = registry
                .iter()
                .find(|a| a.session_id == id && a.cwd == row.folder)
                .and_then(|a| {
                    let fingerprint = format!("terminal-{}-{}", a.pid, a.pid_start);
                    live.iter_mut().find(|l| {
                        l.provider == Provider::Grok && l.id == fingerprint && l.folder == a.cwd
                    })
                });
            if let Some(agent) = owner {
                row.saved = false;
                row.pid = agent.pid;
                row.terminal.clone_from(&agent.terminal);
                grok_status(&path.join("events.jsonl"), &mut row);
                if !row.is_subagent && agent.session_id.is_none() {
                    agent.title = row.title;
                    agent.updated_at = row.updated_at;
                    agent.session_id = row.session_id;
                    agent.summary = row.summary;
                    agent.activity = row.activity;
                    continue;
                }
            } else if row.is_subagent {
                row.summary = Some("Helper session".into());
            }
            out.push(row);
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
                    && fs::read_link(root.join("exe")).is_ok_and(|exe| exe.ends_with("codex"))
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

fn turn_status(db: &Connection, id: &str) -> Option<(String, Option<String>)> {
    // Never read item_json. It includes messages, arguments and output.
    db.query_row(
        "SELECT t.status,
            (SELECT item_type FROM thread_items WHERE thread_id=t.thread_id AND turn_id=t.turn_id
             ORDER BY rollout_ordinal DESC LIMIT 1)
         FROM thread_turns t WHERE t.thread_id=? ORDER BY t.rollout_ordinal DESC LIMIT 1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

fn codex(base: &Path, projects: &[String], live: &mut [Agent], out: &mut Vec<Agent>) {
    let Some(db) = database(&base.join("state_5.sqlite")) else {
        return;
    };
    let history = database(&base.join("thread_history_1.sqlite"));
    let relationships = hierarchy::codex_parents(&db);
    // "title" and "preview" can contain the literal first prompt. Only
    // consult the separate, named thread metadata and helper nicknames.
    let Ok(mut query) = db.prepare(
        "SELECT id,cwd,substr(name,1,200),substr(agent_nickname,1,80),updated_at,substr(git_branch,1,200)
         FROM threads WHERE archived=0 AND coalesce(originator,'')!='sovra'
         AND length(cwd)<=4096 AND length(id)=36 ORDER BY updated_at DESC LIMIT 2048"
    ) else { return; };
    let Ok(mut rows) = query.query([]) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    #[cfg(target_os = "linux")]
    let writers = writers();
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
        if !identifier(&id) || !in_project(&folder, projects) {
            continue;
        }
        let mut row = session(Provider::Codex, &id, folder);
        row.updated_at = Some(updated_at);
        row.title = record.get(2).ok().or_else(|| {
            record
                .get::<_, String>(3)
                .ok()
                .map(|name| format!("Helper · {name}"))
        });
        row.branch = record.get(5).ok();
        row.is_subagent = relationships.contains_key(&id) || record.get::<_, String>(3).is_ok();
        row.parent_session_id = relationships.get(&id).cloned().flatten();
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
        let (state, item) = history
            .as_ref()
            .and_then(|h| turn_status(h, &id))
            .unwrap_or_default();
        let (status, summary) = match state.as_str() {
            "inProgress" if open && now.saturating_sub(updated_at) < 300 => {
                ("Working", item.as_deref().map(tool))
            }
            "completed" => (
                if open { "Idle" } else { "Completed" },
                Some("Last task completed"),
            ),
            "failed" => (
                if open { "Idle" } else { "Saved" },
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
        claude(root.path(), &["/repo".into()], &mut live, &mut rows);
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
            grok(root.path(), &["/repo".into()], &mut client, &mut rows);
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
        codex(&home, &["/repo".into()], &mut live, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(live[0].title.as_deref(), Some("Review"));
        assert_eq!(live[0].summary.as_deref(), Some("Searching the web"));
        assert_eq!(live[0].activity.as_deref(), Some("Working"));
        assert!(rows[0].saved);
        assert!(rows[0].title.is_none());
        assert_eq!(rows[0].activity.as_deref(), Some("Saved"));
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
            &["/repo".into()],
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
        claude(
            &root.path().join(".claude"),
            &["/repo".into()],
            &mut [],
            &mut rows,
        );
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
}
