//! Skill files for the Code helper, as `OpenCode` finds and shows them: `SKILL.md`
//! folders under `.opencode/skill(s)`, `.claude/skills` and `.agents/skills` (in the
//! project and the home folder), listed to the model by id, name and description,
//! with the body loaded on demand through the `skill` tool. The adapter
//! (`sovra-skills`) scans and parses; this file holds the rules.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

/// How deep a skills folder is searched for `SKILL.md`, as `OpenCode`.
pub const MAX_SKILL_DEPTH: usize = 6;
/// Largest skill file read. `OpenCode` has no limit; this keeps one file from
/// filling the context.
pub const MAX_CODE_SKILL_BYTES: usize = 256 * 1024;
/// Most skills kept from all roots together.
pub const MAX_CODE_SKILLS: usize = 500;
/// Files besides `SKILL.md` named in a loaded skill, as `OpenCode`'s sample.
pub const MAX_SKILL_FILES_SHOWN: usize = 10;

/// One skill found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSkill {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// `Some(false)` keeps it from the model: it loads only in a request in which the
    /// developer names it themselves (see [`for_this_request`]).
    pub autoinvoke: Option<bool>,
    /// The skill file's absolute path.
    pub path: String,
    /// The body after the frontmatter.
    pub content: String,
}

/// A skill's id: a top-level `name.md` in a skills folder is `name`; anything else
/// is named after the folder holding it.
pub fn skill_id(skills_folder: &str, file: &str) -> String {
    let file = file.replace('\\', "/");
    let folder = skills_folder.replace('\\', "/");
    let (parent, base) = file.rsplit_once('/').unwrap_or(("", file.as_str()));
    if parent.trim_end_matches('/') == folder.trim_end_matches('/') && base != "SKILL.md" {
        return base.strip_suffix(".md").unwrap_or(base).to_owned();
    }
    parent.rsplit('/').next().unwrap_or(parent).to_owned()
}

/// `OpenCode`'s lenient yes/no reading of frontmatter values.
pub fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// What the person chose on Sovra's Skills page (`metadata["sovra-auto-apply"]`) wins,
/// then `metadata["opencode/autoinvoke"]`; otherwise `disable-model-invocation: true`
/// keeps the skill for the person alone.
pub fn autoinvoke(
    metadata: Option<&Value>,
    disable_model_invocation: Option<&Value>,
) -> Option<bool> {
    let said = |key: &str| {
        metadata
            .and_then(|metadata| metadata.get(key))
            .and_then(flag)
    };
    said("sovra-auto-apply")
        .or_else(|| said("opencode/autoinvoke"))
        .or_else(|| {
            disable_model_invocation
                .and_then(flag)
                .and_then(|disabled| disabled.then_some(false))
        })
}

/// Whether the person switched the skill off on Sovra's Skills page
/// (`metadata["sovra-enabled"]`): then nothing uses it, not even they by its name.
pub fn switched_off(metadata: Option<&Value>) -> bool {
    metadata
        .and_then(|metadata| metadata.get("sovra-enabled"))
        .and_then(flag)
        == Some(false)
}

/// The folders searched for skills, in load order (a later skill replaces an
/// earlier one with the same id).
///
/// `home` is the home folder, `config` the global `OpenCode` config folder
/// (`~/.config/opencode`), `library` the app's own Skills page library (one folder of
/// `SKILL.md` folders), and `project_dirs` the folders from the git root down to the
/// session folder, outermost first.
pub fn skill_roots(
    home: Option<&str>,
    config: Option<&str>,
    library: Option<&str>,
    project_dirs: &[String],
) -> Vec<String> {
    let mut roots = Vec::new();
    let mut push = |root: String| {
        if !roots.contains(&root) {
            roots.push(root);
        }
    };
    // Claude Code and Agent Skills folders first, global before project.
    for name in [".claude", ".agents"] {
        if let Some(home) = home {
            push(format!("{}/{name}/skills", trim(home)));
        }
        for dir in project_dirs {
            push(format!("{}/{name}/skills", trim(dir)));
        }
    }
    // The skills a person installed on the Skills page come next: theirs beats the
    // compatibility folders, and a project's own skill still beats them.
    if let Some(library) = library {
        push(trim(library).to_owned());
    }
    // OpenCode's own folders are the most specific, so they load last and win.
    let opencode = config
        .map(|config| trim(config).to_owned())
        .into_iter()
        .chain(
            project_dirs
                .iter()
                .map(|dir| format!("{}/.opencode", trim(dir))),
        );
    for folder in opencode {
        push(format!("{folder}/skill"));
        push(format!("{folder}/skills"));
    }
    roots
}

