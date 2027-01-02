//! `OpenCode`-style skill files for the Code helper (the core `SkillFiles` port).
//!
//! Unlike the Skills library, these are read in place from the developer's skill
//! folders and never imported, so parsing is as lenient as `OpenCode`'s: the name and
//! description are optional, unknown keys are ignored, and frontmatter that isn't
//! valid YAML (Claude skills often have unquoted colons) falls back to plain
//! `key: value` lines. Every read is bounded and the YAML budget is fixed.

use std::collections::VecDeque;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sovra_core::code::skills::{
    CodeSkill, MAX_CODE_SKILL_BYTES, MAX_CODE_SKILLS, MAX_SKILL_DEPTH, MAX_SKILL_FILES_SHOWN,
    SkillFiles, autoinvoke, skill_id, switched_off,
};

/// Folder names never searched, as `OpenCode`.
const IGNORED: &[&str] = &["node_modules", ".git", ".venv", "venv", "__pycache__"];
/// Folders opened per skills root before the scan stops, so a skills folder that is
/// really a huge tree can't stall a turn.
const MAX_FOLDERS_SCANNED: usize = 5_000;

#[derive(Debug, Default, Clone, Copy)]
pub struct LocalSkillFiles;

impl SkillFiles for LocalSkillFiles {
    fn discover(&self, roots: &[String]) -> Vec<CodeSkill> {
        let mut found = Vec::new();
        for root in roots {
            // A missing root is normal; a linked one is read where it points.
            let Ok(resolved) = fs::canonicalize(root) else {
                continue;
            };
            for file in scan(&resolved) {
                if found.len() >= MAX_CODE_SKILLS * 2 {
                    return found;
                }
                let Some(content) = read_bounded(&file) else {
                    continue;
                };
                match parse(&resolved, &file, &content) {
                    Some(Parsed::Skill(skill)) => found.push(skill),
                    // It would have taken the place of one found earlier with its id.
                    Some(Parsed::SwitchedOff { id }) => found.retain(|skill| skill.id != id),
                    None => {}
                }
            }
        }
        found
    }

    fn sample_files(&self, skill: &CodeSkill) -> Vec<String> {
        let path = Path::new(&skill.path);
        if path.file_name().is_none_or(|name| name != "SKILL.md") {
            return Vec::new();
        }
        let Some(folder) = path.parent() else {
            return Vec::new();
        };
        let mut files = Vec::new();
        let mut queue = VecDeque::from([folder.to_path_buf()]);
        let mut opened = 0;
        while let Some(dir) = queue.pop_front() {
            opened += 1;
            if opened > MAX_FOLDERS_SCANNED {
                break;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if IGNORED.contains(&name.as_ref()) {
                    continue;
                }
                // `file_type` doesn't follow links, so a linked folder can't loop.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    queue.push_back(path);
                } else if kind.is_file() && path != Path::new(&skill.path) {
                    files.push(path.to_string_lossy().into_owned());
                }
            }
        }
        files.sort();
        files.truncate(MAX_SKILL_FILES_SHOWN);
        files
    }
}

/// Skill files under one root, sorted: a folder holding `SKILL.md` is one skill and
/// isn't searched further; top-level `*.md` files are skills too. Dot folders and
/// [`IGNORED`] names are skipped; links are followed to what they point at.
fn scan(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    let mut opened = 0;
    while let Some((dir, depth)) = queue.pop_front() {
        opened += 1;
        if opened > MAX_FOLDERS_SCANNED {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<(String, PathBuf, Option<fs::Metadata>)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (!name.starts_with('.') && !IGNORED.contains(&name.as_str())).then(|| {
                    let path = entry.path();
                    let metadata = fs::metadata(&path).ok();
                    (name, path, metadata)
                })
            })
            .collect();
        children.sort_by(|a, b| a.0.cmp(&b.0));
        let is_file =
            |metadata: &Option<fs::Metadata>| metadata.as_ref().is_some_and(fs::Metadata::is_file);
        if let Some((_, skill, _)) = children
            .iter()
            .find(|(name, _, metadata)| name == "SKILL.md" && is_file(metadata))
        {
            files.push(skill.clone());
            continue;
        }
        if depth == 0 {
            files.extend(
                children
                    .iter()
                    .filter(|(name, _, metadata)| {
                        Path::new(name)
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
                            && is_file(metadata)
                    })
                    .map(|(_, path, _)| path.clone()),
            );
        }
        if depth < MAX_SKILL_DEPTH {
            for (_, path, metadata) in &children {
                if metadata.as_ref().is_some_and(fs::Metadata::is_dir) {
                    queue.push_back((path.clone(), depth + 1));
                }
            }
        }
    }
    files.sort();
    files
}

fn read_bounded(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_CODE_SKILL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CODE_SKILL_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[derive(Debug, Default, Deserialize)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
    metadata: Option<Value>,
    #[serde(rename = "disable-model-invocation")]
    disable_model_invocation: Option<Value>,
}

enum Parsed {
    Skill(CodeSkill),
    /// The person switched it off on the Skills page.
    SwitchedOff {
        id: String,
    },
}

/// One skill file, or `None` when its frontmatter can't be read at all.
fn parse(root: &Path, file: &Path, content: &str) -> Option<Parsed> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let (front, body) = match split_frontmatter(content) {
        Some((header, body)) => (read_frontmatter(header)?, body),
        None => (Frontmatter::default(), content),
    };
    let id = skill_id(&root.to_string_lossy(), &file.to_string_lossy());
    if id.is_empty() {
        return None;
    }
    if switched_off(front.metadata.as_ref()) {
        return Some(Parsed::SwitchedOff { id });
    }
    Some(Parsed::Skill(CodeSkill {
        name: front
            .name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.clone()),
        description: front
            .description
            .map(|description| description.trim().to_owned()),
        autoinvoke: autoinvoke(
            front.metadata.as_ref(),
            front.disable_model_invocation.as_ref(),
        ),
        path: file.to_string_lossy().into_owned(),
        content: body.to_owned(),
        id,
    }))
}

/// `(header, body)` when the file starts with a `---` block.
fn split_frontmatter(content: &str) -> Option<(&str, &str)> {
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

fn read_frontmatter(header: &str) -> Option<Frontmatter> {
    let options = serde_saphyr::options! {
        reject_unsupported_tags: true,
        budget: serde_saphyr::budget! {
            max_depth: 12,
            flow_nesting_limit: 12,
            max_events: 4096,
            max_nodes: 2048,
            max_aliases: 0,
            max_anchors: 0,
            max_documents: 1,
            max_total_scalar_bytes: MAX_CODE_SKILL_BYTES,
        },
    };
    if header.trim().is_empty() {
        return Some(Frontmatter::default());
    }
    serde_saphyr::from_str_with_options::<Frontmatter>(header, options)
        .ok()
        .or_else(|| plain_lines(header))
}

/// The fallback for frontmatter that isn't valid YAML: `key: value` on one line,
/// optionally quoted. Returns `None` when not even that reads.
fn plain_lines(header: &str) -> Option<Frontmatter> {
    let mut front = Frontmatter::default();
    let mut any = false;
    for line in header.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let value = value
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_owned();
        match key.trim() {
            "name" => front.name = Some(value),
            "description" => front.description = Some(value),
            "disable-model-invocation" => {
                front.disable_model_invocation = Some(Value::String(value));
            }
            _ => continue,
        }
        any = true;
    }
    any.then_some(front)
}

#[cfg(test)]
#[path = "code_tests.rs"]
mod tests;
