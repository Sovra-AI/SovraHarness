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
    collections::{BTreeMap, BTreeSet},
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
    let mut agy_open: BTreeMap<String, (u32, String, Option<String>)> = BTreeMap::new();
    let google = home.join(".gemini");
    for folder in GOOGLE_DIRS {
        let dir = google.join(folder);
        if let Some(db) = database(&dir.join("conversation_summaries.db")) {
            if folder == "antigravity-cli" {
                let conversations_dir = dir.join("conversations");
                let presence_dir = dir.join("presence");
                for agent in live
                    .iter_mut()
                    .filter(|a| a.provider == Provider::Antigravity)
                {
                    let mut held = open_conversations(agent.pid, &conversations_dir);
                    let locks = presence_all(agent.pid, &presence_dir);
                    if let Some(id) = presence(agent.pid, &presence_dir) {
                        agent.session_id = Some(id);
                    } else if agent.session_id.is_none()
                        && let Some(first) = locks.iter().chain(held.iter()).next()
                    {
                        agent.session_id = Some(first.clone());
                    }
                    held.extend(locks);
                    for id in held {
                        agy_open.entry(id).or_insert_with(|| {
                            (agent.pid, agent.folder.clone(), agent.branch.clone())
                        });
                    }
                }
                for daemon_pid in super::discovery::antigravity_daemons() {
                    let mut held = open_conversations(daemon_pid, &conversations_dir);
                    held.extend(presence_all(daemon_pid, &presence_dir));
                    for id in held {
                        agy_open
                            .entry(id)
                            .or_insert_with(|| (daemon_pid, String::new(), None));
                    }
                }
            }
            antigravity_in_dir(&db, Some(&dir), projects, &agy_open, &mut saved);
        }
    }
    if let Some(db) = opencode_index(home, variables) {
        opencode(&db, projects, &mut saved);
    }
    gemini_sessions(&gemini_root(home, variables), projects, &mut saved);
    merge_live(saved, live, &agy_open, projects)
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

