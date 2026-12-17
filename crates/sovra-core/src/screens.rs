//! Screens: interfaces an AI writes for one person from their own description
//! ("a board of my open court cases"), shown inside Sovra and kept or thrown away.
//!
//! A screen is untrusted code next to private information, so the rules live here,
//! pure and tested, and every platform adapter applies the same ones:
//!
//! - The page has no internet access, no inline script and no browser storage
//!   ([`crate::plugins::WORKSPACE_POLICY`]). It can only ask Sovra.
//! - It can ask only for the [`ScreenSource`]s it was built with, by name. The
//!   service and tool behind a name never come from the page.
//! - [`permission`] decides each request: looking is free once allowed, anything
//!   that may change something is confirmed by the person, every time.

mod edit;
mod request;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp::ToolAccess;
use crate::plugins::{
    PluginWorkspace, WORKSPACE_API_VERSION, WorkspaceManifest, WorkspaceReply, sha256_hex,
};

pub use edit::{ScreenEdit, ScreenPart};
pub use request::{ScreenAction, ScreenRequest};

/// Document start script: the screen's own calls on top of the shared bridge.
pub const SCREEN_BRIDGE: &str = concat!(
    include_str!("screens/bridge.js"),
    include_str!("plugins/workspace/bridge.js")
);
/// What the AI reads before it writes a screen.
pub const SCREEN_GUIDE: &str = include_str!("screens/guide.md");

pub const SCREEN_FORMAT: u32 = 1;
pub const MAX_SCREEN_PART_BYTES: usize = 256 * 1024;
pub const MAX_SCREEN_SOURCES: usize = 16;
/// The largest answer handed to a page, so one request cannot fill the window's memory.
pub const MAX_SCREEN_ANSWER_BYTES: usize = 2 * 1024 * 1024;
/// Requests one open screen may make each minute before it must slow down.
pub const MAX_SCREEN_REQUESTS_PER_MINUTE: usize = 90;
/// A screen nobody kept is removed this long after it was last changed.
pub const UNKEPT_SCREEN_DAYS: i64 = 7;
/// Marks a screen the person has not chosen to keep, in its artifact source's
/// message id. Keeping it clears the mark.
pub const UNKEPT_SCREEN_MESSAGE: &str = "screen-not-kept";

const MAX_ARGUMENT_BYTES: usize = 16 * 1024;

/// One named thing a screen may ask a connected service for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenSource {
    /// What the page calls it ("cases").
    pub name: String,
    /// Plain words for the person ("Your open cases").
    pub label: String,
    pub service_id: String,
    pub service_name: String,
    pub tool: String,
    /// Sent every time; the page may add to or replace these.
    #[serde(default = "empty_object")]
    pub arguments: Value,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

impl ScreenSource {
    /// What an approval covers. A different tool or different fixed details is a
    /// different approval; the page's name for it and its wording are not.
    pub fn digest(&self) -> String {
        sha256_hex(format!("{}\n{}\n{}", self.service_id, self.tool, self.arguments).as_bytes())
    }

    /// The details to send: the source's own, then what the page asked for.
    pub fn arguments_with(&self, asked: &Value) -> Value {
        let mut all = self.arguments.as_object().cloned().unwrap_or_default();
        if let Some(asked) = asked.as_object() {
            all.extend(
                asked
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
        Value::Object(all)
    }
}

/// Everything that makes a screen; stored as an artifact's content, so versions,
/// search, sharing and deletion work as they do for any saved work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenSpec {
    pub format: u32,
    /// One plain sentence: what it shows.
    #[serde(default)]
    pub summary: String,
    pub html: String,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub sources: Vec<ScreenSource>,
}

impl ScreenSpec {
    /// Tidies and checks what an AI wrote. The messages are for that AI: each says
    /// what to change, so it can correct itself without the person noticing.
    pub fn new(
        summary: &str,
        html: &str,
        css: &str,
        script: &str,
        sources: Vec<ScreenSource>,
    ) -> Result<Self, String> {
        // Small models put everything in one HTML document. Move the pieces to
        // where they are allowed to run instead of refusing the whole screen.
        let (html, styles, scripts) = edit::split_document(&edit::unescaped(html));
        let (css, script) = (
            edit::unescaped(css),
            edit::without_reload(&edit::unescaped(script)),
        );
        let join = |own: &str, found: Vec<String>| {
            let mut all = found;
            if !own.trim().is_empty() {
                all.push(own.trim().to_owned());
            }
            all.join("\n")
        };
        let spec = Self {
            format: SCREEN_FORMAT,
            summary: summary.trim().chars().take(400).collect(),
            html,
            css: join(&css, styles),
            script: join(&script, scripts),
            sources,
        };
        spec.validate()?;
        if let Some(problem) = edit::silent_failure(&spec.script, &spec.sources) {
            return Err(problem);
        }
        Ok(spec)
    }

