//! The Code helper's tools as data: what it asks for, which permission check each
//! request needs, and the pure rules for edits, globs and the todo list (what the
//! helper reads back is formatted in `output.rs`). The runtime implements [`ProjectAccess`] (check, approval wait, IO) over a
//! [`ProjectFiles`] adapter; the agent harness only translates model calls.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Before, CheckContext, Decision, PathPattern, PermissionSet, ToolAction, resolve};
use crate::code::ProjectPath;
use crate::terminal::HostOs;

/// Lines a read returns when the helper doesn't say.
pub const DEFAULT_READ_LINES: usize = 2_000;
/// One read page is also bounded in bytes, as `OpenCode` bounds it.
pub const MAX_PAGE_BYTES: usize = 50 * 1024;
/// Lines of context shown when an edit's text isn't found.
const CLOSEST_LINES: usize = 12;
/// Longer lines are cut so one minified file can't fill the context.
pub const MAX_LINE_CHARS: usize = 2_000;
/// Files larger than this aren't read or edited as text.
pub const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;
/// Most paths a list, glob or search returns.
pub const MAX_RESULTS: usize = 200;
/// How many remembered facts a knowledge search returns unless the helper asks.
pub const DEFAULT_KNOWLEDGE_LIMIT: usize = 8;
pub const MAX_KNOWLEDGE_LIMIT: usize = 25;
/// Most items in the todo list.
pub const MAX_TODOS: usize = 50;
/// Longest glob the helper may send.
const MAX_GLOB_PATTERN_BYTES: usize = 1_024;
/// Most patterns one glob's `{a,b}` groups may expand to.
const MAX_GLOB_ALTERNATIVES: usize = 64;

/// The regular expression a search runs: `literal` text matches exactly, and
/// matching ignores case unless `case_sensitive`, as `OpenCode`'s `grep` options do.
pub fn search_regex(pattern: &str, literal: bool, case_sensitive: bool) -> String {
    let mut regex = String::with_capacity(pattern.len() + 4);
    if !case_sensitive {
        regex.push_str("(?i)");
    }
    if literal {
        for c in pattern.chars() {
            if r"\.+*?()|[]{}^$#&-~".contains(c) {
                regex.push('\\');
            }
            regex.push(c);
        }
    } else {
        regex.push_str(pattern);
    }
    regex
}

/// Whether a path passes through a hidden file or folder (a name starting with `.`).
pub fn is_hidden(path: &str) -> bool {
    path.split('/')
        .any(|part| part.starts_with('.') && part != "." && part != "..")
}

/// One request from the Code helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeToolRequest {
    /// Lines `offset..offset + limit` (1-based) of a text file.
    Read {
        path: String,
        offset: usize,
        limit: usize,
    },
    /// The entries of one folder.
    List { path: String },
    /// Files matching a glob such as `src/**/*.{ts,tsx}` under the folder `path`,
    /// ignoring what git ignores, and hidden files unless `hidden`.
    Glob {
        pattern: String,
        path: String,
        hidden: bool,
        limit: usize,
    },
    /// Lines matching a regular expression (or `literal` text) under `path`, a
    /// folder or one file, optionally only in files matching `include`.
    Grep {
        pattern: String,
        path: String,
        include: Option<String>,
        literal: bool,
        case_sensitive: bool,
        /// Most matches to return; `OpenCode` defaults to 100.
        limit: usize,
    },
    /// Replaces `old` with `new` in one file. `old` must match exactly once unless
    /// `replace_all`.
    Edit {
        path: String,
        old: String,
        new: String,
        replace_all: bool,
    },
    /// Creates or overwrites a whole file.
    Write { path: String, content: String },
    /// `OpenCode`'s `patch` tool: adds, deletes, updates and moves several files,
    /// all or nothing ([`super::patch`]).
    Patch { hunks: Vec<super::patch::Hunk> },
    /// Runs one command in the project folder. A foreground command that outlives
    /// `timeout_secs` moves to the background; a background one is stopped then.
    Command {
        command: String,
        description: String,
        timeout_secs: u64,
        /// Return at once and report the result when it finishes (dev servers, long
        /// builds), as `OpenCode`'s `background` does.
        background: bool,
        /// The folder to run in, relative to the project (`OpenCode`'s `workdir`);
        /// empty means the project folder. Checked like a `cd` into it.
        workdir: String,
    },
    /// Replaces the session's todo list.
    Todo { items: Vec<TodoItem> },
    /// One tool of a connected service (an MCP server Sovra is signed in to), named
    /// `<service>_<tool>` to the model as `OpenCode` names them.
    Connected {
        service_id: String,
        service_name: String,
        tool: String,
        arguments: Value,
    },
    /// Lists a connected service's resources (`uri` `None`) or reads one, as
    /// `OpenCode`'s MCP resource tools do.
    ServiceResource {
        service_id: String,
        service_name: String,
        uri: Option<String>,
    },
    /// Fetches one web page (`OpenCode`'s `webfetch`).
    WebFetch(super::webfetch::WebFetchRequest),
    /// Searches public indexes. Each query is authorized separately; opening a
    /// result is a separate `WebFetch` request with its own permission check.
    WebSearch { queries: Vec<String> },
    /// Loads one skill's instructions by id (`OpenCode`'s `skill`).
    Skill { id: String },
    /// Searches what Sovra remembers (facts, notes, gathered knowledge) by text.
    Knowledge { query: String, limit: usize },
    /// Lists the other agents working on this project (`agent_talk`).
    ListAgents,
    /// Sends one of them a message.
    MessageAgent { agent: String, message: String },
    /// Asks the developer questions and waits for the answers (`OpenCode`'s
    /// `question`).
    Question {
        questions: Vec<super::question::QuestionPrompt>,
    },
    /// Hands a task to a helper agent and waits for its report (`OpenCode`'s
    /// `subagent`).
    Subagent(super::subagent::SubagentRequest),
}

