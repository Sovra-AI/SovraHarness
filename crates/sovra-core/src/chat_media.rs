//! Inline chat media items: recordings, saved artifacts, project documents and
//! chat attachments presented directly in a conversation on desktop or phone.
//!
//! Pure types and helpers only. Items carry opaque, validated references
//! ([`ChatMediaSource`]), never raw filesystem paths.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::artifacts::ArtifactKind;

/// Maximum length (in UTF-8 characters) of an inline card's text excerpt.
pub const MAX_PREVIEW_TEXT_CHARS: usize = 1200;

/// Maximum size (in bytes) for a full-screen text preview loaded into UI memory.
pub const MAX_TEXT_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

/// Maximum size (in bytes) for a full-screen raster image preview loaded into UI memory.
pub const MAX_IMAGE_PREVIEW_BYTES: usize = 8 * 1024 * 1024;

/// How a client renders an inline chat card and its full-screen viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMediaKind {
    Audio,
    Video,
    Image,
    Pdf,
    Document,
    Code,
    Table,
    Webpage,
    Diagram,
    Screen,
    File,
}

impl ChatMediaKind {
    /// Classify a file from its MIME type and filename extension.
    pub fn from_mime_and_name(mime: &str, name: &str) -> Self {
        let mime = mime.trim().to_ascii_lowercase();
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext.trim().to_ascii_lowercase())
            .unwrap_or_default();

        if mime.starts_with("audio/") {
            return Self::Audio;
        }
        if mime.starts_with("video/") {
            return Self::Video;
        }
        if mime == "image/svg+xml" || ext == "svg" {
            return Self::Image;
        }
        if mime.starts_with("image/") {
            return Self::Image;
        }
        if mime == "application/pdf" || ext == "pdf" {
            return Self::Pdf;
        }
        if mime == "text/html" || matches!(ext.as_str(), "html" | "htm") {
            return Self::Webpage;
        }
        if mime == "text/vnd.mermaid" || matches!(ext.as_str(), "mmd" | "mermaid") {
            return Self::Diagram;
        }
        if mime == "text/csv"
            || mime == "text/tab-separated-values"
            || matches!(ext.as_str(), "csv" | "tsv")
        {
            return Self::Table;
        }
        if matches!(
            ext.as_str(),
            "wav" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "flac" | "weba"
        ) {
            return Self::Audio;
        }
        if matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v") {
            return Self::Video;
        }
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "heic" | "heif"
        ) {
            return Self::Image;
        }
        if matches!(
            ext.as_str(),
            "rs" | "py"
                | "js"
                | "ts"
                | "tsx"
                | "jsx"
                | "swift"
                | "kt"
                | "java"
                | "c"
                | "h"
                | "cpp"
                | "hpp"
                | "go"
                | "rb"
                | "sh"
                | "sql"
                | "json"
                | "yaml"
                | "yml"
                | "toml"
                | "xml"
                | "css"
                | "scss"
        ) || matches!(
            mime.as_str(),
            "application/json" | "application/xml" | "text/xml" | "application/javascript"
        ) {
            return Self::Code;
        }
        if mime.starts_with("text/")
            || matches!(
                ext.as_str(),
                "md" | "markdown" | "txt" | "rtf" | "doc" | "docx" | "odt" | "log"
            )
        {
            return Self::Document;
        }
        Self::File
    }

    /// Map a saved artifact kind to its chat media presentation kind.
    pub fn from_artifact_kind(kind: ArtifactKind) -> Self {
        match kind {
            // A saved workflow is read as its steps, never as the form it is saved in.
            ArtifactKind::Document
            | ArtifactKind::Checklist
            | ArtifactKind::Note
            | ArtifactKind::Workflow => Self::Document,
            ArtifactKind::Table => Self::Table,
            ArtifactKind::Code | ArtifactKind::Data => Self::Code,
            ArtifactKind::Diagram => Self::Diagram,
            ArtifactKind::Webpage | ArtifactKind::Project => Self::Webpage,
            ArtifactKind::Picture => Self::Image,
            ArtifactKind::Screen => Self::Screen,
        }
    }

    /// Plain-English label shown on cards and full-screen headers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Image => "Image",
            Self::Pdf => "PDF",
            Self::Document => "Document",
            Self::Code => "Code",
            Self::Table => "Table",
            Self::Webpage => "Webpage",
            Self::Diagram => "Diagram",
            Self::Screen => "Screen",
            Self::File => "File",
        }
    }

    /// Wire string matching serde `rename_all = "snake_case"`.
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Document => "document",
            Self::Code => "code",
            Self::Table => "table",
            Self::Webpage => "webpage",
            Self::Diagram => "diagram",
            Self::Screen => "screen",
            Self::File => "file",
        }
    }
}

/// Opaque, server-verified origin of a chat media item. Never a raw path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatMediaSource {
    Recording {
        project_id: String,
        name: String,
        recorded_at_ms: i64,
    },
    Artifact {
        artifact_id: String,
        artifact_kind: ArtifactKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_at_ms: Option<i64>,
    },
    ProjectSource {
        project_id: String,
        source_id: String,
        updated_at_ms: i64,
    },
    Attachment {
        chat_id: String,
        attachment_id: String,
    },
}

impl ChatMediaSource {
    /// Wire `source_kind` accepted by `DataQuery::Media`.
    pub fn source_kind(&self) -> &'static str {
        match self {
            Self::Recording { .. } => "recording",
            Self::Artifact { .. } => "artifact",
            Self::ProjectSource { .. } => "project_source",
            Self::Attachment { .. } => "attachment",
        }
    }
}