fn trim(path: &str) -> &str {
    if path == "/" {
        path
    } else {
        path.trim_end_matches('/')
    }
}

/// Keeps the last skill for each id, at most [`MAX_CODE_SKILLS`], sorted by id.
pub fn merge(found: impl IntoIterator<Item = CodeSkill>) -> Vec<CodeSkill> {
    let mut by_id = BTreeMap::new();
    for skill in found {
        if by_id.len() == MAX_CODE_SKILLS && !by_id.contains_key(&skill.id) {
            continue;
        }
        by_id.insert(skill.id.clone(), skill);
    }
    by_id.into_values().collect()
}

/// The skills the model is told about: described, not opted out, and not denied.
pub fn listed(skills: &[CodeSkill], denied: impl Fn(&str) -> bool) -> Vec<&CodeSkill> {
    skills
        .iter()
        .filter(|skill| skill.description.is_some() && skill.autoinvoke != Some(false))
        .filter(|skill| !denied(&skill.id))
        .collect()
}

/// The system-prompt section listing skills, worded as `OpenCode`'s.
pub fn guidance(skills: &[&CodeSkill]) -> String {
    let mut lines = vec![
        "Skills provide specialized instructions and workflows for specific tasks.".to_owned(),
        "Use the skill tool to load a skill when a task matches its description.".to_owned(),
        "The user may also invoke a skill directly. When that happens, its instructions appear \
         in the conversation as a <skill_content> block, the same shape the skill tool returns. \
         A skill that is already present this way does not need to be invoked again."
            .to_owned(),
    ];
    if skills.is_empty() {
        lines.push("No skills are currently available.".to_owned());
    } else {
        lines.push("<available_skills>".to_owned());
        for skill in skills {
            lines.extend([
                "  <skill>".to_owned(),
                format!("    <id>{}</id>", skill.id),
                format!("    <name>{}</name>", skill.name),
                format!(
                    "    <description>{}</description>",
                    skill.description.as_deref().unwrap_or_default()
                ),
                "  </skill>".to_owned(),
            ]);
        }
        lines.push("</available_skills>".to_owned());
    }
    lines.join("\n")
}

/// What the `skill` tool returns: the body, its folder, and a sample of its files.
pub fn model_output(skill: &CodeSkill, files: &[String]) -> String {
    let directory = skill
        .path
        .replace('\\', "/")
        .rsplit_once('/')
        .map_or_else(String::new, |(folder, _)| folder.to_owned());
    let mut lines = vec![
        format!("<skill_content name=\"{}\">", skill.name),
        format!("# Skill: {}", skill.name),
        String::new(),
        skill.content.trim().to_owned(),
        String::new(),
        format!("Base directory for this skill: {directory}"),
        "Relative paths in this skill (e.g., scripts/, reference/) are relative to this base \
         directory."
            .to_owned(),
        "Note: file list is sampled.".to_owned(),
        String::new(),
        "<skill_files>".to_owned(),
    ];
    lines.extend(
        files
            .iter()
            .take(MAX_SKILL_FILES_SHOWN)
            .map(|file| format!("<file>{file}</file>")),
    );
    lines.extend(["</skill_files>".to_owned(), "</skill_content>".to_owned()]);
    lines.join("\n")
}

/// Whether a skill is only used in a request in which the developer names it: it is
/// kept for them, or nothing says what it is for.
fn only_when_named(skill: &CodeSkill) -> bool {
    skill.autoinvoke == Some(false) || skill.description.is_none()
}

