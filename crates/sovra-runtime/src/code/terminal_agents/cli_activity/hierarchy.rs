//! Only associate helpers when their provider records the relationship.
use super::{
    Agent, Connection, Path, PathBuf, Provider, Remembered, file, identifier, owned, parse_json,
    session,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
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
        (thread_source='subagent' OR attached_thread_parent_id IS NOT NULL) LIMIT 4096",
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

    fn belongs(&self, id: &str, parent: &str, folder: &str) -> bool {
        self.agent_id == id && self.session_id == parent && self.is_sidechain && self.cwd == folder
    }
}

pub(super) fn verify_child(head: &[u8], id: &str, parent: &str, folder: &str) -> bool {
    Child::read(head).is_some_and(|child| child.belongs(id, parent, folder))
}

pub(super) fn claude_helpers(path: &Path, row: &Agent, budget: &mut usize, out: &mut Vec<Agent>) {
    static HELPERS: LazyLock<Remembered<(Child, Option<u64>)>> = LazyLock::new(Remembered::default);
    static LABELS: LazyLock<Remembered<Label>> = LazyLock::new(Remembered::default);
    let Some(parent) = row.session_id.as_deref() else {
        return;
    };
    let dir = path.with_extension("");
    let children = dir.join("subagents");
    if !owned(&dir, true) || !owned(&children, true) {
        return;
    }
    for entry in fs::read_dir(&children)
        .into_iter()
        .flatten()
        .take(1024)
        .flatten()
    {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("agent-"))
            .and_then(|s| s.strip_suffix(".jsonl"))
            .filter(|s| claude_id(s))
        else {
            continue;
        };
        let Some((found, updated_at)) = HELPERS.get(&entry.path(), |f| {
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
        if !found.belongs(id, parent, &row.folder) {
            continue;
        }
        let mut child = session(Provider::Claude, id, row.folder.clone());
        child.updated_at = updated_at;
        child.parent_session_id = Some(parent.to_owned());
        child.is_subagent = true;
        child.title = LABELS
            .get(&entry.path().with_extension("meta.json"), |f| {
                parse_json(f, 8192)
            })
            .and_then(|m| m.description);
        child.summary = Some("Helper session".into());
        out.push(child);
    }
}

#[derive(Clone, Deserialize)]
struct Label {
    description: Option<String>,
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
    offset: u64,
    children: Vec<String>,
}

#[derive(Default)]
pub(super) struct Feeds {
    links: BTreeMap<String, String>,
    bytes: usize,
}

impl Feeds {
    pub(super) fn include(&mut self, path: PathBuf, parent: &str) {
        static INDEX: LazyLock<Mutex<BTreeMap<PathBuf, Cursor>>> = LazyLock::new(Mutex::default);
        let Some(mut f) = file(&path) else { return };
        let Ok(info) = f.metadata() else { return };
        let Ok(mut index) = INDEX.try_lock() else {
            return;
        };
        if index.len() >= 512 && !index.contains_key(&path) {
            return;
        }
        let cursor = index.entry(path).or_default();
        if cursor.inode != info.ino() || cursor.offset > info.len() {
            *cursor = Cursor {
                inode: info.ino(),
                ..Cursor::default()
            };
        }
        for child in &cursor.children {
            self.links.insert(child.clone(), parent.into());
        }
        if cursor.offset == info.len()
            || self.bytes >= 16 * 1024 * 1024
            || cursor.children.len() >= 1024
        {
            return;
        }
        let Ok(_) = f.seek(SeekFrom::Start(cursor.offset)) else {
            return;
        };
        let mut buf = Vec::new();
        if f.take(1024 * 1024).read_to_end(&mut buf).is_err() {
            return;
        }
        self.bytes += buf.len();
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
