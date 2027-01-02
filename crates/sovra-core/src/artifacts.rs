//! Artifacts: anything Sovra or the team produced that the user keeps — a
//! document, a piece of code, a table, a diagram, a web page, a checklist.
//!
//! The kinds follow what AI clients converge on (Claude artifacts: Markdown,
//! code, HTML, SVG, Mermaid; ChatGPT/Gemini canvas: documents and code;
//! `SovraSRX` `user_artifacts`: note, document, code, data, spreadsheet, link).
//! Each kind is one row in [`KINDS`]; adding a kind is one enum variant plus one
//! row, and the compiler lists every `match` to update. Content is plain text,
//! so every artifact can be previewed, copied and saved as a normal file.

mod glance;
pub mod library;
mod project;
pub use glance::{Glance, GlanceLine, glance};
pub use project::WebsiteProject;

use serde::{Deserialize, Serialize};

use crate::chat_group::FromGroup;
use crate::memory::Timestamp;

/// What sort of thing an artifact is; decides its preview, icon and file type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Document,
    Checklist,
    Table,
    Code,
    Diagram,
    Webpage,
    Picture,
    Data,
    Note,
    Project,
    /// An interface an AI wrote for this person ([`crate::screens`]).
    Screen,
    /// A repeatable task kept as data ([`crate::workflows`]). Its content is
    /// the workflow's saved form. It is shown here as source and never run
    /// from here; it is made and changed through [`crate::workflow_desk`].
    Workflow,
}

/// Facts about one kind. `icon` is a semantic key the UI maps to its icon set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindInfo {
    pub kind: ArtifactKind,
    /// Singular label shown to people ("Document").
    pub label: &'static str,
    /// Plural label for filters ("Documents").
    pub plural: &'static str,
    /// One plain sentence explaining the kind to a non-technical person.
    pub explanation: &'static str,
    pub icon: &'static str,
    /// File extension used when the language does not pick a better one.
    pub extension: &'static str,
    pub mime: &'static str,
    /// Whether "Open" shows it in the web browser (it renders there, not here).
    pub opens_in_browser: bool,
    /// Whether it is written text a model can learn from, so it may be marked
    /// OK to train on. Markup, pictures, data and projects are not.
    pub trainable: bool,
}

/// One row per kind, in the order the library's filters show them.
pub const KINDS: [KindInfo; 12] = [
    KindInfo {
        kind: ArtifactKind::Document,
        label: "Document",
        plural: "Documents",
        explanation: "Writing you can read, print or share, like a letter or a guide.",
        icon: "document",
        extension: "md",
        mime: "text/markdown",
        opens_in_browser: false,
        trainable: true,
    },
    KindInfo {
        kind: ArtifactKind::Checklist,
        label: "Checklist",
        plural: "Checklists",
        explanation: "A list of things to do or buy, with boxes to tick.",
        icon: "checklist",
        extension: "md",
        mime: "text/markdown",
        opens_in_browser: false,
        trainable: true,
    },
    KindInfo {
        kind: ArtifactKind::Table,
        label: "Table",
        plural: "Tables",
        explanation: "Information in rows and columns; opens in a spreadsheet.",
        icon: "table",
        extension: "csv",
        mime: "text/csv",
        opens_in_browser: false,
        trainable: true,
    },
    KindInfo {
        kind: ArtifactKind::Code,
        label: "Code",
        plural: "Code",
        explanation: "Instructions for a computer, such as a script or a formula.",
        icon: "code",
        extension: "txt",
        mime: "text/plain",
        opens_in_browser: false,
        trainable: true,
    },
    KindInfo {
        kind: ArtifactKind::Diagram,
        label: "Diagram",
        plural: "Diagrams",
        explanation: "A chart of boxes and arrows, like a flowchart or a timeline.",
        icon: "diagram",
        extension: "mmd",
        mime: "text/vnd.mermaid",
        opens_in_browser: true,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Webpage,
        label: "Web page",
        plural: "Web pages",
        explanation: "A page that opens in your web browser, like a small app or a flyer.",
        icon: "webpage",
        extension: "html",
        mime: "text/html",
        opens_in_browser: true,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Picture,
        label: "Picture",
        plural: "Pictures",
        explanation: "A drawing, logo or icon that opens in your web browser.",
        icon: "picture",
        extension: "svg",
        mime: "image/svg+xml",
        opens_in_browser: true,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Data,
        label: "Data",
        plural: "Data",
        explanation: "Structured information other apps can read.",
        icon: "data",
        extension: "json",
        mime: "application/json",
        opens_in_browser: false,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Note,
        label: "Note",
        plural: "Notes",
        explanation: "A short note or snippet worth keeping.",
        icon: "note",
        extension: "txt",
        mime: "text/plain",
        opens_in_browser: false,
        trainable: true,
    },
    KindInfo {
        kind: ArtifactKind::Project,
        label: "Website project",
        plural: "Website projects",
        explanation: "A website made of several files, including React, Vue and other frontend frameworks.",
        icon: "project",
        extension: "json",
        mime: "application/json",
        opens_in_browser: true,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Screen,
        label: "Screen",
        plural: "Screens",
        explanation: "A screen made for you, such as a board of your open work. It opens here in Sovra.",
        icon: "screen",
        extension: "json",
        mime: "application/json",
        opens_in_browser: false,
        trainable: false,
    },
    KindInfo {
        kind: ArtifactKind::Workflow,
        label: "Workflow",
        plural: "Workflows",
        explanation: "A task Sovra does the same way every time. You change it and run it from Workflows.",
        icon: "workflow",
        extension: "json",
        mime: "application/json",
        opens_in_browser: false,
        trainable: false,
    },
];

