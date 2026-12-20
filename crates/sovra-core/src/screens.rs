//! Screens: interfaces an AI writes for one person from their own description
//! ("a board of my open court cases"), shown inside Sovra and kept or thrown away.
//!
//! A screen is untrusted code next to private information, so the rules live here,
//! pure and tested, and every platform adapter applies the same ones:
//!
//! - The page has no internet access, no inline script and no browser storage
//!   ([`SCREEN_POLICY`]). It can only ask Sovra. Libraries are downloaded by Sovra
//!   ([`packages`]) and served to it as local files.
//! - It can ask only for the [`ScreenSource`]s it was built with, by name. The
//!   service and tool behind a name never come from the page.
//! - [`permission`] decides each request: looking is free once allowed, anything
//!   that may change something is confirmed by the person, every time.

mod ask;
mod edit;
pub mod packages;
mod request;
mod review;
#[cfg(test)]
mod tests;

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::mcp::ToolAccess;
use crate::plugins::{
    PluginWorkspace, WORKSPACE_API_VERSION, WorkspaceManifest, WorkspaceReply, sha256_hex,
};

pub use ask::{AskChoice, AskQuestion, ScreenQuestions, chosen_look};
pub use edit::{ScreenEdit, ScreenPart};
pub use packages::{PackageKind, ScreenPackage};
pub use request::{ScreenAction, ScreenRequest};
pub use review::design_notes;

/// The plain-words guide to what a screen can reach, linked from its **Sealed box** button.
pub const SCREEN_SAFETY_GUIDE: &str =
    "https://github.com/Sovra-AI/SovraHarness/blob/main/docs/screens.md#what-a-screen-can-reach";

/// Document start script: the screen's own calls on top of the shared bridge.
pub const SCREEN_BRIDGE: &str = concat!(
    include_str!("screens/bridge.js"),
    include_str!("plugins/workspace/bridge.js")
);
/// The plugin page's rules, with fonts and pictures that are already inside the page's own
/// files. A `data:` address holds its content, so it can fetch nothing and tell nobody.
pub const SCREEN_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src data:; connect-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts; webrtc 'block'";
/// What the AI reads before it writes a screen.
pub const SCREEN_GUIDE: &str = include_str!("screens/guide.md");
/// How to make it look designed, handed over with the web research for each new screen.
pub const SCREEN_DESIGN: &str = include_str!("screens/design.md");

/// The visual character a person picks. Each is a font pairing and a set of values in
/// `kit.css`, checked in both themes, so a small model starts from something finished.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenLook {
    #[default]
    Calm,
    Bold,
    Editorial,
    Technical,
}

impl ScreenLook {
    pub const ALL: [Self; 4] = [Self::Calm, Self::Bold, Self::Editorial, Self::Technical];

    pub fn name(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::Bold => "bold",
            Self::Editorial => "editorial",
            Self::Technical => "technical",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Calm => "Calm and clear",
            Self::Bold => "Bold and colourful",
            Self::Editorial => "Elegant, like a magazine",
            Self::Technical => "Compact, lots at once",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Calm => "Soft cards, plenty of space, blue",
            Self::Bold => "Big numbers, strong headings, coral",
            Self::Editorial => "Serif headings, fine lines, green",
            Self::Technical => "Tight rows, precise figures, teal",
        }
    }

    pub fn fonts(self) -> &'static [&'static str] {
        match self {
            Self::Calm => &["font:Figtree"],
            Self::Bold => &["font:Bricolage Grotesque", "font:Instrument Sans"],
            Self::Editorial => &["font:Newsreader", "font:Instrument Sans"],
            Self::Technical => &["font:Geist", "font:Geist Mono"],
        }
    }
}

/// Icons for the built-in pieces, so every screen has them without asking.
const ICONS: &str = "lucide@1";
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
    #[serde(default)]
    pub look: ScreenLook,
    /// Libraries and fonts Sovra downloaded for it, in loading order.
    #[serde(default)]
    pub packages: Vec<ScreenPackage>,
}

impl ScreenSpec {
    /// Every package this screen needs, as written: its look's fonts, what the AI asked
    /// for, what it linked in the markup by habit, and libraries it used but forgot.
    pub fn wanted_packages(&self, asked: &[String], linked: Vec<String>) -> Vec<String> {
        let mut wanted: Vec<String> = self
            .basic_packages()
            .into_iter()
            .map(str::to_owned)
            .collect();
        for name in asked.iter().cloned().chain(linked) {
            if !wanted.contains(&name) {
                wanted.push(name);
            }
        }
        for name in packages::used_without_asking(&self.script, &wanted) {
            wanted.push(name.to_owned());
        }
        wanted
    }