/// The skills a request starts with `@skill-id`, in order, each once. `typed` is what
/// the developer typed of it: the rest of `prompt` may be another agent's message, a
/// command file or Sovra's own words, and none of those starts a skill that is only
/// used when the developer names it.
pub fn mentioned<'a>(prompt: &str, typed: &str, skills: &'a [CodeSkill]) -> Vec<&'a CodeSkill> {
    let by_developer = named_by_developer(typed, skills);
    named_in(prompt, skills)
        .into_iter()
        .filter(|skill| {
            !only_when_named(skill) || by_developer.iter().any(|named| named.id == skill.id)
        })
        .collect()
}

/// The skills named in what the developer typed. A line that starts with `>` quotes
/// somebody else, such as the web pages in a request prepared in Chat.
fn named_by_developer<'a>(typed: &str, skills: &'a [CodeSkill]) -> Vec<&'a CodeSkill> {
    let own: Vec<&str> = typed
        .lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .collect();
    named_in(&own.join("\n"), skills)
}

/// The skills that are only used when the developer names them, and that `typed` names:
/// kept with a request, so it still has them after a restart.
pub fn named_to_keep(typed: &str, skills: &[CodeSkill]) -> Vec<String> {
    named_by_developer(typed, skills)
        .into_iter()
        .filter(|skill| only_when_named(skill))
        .map(|skill| skill.id.clone())
        .collect()
}

/// The words that name `ids` again, for a request that goes on after a restart.
pub fn naming(ids: &[String]) -> String {
    let words: Vec<String> = ids.iter().map(|id| format!("@{id}")).collect();
    words.join(" ")
}

fn named_in<'a>(words: &str, skills: &'a [CodeSkill]) -> Vec<&'a CodeSkill> {
    let mut found: Vec<&CodeSkill> = Vec::new();
    for word in words.split_whitespace() {
        let Some(id) = word.strip_prefix('@') else {
            continue;
        };
        let id = id.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
        if let Some(skill) = skills.iter().find(|skill| skill.id == id)
            && !found.iter().any(|seen| seen.id == skill.id)
        {
            found.push(skill);
        }
    }
    found
}

/// The skills the model may load during one request: all but those that are only used
/// when named (opted out, or without a description), unless the developer names them in
/// what they typed of it.
pub fn for_this_request(found: Vec<CodeSkill>, typed: &str) -> Vec<CodeSkill> {
    let named = named_to_keep(typed, &found);
    found
        .into_iter()
        .filter(|skill| !only_when_named(skill) || named.contains(&skill.id))
        .collect()
}

/// What the model is told when it asks for a skill it cannot have.
pub fn no_such_skill(id: &str) -> String {
    format!(
        "Unable to load skill {id}: no skill has that id, or it is one that only the developer \
         starts. They do that by writing @{id} in a request."
    )
}

/// Parses `skill://<id>` or `skill://<id>/<relative-path>`, rejecting empty ids,
/// backslashes, null bytes, leading slashes, and `.` / `..` path segments.
pub fn parse_skill_uri(path: &str) -> Option<(&str, Option<&str>)> {
    let rest = path.strip_prefix("skill://")?;
    if rest.is_empty() || rest.contains(['\\', '\0']) {
        return None;
    }
    let (id, subpath) = match rest.split_once('/') {
        Some((id, rel)) => (id, Some(rel)),
        None => (rest, None),
    };
    if id.is_empty() || matches!(id, "." | "..") {
        return None;
    }
    if let Some(rel) = subpath
        && (rel.is_empty()
            || rel
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | "..")))
    {
        return None;
    }
    Some((id, subpath))
}

/// Finds and reads skill files. Implemented in `sovra-skills`; the runtime calls it
/// on a blocking worker.
pub trait SkillFiles: Send + Sync + fmt::Debug {
    /// Every skill under `roots`, in root order; unreadable or malformed files are
    /// skipped, as `OpenCode` does.
    fn discover(&self, roots: &[String]) -> Vec<CodeSkill>;
    /// Up to [`MAX_SKILL_FILES_SHOWN`] other files in the skill's folder, sorted.
    fn sample_files(&self, skill: &CodeSkill) -> Vec<String>;
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