impl ArtifactKind {
    pub fn info(self) -> &'static KindInfo {
        let index = match self {
            Self::Document => 0,
            Self::Checklist => 1,
            Self::Table => 2,
            Self::Code => 3,
            Self::Diagram => 4,
            Self::Webpage => 5,
            Self::Picture => 6,
            Self::Data => 7,
            Self::Note => 8,
            Self::Project => 9,
            Self::Screen => 10,
            Self::Workflow => 11,
        };
        &KINDS[index]
    }

    pub fn label(self) -> &'static str {
        self.info().label
    }

    /// Whether this kind can be marked OK to train on.
    pub fn trainable(self) -> bool {
        self.info().trainable
    }

    /// A library card shows this kind as source lines. The app does not run it.
    pub fn previews_as_source(self) -> bool {
        matches!(
            self,
            Self::Code
                | Self::Diagram
                | Self::Webpage
                | Self::Picture
                | Self::Data
                | Self::Project
                | Self::Workflow
        )
    }

    /// The kind a fenced block's language names (` ```mermaid ` is a diagram).
    pub fn for_language(language: &str) -> Self {
        match language.trim().to_ascii_lowercase().as_str() {
            "website-project" => Self::Project,
            "mermaid" | "mmd" => Self::Diagram,
            "html" | "htm" => Self::Webpage,
            "svg" => Self::Picture,
            "csv" | "tsv" => Self::Table,
            "json" | "yaml" | "yml" | "toml" | "xml" => Self::Data,
            "markdown" | "md" => Self::Document,
            "" | "text" | "txt" | "plain" | "plaintext" => Self::Note,
            _ => Self::Code,
        }
    }
}

/// File extension for saving: the language's own when it is code.
pub fn file_extension(kind: ArtifactKind, language: &str) -> &'static str {
    if kind != ArtifactKind::Code {
        return kind.info().extension;
    }
    match language.trim().to_ascii_lowercase().as_str() {
        "python" | "py" => "py",
        "rust" | "rs" => "rs",
        "javascript" | "js" => "js",
        "typescript" | "ts" => "ts",
        "bash" | "sh" | "shell" | "zsh" => "sh",
        "sql" => "sql",
        "css" => "css",
        "java" => "java",
        "c" => "c",
        "cpp" | "c++" => "cpp",
        "go" => "go",
        "swift" => "swift",
        _ => "txt",
    }
}

/// Where an artifact came from, so it can be traced back to its conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSource {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub message_id: String,
    /// Who made it: "Sovra" or a team member's name.
    #[serde(default)]
    pub author: String,
    /// The shared group artifact (its id in hex) this is a kept copy of, so sharing
    /// an edit makes it that artifact's newest version. Empty for everything else.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shared_from: String,
    /// The group whose words it can hold, because an AI wrote it with that group's
    /// notes. It stays on this computer: neither a group nor a phone is told, and an AI
    /// finds it only for a chat that is for the same group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_group: Option<Box<FromGroup>>,
}