    pub fn parse(content: &str) -> Result<Self, String> {
        let spec: Self = serde_json::from_str(content)
            .map_err(|_| "This screen's saved copy could not be read.".to_owned())?;
        spec.validate()?;
        Ok(spec)
    }

    pub fn to_content(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.format != SCREEN_FORMAT {
            return Err("This screen was made by a newer Sovra. Update Sovra to open it.".into());
        }
        if self.html.trim().is_empty() && self.script.trim().is_empty() {
            return Err("The screen is empty. Give html, script or both.".into());
        }
        for (part, text) in [
            ("html", &self.html),
            ("css", &self.css),
            ("script", &self.script),
        ] {
            if text.len() > MAX_SCREEN_PART_BYTES {
                return Err(format!(
                    "The {part} is larger than 256 KB. Use the built-in ui helpers and load data with sovra.data() instead of writing it into the screen."
                ));
            }
        }
        if let Some(handler) = edit::inline_handler(&self.html) {
            return Err(format!(
                "`{handler}` in the html will not run. Remove it, give the element an id, and use addEventListener in script."
            ));
        }
        if self.sources.len() > MAX_SCREEN_SOURCES {
            return Err(format!(
                "A screen can use at most {MAX_SCREEN_SOURCES} data sources."
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        for source in &self.sources {
            if !valid_source_name(&source.name) || !names.insert(&source.name) {
                return Err(format!(
                    "Data source name `{}` must be unique and use 1 to 40 lowercase letters, digits or `_`.",
                    source.name
                ));
            }
            if source.service_id.is_empty()
                || source.tool.is_empty()
                || !source.arguments.is_object()
                || source.arguments.to_string().len() > MAX_ARGUMENT_BYTES
            {
                return Err(format!(
                    "Data source `{}` needs a connected tool, and arguments written as an object no larger than 16 KB.",
                    source.name
                ));
            }
        }
        Ok(())
    }

    pub fn source(&self, name: &str) -> Option<&ScreenSource> {
        self.sources.iter().find(|source| source.name == name)
    }

    /// Sources the person must allow before the screen may open.
    pub fn waiting<'a>(
        &'a self,
        access: impl Fn(&ScreenSource) -> ToolAccess,
        allowed: &[String],
    ) -> Vec<&'a ScreenSource> {
        self.sources
            .iter()
            .filter(|source| {
                access(source) != ToolAccess::Changes && !allowed.contains(&source.digest())
            })
            .collect()
    }

    /// The files the embedded browser serves, in the same checked package form as an
    /// installed plugin page, so both go through one hardened path.
    pub fn page(&self, title: &str) -> Result<PluginWorkspace, String> {
        // `crossorigin`: a sandboxed page is its own origin, and without this the
        // browser hides what went wrong in a script behind "Script error.".
        let index = format!(
            "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<link rel=\"stylesheet\" href=\"kit.css\">\n<link rel=\"stylesheet\" href=\"screen.css\">\n</head>\n<body>\n{}\n<script src=\"kit.js\" crossorigin=\"anonymous\"></script>\n<script src=\"screen.js\" crossorigin=\"anonymous\"></script>\n</body>\n</html>\n",
            crate::artifacts::html_escape(title),
            self.html
        );
        // In a function of its own, so a screen's names never collide with the kit's,
        // and `await` works at the top as every model expects.
        let script = format!("ui.start(async () => {{\n{}\n}});\n", self.script);
        let assets: std::collections::BTreeMap<String, String> = [
            ("workspace/index.html", index),
            (
                "workspace/kit.css",
                include_str!("screens/kit/kit.css").into(),
            ),
            (
                "workspace/kit.js",
                include_str!("screens/kit/kit.js").into(),
            ),
            ("workspace/screen.css", self.css.clone()),
            ("workspace/screen.js", script),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_owned(), text))
        .collect();
        let manifest = WorkspaceManifest {
            stats_server: None,
            api_version: WORKSPACE_API_VERSION,
            title: crate::artifacts::clean_title(title, crate::artifacts::ArtifactKind::Screen),
            description: "A screen made in Sovra.".into(),
            entry: "workspace/index.html".into(),
            state_version: 1,
            assets: assets
                .iter()
                .map(|(path, text)| (path.clone(), sha256_hex(text.as_bytes())))
                .collect(),
        };
        manifest
            .with_assets(assets)
            .map_err(|error| error.to_string())
    }
}

fn valid_source_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Where a screen's remembered choices are kept: the private, atomic store plugin
/// pages use, under a name no plugin can have.
pub fn screen_data_id(artifact_id: &str) -> String {
    format!("ai.sovra.screen-{artifact_id}")
}

/// What Sovra does with one request from a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Run,
    /// Show the person exactly what will be sent and wait for their answer.
    Ask,
    /// The source was never allowed, or changed since.
    Refuse,
}