/// How talking to another agent in the project is judged.
pub(super) fn talk_action() -> ToolAction {
    ToolAction::Tool {
        action: "agents".to_owned(),
        resource: "*".to_owned(),
        read_only: true,
    }
}

impl CodeToolRequest {
    /// The primary action permission. Search requests also require a readable
    /// starting folder (see [`Self::actions`]) and filter every result with [`readable`].
    pub fn action(&self, root: &str) -> Option<ToolAction> {
        match self {
            Self::Read { path, .. } => {
                if let Some((id, _)) = super::skills::parse_skill_uri(path) {
                    Some(ToolAction::Tool {
                        action: "skill".to_owned(),
                        resource: id.to_owned(),
                        read_only: true,
                    })
                } else {
                    Some(ToolAction::Read(resolve(root, path)))
                }
            }
            Self::List { path } => Some(ToolAction::Read(resolve(root, path))),
            Self::Glob { pattern, .. } => Some(ToolAction::Tool {
                action: "glob".into(),
                resource: pattern.clone(),
                read_only: true,
            }),
            Self::Grep { pattern, .. } => Some(ToolAction::Tool {
                action: "grep".into(),
                resource: pattern.clone(),
                read_only: true,
            }),
            Self::Edit { path, .. } | Self::Write { path, .. } => {
                Some(ToolAction::Edit(resolve(root, path)))
            }
            Self::Patch { hunks } => hunks
                .first()
                .map(|hunk| ToolAction::Edit(resolve(root, hunk.path()))),
            Self::Command {
                command, workdir, ..
            } => {
                let mut directories = changed_directories(root, command);
                if !workdir.trim().is_empty() {
                    directories.insert(0, resolve(root, workdir.trim()));
                }
                Some(ToolAction::Command {
                    command: command.clone(),
                    directories,
                    reads: command_reads(root, workdir.trim(), command, HostOs::current()),
                })
            }
            Self::Todo { .. } => Some(ToolAction::Tool {
                action: "todowrite".into(),
                resource: "*".into(),
                read_only: true,
            }),
            Self::WebFetch(fetch) => Some(ToolAction::Tool {
                action: "webfetch".to_owned(),
                resource: fetch.url.clone(),
                read_only: true,
            }),
            Self::Knowledge { query, .. } => Some(ToolAction::Tool {
                action: "knowledge".to_owned(),
                resource: query.clone(),
                read_only: true,
            }),
            // Neither changes a file here; what the receiving agent then does is
            // judged by that agent's own rules.
            Self::ListAgents | Self::MessageAgent { .. } => Some(talk_action()),
            Self::WebSearch { queries } => queries.first().map(|query| ToolAction::Tool {
                action: "websearch".into(),
                resource: query.clone(),
                read_only: true,
            }),
            Self::Skill { id } => Some(ToolAction::Tool {
                action: "skill".to_owned(),
                resource: id.clone(),
                read_only: true,
            }),
            // Asking is itself the developer's chance to answer, so it never needs an
            // approval card first; agent rules (general denies it) still apply.
            Self::Question { .. } => Some(ToolAction::Tool {
                action: "question".to_owned(),
                resource: "*".to_owned(),
                read_only: true,
            }),
            // Services don't say whether a tool only reads, so it counts as changing.
            Self::Connected {
                service_id, tool, ..
            } => Some(ToolAction::Connected {
                service_id: service_id.clone(),
                tool: tool.clone(),
                read_only: false,
            }),
            // Reading what a service offers changes nothing there.
            Self::ServiceResource { service_id, .. } => Some(ToolAction::Connected {
                service_id: service_id.clone(),
                tool: "resources".to_owned(),
                read_only: true,
            }),
            // The child's own calls are checked against its agent's rules.
            Self::Subagent(task) => Some(ToolAction::Tool {
                action: "subagent".to_owned(),
                resource: task.agent.clone(),
                read_only: true,
            }),
        }
    }

