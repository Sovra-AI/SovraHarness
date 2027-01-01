//! Explicitly opened history. Only public dialogue records, never raw trace
//! entries, tool calls, tool output, hidden model text or protocol prompts.
use super::super::folders::within;
use super::{
    Agent, ConfigVariables, GOOGLE_DIRS, Path, Provider, database, fs, gemini_files, gemini_header,
    gemini_root, opencode_index, valid_id,
};
use serde_json::Value;
use sovra_core::code::terminal_agents::Entry;
use std::io::{Read as _, Seek as _, SeekFrom};

const LIMIT: usize = 40;
const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub(in crate::code::terminal_agents) fn conversation(
    agent: &Agent,
    home: &Path,
    variables: &ConfigVariables,
) -> Vec<Entry> {
    let Some(id) = agent.session_id.as_deref().filter(|id| valid_id(id)) else {
        return Vec::new();
    };
    if !Path::new(&agent.folder).is_absolute() {
        return Vec::new();
    }
    match agent.provider {
        Provider::Antigravity => antigravity(id, &agent.folder, home),
        Provider::OpenCode => opencode(id, &agent.folder, home, variables),
        Provider::Gemini => gemini(id, &agent.folder, home, variables),
        Provider::Claude | Provider::Codex | Provider::Grok => Vec::new(),
    }
}

pub(super) fn open_local(path: &Path) -> Option<fs::File> {
    #[cfg(test)]
    crate::code::terminal_agents::testing::file_opened();
    if fs::canonicalize(path).ok()? != path || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK,
    );
    let file = options.open(path).ok()?;
    let info = file.metadata().ok()?;
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::uid(&info) != nix::unistd::Uid::effective().as_raw() {
        return None;
    }
    info.is_file().then_some(file)
}

fn recent(mut file: fs::File, parse: fn(&Value) -> Option<Entry>) -> Vec<Entry> {
    let Ok(info) = file.metadata() else {
        return Vec::new();
    };
    let offset = info.len().saturating_sub(MAX_BYTES);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(offset)).is_err()
        || file.take(MAX_BYTES).read_to_end(&mut bytes).is_err()
    {
        return Vec::new();
    }
    // Ignore a partial oldest record when starting partway through a file.
    let mut lines = bytes.split(|b| *b == b'\n');
    if offset > 0 {
        lines.next();
    }
    let mut entries = lines
        .rev()
        .take(2048)
        .filter(|line| line.len() <= 256 * 1024)
        .filter_map(|line| {
            serde_json::from_slice::<Value>(line)
                .ok()
                .as_ref()
                .and_then(parse)
        })
        .take(LIMIT)
        .collect::<Vec<_>>();
    entries.reverse();
    entries
}

fn antigravity(id: &str, folder: &str, home: &Path) -> Vec<Entry> {
    for dir in GOOGLE_DIRS {
        let root = home.join(".gemini").join(dir);
        let Some(db) = database(&root.join("conversation_summaries.db")) else {
            continue;
        };
        let Ok(uris) = db.query_row(
            "SELECT workspace_uris FROM conversation_summaries
             WHERE conversation_id=?1 AND length(workspace_uris) <= 16384",
            [id],
            |row| row.get::<_, String>(0),
        ) else {
            continue;
        };
        let Ok(paths) = serde_json::from_str::<Vec<String>>(&uris) else {
            continue;
        };
        if !paths.is_empty()
            && !paths
                .iter()
                .any(|uri| super::workspace(uri).is_some_and(|p| p == folder || within(&p, folder)))
        {
            continue;
        }
        let path = root
            .join("brain")
            .join(id)
            .join(".system_generated/logs/transcript.jsonl");
        if let Some(file) = open_local(&path) {
            return recent(file, google_entry);
        }
    }
    Vec::new()
}

fn google_entry(record: &Value) -> Option<Entry> {
    if record.get("status")? != "DONE" {
        return None;
    }
    let role = record.get("source")?.as_str()?;
    let text = record.get("content").and_then(Value::as_str);
    match (record.get("type")?.as_str()?, role) {
        ("USER_INPUT", "USER_EXPLICIT") => {
            // The same field can contain private editor state after the prompt.
            let (_, rest) = text?.split_once("<USER_REQUEST>")?;
            let (request, _) = rest.split_once("</USER_REQUEST>")?;
            Entry::checked("You", request)
        }
        ("PLANNER_RESPONSE", "MODEL") => Entry::checked(Provider::Antigravity.label(), text?),
        _ => None,
    }
}

