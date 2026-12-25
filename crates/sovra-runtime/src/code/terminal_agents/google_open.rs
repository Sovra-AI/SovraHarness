//! Read provider-owned session indexes from a blocking task. Schema mismatches
//! leave the process card intact. A recent timestamp alone never proves activity.
mod dialog;
pub(super) use dialog::conversation;

use rusqlite::{Connection, OpenFlags, config::DbConfig, limits::Limit};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sovra_core::code::{
    ConfigVariables,
    terminal_agents::{Agent, Provider},
};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead as _, BufReader, Read as _},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

pub(super) fn collect(
    home: &Path,
    variables: &ConfigVariables,
    projects: &[String],
    live: &mut [Agent],
) -> Vec<Agent> {
    if projects.is_empty() {
        return Vec::new();
    }
    let mut saved = Vec::new();
    let google = home.join(".gemini");
    for folder in GOOGLE_DIRS {
        let dir = google.join(folder);
        if let Some(db) = database(&dir.join("conversation_summaries.db")) {
            if folder == "antigravity-cli" {
                for agent in live
                    .iter_mut()
                    .filter(|a| a.provider == Provider::Antigravity)
                {
                    if let Some(id) = presence(agent.pid, &dir.join("presence")) {
                        agent.session_id = Some(id);
                    }
                }
            }
            antigravity(&db, projects, &mut saved);
        }
    }
    if let Some(db) = opencode_index(home, variables) {
        opencode(&db, projects, &mut saved);
    }
    gemini_sessions(&gemini_root(home, variables), projects, &mut saved);
    merge_live(saved, live)
}

const GOOGLE_DIRS: [&str; 3] = ["antigravity-cli", "antigravity", "antigravity-ide"];