/// A rich inline card attached to a chat message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMediaItem {
    pub id: String,
    pub title: String,
    pub file_name: String,
    pub mime_type: String,
    pub media_kind: ChatMediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_text: Option<String>,
    pub source: ChatMediaSource,
}

impl ChatMediaItem {
    /// Clamp `preview_text` to [`MAX_PREVIEW_TEXT_CHARS`] characters.
    pub fn truncate_preview(text: &str) -> String {
        let mut chars = text.chars();
        let taken: String = chars.by_ref().take(MAX_PREVIEW_TEXT_CHARS).collect();
        if chars.next().is_some() {
            format!("{taken}…")
        } else {
            taken
        }
    }

    /// Construct a lightweight item for a newly saved artifact.
    pub fn from_artifact_saved(
        artifact_id: String,
        title: String,
        artifact_kind: ArtifactKind,
    ) -> Self {
        let info = artifact_kind.info();
        let slug = if title.trim().is_empty() {
            info.label.to_ascii_lowercase()
        } else {
            title
                .trim()
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .trim_matches('-')
                .to_owned()
        };
        let file_name = if slug.is_empty() {
            format!("artifact.{}", info.extension)
        } else {
            format!("{slug}.{}", info.extension)
        };
        Self {
            id: artifact_id.clone(),
            title,
            file_name,
            mime_type: info.mime.to_owned(),
            media_kind: ChatMediaKind::from_artifact_kind(artifact_kind),
            size_bytes: None,
            duration_ms: None,
            language: None,
            preview_text: None,
            source: ChatMediaSource::Artifact {
                artifact_id,
                artifact_kind,
                updated_at_ms: None,
            },
        }
    }
}

/// Summary row returned to agents by [`ChatMediaProvider::list_viewable`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewableItemSummary {
    pub source_kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    pub title: String,
    pub file_name: String,
    pub media_kind: ChatMediaKind,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub detail: String,
}

/// Runtime port that lets ADK tools list and present authorized recordings,
/// artifacts, project documents, and chat attachments without doing IO in `sovra-adk`.
#[async_trait]
pub trait ChatMediaProvider: Send + Sync {
    async fn list_viewable(
        &self,
        session_id: &str,
        kind_filter: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<ViewableItemSummary>, String>;

    async fn resolve_for_chat(
        &self,
        session_id: &str,
        source_kind: &str,
        id: &str,
        scope_id: Option<&str>,
    ) -> Result<ChatMediaItem, String>;
}

/// Parse a bounded header + rows preview from CSV (or TSV when tabs dominate).
pub fn parse_csv_preview(
    text: &str,
    max_rows: usize,
    max_cols: usize,
) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    if max_rows == 0 || max_cols == 0 || text.trim().is_empty() {
        return None;
    }
    let first_line = text.lines().find(|l| !l.trim().is_empty())?;
    let delimiter = if first_line.matches('\t').count() > first_line.matches(',').count() {
        b'\t'
    } else {
        b','
    };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .ok()?
        .iter()
        .take(max_cols)
        .map(str::to_owned)
        .collect();
    if headers.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for record in reader.records().take(max_rows) {
        let Ok(record) = record else {
            break;
        };
        let row: Vec<String> = record.iter().take(max_cols).map(str::to_owned).collect();
        rows.push(row);
    }
    Some((headers, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_mime_types_and_extensions() {
        assert_eq!(
            ChatMediaKind::from_mime_and_name("audio/wav", "call.wav"),
            ChatMediaKind::Audio
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("application/octet-stream", "clip.m4a"),
            ChatMediaKind::Audio
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("video/x-matroska", "screen.mkv"),
            ChatMediaKind::Video
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("application/pdf", "report.bin"),
            ChatMediaKind::Pdf
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("application/octet-stream", "budget.csv"),
            ChatMediaKind::Table
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("image/png", "photo.png"),
            ChatMediaKind::Image
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("text/html", "index.html"),
            ChatMediaKind::Webpage
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("text/plain", "flow.mmd"),
            ChatMediaKind::Diagram
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("application/octet-stream", "main.rs"),
            ChatMediaKind::Code
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("text/markdown", "notes.md"),
            ChatMediaKind::Document
        );
        assert_eq!(
            ChatMediaKind::from_mime_and_name("application/octet-stream", "archive.bin"),
            ChatMediaKind::File
        );
    }

    #[test]
    fn csv_preview_bounds_rows_and_cols_and_detects_tsv() {
        let csv_data = "a,b,c\n1,2,3\n4,5,6\n7,8,9\n";
        let (headers, rows) = parse_csv_preview(csv_data, 2, 2).unwrap();
        assert_eq!(headers, vec!["a", "b"]);
        assert_eq!(rows, vec![vec!["1", "2"], vec!["4", "5"]]);

        let tsv_data = "name\tscore\nAda\t10\n";
        let (headers, rows) = parse_csv_preview(tsv_data, 5, 5).unwrap();
        assert_eq!(headers, vec!["name", "score"]);
        assert_eq!(rows, vec![vec!["Ada", "10"]]);
        assert!(parse_csv_preview("", 5, 5).is_none());
    }

    #[test]
    fn truncate_preview_respects_char_boundaries() {
        let text = format!("{}😀", "x".repeat(MAX_PREVIEW_TEXT_CHARS));
        let clipped = ChatMediaItem::truncate_preview(&text);
        assert!(clipped.ends_with('…'));
        assert_eq!(clipped.chars().count(), MAX_PREVIEW_TEXT_CHARS + 1);
    }
}