impl ArtifactSource {
    /// The group whose words it can hold, to ask [`crate::chat_group::may_read`].
    pub fn from_group(&self) -> Option<FromGroup> {
        self.from_group.as_deref().copied()
    }

    pub fn mark_from(&mut self, from: Option<FromGroup>) {
        self.from_group = from.map(Box::new);
    }
}

/// Source message used by Code's live preview notice. Chat message IDs are
/// generated independently. The originating session still controls every read.
pub const CODE_PREVIEW_MESSAGE: &str = "code-visual-preview";

/// An artifact before the library assigned it an id and time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactDraft {
    pub title: String,
    pub kind: ArtifactKind,
    /// The code language or format (`python`, `mermaid`); empty when not code.
    #[serde(default)]
    pub language: String,
    pub content: String,
    #[serde(default)]
    pub source: ArtifactSource,
}

/// An earlier version, kept when the artifact is edited (never lost).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactVersion {
    pub content: String,
    pub saved_at: Timestamp,
}

/// A saved artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub title: String,
    pub kind: ArtifactKind,
    #[serde(default)]
    pub language: String,
    pub content: String,
    #[serde(default)]
    pub source: ArtifactSource,
    #[serde(default)]
    pub collection: String,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Earlier contents, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<ArtifactVersion>,
    /// The person marked it OK to train on. Off until they do; only kinds that
    /// are written text can carry it ([`ArtifactKind::trainable`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub train_ok: bool,
}

/// Maximum number of historical versions retained on a single artifact.
pub const MAX_ARTIFACT_VERSIONS: usize = 64;

impl Artifact {
    pub fn from_draft(id: String, draft: ArtifactDraft, at: Timestamp) -> Self {
        Self {
            id,
            title: clean_title(&draft.title, draft.kind),
            kind: draft.kind,
            language: draft.language,
            content: draft.content,
            source: draft.source,
            collection: String::new(),
            pinned: false,
            created_at: at,
            updated_at: at,
            versions: Vec::new(),
            train_ok: false,
        }
    }

    /// Applies an edit, keeping the previous content as a version (bounded to
    /// [`MAX_ARTIFACT_VERSIONS`] newest prior versions).
    pub fn edit(&mut self, title: &str, content: &str, at: Timestamp) {
        if content != self.content {
            self.versions.push(ArtifactVersion {
                content: std::mem::replace(&mut self.content, content.to_owned()),
                saved_at: self.updated_at,
            });
            if self.versions.len() > MAX_ARTIFACT_VERSIONS {
                let excess = self.versions.len() - MAX_ARTIFACT_VERSIONS;
                self.versions.drain(..excess);
            }
        }
        self.title = clean_title(title, self.kind);
        self.updated_at = at;
    }

    /// A safe file name for "Save a copy".
    pub fn file_name(&self) -> String {
        let stem: String = self
            .title
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    ' '
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let stem = if stem.is_empty() {
            "Artifact".to_owned()
        } else {
            stem
        };
        format!("{stem}.{}", file_extension(self.kind, &self.language))
    }

    /// The file contents for saving: Markdown tables become CSV so spreadsheets
    /// open them. Anything else, CSV included, is saved exactly as it is:
    /// re-reading CSV by splitting on commas broke cells such as `"Smith, John"`.
    pub fn export_text(&self) -> String {
        if self.kind == ArtifactKind::Table
            && let Some((headers, rows)) = markdown_table(&self.content)
        {
            let mut out = csv_line(&headers);
            for row in rows {
                out.push_str(&csv_line(&row));
            }
            return out;
        }
        self.content.clone()
    }

    /// A short preview line for cards.
    pub fn preview(&self) -> String {
        if self.kind == ArtifactKind::Screen {
            return truncate(&crate::screens::summary_of(&self.content), 240);
        }
        let line = self
            .content
            .lines()
            .map(|l| {
                l.trim()
                    .trim_start_matches(['#', '-', '*', '>', '|', ' '])
                    .trim_end_matches('|')
                    .trim()
            })
            .find(|l| {
                !l.is_empty()
                    && !l.starts_with("```")
                    && !l.chars().all(|c| c == '-' || c == '|' || c == ':')
            })
            .unwrap_or_default();
        truncate(line, 120)
    }
}