fn opencode_index(home: &Path, variables: &ConfigVariables) -> Option<Connection> {
    let data = absolute(variables, "XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
    let path = match variables.get("OPENCODE_DB") {
        None => data.join("opencode/opencode.db"),
        Some(_) => absolute(variables, "OPENCODE_DB")?,
    };
    database(&path)
}

fn gemini_root(home: &Path, variables: &ConfigVariables) -> PathBuf {
    absolute(variables, "GEMINI_CLI_HOME")
        .unwrap_or_else(|| home.to_owned())
        .join(".gemini/tmp")
}

fn absolute(vars: &ConfigVariables, key: &str) -> Option<PathBuf> {
    vars.get(key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

// Private databases can be large and in use. No migrations, no credentials,
// no provider event payloads and no time spent waiting for a writer.
pub(super) fn database(path: &Path) -> Option<Connection> {
    let info = fs::symlink_metadata(path).ok()?;
    if !info.is_file() {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::uid(&info) != nix::unistd::Uid::effective().as_raw() {
        return None;
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()?;
    db.busy_timeout(Duration::ZERO).ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)
        .ok()?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).ok()?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 4 * 1024 * 1024)
        .ok()?;
    let stop = Instant::now() + Duration::from_millis(100);
    db.progress_handler(1000, Some(move || Instant::now() >= stop))
        .ok()?;
    Some(db)
}

pub(super) fn matches_project(folder: &str, projects: &[String]) -> bool {
    let path = Path::new(folder);
    path.is_absolute()
        && !folder.chars().any(char::is_control)
        && !path.components().any(|c| c == Component::ParentDir)
        && projects
            .iter()
            .any(|root| Path::new(root).is_absolute() && path.starts_with(root))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn record(
    provider: Provider,
    id: String,
    folder: String,
    title: String,
    updated_at: u64,
) -> Option<Agent> {
    if !valid_id(&id) {
        return None;
    }
    Some(Agent {
        id: format!("saved-{}-{id}", provider.program()),
        session_id: Some(id),
        provider,
        folder,
        saved: true,
        title: (!title.trim().is_empty()).then_some(title),
        updated_at: (updated_at > 0).then_some(updated_at),
        ..Agent::default()
    })
}

// An existing .lock file survives exit. Only an actual lock held by this
// terminal for this provider can identify the conversation currently open.
#[cfg(target_os = "linux")]
fn presence(pid: u32, dir: &Path) -> Option<String> {
    let root = PathBuf::from(format!("/proc/{pid}"));
    let mut matches = fs::read_dir(root.join("fd"))
        .ok()?
        .take(2048)
        .flatten()
        .filter_map(|fd| {
            let file = fs::read_link(fd.path()).ok()?;
            if file.parent()? != dir || file.extension()? != "lock" {
                return None;
            }
            let locks = fs::read_to_string(root.join("fdinfo").join(fd.file_name())).ok()?;
            if !locks
                .lines()
                .any(|l| l.starts_with("lock:") && l.contains("FLOCK"))
            {
                return None;
            }
            Some(file.file_stem()?.to_str()?.to_owned())
        });
    let id = matches.next()?;
    matches.next().is_none().then_some(id)
}

#[cfg(not(target_os = "linux"))]
fn presence(_pid: u32, _dir: &Path) -> Option<String> {
    None
}

fn workspace(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "file" || url.host().is_some() {
        return None;
    }
    url.to_file_path().ok()?.into_os_string().into_string().ok()
}

fn antigravity(db: &Connection, projects: &[String], saved: &mut Vec<Agent>) {
    // Child conversations often have only a name. Show the task they
    // belong to only when the recorded workspace list also matches.
    let mut child = db
        .prepare(
            "SELECT substr(c.agent_name,1,48), substr(p.title,1,128), p.conversation_id
         FROM conversation_summaries c JOIN conversation_summaries p
           ON p.conversation_id = c.parent_conversation_id AND p.workspace_uris = c.workspace_uris
         WHERE c.conversation_id = ?1 AND c.parent_conversation_id != '' LIMIT 1",
        )
        .ok();
    let Ok(mut query) = db.prepare(
        "SELECT conversation_id, workspace_uris, substr(title, 1, 180), step_count,
                 unixepoch(last_modified_time), status
           FROM conversation_summaries
          WHERE step_count > 0 AND length(workspace_uris) <= 16384
          ORDER BY last_modified_time DESC LIMIT 512",
    ) else {
        return;
    };
    let Ok(mut rows) = query.query([]) else {
        return;
    };
    while let Ok(Some(row)) = rows.next() {
        let Ok(uris) = row.get::<_, String>(1) else {
            continue;
        };
        let Ok(paths) = serde_json::from_str::<Vec<String>>(&uris) else {
            continue;
        };
        let Some(folder) = paths
            .iter()
            .filter_map(|uri| workspace(uri))
            .find(|path| matches_project(path, projects))
        else {
            continue;
        };
        let (Ok(id), Ok(title), Ok(steps), Some(time), Ok(status)) = (
            row.get(0),
            row.get(2),
            row.get::<_, u32>(3),
            row.get::<_, i64>(4)
                .ok()
                .and_then(|value| u64::try_from(value).ok()),
            row.get::<_, String>(5),
        ) else {
            continue;
        };
        if let Some(mut agent) = record(Provider::Antigravity, id, folder, title, time) {
            if let Some(lookup) = child.as_mut()
                && let Ok((name, task, parent)) =
                    lookup.query_row([agent.session_id.as_deref()], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    })
            {
                if valid_id(&parent) && agent.session_id.as_ref() != Some(&parent) {
                    agent.parent_session_id = Some(parent);
                }
                let label = if name.is_empty() {
                    "Subagent".to_owned()
                } else {
                    name
                };
                agent.title.get_or_insert_with(|| {
                    if task.is_empty() {
                        label
                    } else {
                        format!("{label} · {task}")
                    }
                });
            }
            agent.summary = Some(match steps {
                1 => "1 step".into(),
                _ => format!("{steps} steps"),
            });
            agent.activity = match status.as_str() {
                "CASCADE_RUN_STATUS_IDLE" => Some("Idle".into()),
                "CASCADE_RUN_STATUS_RUNNING" => Some("Working".into()),
                "CASCADE_RUN_STATUS_WAITING_FOR_USER_INPUT" => Some("Waiting for input".into()),
                _ => None,
            };
            saved.push(agent);
        }
    }
}

fn opencode(db: &Connection, projects: &[String], saved: &mut Vec<Agent>) {
    let Ok(mut query) = db.prepare(
        "SELECT id, directory, substr(title, 1, 180), time_updated / 1000, summary_files,
                summary_additions, summary_deletions, parent_id
           FROM session WHERE time_archived IS NULL AND length(directory) <= 4096
          ORDER BY time_updated DESC LIMIT 512",
    ) else {
        return;
    };
    let Ok(mut rows) = query.query([]) else {
        return;
    };
    while let Ok(Some(row)) = rows.next() {
        let Ok(folder) = row.get::<_, String>(1) else {
            continue;
        };
        if !matches_project(&folder, projects) {
            continue;
        }
        let (Ok(id), Ok(title), Some(time)) = (
            row.get(0),
            row.get(2),
            row.get::<_, i64>(3)
                .ok()
                .and_then(|value| u64::try_from(value).ok()),
        ) else {
            continue;
        };
        if let Some(mut agent) = record(Provider::OpenCode, id, folder, title, time) {
            agent.parent_session_id = row
                .get::<_, String>(7)
                .ok()
                .filter(|id| valid_id(id) && Some(id) != agent.session_id.as_ref());
            if let (Ok(files), Ok(added), Ok(removed)) = (
                row.get::<_, u32>(4),
                row.get::<_, u32>(5),
                row.get::<_, u32>(6),
            ) {
                let label = if files == 1 { "file" } else { "files" };
                agent.summary = Some(format!("{files} {label} · +{added} −{removed}"));
            } else if agent.parent_session_id.is_some() {
                agent.summary = Some("Subagent".into());
            }
            saved.push(agent);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    session_id: String,
    project_hash: String,
    summary: Option<String>,
    kind: Option<String>,
    subagent_metadata: Option<Subagent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subagent {
    parent_session_id: Option<String>,
}

// Gemini CLI has both hashed and named project directories. Identify the
// folder by matching the recorded hash to a project path we already know.
// Only the first JSONL record is metadata. Later records are conversation text.
fn gemini_sessions(root: &Path, projects: &[String], saved: &mut Vec<Agent>) {
    let hashes: BTreeMap<_, _> = projects
        .iter()
        .map(|path| (crate::download::hex(&Sha256::digest(path.as_bytes())), path))
        .collect();
    gemini_records(root, |meta, _, time| {
        if let Some(&path) = hashes.get(&meta.project_hash)
            && let Some(mut agent) = record(
                Provider::Gemini,
                meta.session_id,
                path.clone(),
                meta.summary.unwrap_or_default(),
                time,
            )
        {
            if meta.kind.as_deref() == Some("subagent") {
                agent.parent_session_id = meta
                    .subagent_metadata
                    .and_then(|m| m.parent_session_id)
                    .filter(|id| valid_id(id) && Some(id) != agent.session_id.as_ref());
            }
            saved.push(agent);
        }
        false
    });
}

fn gemini_records(root: &Path, mut visit: impl FnMut(Header, fs::File, u64) -> bool) {
    let Ok(dirs) = fs::read_dir(root) else { return };
    let mut remaining = 256;
    for dir in dirs.take(128).flatten() {
        if !dir.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let chats = dir.path().join("chats");
        if !fs::symlink_metadata(&chats).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(files) = fs::read_dir(chats) else {
            continue;
        };
        for entry in files.take(256).flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "jsonl")
                || !entry.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            if remaining == 0 {
                return;
            }
            remaining -= 1;
            let Some(file) = dialog::open_local(&path) else {
                continue;
            };
            let time = file
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let mut header = Vec::new();
            if BufReader::new((&file).take(16_384))
                .read_until(b'\n', &mut header)
                .is_err()
            {
                continue;
            }
            let Ok(meta) = serde_json::from_slice::<Header>(&header) else {
                continue;
            };
            if visit(meta, file, time) {
                return;
            }
        }
    }
}

fn merge_live(mut saved: Vec<Agent>, live: &mut [Agent]) -> Vec<Agent> {
    saved.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    let mut seen = std::collections::BTreeSet::new();
    saved.retain_mut(|history| {
        if !seen.insert(history.id.clone()) {
            return false;
        }
        let mut matched = false;
        for client in live.iter_mut().filter(|a| {
            a.provider == history.provider
                && a.session_id == history.session_id
                && Path::new(&a.folder) == Path::new(&history.folder)
        }) {
            client.title.clone_from(&history.title);
            client
                .parent_session_id
                .clone_from(&history.parent_session_id);
            client.summary.clone_from(&history.summary);
            client.updated_at = history.updated_at;
            if history.activity.is_some() {
                client.activity.clone_from(&history.activity);
            }
            matched = true;
        }
        history.activity = Some("Saved".into());
        !matched
    });
    saved
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_project_metadata_follows_the_conversation_id_and_never_replays_cached_status() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let folder = home.join("my project");
        let project = folder.to_string_lossy().into_owned();
        let metadata = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&metadata).unwrap();
        let path = metadata.join("conversation_summaries.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
            conversation_id TEXT, workspace_uris TEXT, title TEXT, step_count INTEGER,
            last_modified_time TEXT, status TEXT, preview TEXT);",
        )
        .unwrap();
        let uri = url::Url::from_file_path(&folder).unwrap();
        for (id, workspace) in [
            ("some-id", format!(r#"["{uri}"]"#)),
            ("other", format!(r#"["{uri}-other"]"#)),
            ("invalid", "invalid".to_owned()),
            (
                "remote",
                format!(r#"["https://example.org{}"]"#, uri.path()),
            ),
        ] {
            db.execute(
                "INSERT INTO conversation_summaries VALUES
            (?1, ?2, 'Add filters', 22, '2026-01-02 03:04:05.23456789+00:00',
             'CASCADE_RUN_STATUS_RUNNING', 'private conversation')",
                [id.to_owned(), workspace],
            )
            .unwrap();
        }
        drop(db);
        let vars = ConfigVariables::new(BTreeMap::new());
        let projects = [project.clone()];
        let saved = collect(&home, &vars, &projects, &mut []);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].folder, project);
        assert_eq!(saved[0].activity.as_deref(), Some("Saved"));
        assert_eq!(saved[0].summary.as_deref(), Some("22 steps"));
        assert!(saved[0].updated_at.is_some());
        assert!(saved[0].saved);
        let mut live = [Agent {
            id: "terminal-8-1".into(),
            provider: Provider::Antigravity,
            session_id: Some("some-id".into()),
            folder: project,
            ..Agent::default()
        }];
        assert_eq!(
            collect(&home, &vars, &projects, &mut live),
            Vec::<Agent>::new()
        );
        assert_eq!(live[0].title.as_deref(), Some("Add filters"));
        assert_eq!(live[0].activity.as_deref(), Some("Working"));
        assert_eq!(live[0].id, "terminal-8-1");
    }

    #[test]
    fn a_child_shows_only_a_parent_task_from_the_same_workspace() {
        let db = Connection::open_in_memory().unwrap();
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().canonicalize().unwrap();
        let uri = url::Url::from_file_path(&folder).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
            conversation_id TEXT, workspace_uris TEXT, title TEXT, step_count INTEGER,
            last_modified_time TEXT, status TEXT, parent_conversation_id TEXT, agent_name TEXT);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES
            ('parent', ?1, 'Build search', 1, '2026-12-01', '', '', ''),
            ('child', ?1, '', 3, '2026-12-02', '', 'parent', 'Sam'),
            ('other', '[]', 'Private', 1, '2026-12-01', '', '', ''),
            ('different', ?1, '', 4, '2026-12-03', '', 'other', 'Other')",
            [format!(r#"["{uri}"]"#)],
        )
        .unwrap();
        let mut agents = Vec::new();
        antigravity(&db, &[folder.to_string_lossy().into_owned()], &mut agents);
        assert_eq!(agents.len(), 3);
        assert_eq!(agents[0].title, None);
        assert_eq!(agents[0].parent_session_id, None);
        assert_eq!(agents[1].parent_session_id.as_deref(), Some("parent"));
        assert_eq!(agents[1].title.as_deref(), Some("Sam · Build search"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn presence_requires_a_lock_held_by_the_running_cli() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let file = fs::File::create(folder.join("conversation-id.lock")).unwrap();
        let pid = std::process::id();
        assert_eq!(presence(pid, &folder), None);
        file.try_lock().unwrap();
        assert_eq!(presence(pid, &folder).as_deref(), Some("conversation-id"));
        drop(file);
        assert_eq!(presence(pid, &folder), None);
    }

    #[test]
    fn opencode_reads_only_unarchived_local_sessions_and_keeps_process_identity() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let project = home.to_string_lossy().into_owned();
        let path = home.join("my-opencode.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE session (
            id TEXT, directory TEXT, title TEXT, time_updated INTEGER,
            summary_files INTEGER, summary_additions INTEGER, summary_deletions INTEGER,
            parent_id TEXT, time_archived INTEGER);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO session VALUES
            ('ses_1',?1,'Build search',12345,1,7,2,NULL,NULL),
            ('ses_2',?1,'Refactor',23456,NULL,NULL,NULL,'ses_1',NULL),
            ('ses_3',?1,'Old',34567,0,0,0,NULL,34567),
            ('ses_4',?1 || '-other','Elsewhere',45678,0,0,0,NULL,NULL),
            ('ses_5',NULL,'No folder',56789,0,0,0,NULL,NULL)",
            [&project],
        )
        .unwrap();
        drop(db);
        let reader = database(&path).unwrap();
        assert!(reader.execute("DELETE FROM session", []).is_err());
        drop(reader);
        let vars = ConfigVariables::new(BTreeMap::from([(
            "OPENCODE_DB".into(),
            path.to_string_lossy().into_owned(),
        )]));
        let mut live = [Agent {
            provider: Provider::OpenCode,
            folder: project.clone(),
            ..Agent::default()
        }];
        let projects = [project];
        assert_eq!(collect(&home, &vars, &projects, &mut live).len(), 2);
        assert_eq!(live[0].title, None);
        live[0].session_id = Some("ses_1".into());
        let saved = collect(&home, &vars, &projects, &mut live);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].summary.as_deref(), Some("Subagent"));
        assert_eq!(saved[0].parent_session_id.as_deref(), Some("ses_1"));
        assert_eq!(live[0].title.as_deref(), Some("Build search"));
        assert_eq!(live[0].updated_at, Some(12));
        assert_eq!(live[0].summary.as_deref(), Some("1 file · +7 −2"));
        assert!(!live[0].saved);
    }

    #[test]
    fn gemini_matches_by_project_hash_and_only_uses_the_metadata_header() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let dir = home.join(".gemini/tmp/named-project/chats");
        fs::create_dir_all(&dir).unwrap();
        let project = home.to_string_lossy().into_owned();
        let hash = crate::download::hex(&Sha256::digest(project.as_bytes()));
        let meta = serde_json::json!({"sessionId":"session-1","projectHash":hash,"summary":"Plan"});
        fs::write(
            dir.join("session-1.jsonl"),
            format!("{meta}\nprivate content"),
        )
        .unwrap();
        fs::write(dir.join("session-2.jsonl"), format!("invalid\n{meta}")).unwrap();
        let vars = ConfigVariables::new(BTreeMap::new());
        let saved = collect(&home, &vars, &[project], &mut []);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title.as_deref(), Some("Plan"));
        assert_eq!(
            collect(&home, &vars, &["other".into()], &mut []),
            Vec::<Agent>::new()
        );
    }
}