    /// Every permission required by the call. A deny in any requirement wins;
    /// allowing a tool does not also authorize its starting folder.
    pub fn actions(&self, root: &str) -> Vec<ToolAction> {
        if let Self::WebSearch { queries } = self {
            return queries
                .iter()
                .map(|query| ToolAction::Tool {
                    action: "websearch".into(),
                    resource: query.clone(),
                    read_only: true,
                })
                .collect();
        }
        if let Self::Patch { hunks } = self {
            // Every file it touches, including where a file moves to.
            return hunks
                .iter()
                .flat_map(|hunk| match hunk {
                    super::patch::Hunk::Update {
                        path,
                        move_to: Some(to),
                        ..
                    } => vec![path.as_str(), to.as_str()],
                    other => vec![other.path()],
                })
                .map(|path| ToolAction::Edit(resolve(root, path)))
                .collect();
        }
        let mut actions: Vec<_> = self.action(root).into_iter().collect();
        match self {
            Self::Glob { path, .. } | Self::Grep { path, .. } => {
                actions.push(ToolAction::Read(resolve(root, path)));
            }
            _ => {}
        }
        actions
    }

    /// A one-line label for the transcript and approval cards (`Edit src/lib.rs`).
    pub fn summary(&self) -> String {
        match self {
            Self::Read { path, .. } => format!("Read {path}"),
            Self::List { path } => format!("List {}", display_folder(path)),
            Self::Glob { pattern, .. } => format!("Find {pattern}"),
            Self::Grep { pattern, path, .. } => {
                format!("Search {} for {pattern}", display_folder(path))
            }
            Self::Edit { path, .. } => format!("Edit {path}"),
            Self::Write { path, .. } => format!("Write {path}"),
            Self::Patch { hunks } => {
                let mut files: Vec<&str> = Vec::new();
                for hunk in hunks {
                    let to = match hunk {
                        super::patch::Hunk::Update { move_to, .. } => move_to.as_deref(),
                        _ => None,
                    };
                    for path in std::iter::once(hunk.path()).chain(to) {
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    }
                }
                match files.as_slice() {
                    [only] => format!("Patch {only}"),
                    many => format!("Patch {} files", many.len()),
                }
            }
            Self::Command {
                command,
                description,
                background,
                ..
            } => {
                let verb = if *background {
                    "Run in the background"
                } else {
                    "Run"
                };
                if description.is_empty() {
                    format!("{verb} {command}")
                } else {
                    format!("{description}: {command}")
                }
            }
            Self::Todo { items } => format!("Update todos ({})", items.len()),
            Self::WebFetch(fetch) => format!("Fetch {}", fetch.url),
            Self::WebSearch { queries } => format!("Search the web: {}", queries.join("; ")),
            Self::Skill { id } => format!("Load the {id} skill"),
            Self::Knowledge { query, .. } => format!("Search memory for {query}"),
            Self::ListAgents => "See who else is working on this project".to_owned(),
            Self::MessageAgent { message, .. } => format!(
                "Tell another agent: {}",
                message.lines().next().unwrap_or_default()
            ),
            Self::Question { questions } => match questions.as_slice() {
                [only] => format!("Ask: {}", only.header),
                many => format!("Ask {} questions", many.len()),
            },
            Self::Connected {
                service_name, tool, ..
            } => format!("Use {service_name}: {tool}"),
            Self::ServiceResource {
                service_name, uri, ..
            } => match uri {
                Some(uri) => format!("Read {uri} from {service_name}"),
                None => format!("List what {service_name} offers to read"),
            },
            Self::Subagent(task) => format!("{}: {}", agent_label(&task.agent), task.description),
        }
    }

    /// Everything the person is asked to allow. [`Self::summary`] names the step; some
    /// steps do more than their name says, and that has to be readable before it is
    /// allowed: what a message says, what a service is sent, where a command runs.
    /// A file change is shown as the change itself. What Sovra itself says about the step
    /// comes before anything the model wrote, which could imitate it.
    pub fn request(&self) -> String {
        let mut text = self.summary();
        match self {
            Self::Command {
                description,
                background,
                workdir,
                ..
            } => {
                let mut facts = Vec::new();
                if !matches!(workdir.as_str(), "" | ".") {
                    facts.push(in_folder(workdir));
                }
                if *background && !description.is_empty() {
                    facts.push("It keeps running in the background.".to_owned());
                }
                text = with_facts(&facts, &text);
            }
            Self::MessageAgent { message, .. } => text = format!("Tell another agent: {message}"),
            Self::Connected { arguments, .. } => text = with_input(&text, arguments),
            Self::Subagent(task) => {
                let _ = write!(text, "\n\n{}", task.prompt);
            }
            Self::Read { .. }
            | Self::List { .. }
            | Self::Glob { .. }
            | Self::Grep { .. }
            | Self::Edit { .. }
            | Self::Write { .. }
            | Self::Patch { .. }
            | Self::Todo { .. }
            | Self::WebFetch(_)
            | Self::WebSearch { .. }
            | Self::Skill { .. }
            | Self::Knowledge { .. }
            | Self::ListAgents
            | Self::Question { .. }
            | Self::ServiceResource { .. } => {}
        }
        text
    }
}

/// What Sovra says about a step, then the step itself.
pub(super) fn with_facts(facts: &[String], step: &str) -> String {
    if facts.is_empty() {
        step.to_owned()
    } else {
        format!("{}\n\n{step}", facts.join("\n"))
    }
}

pub(super) fn in_folder(folder: &str) -> String {
    format!("In the folder {}", on_one_line(folder))
}