fn csv_line(cells: &[String]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|cell| {
            if cell.contains([',', '"', '\n']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.clone()
            }
        })
        .collect();
    format!("{}\n", quoted.join(","))
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Source lines a library card keeps. Enough to show a page's title, not the file.
const SOURCE_CARD_LINES: usize = 6;
/// Characters stored on one card line. The card also clips anything wider.
const SOURCE_CARD_WIDTH: usize = 72;
/// How much of a packed file the card formatter reads.
const SOURCE_CARD_SCAN: usize = 4_000;

/// Short source lines for a library card.
///
/// A file that already has line breaks keeps those lines. A packed web page or
/// picture is split before each tag and indented, so the card is not one long
/// sentence. This only rearranges text. It does not run or draw the page.
pub fn source_card_lines(content: &str) -> Vec<String> {
    // Only the first lines are shown, so only those are read: a card is drawn
    // on every redraw, and a long document has thousands of lines.
    let mut logical = content
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty());
    let Some(first) = logical.next() else {
        return Vec::new();
    };
    let Some(second) = logical.next() else {
        return if looks_like_markup(first) {
            format_markup(first.trim())
        } else {
            wrap_plain(first.trim())
        };
    };
    [first, second]
        .into_iter()
        .chain(logical)
        .take(SOURCE_CARD_LINES)
        .map(|line| truncate(line, SOURCE_CARD_WIDTH))
        .collect()
}

fn looks_like_markup(text: &str) -> bool {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('<') {
        return false;
    }
    let sample: String = trimmed.chars().take(SOURCE_CARD_SCAN).collect();
    let lower = sample.to_ascii_lowercase();
    let mut open = false;
    let mut close = false;
    let bytes = sample.as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b'<' {
            match bytes[index + 1] {
                b'/' => close = true,
                b'!' | b'?' => open = true,
                byte if byte.is_ascii_alphabetic() => open = true,
                _ => {}
            }
        }
        index += 1;
    }
    open && (close || lower.contains("<!doctype") || lower.contains("<svg"))
}

fn format_markup(text: &str) -> Vec<String> {
    let sample: String = text.chars().take(SOURCE_CARD_SCAN).collect();
    let tokens = markup_tokens(&sample);
    let mut lines = Vec::new();
    let mut indent = 0_usize;
    let mut index = 0;
    while index < tokens.len() && lines.len() < SOURCE_CARD_LINES {
        match &tokens[index] {
            MarkupToken::Text(text) => {
                push_source_line(&mut lines, indent, text);
                index += 1;
            }
            MarkupToken::Tag(tag) if is_closing_tag(tag) => {
                indent = indent.saturating_sub(1);
                push_source_line(&mut lines, indent, tag);
                index += 1;
            }
            MarkupToken::Tag(tag) if is_void_tag(tag) => {
                push_source_line(&mut lines, indent, tag);
                index += 1;
            }
            MarkupToken::Tag(tag)
                if tokens.get(index + 1).is_some_and(|next| {
                    tokens.get(index + 2).is_some_and(|close| {
                        matches!(next, MarkupToken::Text(_)) && is_matching_close(tag, close)
                    })
                }) =>
            {
                let MarkupToken::Text(text) = &tokens[index + 1] else {
                    break;
                };
                let MarkupToken::Tag(close) = &tokens[index + 2] else {
                    break;
                };
                push_source_line(&mut lines, indent, &format!("{tag}{text}{close}"));
                index += 3;
            }
            MarkupToken::Tag(tag)
                if tokens
                    .get(index + 1)
                    .is_some_and(|close| is_matching_close(tag, close)) =>
            {
                let MarkupToken::Tag(close) = &tokens[index + 1] else {
                    break;
                };
                push_source_line(&mut lines, indent, &format!("{tag}{close}"));
                index += 2;
            }
            MarkupToken::Tag(tag) => {
                push_source_line(&mut lines, indent, tag);
                indent += 1;
                index += 1;
            }
        }
    }
    lines
}

enum MarkupToken {
    Tag(String),
    Text(String),
}

fn markup_tokens(text: &str) -> Vec<MarkupToken> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(start) = rest.find('<') {
            push_markup_text(&mut tokens, &rest[..start]);
            let after = &rest[start..];
            if let Some(end) = after.find('>') {
                tokens.push(MarkupToken::Tag(after[..=end].to_owned()));
                rest = &after[end + 1..];
            } else {
                push_markup_text(&mut tokens, after);
                break;
            }
        } else {
            push_markup_text(&mut tokens, rest);
            break;
        }
    }
    tokens
}