fn gemini(id: &str, folder: &str, home: &Path, vars: &ConfigVariables) -> Vec<Entry> {
    use sha2::{Digest as _, Sha256};
    let hash = crate::download::hex(&Sha256::digest(folder.as_bytes()));
    let mut result = Vec::new();
    gemini_files(&gemini_root(home, vars), |path| {
        let Some(file) = open_local(path) else {
            return false;
        };
        if gemini_header(&file)
            .is_none_or(|(meta, _)| meta.session_id != id || meta.project_hash != hash)
        {
            return false;
        }
        result = recent(file, gemini_entry);
        true
    });
    result
}

fn gemini_entry(record: &Value) -> Option<Entry> {
    let role = match record.get("type")?.as_str()? {
        "user" => "You",
        "gemini" => Provider::Gemini.label(),
        _ => return None,
    };
    let content = record
        .get("displayContent")
        .or_else(|| record.get("content"))?;
    if let Some(text) = content.as_str() {
        return Entry::checked(role, text);
    }
    let text = content
        .as_array()?
        .iter()
        .filter_map(|part| {
            if let Some(value) = part.as_str() {
                return Some(value);
            }
            // Discard every part with extra fields such as thought, thoughtSignature
            // or functionResponse. A plain text part has one field.
            if part.as_object()?.len() != 1 {
                return None;
            }
            part.get("text")?.as_str()
        })
        .collect::<Vec<_>>()
        .join("\n");
    Entry::checked(role, &text)
}