/// `text` with its line breaks written out, where a second line could pass for
/// something else.
fn on_one_line(text: &str) -> String {
    text.replace('\r', "\\r").replace('\n', "\\n")
}

/// One thing a step is given, as `name: value` on one line.
pub(super) fn field(name: &str, value: &Value) -> String {
    match value {
        Value::String(words) => format!("{}: {}", on_one_line(name), on_one_line(words)),
        other => format!("{}: {other}", on_one_line(name)),
    }
}

/// A step's name, then what it is given, one `name: value` to a line. Text keeps its
/// own line breaks, set in from the edge so that no line of it passes for a field.
pub(super) fn with_input(title: &str, input: &Value) -> String {
    const SET_IN: &str = "\n    ";
    let mut text = title.replace('\n', SET_IN);
    let Some(fields) = input.as_object().filter(|fields| !fields.is_empty()) else {
        return text;
    };
    text.push('\n');
    for (name, value) in fields {
        match value {
            Value::String(words) if words.contains('\n') => {
                let words = words.replace('\n', SET_IN);
                let _ = write!(text, "\n{}:{SET_IN}{words}", on_one_line(name));
            }
            value => {
                text.push('\n');
                text.push_str(&field(name, value));
            }
        }
    }
    text
}

/// A built-in helper by its name, a project's own by its id.
fn agent_label(id: &str) -> &str {
    match super::CodeAgent::from_id(id) {
        Some(agent) => agent.name(),
        None => id,
    }
}

fn display_folder(path: &str) -> &str {
    if path.is_empty() || path == "." {
        "the project"
    } else {
        path
    }
}

/// Whether a search may show `relative`: rules that hide a file from reads hide it
/// from searches too, and a search never stops to ask about each file.
pub fn readable(set: &PermissionSet, context: CheckContext, relative: &str) -> bool {
    let action = ToolAction::Read(ProjectPath::Inside(relative.to_owned()));
    super::decide(set, &action, context) == Decision::Allow
}

/// Programs whose operands name files or folders they read. Most run without
/// asking as read-only, and the rest can copy or send what they read, so every
/// operand passes the read rules first.
const FILE_READERS: &[&str] = &[
    "cat",
    "head",
    "tail",
    "wc",
    "stat",
    "tree",
    "diff",
    "cmp",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ls",
    "dir",
    "du",
    "nl",
    "cut",
    "column",
    "less",
    "more",
    "uniq",
    "sort",
    "file",
    "find",
    "readlink",
    "realpath",
    "type",
    "get-content",
    "gc",
    "get-childitem",
    "gci",
    "select-string",
    "sls",
    "get-item",
    "gi",
    "test-path",
    "resolve-path",
    "cp",
    "mv",
    "ln",
    "base64",
    "xxd",
    "od",
    "hexdump",
    "strings",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "shasum",
    "tar",
    "zip",
    "gzip",
    "scp",
    "rsync",
    "sed",
    "gsed",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "jq",
    "copy-item",
    "move-item",
];

/// Readers whose first operand is a pattern or a script, not a file, unless one
/// was given with an option instead.
const PATTERN_FIRST: &[&str] = &[
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "sed",
    "gsed",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "jq",
    "select-string",
    "sls",
];

const PATTERN_OPTIONS: &[&str] = &[
    "-e",
    "-f",
    "--regexp",
    "--file",
    "--expression",
    "--from-file",
    "-Pattern",
];