fn push_markup_text(tokens: &mut Vec<MarkupToken>, text: &str) {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !words.is_empty() {
        tokens.push(MarkupToken::Text(words));
    }
}

fn push_source_line(lines: &mut Vec<String>, indent: usize, text: &str) {
    if lines.len() >= SOURCE_CARD_LINES {
        return;
    }
    let mut line = "  ".repeat(indent.min(8));
    line.push_str(text.trim());
    lines.push(truncate(&line, SOURCE_CARD_WIDTH));
}

fn is_closing_tag(tag: &str) -> bool {
    tag.trim_start().starts_with("</")
}

fn is_matching_close(open: &str, token: &MarkupToken) -> bool {
    let MarkupToken::Tag(close) = token else {
        return false;
    };
    is_closing_tag(close) && tag_name(open).eq_ignore_ascii_case(&tag_name(close))
}

fn is_void_tag(tag: &str) -> bool {
    let name = tag_name(tag);
    name.starts_with('!')
        || name.starts_with('?')
        || tag.trim_end().ends_with("/>")
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "source"
                | "track"
                | "wbr"
        )
}

fn tag_name(tag: &str) -> String {
    let inner = tag
        .trim()
        .trim_start_matches('<')
        .trim_start_matches('/')
        .trim_end_matches('>')
        .trim()
        .trim_end_matches('/')
        .trim();
    inner
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn wrap_plain(text: &str) -> Vec<String> {
    let budget = SOURCE_CARD_LINES * SOURCE_CARD_WIDTH + SOURCE_CARD_WIDTH;
    let sample: String = text.chars().take(budget).collect();
    let mut lines = Vec::new();
    let mut rest = sample.as_str();
    while !rest.is_empty() && lines.len() < SOURCE_CARD_LINES {
        if rest.chars().count() <= SOURCE_CARD_WIDTH {
            lines.push(rest.to_owned());
            break;
        }
        let window: String = rest.chars().take(SOURCE_CARD_WIDTH).collect();
        if let Some(at) = window.rfind([' ', '{', '}', ';', ',', '[', ']']) {
            let kept = window[..at].chars().count();
            if kept >= SOURCE_CARD_WIDTH / 2 {
                let head = window[..at].trim_end();
                if !head.is_empty() {
                    lines.push(head.to_owned());
                }
                rest = rest
                    .char_indices()
                    .nth(kept + 1)
                    .map_or("", |(byte, _)| &rest[byte..])
                    .trim_start();
                continue;
            }
        }
        lines.push(truncate(&window, SOURCE_CARD_WIDTH));
        rest = rest
            .char_indices()
            .nth(SOURCE_CARD_WIDTH)
            .map_or("", |(byte, _)| &rest[byte..])
            .trim_start();
    }
    lines
}

/// A non-empty, single-line title of reasonable length.
pub fn clean_title(title: &str, kind: ArtifactKind) -> String {
    let line = title
        .lines()
        .map(|l| {
            l.trim()
                .trim_start_matches('#')
                .trim()
                .trim_matches(['*', '_', '`'])
                .trim()
        })
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if line.is_empty() {
        format!("Untitled {}", kind.label().to_lowercase())
    } else {
        truncate(line, 60)
    }
}

/// Headers and rows of a Markdown pipe table, or of CSV text.
pub fn parse_markdown_table(text: &str) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    if let Some(table) = markdown_table(text) {
        return Some(table);
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() >= 2 && lines.iter().all(|l| l.contains(',')) {
        let split_csv = |l: &str| {
            l.split(',')
                .map(|c| c.trim().trim_matches('"').to_owned())
                .collect()
        };
        let headers: Vec<String> = split_csv(lines[0]);
        let rows = lines[1..].iter().map(|l| split_csv(l)).collect();
        return Some((headers, rows));
    }
    None
}

/// Headers and rows of a Markdown pipe table only (a header line, then a
/// separator line). CSV text is not one.
fn markdown_table(text: &str) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let header = lines.next().filter(|line| line.contains('|'))?;
    lines.next().filter(|line| is_separator(line))?;
    let rows = lines
        .take_while(|line| line.contains('|'))
        .map(pipe_cells)
        .collect();
    Some((pipe_cells(header), rows))
}