// Antigravity can keep multiple conversation SQLite databases open inside one
// CLI process. Only files actually held open via /proc/<pid>/fd count as live.
#[cfg(target_os = "linux")]
fn open_conversations(pid: u32, dir: &Path) -> BTreeSet<String> {
    let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return BTreeSet::new();
    };
    fds.take(2048)
        .flatten()
        .filter_map(|fd| {
            let file = fs::read_link(fd.path()).ok()?;
            if file.parent()? != dir || file.extension()? != "db" {
                return None;
            }
            let stem = file.file_stem()?.to_str()?;
            valid_id(stem).then(|| stem.to_owned())
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn open_conversations(_pid: u32, _dir: &Path) -> BTreeSet<String> {
    BTreeSet::new()
}

fn workspace(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "file" || url.host().is_some() {
        return None;
    }
    url.to_file_path().ok()?.into_os_string().into_string().ok()
}

#[cfg(target_os = "linux")]
fn presence_all(pid: u32, dir: &Path) -> BTreeSet<String> {
    let root = PathBuf::from(format!("/proc/{pid}"));
    let Ok(fds) = fs::read_dir(root.join("fd")) else {
        return BTreeSet::new();
    };
    fds.take(2048)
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
            let stem = file.file_stem()?.to_str()?;
            valid_id(stem).then(|| stem.to_owned())
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn presence_all(_pid: u32, _dir: &Path) -> BTreeSet<String> {
    BTreeSet::new()
}

fn is_archived(dir: Option<&Path>, id: &str) -> bool {
    let Some(dir) = dir else { return false };
    let path = dir.join("annotations").join(format!("{id}.pbtxt"));
    let Some(file) = dialog::open_local(&path) else {
        return false;
    };
    let mut text = String::new();
    if file.take(16384).read_to_string(&mut text).is_err() {
        return false;
    }
    text.lines()
        .any(|line| line.trim().replace(' ', "") == "archived:true")
}

#[cfg(test)]
fn antigravity(db: &Connection, projects: &[String], saved: &mut Vec<Agent>) {
    antigravity_in_dir(db, None, projects, &BTreeMap::new(), saved);
}

fn antigravity_in_dir(
    db: &Connection,
    dir: Option<&Path>,
    projects: &[String],
    agy_open: &BTreeMap<String, (u32, String, Option<String>)>,
    saved: &mut Vec<Agent>,
) {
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
    let filter = "(step_count > 0 OR has_waiting_steps != 0 OR not_fully_idle != 0 \
        OR status IN ('CASCADE_RUN_STATUS_RUNNING','CASCADE_RUN_STATUS_BUSY',\
        'CASCADE_RUN_STATUS_CANCELING','CASCADE_RUN_STATUS_WAITING_FOR_USER_INPUT'))";
    let Ok(mut query) = db
        .prepare(&format!(
            "SELECT conversation_id, workspace_uris, substr(title, 1, 180), step_count,
                    MAX(0, COALESCE(unixepoch(last_modified_time), 0)), status,
                    parent_conversation_id, non_top_level, not_fully_idle,
                    has_waiting_steps, killed, spawner_conversation_id, nesting_depth
               FROM conversation_summaries
              WHERE {filter} AND length(workspace_uris) <= 16384
              ORDER BY last_modified_time DESC LIMIT 512"
        ))
        .or_else(|_| {
            db.prepare(
                "SELECT conversation_id, workspace_uris, substr(title, 1, 180), step_count,
                        MAX(0, COALESCE(unixepoch(last_modified_time), 0)), status,
                        parent_conversation_id, non_top_level, 0, 0, 0, '', 0
                   FROM conversation_summaries
                  WHERE step_count > 0 AND length(workspace_uris) <= 16384
                  ORDER BY last_modified_time DESC LIMIT 512",
            )
        })
        .or_else(|_| {
            db.prepare(
                "SELECT conversation_id, workspace_uris, substr(title, 1, 180), step_count,
                        MAX(0, COALESCE(unixepoch(last_modified_time), 0)), status,
                        parent_conversation_id, 0, 0, 0, 0, '', 0
                   FROM conversation_summaries
                  WHERE step_count > 0 AND length(workspace_uris) <= 16384
                  ORDER BY last_modified_time DESC LIMIT 512",
            )
        })
        .or_else(|_| {
            db.prepare(
                "SELECT conversation_id, workspace_uris, substr(title, 1, 180), step_count,
                        MAX(0, COALESCE(unixepoch(last_modified_time), 0)), status,
                        '', 0, 0, 0, 0, '', 0
                   FROM conversation_summaries
                  WHERE step_count > 0 AND length(workspace_uris) <= 16384
                  ORDER BY last_modified_time DESC LIMIT 512",
            )
        })
    else {
        return;
    };
    let Ok(mut rows) = query.query([]) else {
        return;
    };
    while let Ok(Some(row)) = rows.next() {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        if !valid_id(&id) || is_archived(dir, &id) {
            continue;
        }
        let uris = row.get::<_, String>(1).unwrap_or_default();
        let parsed_folder = serde_json::from_str::<Vec<String>>(&uris)
            .ok()
            .and_then(|paths| {
                paths
                    .iter()
                    .filter_map(|uri| workspace(uri))
                    .find(|path| matches_project(path, projects))
            });
        // If a live agy process owns an empty-workspace row, use its verified cwd.
        let folder = parsed_folder.or_else(|| {
            if !uris.trim().is_empty() {
                return None;
            }
            let (_, live_folder, _) = agy_open.get(&id)?;
            (!live_folder.is_empty() && matches_project(live_folder, projects))
                .then(|| live_folder.clone())
        });
        let Some(folder) = folder else {
            continue;
        };
        let (Ok(title), Ok(steps), Some(time), Ok(status)) = (
            row.get(2),
            row.get::<_, u32>(3),
            row.get::<_, i64>(4)
                .ok()
                .and_then(|value| u64::try_from(value).ok()),
            row.get::<_, String>(5),
        ) else {
            continue;
        };
        let raw_parent = row.get::<_, String>(6).unwrap_or_default();
        let non_top_level = row.get::<_, i64>(7).unwrap_or_default();
        let not_fully_idle = row.get::<_, i64>(8).unwrap_or_default();
        let has_waiting_steps = row.get::<_, i64>(9).unwrap_or_default();
        let killed = row.get::<_, i64>(10).unwrap_or_default();
        let raw_spawner = row.get::<_, String>(11).unwrap_or_default();
        let nesting_depth = row.get::<_, i64>(12).unwrap_or_default();
        if let Some(mut agent) = record(Provider::Antigravity, id, folder, title, time) {
            if non_top_level != 0
                || !raw_parent.is_empty()
                || !raw_spawner.is_empty()
                || nesting_depth > 0
            {
                agent.is_subagent = true;
            }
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
                agent.is_subagent = true;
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
            } else if agent.parent_session_id.is_none()
                && let Some(spawner) = (!raw_spawner.is_empty())
                    .then_some(raw_spawner.as_str())
                    .or_else(|| (!raw_parent.is_empty()).then_some(raw_parent.as_str()))
                && valid_id(spawner)
                && agent.session_id.as_deref() != Some(spawner)
                && let Ok(parent_uris) = db.query_row(
                    "SELECT workspace_uris FROM conversation_summaries WHERE conversation_id=?1 LIMIT 1",
                    [spawner],
                    |r| r.get::<_, String>(0),
                )
                && serde_json::from_str::<Vec<String>>(&parent_uris).is_ok_and(|paths| {
                    paths
                        .iter()
                        .filter_map(|uri| workspace(uri))
                        .any(|path| matches_project(&path, projects))
                })
            {
                agent.parent_session_id = Some(spawner.to_owned());
            }
            agent.summary = Some(match steps {
                1 => "1 step".into(),
                _ => format!("{steps} steps"),
            });
            agent.activity = if has_waiting_steps != 0
                || status == "CASCADE_RUN_STATUS_WAITING_FOR_USER_INPUT"
            {
                Some("Waiting for input".into())
            } else if killed == 0
                && (matches!(
                    status.as_str(),
                    "CASCADE_RUN_STATUS_RUNNING"
                        | "CASCADE_RUN_STATUS_BUSY"
                        | "CASCADE_RUN_STATUS_CANCELING"
                ) || not_fully_idle != 0)
            {
                Some("Working".into())
            } else if status == "CASCADE_RUN_STATUS_IDLE" {
                Some("Idle".into())
            } else {
                None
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

fn merge_live(
    mut saved: Vec<Agent>,
    live: &mut [Agent],
    agy_open: &BTreeMap<String, (u32, String, Option<String>)>,
    projects: &[String],
) -> Vec<Agent> {
    saved.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    let mut seen = BTreeSet::new();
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
            client.is_subagent = history.is_subagent;
            client.summary.clone_from(&history.summary);
            client.updated_at = history.updated_at;
            if history.activity.is_some() {
                client.activity.clone_from(&history.activity);
            }
            matched = true;
        }
        if !matched
            && history.provider == Provider::Antigravity
            && let Some(id) = history.session_id.as_deref()
            && let Some((pid, _, branch)) = agy_open.get(id)
            && matches_project(&history.folder, projects)
        {
            history.saved = false;
            history.pid = *pid;
            history.id = format!("terminal-{pid}-{id}");
            if history.branch.is_none() {
                history.branch.clone_from(branch);
            }
            if history.activity.is_none() {
                history.activity = Some("Open".into());
            }
            return true;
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
        assert!(agents[0].is_subagent);
        assert_eq!(agents[1].parent_session_id.as_deref(), Some("parent"));
        assert_eq!(agents[1].title.as_deref(), Some("Sam · Build search"));
        assert!(agents[1].is_subagent);
        assert!(!agents[2].is_subagent);
        assert_eq!(agents[2].parent_session_id, None);
        assert_eq!(agents[2].title.as_deref(), Some("Build search"));
    }

    #[test]
    fn antigravity_marks_orphaned_and_non_top_level_rows_as_subagents() {
        let db = Connection::open_in_memory().unwrap();
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().canonicalize().unwrap();
        let uri = url::Url::from_file_path(&folder).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
            conversation_id TEXT, workspace_uris TEXT, title TEXT, step_count INTEGER,
            last_modified_time TEXT, status TEXT, parent_conversation_id TEXT,
            agent_name TEXT, non_top_level INTEGER);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES
            ('top', ?1, 'Main task', 10, '2026-12-01', 'CASCADE_RUN_STATUS_IDLE', '', '', 0),
            ('orphan', ?1, '', 171, '2026-12-02', 'CASCADE_RUN_STATUS_IDLE', 'missing', 'self', 1),
            ('nested', ?1, '', 55, '2026-12-03', 'CASCADE_RUN_STATUS_IDLE', '', 'self', 1)",
            [format!(r#"["{uri}"]"#)],
        )
        .unwrap();
        let mut agents = Vec::new();
        antigravity(&db, &[folder.to_string_lossy().into_owned()], &mut agents);
        assert_eq!(agents.len(), 3);
        let top = agents
            .iter()
            .find(|a| a.session_id.as_deref() == Some("top"))
            .unwrap();
        assert!(!top.is_subagent);
        for id in ["orphan", "nested"] {
            let row = agents
                .iter()
                .find(|a| a.session_id.as_deref() == Some(id))
                .unwrap();
            assert!(row.is_subagent);
            assert_eq!(row.parent_session_id, None);
            assert_eq!(row.title, None);
        }
    }

    #[test]
    fn antigravity_promotes_additional_open_conversations_and_keeps_closed_ones_saved() {
        let project = "/repo/app".to_owned();
        let mut first = record(
            Provider::Antigravity,
            "one".into(),
            project.clone(),
            "One".into(),
            10,
        )
        .unwrap();
        first.activity = Some("Idle".into());
        let mut second = record(
            Provider::Antigravity,
            "two".into(),
            project.clone(),
            "Two".into(),
            20,
        )
        .unwrap();
        second.activity = Some("Working".into());
        let mut closed = record(
            Provider::Antigravity,
            "three".into(),
            project.clone(),
            "Three".into(),
            30,
        )
        .unwrap();
        closed.activity = Some("Working".into());
        let mut live = [Agent {
            id: "terminal-42-1".into(),
            pid: 42,
            provider: Provider::Antigravity,
            session_id: Some("one".into()),
            folder: project.clone(),
            branch: Some("main".into()),
            ..Agent::default()
        }];
        let agy_open = BTreeMap::from([
            ("one".into(), (42, project.clone(), Some("main".into()))),
            ("two".into(), (42, project.clone(), Some("main".into()))),
        ]);
        let rest = merge_live(
            vec![first, second, closed],
            &mut live,
            &agy_open,
            &[project],
        );
        assert_eq!(live[0].title.as_deref(), Some("One"));
        assert_eq!(live[0].activity.as_deref(), Some("Idle"));
        let promoted = rest
            .iter()
            .find(|a| a.session_id.as_deref() == Some("two"))
            .unwrap();
        assert!(!promoted.saved);
        assert_eq!(promoted.pid, 42);
        assert_eq!(promoted.activity.as_deref(), Some("Working"));
        assert_eq!(promoted.branch.as_deref(), Some("main"));
        let saved = rest
            .iter()
            .find(|a| a.session_id.as_deref() == Some("three"))
            .unwrap();
        assert!(saved.saved);
        assert_eq!(saved.activity.as_deref(), Some("Saved"));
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

    #[test]
    fn antigravity_reads_waiting_not_fully_idle_killed_zero_step_and_skips_archived() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let dir = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(dir.join("annotations")).unwrap();
        let folder = home.join("repo");
        let uri = url::Url::from_file_path(&folder).unwrap();
        let db = Connection::open(dir.join("conversation_summaries.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT, workspace_uris TEXT, title TEXT, step_count INTEGER,
                last_modified_time TEXT, status TEXT, parent_conversation_id TEXT,
                non_top_level INTEGER, not_fully_idle INTEGER, has_waiting_steps INTEGER,
                killed INTEGER, spawner_conversation_id TEXT, nesting_depth INTEGER,
                agent_name TEXT);",
        )
        .unwrap();
        let ws = format!(r#"["{uri}"]"#);
        for row in [
            (
                "bg-active",
                &ws,
                "BG",
                10,
                "2026-12-27 00:00:00+00:00",
                "CASCADE_RUN_STATUS_IDLE",
                "",
                0,
                1,
                0,
                0,
                "",
                0,
                "",
            ),
            (
                "waiting",
                &ws,
                "Wait",
                5,
                "2026-12-27 00:00:00+00:00",
                "CASCADE_RUN_STATUS_IDLE",
                "",
                0,
                0,
                1,
                0,
                "",
                0,
                "",
            ),
            (
                "killed",
                &ws,
                "Dead",
                5,
                "2026-12-27 00:00:00+00:00",
                "CASCADE_RUN_STATUS_RUNNING",
                "",
                0,
                1,
                0,
                1,
                "",
                0,
                "",
            ),
            (
                "starting",
                &ws,
                "Start",
                0,
                "0001-01-01 00:00:00+00:00",
                "CASCADE_RUN_STATUS_RUNNING",
                "",
                0,
                1,
                0,
                0,
                "",
                0,
                "",
            ),
            (
                "archived",
                &ws,
                "Old",
                9,
                "2026-12-27 00:00:00+00:00",
                "CASCADE_RUN_STATUS_IDLE",
                "",
                0,
                0,
                0,
                0,
                "",
                0,
                "",
            ),
        ] {
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rusqlite::params![
                    row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9, row.10,
                    row.11, row.12, row.13
                ],
            )
            .unwrap();
        }
        fs::write(dir.join("annotations/archived.pbtxt"), "archived: true\n").unwrap();
        let mut agents = Vec::new();
        antigravity_in_dir(
            &db,
            Some(&dir),
            &[folder.to_string_lossy().into_owned()],
            &BTreeMap::new(),
            &mut agents,
        );
        let by_id = |id: &str| agents.iter().find(|a| a.session_id.as_deref() == Some(id));
        assert!(by_id("archived").is_none());
        assert_eq!(
            by_id("bg-active").unwrap().activity.as_deref(),
            Some("Working")
        );
        assert_eq!(
            by_id("waiting").unwrap().activity.as_deref(),
            Some("Waiting for input")
        );
        assert_eq!(by_id("killed").unwrap().activity, None);
        assert_eq!(
            by_id("starting").unwrap().activity.as_deref(),
            Some("Working")
        );
        assert_eq!(by_id("starting").unwrap().updated_at, None);
    }
}