/// Every file or folder `command` reads, as far as its words show: the operands of
/// programs that read files, files sent by `curl`, and `< file` redirects. A path
/// follows the `cd`s before it. One that can't be placed (`~`, `$HOME/x`, anything
/// after a `cd` to an unknown folder) counts as outside the project, so it asks.
fn command_reads(root: &str, workdir: &str, command: &str, os: HostOs) -> Vec<ProjectPath> {
    // The folder the shell is in, as text `resolve` accepts; `None` once unknown.
    let mut folder = Some(workdir.to_owned());
    let mut reads = Vec::new();
    let mut add = |folder: &Option<String>, text: &str, dynamic: bool| {
        let rooted = text.starts_with(['/', '\\']) || text.chars().nth(1) == Some(':');
        let path = if dynamic || text.contains('$') || text.starts_with('~') || text.is_empty() {
            ProjectPath::Outside(text.to_owned())
        } else if rooted {
            resolve(root, text)
        } else {
            match folder.as_deref() {
                Some("") => resolve(root, text),
                Some(folder) => resolve(root, &format!("{folder}/{text}")),
                None => ProjectPath::Outside(text.to_owned()),
            }
        };
        if !reads.contains(&path) {
            reads.push(path);
        }
    };
    for part in &crate::terminal::analyse_for(command, os).commands {
        for redirect in &part.redirects {
            if let crate::terminal::Redirect::Read(target) = redirect {
                add(&folder, target, false);
            }
        }
        let name = part.program_name();
        let name = name.as_str();
        let texts = || part.args().iter().map(|word| word.text.as_str());
        match name {
            "cd" | "pushd" | "popd" | "set-location" | "sl" | "chdir" => {
                let target = part
                    .args()
                    .iter()
                    .find(|word| !word.text.starts_with('-'))
                    .filter(|word| !word.dynamic && !word.glob && !word.text.starts_with('~'))
                    .filter(|_| name != "popd");
                folder = match (target, folder) {
                    (Some(target), _)
                        if target.text.starts_with(['/', '\\'])
                            || target.text.chars().nth(1) == Some(':') =>
                    {
                        Some(target.text.clone())
                    }
                    (Some(target), Some(folder)) if folder.is_empty() => Some(target.text.clone()),
                    (Some(target), Some(folder)) => Some(format!("{folder}/{}", target.text)),
                    _ => None,
                };
            }
            // `-d @file`, `-F name=@file` and `-T file` send a file's contents.
            "curl" | "wget" => {
                let mut upload = false;
                for word in part.args() {
                    let text = word.text.as_str();
                    if std::mem::take(&mut upload) {
                        add(&folder, text, word.dynamic);
                    } else if matches!(text, "-T" | "--upload-file" | "--post-file" | "--body-file")
                    {
                        upload = true;
                    } else if let Some(file) = text
                        .strip_prefix("--post-file=")
                        .or_else(|| text.strip_prefix("--body-file="))
                        .or_else(|| text.strip_prefix("--upload-file="))
                    {
                        add(&folder, file, word.dynamic);
                    } else if let Some((_, file)) = text.split_once('@')
                        && !text.contains("://")
                    {
                        add(
                            &folder,
                            file.split(';').next().unwrap_or(file),
                            word.dynamic,
                        );
                    }
                }
            }
            // `git diff --no-index a b` compares any two files on the computer.
            "git" if texts().any(|arg| arg == "--no-index") => {
                for word in part.args().iter().skip(1) {
                    if !word.text.starts_with('-') {
                        add(&folder, &word.text, word.dynamic);
                    }
                }
            }
            _ if FILE_READERS.contains(&name) => {
                let mut skip_pattern = PATTERN_FIRST.contains(&name)
                    && !texts().any(|arg| PATTERN_OPTIONS.contains(&arg));
                for word in part.args() {
                    let text = word.text.as_str();
                    if let Some(option) = text.strip_prefix('-') {
                        // `--file=/etc/passwd`: the value is a path like any other.
                        if let Some((_, value)) = option.split_once('=')
                            && text.starts_with("--")
                        {
                            add(&folder, value, word.dynamic);
                        }
                    } else if std::mem::take(&mut skip_pattern) {
                        // The pattern or script, not a file.
                    } else {
                        add(&folder, text, word.dynamic);
                    }
                }
            }
            _ => {}
        }
    }
    reads
}

/// Where `cd`/`pushd` parts of `command` would take the shell, judged against the
/// project root, so a command can't walk out of the project unnoticed.
fn changed_directories(root: &str, command: &str) -> Vec<ProjectPath> {
    crate::terminal::analyse_for(command, HostOs::current())
        .commands
        .iter()
        .filter(|part| matches!(part.program_name().as_str(), "cd" | "pushd"))
        .filter_map(|part| {
            part.args()
                .iter()
                .map(|word| word.text.as_str())
                .find(|arg| !arg.starts_with('-'))
        })
        .map(|target| {
            if target == "~" || target.starts_with("~/") || target.starts_with('$') {
                ProjectPath::Outside(target.to_owned())
            } else {
                resolve(root, target)
            }
        })
        .collect()
}

/// What a tool call came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeToolOutcome {
    /// The tool ran; this is what the helper reads.
    Done(String),
    /// The person said no on the approval card.
    Declined,
    /// The person said no and said what they want instead.
    Instead(String),
    /// A rule or the permission mode refused it without asking.
    Refused(String),
    /// It was allowed but didn't work (missing file, ambiguous edit, …).
    Failed(String),
    /// A picture read for the helper: `text` says what it is, and the pictures go
    /// with the result, as `OpenCode` attaches them.
    Media {
        text: String,
        images: Vec<MediaImage>,
    },
}

/// A picture handed to the model with a tool result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaImage {
    pub mime_type: String,
    pub data: Vec<u8>,
}

/// What `read_file` gets from a picture or a document such as a PDF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectMedia {
    /// The document's text, or a line saying what the picture is.
    pub text: String,
    pub images: Vec<MediaImage>,
}

/// Pictures and PDFs, which `read_file` reads as media rather than text.
pub fn is_media_path(path: &str) -> bool {
    let Some((_, extension)) = path.rsplit_once('.') else {
        return false;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "pdf"
    )
}

impl CodeToolOutcome {
    /// The tool result the model sees. Declines and refusals tell it not to retry
    /// the same thing, as Claude Code and `OpenCode` do.
    pub fn report_for_model(&self) -> Value {
        match self {
            Self::Done(output) => json!({ "status": "ok", "output": output }),
            Self::Declined => json!({
                "status": "declined",
                "message": "The developer declined this. Don't retry it or a variant; \
                            ask what they would like instead."
            }),
            Self::Instead(message) => json!({
                "status": "declined",
                "message": format!(
                    "The developer declined this and said: {message} Follow that instead; \
                     don't retry the declined call."
                )
            }),
            Self::Refused(reason) => json!({
                "status": "refused",
                "message": format!("{reason} Don't retry it; work within the rules or ask.")
            }),
            Self::Failed(error) => json!({ "status": "error", "message": error }),
            // The harness lifts `inline_data` into the function response's media.
            Self::Media { text, images } => json!({
                "status": "ok",
                "output": text,
                "inline_data": images
                    .iter()
                    .map(|image| json!({ "mime_type": image.mime_type, "data": image.data }))
                    .collect::<Vec<_>>(),
            }),
        }
    }
}