fn opencode(id: &str, folder: &str, home: &Path, vars: &ConfigVariables) -> Vec<Entry> {
    let Some(db) = opencode_index(home, vars).and_then(|path| database(&path)) else {
        return Vec::new();
    };
    // Keep the session/folder check and dialogue lookup in one snapshot.
    // Ignore synthetic messages (injected tool context) and internal summaries.
    let Ok(mut query) = db.prepare(
        "SELECT json_extract(m.data,'$.role'), json_extract(p.data,'$.text')
           FROM session s
           JOIN message m ON s.id = m.session_id
           JOIN part p ON p.message_id=m.id AND p.session_id=m.session_id
          WHERE s.id=?1 AND s.directory=?2 AND s.time_archived IS NULL
            AND json_extract(m.data,'$.role') IN ('assistant','user')
            AND json_type(m.data,'$.summary') IS NOT 'true'
            AND json_extract(p.data,'$.type')='text'
            AND COALESCE(json_extract(p.data,'$.synthetic'),0)=0
            AND COALESCE(json_extract(p.data,'$.ignored'),0)=0
            AND COALESCE(json_extract(p.data,'$.thought'),0)=0
            AND json_type(p.data,'$.text')='text'
            AND length(json_extract(p.data,'$.text')) <= 262144
          ORDER BY m.time_created DESC, m.id DESC, p.id DESC LIMIT 80",
    ) else {
        return Vec::new();
    };
    let Ok(mut rows) = query.query([id, folder]) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let (Ok(role), Ok(text)) = (row.get::<_, String>(0), row.get::<_, String>(1)) else {
            continue;
        };
        let role = if role == "user" {
            "You"
        } else {
            Provider::OpenCode.label()
        };
        if let Some(entry) = Entry::checked(role, &text) {
            entries.push(entry);
            if entries.len() == LIMIT {
                break;
            }
        }
    }
    entries.reverse();
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn vars() -> ConfigVariables {
        ConfigVariables::new(BTreeMap::new())
    }
    fn session(provider: Provider, home: &Path) -> Agent {
        Agent {
            provider,
            folder: home.to_string_lossy().into_owned(),
            session_id: Some("session-id".into()),
            ..Agent::default()
        }
    }

    #[test]
    fn antigravity_checks_folder_and_discards_editor_state_and_internal_steps() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let root = home.join(".gemini/antigravity-cli");
        let logs = root.join("brain/session-id/.system_generated/logs");
        fs::create_dir_all(&logs).unwrap();
        let db = rusqlite::Connection::open(root.join("conversation_summaries.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries(conversation_id TEXT, workspace_uris TEXT);",
        )
        .unwrap();
        let uri = url::Url::from_file_path(&home).unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES ('session-id',?1)",
            [json!([uri.as_str()]).to_string()],
        )
        .unwrap();
        drop(db);
        let lines = [
            json!({"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","content":"<USER_REQUEST>Review</USER_REQUEST>private context"}),
            json!({"type":"SYSTEM_MESSAGE","source":"SYSTEM","status":"DONE","content":"private system"}),
            json!({"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"Working note","tool_calls":[{"name":"write"}]}),
            json!({"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"Authorization: hidden"}),
            json!({"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"Reviewed","thinking":"hidden thoughts"}),
        ];
        fs::write(
            logs.join("transcript.jsonl"),
            lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let mut agent = session(Provider::Antigravity, &home);
        let entries = conversation(&agent, &home, &vars());
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].text, "Review");
        assert_eq!(entries[1].text, "Working note");
        assert_eq!(entries[2].text, "Reviewed");
        agent.folder.push_str("-other");
        assert_eq!(conversation(&agent, &home, &vars()), Vec::<Entry>::new());
        agent.session_id = Some("../session-id".into());
        assert_eq!(conversation(&agent, &home, &vars()), Vec::<Entry>::new());
    }

    #[test]
    fn open_code_only_displays_plain_messages_from_the_exact_session() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let root = home.join(".local/share/opencode");
        fs::create_dir_all(&root).unwrap();
        let db = rusqlite::Connection::open(root.join("opencode.db")).unwrap();
        db.execute_batch(
            r#"
            CREATE TABLE session(id TEXT, directory TEXT, time_archived INTEGER);
            CREATE TABLE message(id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
            CREATE TABLE part(id TEXT, message_id TEXT, session_id TEXT, data TEXT);
            INSERT INTO message VALUES
                ('one','session-id',1,'{"role":"user"}'),
                ('two','session-id',2,'{"role":"assistant"}');
            INSERT INTO part VALUES
                ('a','one','session-id','{"type":"text","text":"Start"}'),
                ('b','one','session-id','{"type":"text","text":"Context","synthetic":true}'),
                ('c','two','session-id','{"type":"reasoning","text":"Thought"}'),
                ('d','two','session-id','{"type":"tool","text":"Arguments"}'),
                ('e','two','session-id','{"type":"text","text":"Done"}'),
                ('f','two','other-id','{"type":"text","text":"Other"}');
        "#,
        )
        .unwrap();
        let mut agent = session(Provider::OpenCode, &home);
        db.execute(
            "INSERT INTO session VALUES ('session-id',?1,NULL)",
            [&agent.folder],
        )
        .unwrap();
        drop(db);
        let entries = conversation(&agent, &home, &vars());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].role, "You");
        assert_eq!(entries[0].text, "Start");
        assert_eq!(entries[1].text, "Done");
        agent.folder.push_str("-other");
        assert_eq!(conversation(&agent, &home, &vars()), Vec::<Entry>::new());
    }

    #[test]
    fn gemini_only_displays_the_latest_public_turns_for_the_verified_header() {
        use sha2::{Digest as _, Sha256};
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let root = home.join(".gemini/tmp/named/chats");
        fs::create_dir_all(&root).unwrap();
        let mut agent = session(Provider::Gemini, &home);
        let hash = crate::download::hex(&Sha256::digest(agent.folder.as_bytes()));
        let mut lines = vec![json!({"sessionId":"session-id","projectHash":hash}).to_string()];
        for i in 0..45 {
            lines.push(json!({"type":"gemini","content":[{"text":"Hidden","thought":true},{"text":i.to_string()}]}).to_string());
        }
        fs::write(root.join("session-1.jsonl"), lines.join("\n")).unwrap();
        let entries = conversation(&agent, &home, &vars());
        assert_eq!(entries.len(), 40);
        assert_eq!(entries[0].text, "5");
        assert_eq!(entries[39].text, "44");
        agent.session_id = Some("another".into());
        assert_eq!(conversation(&agent, &home, &vars()), Vec::<Entry>::new());
    }
}