/// A service says whether a tool only looks. Without that word Sovra cannot know, so
/// one approval covers the exact request the person saw and nothing else.
pub fn permission(
    source: &ScreenSource,
    access: ToolAccess,
    asked: &Value,
    allowed: &[String],
) -> Permission {
    let same_details = source.arguments_with(asked) == source.arguments_with(&Value::Null);
    let allowed = allowed.contains(&source.digest());
    match access {
        ToolAccess::Reads | ToolAccess::Unknown if !allowed => Permission::Refuse,
        ToolAccess::Reads => Permission::Run,
        ToolAccess::Unknown if same_details => Permission::Run,
        ToolAccess::Changes | ToolAccess::Unknown => Permission::Ask,
    }
}

/// An answer a screen was given, kept to put names to record numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenAnswer {
    pub service_id: String,
    pub label: String,
    pub value: Value,
}

/// The title of the one record this number belongs to, from what the same service
/// answered. Never from the page, which could claim any name.
fn record_name(seen: &[SeenAnswer], service_id: &str, key: &str, wanted: &Value) -> Option<String> {
    fn search<'a>(
        value: &'a Value,
        keys: &[&str],
        wanted: &Value,
        depth: u8,
        found: &mut Vec<&'a str>,
    ) {
        match value {
            Value::Array(items) if depth > 0 => {
                for item in items {
                    search(item, keys, wanted, depth - 1, found);
                }
            }
            Value::Object(fields) if depth > 0 => {
                if keys.iter().any(|key| fields.get(*key) == Some(wanted)) {
                    let name = ["title", "name", "label", "subject", "summary"]
                        .iter()
                        .filter_map(|name| fields.get(*name)?.as_str())
                        .find(|name| !name.trim().is_empty());
                    // A match without a name still counts: it may be the real one.
                    found.push(name.unwrap_or_default());
                }
                for item in fields.values() {
                    search(item, keys, wanted, depth - 1, found);
                }
            }
            _ => {}
        }
    }
    let lower = key.to_ascii_lowercase();
    if !lower.ends_with("id") || !(wanted.is_number() || wanted.is_string()) {
        return None;
    }
    let keys: &[&str] = if lower.ends_with("_id") {
        &[key, "id"]
    } else {
        &[key]
    };
    // The latest answer wins: an older one may hold a name that has since changed.
    let mut names = Vec::new();
    let answers: Vec<_> = seen
        .iter()
        .filter(|seen| seen.service_id == service_id)
        .collect();
    for answer in answers.iter().rev() {
        let mut found = Vec::new();
        search(&answer.value, keys, wanted, 6, &mut found);
        found.sort_unstable();
        found.dedup();
        match found.as_slice() {
            [] => {}
            [name] if !name.is_empty() => {
                if !names.iter().any(|(label, _)| *label == answer.label) {
                    names.push((answer.label.clone(), (*name).to_owned()));
                }
            }
            // Two records share the number, so no name is certain.
            _ => return None,
        }
    }
    let [(label, name)] = names.as_slice() else {
        return None;
    };
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().filter(|c| !c.is_control()).take(80).collect();
    Some(format!("“{short}” in {label}"))
}

/// What a saved screen shows, in words. Its code is only ever shown on request.
pub fn summary_of(content: &str) -> String {
    ScreenSpec::parse(content)
        .ok()
        .map(|spec| spec.summary)
        .filter(|summary| !summary.trim().is_empty())
        .unwrap_or_else(|| "A screen made for you.".to_owned())
}

/// The question on the confirmation strip: every detail, in words.
pub fn describe_request(source: &ScreenSource, arguments: &Value, seen: &[SeenAnswer]) -> String {
    let details: Vec<String> = arguments
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| {
            let known = record_name(seen, &source.service_id, name, value)
                .map(|record| format!(" ({record})"))
                .unwrap_or_default();
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            format!("{}: {value}{known}", name.replace('_', " "))
        })
        .collect();
    let what = format!("{} · {}", source.service_name, source.label);
    if details.is_empty() {
        what
    } else {
        format!("{what}\n{}", details.join("\n"))
    }
}

/// A data source as an AI names it: by the tool it can already call.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SourceDraft {
    pub name: String,
    pub tool: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "empty_object")]
    pub arguments: Value,
}