/// The runtime's side of the Code tools, as the agent harness sees it.
#[async_trait::async_trait]
pub trait ProjectAccess: Send + Sync + fmt::Debug {
    /// The project folder as an absolute path.
    fn root(&self) -> &str;
    /// Whether the helper may hand tasks to subagents. Subagents themselves can't,
    /// which keeps delegation one level deep.
    fn offers_subagents(&self) -> bool {
        false
    }
    /// How many items of the helper's own plan are still pending or in progress, so
    /// a step that ends with work open can be told to carry on.
    fn plan_open(&self) -> usize {
        0
    }
    /// Messages the developer steered in while the helper worked, taken for the
    /// next model call; each is handed over once. Subagents get none.
    fn take_steering(&self) -> Vec<String> {
        Vec::new()
    }
    /// Notes from Sovra itself for the next model call of the turn that is running,
    /// such as another agent having started on the project; each is handed over
    /// once. Never the person's words. Subagents get none.
    fn take_notes(&self) -> Vec<String> {
        Vec::new()
    }
    /// Checks the request, asks the developer when needed, runs it and reports.
    /// Dropping the future abandons the approval wait or stops the command.
    async fn call(&self, call_id: &str, request: CodeToolRequest) -> CodeToolOutcome;
}

/// One folder entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    /// Project-relative, `/`-separated.
    pub path: String,
    pub is_folder: bool,
}

/// Paths a walk found, and whether it stopped at its limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found<T> {
    pub items: Vec<T>,
    pub truncated: bool,
}

/// One matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepMatch {
    pub path: String,
    /// 1-based.
    pub line: usize,
    pub text: String,
}

/// Why project file IO failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectFileError {
    #[error("{0} doesn't exist.")]
    NotFound(String),
    #[error("{0} is a folder.")]
    IsFolder(String),
    #[error("{0} isn't a folder.")]
    NotFolder(String),
    #[error("{0} is larger than {MAX_TEXT_BYTES} bytes.")]
    TooLarge(String),
    #[error("{0} isn't UTF-8 text.")]
    NotText(String),
    #[error("{0} leaves the project folder (through a link or `..`).")]
    Escapes(String),
    #[error("Invalid pattern: {0}")]
    Pattern(String),
    #[error("{path}: {message}")]
    Io { path: String, message: String },
}

/// Bounded, project-confined file IO. Implemented in `sovra-files`. Every `relative`
/// path is project-relative and `/`-separated; implementations must refuse anything
/// that resolves outside `root`, including through symlinks.
pub trait ProjectFiles: Send + Sync + fmt::Debug {
    fn read_text(&self, root: &str, relative: &str) -> Result<String, ProjectFileError>;
    fn list(&self, root: &str, relative: &str) -> Result<Found<FolderEntry>, ProjectFileError>;
    /// Files under `relative` matching any of `patterns` (all files when empty),
    /// skipping what git ignores and what `visible` rejects.
    fn glob(
        &self,
        root: &str,
        relative: &str,
        patterns: &[PathPattern],
        visible: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError>;
    fn grep(
        &self,
        root: &str,
        relative: &str,
        regex: &str,
        include: &[PathPattern],
        visible: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<GrepMatch>, ProjectFileError>;
    /// Writes atomically, creating parent folders.
    fn write(&self, root: &str, relative: &str, content: &[u8]) -> Result<(), ProjectFileError>;
    /// Applies a prepared helper edit only if the file still matches `expected`
    /// (`None` means it must not exist). Serialize comparison, snapshot and write
    /// with other adapter writes. Return the undo snapshot only after success;
    /// when `checkpoint` is false, retain no backup and return `None`.
    fn write_text_checked(
        &self,
        root: &str,
        relative: &str,
        expected: Option<&str>,
        text: &str,
        checkpoint: bool,
    ) -> Result<Option<Before>, ProjectFileError>;
    /// Saves an editor buffer only if the file still matches what the editor read.
    /// Adapters serialize this check with their other writes.
    fn save_text(
        &self,
        root: &str,
        relative: &str,
        expected: &str,
        text: &str,
    ) -> Result<(), ProjectFileError> {
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_TEXT_BYTES {
            return Err(ProjectFileError::TooLarge(relative.to_owned()));
        }
        if self.read_text(root, relative)? != expected {
            return Err(ProjectFileError::Io {
                path: relative.to_owned(),
                message: "Changed on disk. Your edits are kept; reload or compare before saving."
                    .into(),
            });
        }
        self.write(root, relative, text.as_bytes())
    }
    /// A picture's bytes or a document's text, for `read_file` on a picture or PDF.
    fn read_media(&self, _root: &str, relative: &str) -> Result<ProjectMedia, ProjectFileError> {
        Err(ProjectFileError::NotText(relative.to_owned()))
    }
    /// Stores the file's current state for rewind.
    fn snapshot(&self, root: &str, relative: &str) -> Result<Before, ProjectFileError>;
    /// Returns the file to a stored state (deleting it for [`Before::Missing`]).
    fn restore(&self, root: &str, relative: &str, before: &Before) -> Result<(), ProjectFileError>;
    /// Checks every expected state before any write, serializes with adapter
    /// writes, and preserves newer edits. Recover completed writes if a later IO
    /// operation fails, without overwriting an external edit during recovery.
    fn restore_checked(
        &self,
        root: &str,
        files: &[super::RestoreFile],
    ) -> Result<(), ProjectFileError> {
        for file in files {
            self.restore(root, &file.path, &file.before)?;
        }
        Ok(())
    }
}

/// Why an edit didn't apply.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("old_string is empty; use write_file to create or replace a whole file.")]
    EmptyOld,
    #[error("old_string and new_string are the same.")]
    NoChange,
    #[error(
        "old_string wasn't found. Read the file again and copy the text exactly.{}",
        .closest.as_deref().map_or_else(String::new, |lines| format!(" The closest lines are:\n{lines}"))
    )]
    NotFound {
        /// Numbered lines near the best partial match, when any line matched.
        closest: Option<String>,
    },
    #[error(
        "old_string matches {0} places. Include more surrounding lines so it matches once, \
         or set replace_all."
    )]
    Ambiguous(usize),
}

