//! `OpenCode` agent definition files for the Code helper (the core `AgentFiles`
//! port): `agent(s)/**/*.md` and `mode(s)/*.md` under each config folder.
//!
//! YAML mappings are read into [`Front`] in the order the author wrote them,
//! because permission rules are last-match-wins and their order is policy. Like
//! `OpenCode`, frontmatter with an unquoted `: ` in a plain value (common in
//! descriptions) is retried with that value quoted. Every read is bounded.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use sovra_core::code::agent_files::{AgentFile, AgentFiles, FoundAgentFiles, Front};

/// Largest agent file read; system prompts are text, so this is generous.
const MAX_AGENT_BYTES: usize = 256 * 1024;
/// Most agent files read across all folders.
const MAX_AGENT_FILES: usize = 500;
/// How deep `agent(s)` folders are searched.
const MAX_DEPTH: usize = 8;
/// Folder names never searched, as `OpenCode`.
const IGNORED: &[&str] = &["node_modules", ".git", ".venv", "venv", "__pycache__"];

#[derive(Debug, Default, Clone, Copy)]
pub struct LocalAgentFiles;

impl AgentFiles for LocalAgentFiles {
    fn read(&self, folders: &[String]) -> FoundAgentFiles {
        let mut found = FoundAgentFiles::default();
        for folder in folders {
            let base = Path::new(folder);
            for path in agent_paths(base) {
                if found.files.len() >= MAX_AGENT_FILES {
                    return found;
                }
                let shown = path.to_string_lossy().into_owned();
                match read_bounded(&path).and_then(|text| split(&text)) {
                    Ok((front, body)) => found.files.push(AgentFile {
                        folder: folder.clone(),
                        path: shown,
                        front,
                        body,
                    }),
                    Err(reason) => found.skipped.push((shown, reason)),
                }
            }
        }
        found
    }
}

/// `agent(s)/**/*.md` (sorted, recursive) then `mode(s)/*.md` (sorted, top level).
fn agent_paths(base: &Path) -> Vec<PathBuf> {
    let mut agents = Vec::new();
    for name in ["agent", "agents"] {
        collect(&base.join(name), MAX_DEPTH, &mut agents);
    }
    agents.sort();
    let mut modes = Vec::new();
    for name in ["mode", "modes"] {
        collect(&base.join(name), 0, &mut modes);
    }
    modes.sort();
    agents.extend(modes);
    agents
}

/// Markdown files under `dir`, `depth` folders deep; links are followed to what they
/// point at, and folders already visited are skipped so a link loop ends.
fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let mut queue = VecDeque::from([(dir.to_path_buf(), 0)]);
    let mut seen = Vec::new();
    while let Some((dir, level)) = queue.pop_front() {
        let Ok(real) = fs::canonicalize(&dir) else {
            continue;
        };
        if seen.contains(&real) || seen.len() > 5_000 {
            continue;
        }
        seen.push(real);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if IGNORED.contains(&name.as_str()) {
                continue;
            }
            let path = entry.path();
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.is_dir() && level < depth {
                queue.push_back((path, level + 1));
            } else if metadata.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            {
                out.push(path);
            }
        }
    }
}

fn read_bounded(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| format!("couldn't open it: {error}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_AGENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("couldn't read it: {error}"))?;
    if bytes.len() > MAX_AGENT_BYTES {
        return Err(format!("it is over {} KB", MAX_AGENT_BYTES / 1024));
    }
    String::from_utf8(bytes).map_err(|_| "it isn't UTF-8 text".to_owned())
}

/// The frontmatter (empty without one) and the body.
fn split(text: &str) -> Result<(Vec<(String, Front)>, String), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return Ok((Vec::new(), text.to_owned()));
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let header = &rest[..offset];
            let body = rest[offset + line.len()..].to_owned();
            let front = parse_yaml(header).or_else(|_| parse_yaml(&quote_plain_colons(header)))?;
            return Ok((front, body));
        }
        offset += line.len();
    }
    Err("its frontmatter has no closing --- line".to_owned())
}

fn parse_yaml(header: &str) -> Result<Vec<(String, Front)>, String> {
    if header.trim().is_empty() {
        return Ok(Vec::new());
    }
    let options = serde_saphyr::options! {
        reject_unsupported_tags: true,
        budget: serde_saphyr::budget! {
            max_depth: 12,
            flow_nesting_limit: 12,
            max_events: 8192,
            max_nodes: 4096,
            max_aliases: 0,
            max_anchors: 0,
            max_documents: 1,
            max_total_scalar_bytes: MAX_AGENT_BYTES,
        },
    };
    match serde_saphyr::from_str_with_options::<Ordered>(header, options) {
        Ok(Ordered(Front::Map(entries))) => Ok(entries),
        Ok(_) => Err("its frontmatter isn't a set of key: value lines".to_owned()),
        Err(_) => Err("its frontmatter isn't valid YAML".to_owned()),
    }
}

/// Quotes top-level plain values that contain `: `, the one YAML mistake other
/// coding agents accept (`description: Use when: the build fails`).
fn quote_plain_colons(header: &str) -> String {
    header
        .lines()
        .map(|line| {
            let Some((key, value)) = line.split_once(": ") else {
                return line.to_owned();
            };
            let trimmed = value.trim();
            let plain = !line.starts_with([' ', '\t', '-', '#'])
                && !key.contains([' ', '"', '\''])
                && trimmed.contains(": ")
                && !trimmed.starts_with(['"', '\'', '[', '{', '|', '>']);
            if plain {
                format!(
                    "{key}: \"{}\"",
                    trimmed.replace('\\', "\\\\").replace('"', "\\\"")
                )
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A YAML value read into [`Front`], keeping mapping order.
struct Ordered(Front);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(OrderedVisitor).map(Ordered)
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = Front;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a YAML value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Front, E> {
        Ok(Front::Bool(value))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "frontmatter numbers are small counts, kept as f64 like OpenCode's JSON"
    )]
    fn visit_i64<E>(self, value: i64) -> Result<Front, E> {
        Ok(Front::Number(value as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "frontmatter numbers are small counts, kept as f64 like OpenCode's JSON"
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

    fn visit_unit<E>(self) -> Result<Front, E> {
        Ok(Front::Null)
    }

    fn visit_none<E>(self) -> Result<Front, E> {
        Ok(Front::Null)
    }

    fn visit_some<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Front, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Front, A::Error> {
        let mut items = Vec::new();
        while let Some(Ordered(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Front::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Front, A::Error> {
        let mut entries: Vec<(String, Front)> = Vec::new();
        while let Some((key, Ordered(value))) = map.next_entry::<Key, Ordered>()? {
            // A repeated key replaces the value in its first position.
            if let Some(slot) = entries.iter_mut().find(|(name, _)| *name == key.0) {
                slot.1 = value;
            } else {
                entries.push((key.0, value));
            }
        }
        Ok(Front::Map(entries))
    }
}

/// A mapping key; YAML allows numbers and booleans as keys, read here as text.
struct Key(String);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match deserializer.deserialize_any(OrderedVisitor)? {
            Front::Text(text) => Ok(Self(text)),
            Front::Bool(flag) => Ok(Self(flag.to_string())),
            Front::Number(number) => Ok(Self(number.to_string())),
            Front::Null | Front::List(_) | Front::Map(_) => {
                Err(de::Error::custom("mapping keys must be text"))
            }
        }
    }
}

#[cfg(test)]
#[path = "code_agents_tests.rs"]
mod tests;