    /// What every screen of this look comes with. It still opens if one cannot be had.
    pub fn basic_packages(&self) -> Vec<&'static str> {
        let mut basic = self.look.fonts().to_vec();
        basic.push(ICONS);
        basic
    }

    /// Web addresses of scripts and stylesheets written into the markup or styles.
    pub fn linked_packages(html: &str, css: &str) -> Vec<String> {
        edit::linked(&edit::unescaped(html), &edit::unescaped(css))
    }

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
        let (html, styles, scripts) =
            edit::split_document(&edit::without_links(&edit::unescaped(html)));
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
            css: edit::without_links(&join(&css, styles)).trim().to_owned(),
            script: join(&script, scripts),
            sources,
            look: ScreenLook::default(),
            packages: Vec::new(),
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
    ///
    /// `files` holds the text of each package by checksum.
    pub fn page(
        &self,
        title: &str,
        files: &std::collections::BTreeMap<String, String>,
    ) -> Result<PluginWorkspace, String> {
        let (mut styles, mut scripts, mut loaded) = (String::new(), String::new(), Vec::new());
        for (at, package) in self.packages.iter().enumerate() {
            let text = files
                .get(&package.sha256)
                .ok_or_else(|| format!("This screen needs {}, which could not be loaded. Check your connection and open it again.", package.name))?;
            let path = match package.kind {
                PackageKind::Style => {
                    let _ = writeln!(styles, "<link rel=\"stylesheet\" href=\"lib-{at}.css\">");
                    format!("workspace/lib-{at}.css")
                }
                PackageKind::Script => {
                    let _ = writeln!(
                        scripts,
                        "<script src=\"lib-{at}.js\" crossorigin=\"anonymous\"></script>"
                    );
                    format!("workspace/lib-{at}.js")
                }
            };
            loaded.push((path, text.clone()));
        }
        // `crossorigin`: a sandboxed page is its own origin, and without this the
        // browser hides what went wrong in a script behind "Script error.".
        let index = format!(
            "<!doctype html>\n<html lang=\"en\" data-look=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<link rel=\"stylesheet\" href=\"kit.css\">\n{styles}<link rel=\"stylesheet\" href=\"screen.css\">\n</head>\n<body>\n{}\n{scripts}<script src=\"kit.js\" crossorigin=\"anonymous\"></script>\n<script src=\"screen.js\" crossorigin=\"anonymous\"></script>\n</body>\n</html>\n",
            self.look.name(),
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
        .chain(loaded)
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
        let page = PluginWorkspace { manifest, assets };
        check_page(&page)?;
        Ok(page)
    }
}

/// What a plugin page must pass, with room for libraries a plugin would not be sent with.
pub fn check_page(page: &PluginWorkspace) -> Result<(), String> {
    page.manifest
        .validate()
        .map_err(|error| error.to_string())?;
    let size: usize = page.assets.values().map(String::len).sum();
    let same = page.assets.len() == page.manifest.assets.len()
        && page.assets.iter().all(|(path, text)| {
            page.manifest.assets.get(path) == Some(&sha256_hex(text.as_bytes()))
        });
    if !same {
        return Err("This screen's files do not match. Nothing was opened.".into());
    }
    if size > packages::MAX_PACKAGES_BYTES + 4 * MAX_SCREEN_PART_BYTES {
        return Err("This screen is too large to open. Use fewer packages.".into());
    }
    Ok(())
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

/// A detail the tool does not list, so the screen asked for something the tool
/// would quietly ignore: a "Close" button wired to a tool that only lists, say.
/// Tools that list no details, or allow extra ones, accept anything.
pub fn unknown_detail(schema: &Value, arguments: &Value) -> Option<String> {
    let known = schema.get("properties")?.as_object()?;
    if schema
        .get("additionalProperties")
        .is_some_and(|extra| extra != &Value::Bool(false))
    {
        return None;
    }
    let stray = arguments
        .as_object()?
        .keys()
        .find(|name| !known.contains_key(*name))?;
    let takes: Vec<&str> = known.keys().map(String::as_str).collect();
    Some(if takes.is_empty() {
        format!("This tool takes no details, but the screen sent “{stray}”.")
    } else {
        format!(
            "This tool does not take “{stray}”. It takes: {}. Use another tool for that.",
            takes.join(", ")
        )
    })
}

/// Checks each `sovra.data("name", {…})` in the script against what that tool takes,
/// so a button sent to the wrong tool is caught while the screen is made, not when
/// the person presses it and nothing happens.
pub fn stray_details(
    script: &str,
    sources: &[ScreenSource],
    offers: &[crate::mcp::ToolOffer],
) -> Option<String> {
    script.split("sovra.data(").skip(1).find_map(|rest| {
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let name = rest[1..].split(quote).next()?;
        let after = rest[1 + name.len() + 1..].trim_start().strip_prefix(',')?;
        let keys = literal_keys(after.trim_start().strip_prefix('{')?)?;
        let source = sources.iter().find(|source| source.name == name)?;
        let offer = offers.iter().find(|offer| {
            offer.service_id == source.service_id && offer.tool.name == source.tool
        })?;
        let sent = Value::Object(keys.iter().map(|key| (key.clone(), Value::Null)).collect());
        let problem = unknown_detail(&offer.tool.input_schema, &sent)?;
        let takes = |schema: &Value, key: &str| {
            schema["properties"]
                .as_object()
                .is_some_and(|known| known.contains_key(key))
        };
        // Another tool that takes what this one does not is probably what was meant.
        let strays: Vec<&String> = keys
            .iter()
            .filter(|key| !takes(&offer.tool.input_schema, key))
            .collect();
        let better: Vec<String> = offers
            .iter()
            .filter(|other| {
                other.tool.name != source.tool
                    && strays.iter().any(|key| takes(&other.tool.input_schema, key))
            })
            .map(|other| {
                format!(
                    "`{}`",
                    crate::mcp::tool_alias(&other.service_id, &other.tool.name)
                )
            })
            .collect();
        let instead = if better.is_empty() {
            String::new()
        } else {
            format!(" Add a `data` entry for {} and call that instead.", better.join(" or "))
        };
        Some(format!(
            "Not shown yet: sovra.data(\"{name}\", …) reads `{}`. {problem}{instead} A button that sends details a tool does not take does nothing when pressed.",
            source.tool
        ))
    })
}

/// The names in the object literal that starts `text` (just after its `{`), at its
/// own level only. `None` when it is not a plain literal Sovra can read.
fn literal_keys(text: &str) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    let (mut depth, mut part, mut quote) = (0_i32, String::new(), None::<char>);
    for c in text.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            if depth == 0 {
                part.push(c);
            }
            continue;
        }
        match c {
            '"' | '\'' | '`' => {
                quote = Some(c);
                if depth == 0 {
                    part.push(c);
                }
            }
            '{' | '[' | '(' => depth += 1,
            '}' if depth == 0 => {
                keys.extend(key_of(&part));
                return Some(keys);
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                keys.extend(key_of(&part));
                part.clear();
            }
            _ if depth == 0 => part.push(c),
            _ => {}
        }
    }
    None
}