/// Applies an edit the way `OpenCode` does: an exact match first, then one that treats
/// typographic quotes, dashes and spaces as their plain forms, then one that ignores
/// each line's leading and trailing whitespace, so a re-indented copy of the text still
/// lands. Either way it must be unique unless `replace_all`. Line endings follow the
/// file.
pub fn apply_edit(
    content: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Result<String, EditError> {
    if old.is_empty() {
        return Err(EditError::EmptyOld);
    }
    if old == new {
        return Err(EditError::NoChange);
    }
    let endings_only = old.replace("\r\n", "\n") == new.replace("\r\n", "\n");
    let (old, new) = if endings_only {
        (old.to_owned(), new.to_owned())
    } else if content.contains("\r\n") {
        (to_crlf(old), to_crlf(new))
    } else {
        (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"))
    };
    let mut exact = content.match_indices(old.as_str());
    if let Some((start, _)) = exact.next() {
        let remaining = exact.count();
        if remaining == 0 {
            return Ok(splice(content, &[(start, start + old.len())], &new));
        }
        if replace_all {
            return Ok(content.replace(old.as_str(), &new));
        }
        return Err(EditError::Ambiguous(remaining + 1));
    }
    if endings_only {
        return Err(EditError::NotFound { closest: None });
    }
    let normalised = normalised_matches(content, &old);
    let (spans, replacement) = if normalised.is_empty() {
        (
            trimmed_line_matches(content, &old),
            new.trim_matches(['\n', '\r']),
        )
    } else {
        (normalised, new.as_str())
    };
    match spans.as_slice() {
        [] => {}
        [only] => return Ok(splice(content, &[*only], replacement)),
        many if replace_all => return Ok(splice(content, many, replacement)),
        many => return Err(EditError::Ambiguous(many.len())),
    }
    Err(EditError::NotFound {
        closest: closest_lines(content, &old),
    })
}

/// Curly quotes, long dashes and odd spaces as the plain characters a model may type.
fn plain(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2007}' | '\u{2009}' | '\u{200A}' | '\u{202F}' | '\u{3000}' => ' ',
        other => other,
    }
}

/// Byte spans of `old` in `content` when both are read through [`plain`].
fn normalised_matches(content: &str, old: &str) -> Vec<(usize, usize)> {
    let wanted: String = old.chars().map(plain).collect();
    let mut text = String::with_capacity(content.len());
    // The content byte each normalised byte came from, plus the end.
    let mut origin = Vec::with_capacity(content.len() + 1);
    for (offset, ch) in content.char_indices() {
        let before = text.len();
        text.push(plain(ch));
        origin.extend(std::iter::repeat_n(offset, text.len() - before));
    }
    origin.push(content.len());
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(&wanted) {
        let start = from + found;
        let end = start + wanted.len();
        spans.push((origin[start], origin[end]));
        from = end;
    }
    spans
}