/// The cells of one pipe-table row. `\|` is a pipe inside a cell, not a divider.
fn pipe_cells(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cells.last_mut().expect("starts with one cell").push('|');
        } else if c == '|' {
            cells.push(String::new());
        } else {
            cells.last_mut().expect("starts with one cell").push(c);
        }
    }
    // The pipes that frame the row are not cells.
    if cells.len() > 1 && cells.last().is_some_and(|cell| cell.trim().is_empty()) {
        cells.pop();
    }
    if cells.len() > 1 && cells[0].trim().is_empty() {
        cells.remove(0);
    }
    cells.iter().map(|cell| cell.trim().to_owned()).collect()
}

fn is_separator(line: &str) -> bool {
    line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// One part of a reply that could be kept on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub kind: ArtifactKind,
    pub language: String,
    pub content: String,
    /// Byte range in the reply, for "most of the reply is this block".
    pub span: std::ops::Range<usize>,
}

/// Finds fenced blocks, pipe tables and checklists in a Markdown reply.
pub fn find_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim();
        if let Some(info) = trimmed.strip_prefix("```") {
            let language = info
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
            let mut content = String::new();
            for inner in lines.by_ref() {
                offset += inner.len();
                if inner.trim_start().starts_with("```") {
                    break;
                }
                content.push_str(inner);
            }
            if !content.trim().is_empty() {
                pieces.push(Piece {
                    kind: ArtifactKind::for_language(&language),
                    language,
                    content: content.trim_end().to_owned(),
                    span: start..offset,
                });
            }
            continue;
        }
        let table_start =
            trimmed.starts_with('|') && lines.peek().is_some_and(|next| is_separator(next.trim()));
        let checklist_start = is_task_line(trimmed);
        if table_start || checklist_start {
            let mut content = line.to_owned();
            while let Some(next) = lines.peek() {
                let next_trimmed = next.trim();
                let continues = if table_start {
                    next_trimmed.starts_with('|') || is_separator(next_trimmed)
                } else {
                    is_task_line(next_trimmed)
                };
                if !continues {
                    break;
                }
                offset += next.len();
                content.push_str(next);
                lines.next();
            }
            pieces.push(Piece {
                kind: if table_start {
                    ArtifactKind::Table
                } else {
                    ArtifactKind::Checklist
                },
                language: String::new(),
                content: content.trim_end().to_owned(),
                span: start..offset,
            });
        }
    }
    pieces
}

fn is_task_line(line: &str) -> bool {
    ["- [ ]", "- [x]", "- [X]", "* [ ]", "* [x]"]
        .iter()
        .any(|p| line.starts_with(p))
}

/// The single best artifact for "Save" on a reply: the reply's main block when it
/// is most of the reply, otherwise the whole reply as a document.
pub fn draft_from_reply(text: &str, source: ArtifactSource, fallback_title: &str) -> ArtifactDraft {
    let pieces = find_pieces(text);
    let prose = text.len().max(1);
    if let Some(main) = pieces.iter().max_by_key(|p| p.span.len())
        && main.span.len() * 10 >= prose * 6
    {
        return ArtifactDraft {
            title: title_for(text, main, fallback_title),
            kind: main.kind,
            language: main.language.clone(),
            content: main.content.clone(),
            source,
        };
    }
    let checklist = pieces.iter().any(|p| p.kind == ArtifactKind::Checklist);
    ArtifactDraft {
        title: heading(text).unwrap_or_else(|| fallback_title.to_owned()),
        kind: if checklist {
            ArtifactKind::Checklist
        } else {
            ArtifactKind::Document
        },
        language: String::new(),
        content: text.trim().to_owned(),
        source,
    }
}

/// A draft for one piece (the "Save" button on a code block).
pub fn draft_from_piece(
    language: &str,
    content: &str,
    source: ArtifactSource,
    fallback_title: &str,
) -> ArtifactDraft {
    let kind = ArtifactKind::for_language(language);
    let title = if kind == ArtifactKind::Code && !language.is_empty() {
        format!("{fallback_title} ({language})")
    } else {
        fallback_title.to_owned()
    };
    ArtifactDraft {
        title,
        kind,
        language: language.to_owned(),
        content: content.trim_end().to_owned(),
        source,
    }
}

fn heading(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with('#'))
        .map(|l| l.trim_start_matches('#').trim().to_owned())
        .filter(|l| !l.is_empty())
}