fn key_of(part: &str) -> Option<String> {
    let part = part.trim();
    if part.is_empty() || part.starts_with("...") {
        return None;
    }
    let key = part.split(':').next()?.trim().trim_matches(['"', '\'']);
    key.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        .then(|| key.to_owned())
        .filter(|key| !key.is_empty())
}

/// What a press on "Ask Sovra to fix it" says, before what the screen reported.
pub const FIX_REQUEST: &str =
    "/build-ui Fix the screen I have open. Part of it is not working. It reported: ";
/// What a press on one of the suggested next steps says, before the step.
pub const CHANGE_REQUEST: &str = "/build-ui Change my screen: ";

/// Whether the person asked for a new screen, as opposed to a change to the one open.
/// Only the skill's own command starts one; Sovra's fix and next-step buttons use it
/// too, but they change the screen that is there.
pub fn wants_a_new_screen(said: &str) -> bool {
    let said = said.trim_start();
    let command = said.split_whitespace().next().unwrap_or_default();
    ["/build-ui", "/build-screen", "/screen", "/dashboard"].contains(&command)
        && !said.starts_with(FIX_REQUEST.trim_end())
        && !said.starts_with(CHANGE_REQUEST.trim_end())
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
    /// Required: a model that could leave it out forgets what the person chose.
    pub look: ScreenLook,
    /// Packages from the web: npm names, `font:…`, or library site addresses.
    #[serde(default)]
    pub packages: Vec<String>,
    /// Short next improvements, offered to the person as buttons.
    #[serde(default)]
    pub ideas: Vec<String>,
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
    #[serde(default)]
    pub look: Option<ScreenLook>,
    /// Every package it uses from now on, when they change.
    #[serde(default)]
    pub packages: Option<Vec<String>>,
    #[serde(default)]
    pub ideas: Vec<String>,
}

/// What has to happen in a chat before a new screen is written. A small model skips
/// advice, so these are steps it cannot skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenStep {
    /// It looked at how others design this kind of screen.
    Researched,
    /// It asked the person, in this turn.
    Asked { turn: String },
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
    /// Notes that a step before building happened in this chat.
    fn step(&self, session_id: &str, step: ScreenStep);
    /// Whether the person may be asked now. One form for each screen: answering it should
    /// get them a screen, not more questions.
    fn may_ask(&self, session_id: &str) -> Result<(), String>;
    /// Whether this chat already shows a screen, which a request would change.
    fn has_screen(&self, session_id: &str) -> bool;
    /// Whether a new screen may be written now; the message says what to do first.
    /// `just_build` is for a person who said not to ask.
    fn ready(&self, session_id: &str, turn: &str, just_build: bool) -> Result<(), String>;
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
