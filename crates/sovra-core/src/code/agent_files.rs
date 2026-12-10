//! Agent definition files for the Code helper, read the way `OpenCode` reads them:
//! `agent(s)/**/*.md` and `mode(s)/*.md` under the global config folder
//! (`~/.config/opencode`) and each project `.opencode` folder. The frontmatter sets
//! the agent's fields and the body is its system prompt. Files in the newer format
//! and the older (v1) one are both understood; v1 permission maps become ordered
//! rules, because the last matching rule wins and the author's key order is policy.
//!
//! The `sovra-skills` adapter finds the files and parses the YAML into [`Front`]
//! (keeping key order); everything here is pure.

use super::{PermissionRule, RuleEffect};

/// Frontmatter as parsed YAML, with mapping order kept.
#[derive(Debug, Clone, PartialEq)]
pub enum Front {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Self>),
    Map(Vec<(String, Self)>),
}

impl Front {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The entries of a map, in the order they were written.
    pub fn map(&self) -> Option<&[(String, Self)]> {
        match self {
            Self::Map(entries) => Some(entries),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Self> {
        self.map()?
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }
}

/// Read straight from JSON with each map's key order kept, so a config's
/// `permission` map keeps the author's order (the last matching rule wins)
/// whatever `serde_json` features the build has.
impl<'de> serde::Deserialize<'de> for Front {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Front;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_unit<E>(self) -> Result<Front, E> {
                Ok(Front::Null)
            }
            fn visit_none<E>(self) -> Result<Front, E> {
                Ok(Front::Null)
            }
            fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Front, D::Error> {
                <Front as serde::Deserialize>::deserialize(d)
            }
            fn visit_bool<E>(self, value: bool) -> Result<Front, E> {
                Ok(Front::Bool(value))
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "config numbers are small counts"
            )]
            fn visit_i64<E>(self, value: i64) -> Result<Front, E> {
                Ok(Front::Number(value as f64))
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "config numbers are small counts"
            )]
            fn visit_u64<E>(self, value: u64) -> Result<Front, E> {
                Ok(Front::Number(value as f64))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Front, E> {
                Ok(Front::Number(value))
            }
            fn visit_str<E>(self, value: &str) -> Result<Front, E> {
                Ok(Front::Text(value.to_owned()))
            }
            fn visit_string<E>(self, value: String) -> Result<Front, E> {
                Ok(Front::Text(value))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Front, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Front::List(items))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Front, A::Error> {
                let mut entries: Vec<(String, Front)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Front>()? {
                    // A repeated key replaces the earlier value in place, as JSON.parse does.
                    if let Some(slot) = entries.iter_mut().find(|(name, _)| *name == key) {
                        slot.1 = value;
                    } else {
                        entries.push((key, value));
                    }
                }
                Ok(Front::Map(entries))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// One agent file as the adapter read it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentFile {
    /// The config folder searched (`~/.config/opencode` or a project `.opencode`).
    pub folder: String,
    /// The file's path, under `folder`.
    pub path: String,
    pub front: Vec<(String, Front)>,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMode {
    /// Only the helper can call it, as a subagent.
    Subagent,
    /// The developer can pick it for a session.
    Primary,
    All,
}

/// A model chosen by an agent file (`provider/model#variant`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
    pub variant: Option<String>,
}

/// A permission rule as an agent file writes it; the session engine turns it into
/// a `PermissionRule`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRule {
    pub action: String,
    pub resource: String,
    pub effect: RuleEffect,
}

/// What one file sets. `None` leaves the field as an earlier file or the built-in
/// agent had it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentOverride {
    pub id: String,
    pub description: Option<String>,
    pub mode: Option<AgentMode>,
    pub hidden: Option<bool>,
    pub color: Option<String>,
    pub steps: Option<u32>,
    pub disabled: bool,
    pub model: Option<ModelChoice>,
    pub system: Option<String>,
    /// Appended after earlier rules, so they win when they match.
    pub permissions: Vec<FileRule>,
}