fn title_for(text: &str, piece: &Piece, fallback: &str) -> String {
    if let Some(heading) = heading(text) {
        return heading;
    }
    let lead = text[..piece.span.start].trim();
    let first = lead
        .lines()
        .next_back()
        .unwrap_or_default()
        .trim()
        .trim_end_matches(':');
    if !first.is_empty() && first.chars().count() <= 60 {
        first.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// Stable sorting choices for large libraries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArtifactSort {
    #[default]
    Recent,
    Name,
    Oldest,
}

/// Which artifacts the library page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactFilter {
    pub collection: Option<String>,
    pub favorites_only: bool,
    pub sort: ArtifactSort,
    pub kind: Option<ArtifactKind>,
    pub query: String,
}

/// A request from the UI about artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactCommand {
    Load,
    Organize {
        id: String,
        collection: String,
        pinned: bool,
    },
    /// Mark it OK to train on, or take the mark away.
    SetTrainOk {
        id: String,
        enabled: bool,
    },
    RunProject {
        id: String,
        session_id: String,
    },
    /// Serve a saved web page on this computer until stopped or Sovra closes.
    Deploy {
        id: String,
    },
    StopDeployment {
        id: String,
    },
    Save(ArtifactDraft),
    Edit {
        id: String,
        title: String,
        content: String,
    },
    Delete {
        id: String,
    },
    /// Write the artifact to `path` (chosen by the user in a save dialog).
    Export {
        id: String,
        path: String,
    },
    /// Serve a browser preview over loopback HTTP and open its URL.
    Open {
        id: String,
    },
}

/// A notification from the runtime about artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactEvent {
    Loaded(Vec<Artifact>),
    BuildStatus { id: String, message: Option<String> },
    Deployed { id: String, url: String },
    DeploymentStopped { id: String },
    Saved(Box<Artifact>),
    Deleted { id: String },
    Exported { id: String, path: String },
    Error(String),
}

/// The user's artifact library, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactLibrary {
    pub artifacts: Vec<Artifact>,
    /// Ephemeral browser addresses; never restored after application restart.
    pub deployments: std::collections::BTreeMap<String, String>,
    pub builds: std::collections::BTreeMap<String, String>,
    pub loaded: bool,
    /// The last thing that happened, in plain words, for a status line.
    pub notice: Option<String>,
}

impl ArtifactLibrary {
    pub fn apply(&mut self, event: &ArtifactEvent) {
        match event {
            ArtifactEvent::BuildStatus { id, message } => {
                if let Some(message) = message {
                    self.builds.insert(id.clone(), message.clone());
                } else {
                    self.builds.remove(id);
                }
            }
            ArtifactEvent::Deployed { id, url } => {
                self.deployments.insert(id.clone(), url.clone());
                self.notice = Some(format!("Website running on this computer: {url}"));
            }
            ArtifactEvent::DeploymentStopped { id } => {
                self.deployments.remove(id);
                self.notice =
                    Some("Website stopped. Your saved source is still in Artifacts.".into());
            }
            ArtifactEvent::Loaded(artifacts) => {
                self.artifacts.clone_from(artifacts);
                self.sort();
                self.loaded = true;
            }
            ArtifactEvent::Saved(artifact) => {
                self.notice = Some(format!("Saved “{}” to Artifacts", artifact.title));
                if let Some(existing) = self.artifacts.iter_mut().find(|a| a.id == artifact.id) {
                    *existing = artifact.as_ref().clone();
                } else {
                    self.artifacts.push(artifact.as_ref().clone());
                }
                self.sort();
            }
            ArtifactEvent::Deleted { id } => {
                self.artifacts.retain(|a| a.id != *id);
                self.deployments.remove(id);
                self.notice = Some("Deleted".to_owned());
            }
            ArtifactEvent::Exported { path, .. } => {
                self.notice = Some(format!("Saved a copy to {path}"));
            }
            ArtifactEvent::Error(message) => self.notice = Some(message.clone()),
        }
    }

    fn sort(&mut self) {
        self.artifacts
            .sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
    }