/// Binds drafts to tools the person has connected. A name that fits nothing, or
/// more than one tool, is explained to the AI rather than guessed at.
pub fn bind_sources(
    drafts: Vec<SourceDraft>,
    offers: &[crate::mcp::ToolOffer],
) -> Result<Vec<ScreenSource>, String> {
    drafts
        .into_iter()
        .map(|draft| {
            let exact = offers.iter().find(|offer| {
                crate::mcp::tool_alias(&offer.service_id, &offer.tool.name) == draft.tool
            });
            let offer = exact.map_or_else(
                || {
                    let mut named = offers.iter().filter(|offer| offer.tool.name == draft.tool);
                    match (named.next(), named.next()) {
                        (Some(only), None) => Ok(only),
                        (Some(_), Some(_)) => Err(format!(
                            "More than one connected service has a tool called `{}`. Use its full name from your tool list.",
                            draft.tool
                        )),
                        (None, _) => Err(format!(
                            "There is no connected tool called `{}`. Use the exact name of a `connected_…` tool from your tool list, or leave the source out.",
                            draft.tool
                        )),
                    }
                },
                Ok,
            )?;
            let label = if draft.label.trim().is_empty() {
                [&offer.tool.title, &offer.tool.name]
                    .into_iter()
                    .find(|text| !text.trim().is_empty())
                    .map(|text| text.replace('_', " "))
                    .unwrap_or_default()
            } else {
                draft.label.trim().chars().take(120).collect()
            };
            Ok(ScreenSource {
                name: draft.name,
                label,
                service_id: offer.service_id.clone(),
                service_name: offer.service_name.clone(),
                tool: offer.tool.name.clone(),
                arguments: draft.arguments,
            })
        })
        .collect()
}

/// A new screen, as the `build_screen` tool hands it over.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScreenDraft {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub html: String,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub data: Vec<SourceDraft>,
}

/// Changes to a screen that exists, as the `change_screen` tool hands them over.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScreenChange {
    /// Its id or title; empty means the one that is open.
    #[serde(default)]
    pub screen: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub edits: Vec<ScreenEdit>,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub css: Option<String>,
    #[serde(default)]
    pub script: Option<String>,
    /// Every source the screen has from now on, when they change.
    #[serde(default)]
    pub data: Option<Vec<SourceDraft>>,
}

/// What happened when a built or changed screen was put in front of the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenBuilt {
    pub id: String,
    pub title: String,
    pub outcome: ScreenCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenCheck {
    /// It opened and nothing went wrong.
    Working,
    /// It opened, and these went wrong.
    Problems(Vec<String>),
    /// The person has not yet allowed the services it uses.
    WaitingForPermission,
    /// Nobody is looking at it, so it has not run.
    NotSeen,
}

/// What the runtime does for the screen tools.
#[async_trait::async_trait]
pub trait ScreenMaker: Send + Sync + std::fmt::Debug {
    async fn build(&self, session_id: &str, draft: ScreenDraft) -> Result<ScreenBuilt, String>;
    async fn change(&self, session_id: &str, change: ScreenChange) -> Result<ScreenBuilt, String>;
    /// The id, title and source of a screen by id or title; empty means the open one.
    async fn read(
        &self,
        session_id: &str,
        which: &str,
    ) -> Result<(String, String, ScreenSpec), String>;
}

/// Commands from Sovra's own controls, or a message from the page in one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenCommand {
    Open {
        id: String,
        /// The chat it opens beside.
        session_id: String,
        request_id: u64,
    },
    Request {
        session: u64,
        message: String,
    },
    Close {
        session: u64,
    },
    /// The person allowed every source this screen has now.
    Allow {
        id: String,
        session_id: String,
        request_id: u64,
    },
    /// Their answer to one [`ScreenEvent::Ask`].
    Answer {
        session: u64,
        request: u32,
        allow: bool,
    },
    Keep {
        id: String,
    },
    /// Puts an earlier version back; the current one is kept as a version.
    Restore {
        id: String,
        version: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenEvent {
    /// An AI finished building or changing it: show it beside that chat.
    Ready {
        id: String,
        session_id: String,
    },
    Opened {
        request_id: u64,
        session: u64,
        id: String,
        page: std::sync::Arc<PluginWorkspace>,
    },
    /// It cannot open until the person allows these.
    NeedsPermission {
        request_id: u64,
        id: String,
        sources: Vec<(String, String, ToolAccess)>,
    },
    Failed {
        request_id: u64,
        message: String,
    },
    Replied {
        session: u64,
        reply: WorkspaceReply,
    },
    Ask {
        session: u64,
        request: u32,
        question: ScreenQuestion,
    },
    /// Something in the page broke.
    Problem {
        session: u64,
        message: String,
    },
    /// The person pointed at a part of the page.
    Picked {
        session: u64,
        part: String,
    },
    /// The page offers words for the chat box; the person decides whether to send them.
    Draft {
        session: u64,
        text: String,
    },
    Closed {
        session: u64,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenQuestion {
    /// Ask a service to do something that may change it.
    Change(String),
    /// Open this address in the person's own browser.
    Link(String),
}
