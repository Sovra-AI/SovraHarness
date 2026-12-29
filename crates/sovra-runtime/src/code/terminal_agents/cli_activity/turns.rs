//! On-demand reading of visible conversation turns. Restrict roles and block
//! types before formatting. Unknown or malformed layouts produce no preview.
use super::{
    Agent, ConfigVariables, Entry, GrokSummary, Path, Provider, base, database, file, hierarchy,
    identifier, owned, read_json, recent_lines, tool,
};
use serde_json::Value;
use std::{fs, io::Read as _, path::PathBuf};

const MAX_ENTRIES: usize = 40;
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE: usize = 256 * 1024;

// Providers can record hundreds of calls between replies. Walk backwards
// and retain the last action of each burst so it doesn't hide the dialogue.
fn push_turn(turns: &mut Vec<Entry>, entry: Option<Entry>) {
    if let Some(entry) = entry
        && !(entry.role == "Activity" && turns.last().is_some_and(|e| e.role == "Activity"))
    {
        turns.push(entry);
    }
}

pub(super) fn read(
    agent: &Agent,
    home: &Path,
    claude_dir: Option<&Path>,
    variables: &ConfigVariables,
) -> Option<Vec<Entry>> {
    let id = agent.session_id.as_deref()?;
    if !super::in_project(&agent.folder, std::slice::from_ref(&agent.project))
        && !agent
            .worktree_root
            .as_ref()
            .is_some_and(|p| super::in_project(&agent.folder, std::slice::from_ref(p)))
    {
        return None;
    }
    let path = match agent.provider {
        Provider::Codex if identifier(id) => {
            return codex(&base(home, variables, "CODEX_HOME", ".codex"), agent, id);
        }
        Provider::Grok if identifier(id) => {
            grok_path(&base(home, variables, "GROK_HOME", ".grok"), agent, id)?
        }
        Provider::Claude => claude_path(
            &claude_dir.map_or_else(
                || base(home, variables, "CLAUDE_CONFIG_DIR", ".claude"),
                Path::to_owned,
            ),
            agent,
            id,
        )?,
        _ => return None,
    };
    let bytes = recent_lines(&mut file(&path)?, MAX_BYTES)?;
    let mut turns = Vec::new();
    for line in bytes
        .split(|b| *b == b'\n')
        .rev()
        .take(4096)
        .filter(|line| line.len() <= MAX_LINE)
    {
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let entry = if agent.provider == Provider::Claude {
            claude_entry(&record, agent, id)
        } else {
            grok_entry(&record, agent)
        };
        push_turn(&mut turns, entry);
        if turns.len() == MAX_ENTRIES {
            break;
        }
    }
    turns.reverse();
    Some(turns)
}

fn grok_path(base: &Path, agent: &Agent, id: &str) -> Option<PathBuf> {
    let root = base.join("sessions");
    if !owned(&root, true) {
        return None;
    }
    let project = fs::read_dir(&root)
        .ok()?
        .take(1024)
        .flatten()
        .find(|e| super::grok_dir_cwd(&e.path()).as_deref() == Some(agent.folder.as_str()))?
        .path();
    let folder = project.join(id);
    if !owned(&project, true) || !owned(&folder, true) {
        return None;
    }
    let info = read_json::<GrokSummary>(&folder.join("summary.json"), 32768)?.info;
    (info.id == id && info.cwd == agent.folder).then(|| folder.join("chat_history.jsonl"))
}

fn claude_path(base: &Path, agent: &Agent, id: &str) -> Option<PathBuf> {
    let root = base.join("projects");
    if !owned(&root, true) {
        return None;
    }
    let primary_slug = agent
        .folder
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let project_slug = agent
        .project
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let candidates = [root.join(&primary_slug), root.join(&project_slug)];
    let find_file = |project: &Path| -> Option<PathBuf> {
        if !owned(project, true) {
            return None;
        }
        if identifier(id) {
            let candidate = project.join(format!("{id}.jsonl"));
            return owned(&candidate, false).then_some(candidate);
        }
        let parent = agent
            .parent_session_id
            .as_deref()
            .filter(|s| identifier(s))?;
        let group = project.join(parent);
        let agents = group.join("subagents");
        if !hierarchy::claude_id(id) || !owned(&group, true) || !owned(&agents, true) {
            return None;
        }
        let direct = agents.join(format!("agent-{id}.jsonl"));
        let path = if owned(&direct, false) {
            direct
        } else {
            let workflows = agents.join("workflows");
            if !owned(&workflows, true) {
                return None;
            }
            fs::read_dir(&workflows)
                .ok()?
                .take(64)
                .flatten()
                .map(|e| e.path().join(format!("agent-{id}.jsonl")))
                .find(|p| owned(p, false))?
        };
        let mut head = Vec::new();
        file(&path)?.take(32768).read_to_end(&mut head).ok()?;
        let scopes = [agent.folder.clone(), agent.project.clone()];
        hierarchy::verify_child_in_project(&head, id, parent, &agent.folder, &scopes)
            .then_some(path)
    };
    if let Some(found) = candidates.iter().find_map(|p| find_file(p)) {
        return Some(found);
    }
    // Sessions that entered a worktree mid-conversation can live under another
    // slug sharing the project prefix.
    fs::read_dir(&root)
        .ok()?
        .take(2048)
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&project_slug))
        .find_map(|e| find_file(&e.path()))
}

