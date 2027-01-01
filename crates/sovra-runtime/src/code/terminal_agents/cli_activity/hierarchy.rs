//! Only associate helpers when their provider records the relationship.
use super::{
    Agent, Connection, Folders, Path, Provider, Remembered, file, identifier, names, owned,
    parse_json, session,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs,
    io::{Read as _, Seek as _, SeekFrom},
    os::unix::fs::MetadataExt as _,
    sync::{LazyLock, Mutex},
    time::UNIX_EPOCH,
};

pub(super) fn codex_parents(db: &Connection) -> BTreeMap<String, Option<String>> {
    let mut links = BTreeMap::new();
    // The spawn edges also work on versions without attached side chats.
    for sql in [
        "SELECT id,attached_thread_parent_id FROM threads WHERE archived=0 AND
        (thread_source='subagent' OR attached_thread_parent_id IS NOT NULL)
        ORDER BY updated_at DESC LIMIT 4096",
        "SELECT child_thread_id,parent_thread_id FROM thread_spawn_edges LIMIT 4096",
    ] {
        let Ok(mut stmt) = db.prepare(sql) else {
            continue;
        };
        let Ok(mut rows) = stmt.query([]) else {
            continue;
        };
        while let Ok(Some(row)) = rows.next() {
            let Ok(id) = row.get::<_, String>(0) else {
                continue;
            };
            if identifier(&id) {
                let parent = row
                    .get::<_, String>(1)
                    .ok()
                    .filter(|p| identifier(p) && p != &id);
                links.insert(id, parent);
            }
        }
    }
    if let Ok(mut stmt) = db.prepare(
        "SELECT id, json_extract(source, '$.subagent.thread_spawn.parent_thread_id')
         FROM threads WHERE archived=0 AND json_extract(source, '$.subagent.thread_spawn.parent_thread_id') IS NOT NULL
         ORDER BY updated_at DESC LIMIT 4096",
    ) && let Ok(mut rows) = stmt.query([])
    {
        while let Ok(Some(row)) = rows.next() {
            let (Ok(id), Ok(parent)) = (row.get::<_, String>(0), row.get::<_, String>(1)) else {
                continue;
            };
            if identifier(&id) && identifier(&parent) && parent != id {
                links.entry(id).or_insert(Some(parent));
            }
        }
    }
    links
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Child {
    agent_id: String,
    session_id: String,
    cwd: String,
    is_sidechain: bool,
}

pub(super) fn claude_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Child {
    fn read(head: &[u8]) -> Option<Self> {
        head.split(|b| *b == b'\n')
            .take(24)
            .find_map(|line| serde_json::from_slice(line).ok())
    }

    fn belongs_in_project(&self, id: &str, parent: &str, folder: &str, projects: &Folders) -> bool {
        self.agent_id == id
            && self.session_id == parent
            && self.is_sidechain
            && (self.cwd == folder || projects.hold(&self.cwd))
    }
}

pub(super) fn verify_child_in_project(
    head: &[u8],
    id: &str,
    parent: &str,
    folder: &str,
    projects: &Folders,
) -> bool {
    Child::read(head).is_some_and(|child| child.belongs_in_project(id, parent, folder, projects))
}

fn scan_claude_subagent_dir(
    children: &Path,
    row: &Agent,
    parent: &str,
    projects: &Folders,
    active_subagents: &BTreeMap<String, Option<String>>,
    budget: &mut usize,
    out: &mut Vec<Agent>,
) {
    static HELPERS: LazyLock<Remembered<(Child, Option<u64>)>> = LazyLock::new(Remembered::default);
    static LABELS: LazyLock<Remembered<Label>> = LazyLock::new(Remembered::default);
    for name in names(children).iter().take(1024) {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let path = children.join(name);
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("agent-"))
            .and_then(|s| s.strip_suffix(".jsonl"))
            .filter(|s| claude_id(s))
        else {
            continue;
        };
        let Some((found, updated_at)) = HELPERS.get(&path, |f| {
            let modified = f
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|t| t.as_secs());
            let mut head = Vec::new();
            f.take(32768).read_to_end(&mut head).ok()?;
            Some((Child::read(&head)?, modified))
        }) else {
            continue;
        };
        if !found.belongs_in_project(id, parent, &row.folder, projects) {
            continue;
        }
        let mut child = session(Provider::Claude, id, row.folder.clone());
        child.updated_at = updated_at;
        child.parent_session_id = Some(parent.to_owned());
        child.is_subagent = true;
        let meta = LABELS.get(&path.with_extension("meta.json"), |f| {
            parse_json::<Label>(f, 8192)
        });
        child.title = meta
            .as_ref()
            .and_then(|m| m.description.clone())
            .filter(|t| super::clean_title(t))
            .or_else(|| active_subagents.get(id).cloned().flatten());
        if let Some(branch) = meta.and_then(|m| m.worktree_branch) {
            child.branch = Some(branch);
        }
        if active_subagents.contains_key(id) {
            child.saved = false;
            child.pid = 0;
            child.activity = Some("Working".into());
            child.summary = Some("Working on helper task".into());
        } else {
            child.summary = Some("Helper session".into());
        }
        out.push(child);
    }
}