/// The folders searched for agent files, in load order: the global config folder,
/// then each project `.opencode` from the git root down to the session folder.
pub fn agent_folders(config: Option<&str>, project_dirs: &[String]) -> Vec<String> {
    config
        .map(|config| config.trim_end_matches('/').to_owned())
        .into_iter()
        .chain(
            project_dirs
                .iter()
                .map(|dir| format!("{}/.opencode", dir.trim_end_matches('/'))),
        )
        .collect()
}

/// The id a file defines and whether it is a primary agent (`mode(s)/*.md`), or
/// `None` for a file outside the agent folders. `agents/review/strict.md` is
/// `review/strict`; only `agent(s)` is searched below the top level.
pub fn agent_id(folder: &str, path: &str) -> Option<(String, bool)> {
    let folder = folder.replace('\\', "/");
    let path = path.replace('\\', "/");
    let relative = path
        .strip_prefix(folder.trim_end_matches('/'))?
        .trim_start_matches('/');
    let stem = relative.strip_suffix(".md")?;
    let (top, rest) = stem.split_once('/')?;
    let primary = match top {
        "agent" | "agents" => false,
        "mode" | "modes" if !rest.contains('/') => true,
        _ => return None,
    };
    (!rest.is_empty()).then(|| (rest.to_owned(), primary))
}

/// Keys of the current format.
const NATIVE: &[&str] = &[
    "model",
    "variant",
    "request",
    "system",
    "description",
    "mode",
    "hidden",
    "color",
    "steps",
    "disabled",
    "permissions",
];
/// Keys only the current format has; one of them means the file isn't v1.
const NATIVE_ONLY: &[&str] = &["permissions", "request", "system", "disabled"];

/// Reads one file. An `Err` skips the file, as `OpenCode` does with frontmatter it
/// can't decode; the message says why.
pub fn parse_agent_file(file: &AgentFile) -> Result<AgentOverride, String> {
    let (id, primary) = agent_id(&file.folder, &file.path)
        .ok_or_else(|| format!("{} isn't in an agent folder", file.path))?;
    let front = Front::Map(file.front.clone());
    let keys: Vec<&str> = file.front.iter().map(|(key, _)| key.as_str()).collect();
    let unsupported = keys.iter().any(|key| !NATIVE.contains(key));
    let legacy = unsupported && !keys.iter().any(|key| NATIVE_ONLY.contains(key));
    let body = file.body.trim();
    let mut agent = if legacy {
        legacy_agent(&front)?
    } else {
        native_agent(&front)?
    };
    agent.id = id;
    // The body is the system prompt; an empty body keeps the built-in prompt.
    if !body.is_empty() {
        agent.system = Some(body.to_owned());
    }
    if primary {
        agent.mode = Some(AgentMode::Primary);
    }
    Ok(agent)
}