    pub fn get(&self, id: &str) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.id == id)
    }

    pub fn filtered(&self, filter: &ArtifactFilter) -> Vec<&Artifact> {
        let query = crate::text_search::Needle::new(&filter.query);
        let mut found: Vec<_> = self
            .artifacts
            .iter()
            .filter(|a| !filter.favorites_only || a.pinned)
            .filter(|a| {
                filter
                    .collection
                    .as_ref()
                    .is_none_or(|folder| &a.collection == folder)
            })
            .filter(|a| filter.kind.is_none_or(|kind| a.kind == kind))
            .filter(|a| {
                query.is_empty()
                    || query.found_in(&a.collection)
                    || query.found_in(&a.title)
                    || query.found_in(&a.content)
                    || query.found_in(&a.source.author)
            })
            .collect();
        found.sort_by(|a, b| {
            match filter.sort {
                ArtifactSort::Recent => b.updated_at.cmp(&a.updated_at),
                ArtifactSort::Name => crate::text_search::cmp_ignore_case(&a.title, &b.title),
                ArtifactSort::Oldest => a.created_at.cmp(&b.created_at),
            }
            .then(a.id.cmp(&b.id))
        });
        found
    }

    /// Folder names and counts; the empty name represents unfiled work.
    pub fn collections(&self) -> std::collections::BTreeMap<String, usize> {
        let mut counts = std::collections::BTreeMap::new();
        for artifact in &self.artifacts {
            *counts.entry(artifact.collection.clone()).or_default() += 1;
        }
        counts
    }

    /// Kinds present in the library, in filter order, with counts.
    pub fn kind_counts(&self) -> Vec<(ArtifactKind, usize)> {
        KINDS
            .iter()
            .map(|info| {
                (
                    info.kind,
                    self.artifacts
                        .iter()
                        .filter(|a| a.kind == info.kind)
                        .count(),
                )
            })
            .filter(|(_, count)| *count > 0)
            .collect()
    }
}

/// A unique id from the save time and a per-process counter.
pub fn artifact_id(at: Timestamp, sequence: u64) -> String {
    format!("art-{}-{sequence}", at.millis())
}

/// A self-contained page that shows the artifact in a browser: HTML as is, SVG
/// in a page, Mermaid rendered by mermaid.js (fetched from a CDN, so diagrams
/// need internet; the source is shown underneath either way).
pub fn browser_page(artifact: &Artifact) -> String {
    let title = html_escape(&artifact.title);
    match artifact.kind {
        ArtifactKind::Webpage => artifact.content.clone(),
        ArtifactKind::Picture => format!(
            "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
             <body style=\"margin:0;display:grid;place-items:center;min-height:100vh;background:#fff\">{}</body>",
            artifact.content
        ),
        ArtifactKind::Diagram => format!(
            "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
             <body style=\"font-family:system-ui;margin:2rem\"><h1>{title}</h1>\
             <pre class=\"mermaid\">{}</pre>\
             <script type=\"module\">import mermaid from 'https://cdn.jsdelivr.net/npm/mermaid@11.4.1/dist/mermaid.esm.min.mjs';mermaid.initialize({{startOnLoad:true}});</script></body>",
            html_escape(&artifact.content)
        ),
        ArtifactKind::Document
        | ArtifactKind::Checklist
        | ArtifactKind::Table
        | ArtifactKind::Code
        | ArtifactKind::Data
        | ArtifactKind::Note
        | ArtifactKind::Project
        | ArtifactKind::Screen
        | ArtifactKind::Workflow => format!(
            "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
             <body style=\"font-family:system-ui;margin:2rem;max-width:48rem\"><h1>{title}</h1>\
             <pre style=\"white-space:pre-wrap\">{}</pre></body>",
            html_escape(&artifact.content)
        ),
    }
}

pub(crate) fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod version_cap_tests {
    use super::*;

    #[test]
    fn edits_cap_retained_versions_to_newest() {
        let mut artifact = Artifact::from_draft(
            "cap-test".into(),
            ArtifactDraft {
                title: "Doc".into(),
                kind: ArtifactKind::Document,
                language: String::new(),
                content: "v0".into(),
                source: ArtifactSource::default(),
            },
            Timestamp(0),
        );
        for i in 1..=(MAX_ARTIFACT_VERSIONS + 10) {
            artifact.edit(
                "Doc",
                &format!("v{i}"),
                Timestamp(i64::try_from(i).unwrap()),
            );
        }
        assert_eq!(artifact.versions.len(), MAX_ARTIFACT_VERSIONS);
        assert_eq!(artifact.versions[0].content, "v10");
        assert_eq!(
            artifact.versions[MAX_ARTIFACT_VERSIONS - 1].content,
            format!("v{}", MAX_ARTIFACT_VERSIONS + 9)
        );
    }
}