pub(super) fn claude_helpers(
    path: &Path,
    row: &Agent,
    projects: &Folders,
    active_subagents: &BTreeMap<String, Option<String>>,
    budget: &mut usize,
    out: &mut Vec<Agent>,
) {
    let Some(parent) = row.session_id.as_deref() else {
        return;
    };
    let dir = path.with_extension("");
    let children = dir.join("subagents");
    if !owned(&dir, true) || !owned(&children, true) {
        return;
    }
    scan_claude_subagent_dir(
        &children,
        row,
        parent,
        projects,
        active_subagents,
        budget,
        out,
    );
    let workflows = children.join("workflows");
    if owned(&workflows, true) {
        for wf in fs::read_dir(&workflows)
            .into_iter()
            .flatten()
            .take(64)
            .flatten()
        {
            if *budget == 0 {
                return;
            }
            if wf.file_type().is_ok_and(|t| t.is_dir()) {
                scan_claude_subagent_dir(
                    &wf.path(),
                    row,
                    parent,
                    projects,
                    active_subagents,
                    budget,
                    out,
                );
            }
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Label {
    description: Option<String>,
    worktree_branch: Option<String>,
}

#[derive(Clone, Deserialize)]
struct GrokSubagentMeta {
    parent_session_id: String,
    child_session_id: String,
    description: Option<String>,
    status: Option<String>,
}

pub(super) struct GrokChildMeta {
    pub(super) parent: String,
    pub(super) description: Option<String>,
    pub(super) running: bool,
}

pub(super) fn grok_subagent_meta(
    parent_dir: &Path,
    parent_id: &str,
    out: &mut BTreeMap<String, GrokChildMeta>,
) -> bool {
    static HELPERS: LazyLock<Remembered<GrokSubagentMeta>> = LazyLock::new(Remembered::default);
    let children = parent_dir.join("subagents");
    let mut any_running = false;
    for name in names(&children).iter().take(1024) {
        let meta_path = children.join(name).join("meta.json");
        let Some(meta) = HELPERS.get(&meta_path, |f| parse_json(f, 65536)) else {
            continue;
        };
        if meta.parent_session_id != parent_id
            || !identifier(&meta.child_session_id)
            || meta.child_session_id == parent_id
        {
            continue;
        }
        let running = meta.status.as_deref() == Some("running");
        any_running |= running;
        out.insert(
            meta.child_session_id,
            GrokChildMeta {
                parent: parent_id.to_owned(),
                description: meta.description.filter(|d| super::clean_title(d)),
                running,
            },
        );
    }
    any_running
}

// The Grok spawn update is in the parent's feed, which may be many MB.
// Keep only IDs and progress across scans. Never cache an update body.
#[derive(Deserialize)]
struct Notification {
    params: Params,
}
#[derive(Deserialize)]
struct Params {
    #[serde(rename = "sessionId")]
    session: String,
    update: Spawn,
}
#[derive(Deserialize)]
struct Spawn {
    #[serde(rename = "sessionUpdate")]
    event: String,
    parent_session_id: String,
    child_session_id: String,
}

#[derive(Default)]
struct Cursor {
    inode: u64,
    /// Where the first record begins that was not complete yet.
    offset: u64,
    /// How far the feed was read.
    read: u64,
    children: Vec<String>,
}

#[derive(Default)]
pub(super) struct Feeds {
    links: BTreeMap<String, String>,
    bytes: usize,
}

impl Feeds {
    pub(super) fn include(&mut self, path: &Path, parent: &str) {
        static INDEX: LazyLock<Mutex<HashMap<OsString, Cursor>>> = LazyLock::new(Mutex::default);
        // A feed only grows, so its length says whether there is more to read.
        let Some(info) = fs::symlink_metadata(path)
            .ok()
            .filter(fs::Metadata::is_file)
        else {
            return;
        };
        let Ok(mut index) = INDEX.try_lock() else {
            return;
        };
        if index.len() >= 1024 && !index.contains_key(path.as_os_str()) {
            return;
        }
        let cursor = index.entry(path.as_os_str().to_owned()).or_default();
        if cursor.inode != info.ino() || cursor.read > info.len() {
            *cursor = Cursor {
                inode: info.ino(),
                ..Cursor::default()
            };
        }
        for child in &cursor.children {
            self.links.insert(child.clone(), parent.into());
        }
        if cursor.read == info.len()
            || self.bytes >= 64 * 1024 * 1024
            || cursor.children.len() >= 1024
        {
            return;
        }
        let Some(mut f) = file(path) else { return };
        let Ok(_) = f.seek(SeekFrom::Start(cursor.offset)) else {
            return;
        };
        let mut buf = Vec::new();
        if f.take(8 * 1024 * 1024).read_to_end(&mut buf).is_err() {
            return;
        }
        self.bytes += buf.len();
        cursor.read = cursor.offset + u64::try_from(buf.len()).unwrap_or_default();
        // Revisit an incomplete final record next time. Skip oversized records.
        let end = buf
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(buf.len(), |n| n + 1);
        cursor.offset += u64::try_from(end).unwrap_or_default();
        let data = String::from_utf8_lossy(&buf[..end]);
        for line in data
            .lines()
            .filter(|l| l.len() <= 32768 && l.contains("\"subagent_spawned\""))
        {
            let Ok(record) = serde_json::from_str::<Notification>(line) else {
                continue;
            };
            let update = record.params.update;
            let child = update.child_session_id;
            if update.event == "subagent_spawned"
                && record.params.session == parent
                && update.parent_session_id == parent
                && identifier(&child)
                && child != parent
                && !cursor.children.contains(&child)
            {
                self.links.insert(child.clone(), parent.into());
                cursor.children.push(child);
                if cursor.children.len() >= 1024 {
                    break;
                }
            }
        }
    }

    pub(super) fn apply(&self, rows: &mut [Agent]) {
        for row in rows {
            if row.is_subagent
                && let Some(parent) = row.session_id.as_ref().and_then(|id| self.links.get(id))
            {
                row.parent_session_id = Some(parent.clone());
            }
        }
    }
}