fn native_agent(front: &Front) -> Result<AgentOverride, String> {
    let variant = optional_text(front, "variant")?;
    let model = match front.get("model") {
        None | Some(Front::Null) => None,
        Some(Front::Text(text)) => {
            // A separate legacy `variant` joins a model that names none.
            let joined = match variant {
                Some(variant) if !text.contains('#') && !variant.contains('#') => {
                    format!("{text}#{variant}")
                }
                _ => text.clone(),
            };
            Some(model_from_text(&joined)?)
        }
        Some(map @ Front::Map(_)) => Some(ModelChoice {
            provider: required_text(map, "providerID")?,
            model: required_text(map, "model")?,
            variant: optional_text(map, "variant")?.map(str::to_owned),
        }),
        Some(_) => return Err("model must be provider/model or a map".to_owned()),
    };
    let permissions = match front.get("permissions") {
        None | Some(Front::Null) => Vec::new(),
        Some(Front::List(rules)) => rules
            .iter()
            .map(|rule| {
                Ok(FileRule {
                    action: renamed_tool(&required_text(rule, "action")?).to_owned(),
                    resource: required_text(rule, "resource")?,
                    effect: effect(rule.get("effect").and_then(Front::text))?,
                })
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("permissions must be a list of rules".to_owned()),
    };
    Ok(AgentOverride {
        description: optional_text(front, "description")?.map(str::to_owned),
        mode: mode(front)?,
        hidden: optional_bool(front, "hidden")?,
        // An unsupported colour doesn't drop the agent.
        color: optional_text(front, "color")?
            .filter(|color| is_hex_color(color))
            .map(str::to_owned),
        steps: steps(front, "steps")?,
        disabled: optional_bool(front, "disabled")?.unwrap_or(false),
        model,
        system: optional_text(front, "system")?.map(str::to_owned),
        permissions,
        ..AgentOverride::default()
    })
}

/// One `agents.<id>` entry of `opencode.json` (the current format), or of the
/// older `agent.<id>` map when `legacy` is set.
pub fn parse_agent_entry(id: &str, front: &Front, legacy: bool) -> Result<AgentOverride, String> {
    let mut agent = if legacy {
        legacy_agent(front)?
    } else {
        native_agent(front)?
    };
    id.clone_into(&mut agent.id);
    Ok(agent)
}

/// The older (v1) `tools` and `permission` settings as ordered rules: `tools`
/// first, then `permission`, each key where it first appears and a later value for
/// the same key replacing it in place, like `Object.assign`.
pub fn legacy_rules(front: &Front) -> Result<Vec<FileRule>, String> {
    let mut permission: Vec<(String, Front)> = Vec::new();
    let mut set = |key: String, value: Front| {
        if let Some(slot) = permission.iter_mut().find(|(name, _)| *name == key) {
            slot.1 = value;
        } else {
            permission.push((key, value));
        }
    };
    if let Some(tools) = front.get("tools") {
        let tools = tools.map().ok_or("tools must be a map of true/false")?;
        for (tool, enabled) in tools {
            let Front::Bool(enabled) = enabled else {
                return Err(format!("tools.{tool} must be true or false"));
            };
            let key = if tool == "write" || tool == "patch" {
                "edit"
            } else {
                tool
            };
            let value = if *enabled { "allow" } else { "deny" };
            set(key.to_owned(), Front::Text(value.to_owned()));
        }
    }
    match front.get("permission") {
        None | Some(Front::Null) => {}
        Some(Front::Text(effect)) => set("*".to_owned(), Front::Text(effect.clone())),
        Some(Front::Map(entries)) => {
            for (key, value) in entries {
                set(key.clone(), value.clone());
            }
        }
        Some(_) => return Err("permission must be ask, allow, deny or a map".to_owned()),
    }
    let mut permissions = Vec::new();
    for (key, rule) in permission {
        let action = normalize_action(&key).to_owned();
        match rule {
            Front::Text(text) => permissions.push(FileRule {
                action,
                resource: "*".to_owned(),
                effect: effect(Some(&text))?,
            }),
            Front::Map(patterns) => {
                if ["question", "websearch", "doom_loop"].contains(&key.as_str()) {
                    return Err(format!("{key} must be ask, allow or deny"));
                }
                for (resource, value) in patterns {
                    permissions.push(FileRule {
                        action: action.clone(),
                        resource,
                        effect: effect(value.text())?,
                    });
                }
            }
            _ => {
                return Err(format!(
                    "permission.{key} must be ask, allow, deny or a map"
                ));
            }
        }
    }
    Ok(permissions)
}

fn legacy_agent(front: &Front) -> Result<AgentOverride, String> {
    let model = optional_text(front, "model")?
        .map(|model| {
            let variant = optional_text(front, "variant")?;
            let joined = match variant {
                Some(variant)
                    if !model.contains('#') && !variant.is_empty() && !variant.contains('#') =>
                {
                    format!("{model}#{variant}")
                }
                _ => model.to_owned(),
            };
            model_from_text(&joined)
        })
        .transpose()?;
    let permissions = legacy_rules(front)?;
    let color = optional_text(front, "color")?.map(|color| {
        if color.starts_with('#') {
            color.to_owned()
        } else {
            "#aaaaaa".to_owned()
        }
    });
    Ok(AgentOverride {
        description: optional_text(front, "description")?.map(str::to_owned),
        mode: mode(front)?,
        hidden: optional_bool(front, "hidden")?,
        color: color.filter(|color| is_hex_color(color)),
        steps: steps(front, "steps")?.or(steps(front, "maxSteps")?),
        disabled: optional_bool(front, "disable")?.unwrap_or(false),
        model,
        system: optional_text(front, "prompt")?.map(str::to_owned),
        permissions,
        ..AgentOverride::default()
    })
}

/// v1 tool and permission keys under their current action names.
pub fn normalize_action(action: &str) -> &str {
    match action {
        "write" | "patch" | "apply_patch" => "edit",
        "task" => "subagent",
        "bash" => "shell",
        other => renamed_tool(other),
    }
}

fn renamed_tool(action: &str) -> &str {
    match action {
        "experimental_image_generate" => "generate_image",
        "experimental_video_generate" => "generate_video",
        other => other,
    }
}

fn model_from_text(text: &str) -> Result<ModelChoice, String> {
    let invalid =
        || format!("model {text:?} must look like provider/model or provider/model#variant");
    let (provider, rest) = text.split_once('/').ok_or_else(invalid)?;
    let (model, variant) = match rest.split_once('#') {
        Some((model, variant)) => (model, Some(variant)),
        None => (rest, None),
    };
    if provider.is_empty()
        || provider.contains('#')
        || model.is_empty()
        || variant.is_some_and(|variant| variant.is_empty() || variant.contains('#'))
    {
        return Err(invalid());
    }
    Ok(ModelChoice {
        provider: provider.to_owned(),
        model: model.to_owned(),
        variant: variant.map(str::to_owned),
    })
}

fn effect(value: Option<&str>) -> Result<RuleEffect, String> {
    match value {
        Some("allow") => Ok(RuleEffect::Allow),
        Some("ask") => Ok(RuleEffect::Ask),
        Some("deny") => Ok(RuleEffect::Deny),
        other => Err(format!("effect must be ask, allow or deny, not {other:?}")),
    }
}

fn mode(front: &Front) -> Result<Option<AgentMode>, String> {
    match optional_text(front, "mode")? {
        None => Ok(None),
        Some("subagent") => Ok(Some(AgentMode::Subagent)),
        Some("primary") => Ok(Some(AgentMode::Primary)),
        Some("all") => Ok(Some(AgentMode::All)),
        Some(other) => Err(format!(
            "mode must be subagent, primary or all, not {other}"
        )),
    }
}

fn steps(front: &Front, key: &str) -> Result<Option<u32>, String> {
    match front.get(key) {
        None | Some(Front::Null) => Ok(None),
        Some(Front::Number(number))
            if number.fract() == 0.0 && *number >= 1.0 && *number <= f64::from(u32::MAX) =>
        {
            Ok(Some(
                number
                    .to_string()
                    .parse()
                    .map_err(|_| format!("{key} is too large"))?,
            ))
        }
        Some(_) => Err(format!("{key} must be a positive whole number")),
    }
}

fn optional_text<'a>(front: &'a Front, key: &str) -> Result<Option<&'a str>, String> {
    match front.get(key) {
        None | Some(Front::Null) => Ok(None),
        Some(Front::Text(text)) => Ok(Some(text)),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn required_text(front: &Front, key: &str) -> Result<String, String> {
    optional_text(front, key)?
        .map(str::to_owned)
        .ok_or_else(|| format!("{key} is required"))
}

fn optional_bool(front: &Front, key: &str) -> Result<Option<bool>, String> {
    match front.get(key) {
        None | Some(Front::Null) => Ok(None),
        Some(Front::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(format!("{key} must be true or false")),
    }
}

fn is_hex_color(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Applies files in load order on top of `agents` (the built-ins first): fields a
/// file sets replace earlier values, its rules are appended, and `disabled` removes
/// the agent (a later file can add it back).
pub fn apply(agents: &mut Vec<AgentOverride>, files: impl IntoIterator<Item = AgentOverride>) {
    for file in files {
        if file.disabled {
            agents.retain(|agent| agent.id != file.id);
            continue;
        }
        let Some(agent) = agents.iter_mut().find(|agent| agent.id == file.id) else {
            agents.push(file);
            continue;
        };
        let AgentOverride {
            id: _,
            description,
            mode,
            hidden,
            color,
            steps,
            disabled: _,
            model,
            system,
            permissions,
        } = file;
        agent.description = description.or(agent.description.take());
        agent.mode = mode.or(agent.mode);
        agent.hidden = hidden.or(agent.hidden);
        agent.color = color.or(agent.color.take());
        agent.steps = steps.or(agent.steps);
        agent.model = model.or(agent.model.take());
        agent.system = system.or(agent.system.take());
        agent.permissions.extend(permissions);
    }
}

/// Every file applied in load order, from nothing: what the files say about each
/// agent id (built-in ids included).
pub fn layered(files: impl IntoIterator<Item = AgentOverride>) -> Vec<AgentOverride> {
    let mut agents = Vec::new();
    apply(&mut agents, files);
    agents
}

/// An agent file's rules as session rules, in order. A rule naming something Sovra
/// can't check (an unknown action, an invalid path pattern) is left out.
pub fn file_rules(agent: &AgentOverride) -> Vec<PermissionRule> {
    agent
        .permissions
        .iter()
        .filter_map(|rule| {
            super::config::target(&rule.action, &rule.resource).map(|target| PermissionRule {
                effect: rule.effect,
                target,
            })
        })
        .collect()
}

/// Whether the developer can pick the agent for a session.
pub fn selectable(agent: &AgentOverride) -> bool {
    agent.mode != Some(AgentMode::Subagent) && agent.hidden != Some(true)
}

/// The session's agent: the configured `default_agent` when selectable, else
/// `build`, else the first selectable one.
pub fn default_agent<'a>(
    configured: Option<&str>,
    agents: &'a [AgentOverride],
) -> Option<&'a AgentOverride> {
    let pick = |id: &str| {
        agents
            .iter()
            .find(|agent| agent.id == id && selectable(agent))
    };
    configured
        .and_then(pick)
        .or_else(|| pick("build"))
        .or_else(|| agents.iter().find(|agent| selectable(agent)))
}

/// Agent files found on disk, plus the ones that couldn't be read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoundAgentFiles {
    /// In load order: folder by folder, each folder's files sorted.
    pub files: Vec<AgentFile>,
    /// `(path, reason)` for files skipped as unreadable or not valid frontmatter.
    pub skipped: Vec<(String, String)>,
}

/// Finds and reads agent files. Implemented in `sovra-skills`; the runtime calls it
/// on a blocking worker.
pub trait AgentFiles: Send + Sync + std::fmt::Debug {
    fn read(&self, folders: &[String]) -> FoundAgentFiles;
}

/// Every agent the files define, in load order; bad files are added to `skipped`.
pub fn parse_all(found: &FoundAgentFiles) -> (Vec<AgentOverride>, Vec<(String, String)>) {
    let mut skipped = found.skipped.clone();
    let mut agents = Vec::new();
    for file in &found.files {
        match parse_agent_file(file) {
            Ok(agent) => agents.push(agent),
            Err(reason) => skipped.push((file.path.clone(), reason)),
        }
    }
    (agents, skipped)
}

#[cfg(test)]
#[path = "agent_files_tests.rs"]
mod tests;