fn message(role: &str, body: &Value) -> Option<Entry> {
    if let Some(text) = body.as_str() {
        return Entry::checked(role, text);
    }
    let parts = body
        .as_array()?
        .iter()
        .filter(|item| item["type"] == "text")
        .filter_map(|item| item["text"].as_str())
        .collect::<Vec<_>>();
    Entry::checked(role, &parts.join("\n"))
}

fn claude_entry(record: &Value, agent: &Agent, id: &str) -> Option<Entry> {
    let session = agent.parent_session_id.as_deref().unwrap_or(id);
    let cwd_ok = record["cwd"].as_str().is_some_and(|cwd| {
        cwd == agent.folder
            || super::in_project(cwd, std::slice::from_ref(&agent.project))
            || agent
                .worktree_root
                .as_ref()
                .is_some_and(|w| super::in_project(cwd, std::slice::from_ref(w)))
    });
    if record["sessionId"] != session
        || !cwd_ok
        || record["isMeta"] == true
        || record["isCompactSummary"] == true
        || record["isSidechain"] == true && record["agentId"] != id
        || agent.is_subagent && record["agentId"] != id
        || !record["toolUseResult"].is_null()
    {
        return None;
    }
    let m = &record["message"];
    match record["type"].as_str()? {
        "user"
            if m["role"] == "user"
                && !agent.is_subagent
                && record["sourceToolAssistantUUID"].is_null() =>
        {
            message("You", &m["content"])
        }
        "assistant" if m["role"] == "assistant" => message(agent.provider.label(), &m["content"])
            .or_else(|| {
                let used = m["content"]
                    .as_array()?
                    .iter()
                    .find(|b| b["type"] == "tool_use")?;
                Entry::checked("Activity", tool(used["name"].as_str()?))
            }),
        _ => None,
    }
}

fn strip_user_query(text: &str) -> &str {
    let trimmed = text.trim();
    trimmed
        .strip_prefix("<user_query>")
        .and_then(|s| s.strip_suffix("</user_query>"))
        .map_or(trimmed, str::trim)
}

fn grok_entry(record: &Value, agent: &Agent) -> Option<Entry> {
    if !record["synthetic_reason"].is_null() {
        return None;
    }
    match record["type"].as_str()? {
        "user" if !agent.is_subagent => {
            if let Some(text) = record["content"].as_str() {
                Entry::checked("You", strip_user_query(text))
            } else {
                message("You", &record["content"])
            }
        }
        "assistant" => message(agent.provider.label(), &record["content"]).or_else(|| {
            let call = record["tool_calls"].as_array()?.first()?;
            let name = call["name"]
                .as_str()
                .or_else(|| call["function"]["name"].as_str())?;
            Entry::checked("Activity", tool(name))
        }),
        _ => None,
    }
}

fn codex(root: &Path, agent: &Agent, id: &str) -> Option<Vec<Entry>> {
    let db = database(&root.join("state_5.sqlite"))?;
    db.query_row(
        "SELECT 1 FROM threads WHERE archived=0 AND id=? AND cwd=?
            AND coalesce(originator,'')!='sovra'",
        [id, &agent.folder],
        |_| Ok(()),
    )
    .ok()?;
    let history = database(&root.join("thread_history_1.sqlite"))?;
    let mut query = history
        .prepare(
            "SELECT item_type, CASE WHEN item_type IN ('userMessage','agentMessage')
            AND length(CAST(item_json AS BLOB))<=262144 THEN item_json END
         FROM thread_items WHERE thread_id=? AND item_type IN
         ('userMessage','agentMessage','commandExecution','fileChange','webSearch',
          'collabAgentToolCall','mcpToolCall','subAgentActivity','imageView','sleep')
         ORDER BY rollout_ordinal DESC LIMIT 512",
        )
        .ok()?;
    let mut rows = query.query([id]).ok()?;
    let mut turns = Vec::new();
    let mut remaining = MAX_BYTES;
    while turns.len() < MAX_ENTRIES {
        let Some(row) = rows.next().ok()? else { break };
        let kind = row.get::<_, String>(0).ok()?;
        let entry = if matches!(kind.as_str(), "userMessage" | "agentMessage") {
            let Ok(data) = row.get::<_, String>(1) else {
                continue;
            };
            let Some(left) = remaining.checked_sub(u64::try_from(data.len()).ok()?) else {
                break;
            };
            remaining = left;
            let Ok(item) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            if item["type"] != kind {
                continue;
            }
            match kind.as_str() {
                "userMessage" if !agent.is_subagent => message("You", &item["content"]),
                "agentMessage"
                    if item["phase"].is_null()
                        || matches!(
                            item["phase"].as_str(),
                            Some("commentary" | "final_answer")
                        ) =>
                {
                    message(agent.provider.label(), &item["text"])
                }
                _ => None,
            }
        } else {
            Entry::checked("Activity", tool(&kind))
        };
        push_turn(&mut turns, entry);
    }
    turns.reverse();
    Some(turns)
}