/// The numbered window of lines sharing the most trimmed lines with `old`, so the
/// helper can see what the file really says there.
fn closest_lines(content: &str, old: &str) -> Option<String> {
    let wanted: Vec<&str> = old
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let lines: Vec<&str> = content.lines().collect();
    let window = wanted.len().clamp(1, CLOSEST_LINES);
    // Each file line is looked up once; a window's score is then a difference of
    // running totals, so a failed edit in a huge file costs one pass over it.
    let wanted_lines: std::collections::HashSet<&str> = wanted.iter().copied().collect();
    let mut shared_before = Vec::with_capacity(lines.len() + 1);
    shared_before.push(0_usize);
    for line in &lines {
        let last = shared_before[shared_before.len() - 1];
        shared_before.push(last + usize::from(wanted_lines.contains(line.trim())));
    }
    let (score, start) = (0..lines.len())
        .map(|start| {
            let end = (start + window).min(lines.len());
            (shared_before[end] - shared_before[start], start)
        })
        .max_by_key(|(score, start)| (*score, std::cmp::Reverse(*start)))?;
    if score == 0 {
        return None;
    }
    let end = (start + window).min(lines.len());
    Some(
        lines[start..end]
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let shown: String = line.chars().take(MAX_LINE_CHARS).collect();
                format!("{}\t{shown}", start + index + 1)
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Byte spans of whole-line blocks whose trimmed lines equal `old`'s trimmed lines.
fn trimmed_line_matches(content: &str, old: &str) -> Vec<(usize, usize)> {
    let wanted: Vec<&str> = old
        .trim_matches(['\n', '\r'])
        .lines()
        .map(str::trim)
        .collect();
    if wanted.iter().all(|line| line.is_empty()) {
        return Vec::new();
    }
    // (start, end-without-newline) of each line.
    let mut lines = Vec::new();
    let mut start = 0;
    for piece in content.split_inclusive('\n') {
        let body = piece.trim_end_matches(['\n', '\r']);
        lines.push((start, start + body.len()));
        start += piece.len();
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index + wanted.len() <= lines.len() {
        let block = &lines[index..index + wanted.len()];
        let same = block
            .iter()
            .zip(&wanted)
            .all(|((from, to), line)| content[*from..*to].trim() == *line);
        if same {
            spans.push((block[0].0, block[block.len() - 1].1));
            index += wanted.len();
        } else {
            index += 1;
        }
    }
    spans
}

fn splice(content: &str, spans: &[(usize, usize)], new: &str) -> String {
    let mut out = String::with_capacity(content.len() + new.len());
    let mut at = 0;
    for (from, to) in spans {
        out.push_str(&content[at..*from]);
        out.push_str(new);
        at = *to;
    }
    out.push_str(&content[at..]);
    out
}

/// Turns a model's glob into project-relative patterns: expands one level of
/// `{a,b}` alternatives, and makes a pattern without `/` match at any depth, as
/// ripgrep and `.gitignore` do (`*.rs` finds `src/lib.rs`).
pub fn glob_patterns(pattern: &str) -> Result<Vec<PathPattern>, ProjectFileError> {
    let pattern = pattern.trim().trim_start_matches("./");
    if pattern.is_empty() {
        return Err(ProjectFileError::Pattern("the pattern is empty".to_owned()));
    }
    if pattern.len() > MAX_GLOB_PATTERN_BYTES {
        return Err(ProjectFileError::Pattern(
            "the pattern is too long".to_owned(),
        ));
    }
    // Every `{a,b}` group multiplies the patterns, so the total is worked out
    // before anything is expanded: thirty two-way groups would be a billion.
    if brace_alternatives(pattern) > MAX_GLOB_ALTERNATIVES {
        return Err(ProjectFileError::Pattern(
            "too many {…} alternatives".to_owned(),
        ));
    }
    expand_braces(pattern)?
        .into_iter()
        .map(|alternative| {
            let anchored = if alternative.contains('/') {
                alternative
            } else {
                format!("**/{alternative}")
            };
            PathPattern::new(&anchored).ok_or_else(|| {
                ProjectFileError::Pattern(format!("{anchored} names a place outside the project"))
            })
        })
        .collect()
}

/// How many patterns [`expand_braces`] would return, without building any.
fn brace_alternatives(pattern: &str) -> usize {
    let mut total = 1_usize;
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let choices = rest[open + 1..open + close].split(',').count();
        total = total.saturating_mul(choices);
        rest = &rest[open + close + 1..];
    }
    total
}

fn expand_braces(pattern: &str) -> Result<Vec<String>, ProjectFileError> {
    let Some(open) = pattern.find('{') else {
        return Ok(vec![pattern.to_owned()]);
    };
    let close = pattern[open..]
        .find('}')
        .map(|offset| open + offset)
        .ok_or_else(|| ProjectFileError::Pattern(format!("unclosed {{ in {pattern}")))?;
    let (head, tail) = (&pattern[..open], &pattern[close + 1..]);
    let mut out = Vec::new();
    for choice in pattern[open + 1..close].split(',') {
        out.extend(expand_braces(&format!("{head}{choice}{tail}"))?);
    }
    Ok(out)
}

/// One item of the helper's plan for a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub content: String,
    pub status: TodoStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

/// Checks a todo list the helper sent: bounded, no blank items, at most one in
/// progress so the developer can see what is happening now.
pub fn validate_todos(items: &[TodoItem]) -> Result<(), String> {
    if items.len() > MAX_TODOS {
        return Err(format!("At most {MAX_TODOS} todo items."));
    }
    if items.iter().any(|item| item.content.trim().is_empty()) {
        return Err("Todo items need text.".to_owned());
    }
    let active = items
        .iter()
        .filter(|item| item.status == TodoStatus::InProgress)
        .count();
    if active > 1 {
        return Err("Only one todo item can be in progress at a time.".to_owned());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
