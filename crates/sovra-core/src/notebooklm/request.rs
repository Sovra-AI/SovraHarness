//! Typed requests and pure validation rules for both official `NotebookLM` APIs.

use serde::{Deserialize, Serialize};

use super::{NotebookLmError, NotebookLmMode};

/// Official maximum display name / title length (Personal API limit).
pub const MAX_DISPLAY_NAME_CHARS: usize = 500;
/// Official maximum inline `textContent` size (1 MB).
pub const MAX_INLINE_TEXT_BYTES: usize = 1_048_576;
/// Official maximum REST file upload size (200 MiB).
pub const MAX_UPLOAD_BYTES: u64 = 200 * 1024 * 1024;
/// Official Personal API default and maximum `pageSize`.
pub const DEFAULT_PAGE_SIZE_PERSONAL: u32 = 50;
pub const MAX_PAGE_SIZE_PERSONAL: u32 = 100;
/// Official Enterprise API maximum `pageSize` on `listRecentlyViewed`.
pub const MAX_PAGE_SIZE_ENTERPRISE: u32 = 500;
/// Maximum items per batch delete or share request.
pub const MAX_BATCH_ITEMS: usize = 50;

/// Verified upload MIME allowlist from Google's Personal Gemini Notebook API documentation.
/// Note: any `audio/*` MIME type is also accepted by [`is_supported_upload_mime`].
pub const SUPPORTED_UPLOAD_MIME_TYPES: [&str; 27] = [
    "application/pdf",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.oasis.opendocument.text",
    "application/epub+zip",
    "application/rtf",
    "text/rtf",
    "application/x-hwp",
    "application/vnd.hancom.hwp",
    "text/csv",
    "text/plain",
    "text/markdown",
    "application/x-ogg",
    "video/3gpp",
    "video/3gpp2",
    "image/avif",
    "image/bmp",
    "image/gif",
    "image/heic",
    "image/heif",
    "image/jp2",
    "image/jpeg",
    "image/png",
    "image/tiff",
    "image/vnd.microsoft.icon",
    "image/webp",
    "image/x-icon",
];

/// Enterprise `notebooks:share` role values (`accountAndRoles[].role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    Owner,
    Writer,
    Reader,
    NotShared,
}

impl ProjectRole {
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Owner => "PROJECT_ROLE_OWNER",
            Self::Writer => "PROJECT_ROLE_WRITER",
            Self::Reader => "PROJECT_ROLE_READER",
            Self::NotShared => "PROJECT_ROLE_NOT_SHARED",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::Writer => "Editor",
            Self::Reader => "Viewer",
            Self::NotShared => "Remove access",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, NotebookLmError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "owner" | "project_role_owner" => Ok(Self::Owner),
            "writer" | "editor" | "project_role_writer" => Ok(Self::Writer),
            "reader" | "viewer" | "project_role_reader" => Ok(Self::Reader),
            "not_shared" | "remove" | "project_role_not_shared" => Ok(Self::NotShared),
            other => Err(NotebookLmError::InvalidInput(format!(
                "Unknown sharing role \"{other}\". Choose owner, writer, reader or not_shared."
            ))),
        }
    }
}

/// One recipient in an Enterprise `notebooks:share` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareEntry {
    pub email: String,
    pub role: ProjectRole,
}

/// Whether a `NotebookLM` request only reads, adds/modifies, or requires an explicit Allow card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotebookLmImpact {
    Reads,
    Adds,
    NeedsYourOk,
}

/// Every official Personal `v1` and Enterprise `v1alpha` `NotebookLM` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookLmRequest {
    // Shared across Personal v1 and Enterprise v1alpha
    ListNotebooks {
        page_size: Option<u32>,
        page_token: Option<String>,
        /// Personal only (`filter=notebook.is_owner = true|false`).
        owned_only: Option<bool>,
    },
    GetNotebook {
        notebook_id: String,
    },
    CreateNotebook {
        title: String,
    },
    /// Personal `v1` only (`PATCH ?updateMask=displayName`).
    RenameNotebook {
        notebook_id: String,
        title: String,
    },
    /// Personal `v1` only (`GET /v1/{parent}/sources`).
    ListSources {
        notebook_id: String,
        page_size: Option<u32>,
        page_token: Option<String>,
    },
    GetSource {
        notebook_id: String,
        source_id: String,
    },
    AddWebSource {
        notebook_id: String,
        display_name: String,
        url: String,
    },
    AddTextSource {
        notebook_id: String,
        display_name: String,
        content: String,
        mime_type: String,
    },
    /// Local file upload: Personal media/multipart/resumable; Enterprise raw `sources:uploadFile`.
    UploadFileSource {
        notebook_id: String,
        display_name: String,
        mime_type: String,
        local_path: String,
    },

    // Enterprise v1alpha only
    BatchDeleteNotebooks {
        notebook_ids: Vec<String>,
    },
    ShareNotebook {
        notebook_id: String,
        entries: Vec<ShareEntry>,
        notify_via_email: bool,
    },
    AddDriveSource {
        notebook_id: String,
        display_name: String,
        document_id: String,
        mime_type: String,
    },
    AddYouTubeSource {
        notebook_id: String,
        url: String,
    },
    BatchDeleteSources {
        notebook_id: String,
        source_ids: Vec<String>,
    },
    CreateAudioOverview {
        notebook_id: String,
        source_ids: Vec<String>,
        episode_focus: Option<String>,
        language_code: Option<String>,
    },
    DeleteAudioOverview {
        notebook_id: String,
        audio_overview_id: String,
    },
    /// Enterprise `notebooks:interactSources`.
    InteractSources {
        notebook_id: String,
        user_query: String,
    },
}

impl NotebookLmRequest {
    pub const fn impact(&self) -> NotebookLmImpact {
        match self {
            Self::ListNotebooks { .. }
            | Self::GetNotebook { .. }
            | Self::ListSources { .. }
            | Self::GetSource { .. }
            | Self::InteractSources { .. } => NotebookLmImpact::Reads,
            Self::CreateNotebook { .. }
            | Self::RenameNotebook { .. }
            | Self::AddWebSource { .. }
            | Self::AddTextSource { .. }
            | Self::AddDriveSource { .. }
            | Self::AddYouTubeSource { .. }
            | Self::CreateAudioOverview { .. } => NotebookLmImpact::Adds,
            Self::UploadFileSource { .. }
            | Self::BatchDeleteNotebooks { .. }
            | Self::ShareNotebook { .. }
            | Self::BatchDeleteSources { .. }
            | Self::DeleteAudioOverview { .. } => NotebookLmImpact::NeedsYourOk,
        }
    }

    pub const fn is_read_only(&self) -> bool {
        matches!(self.impact(), NotebookLmImpact::Reads)
    }

    /// The address of the web page or video that Google fetches for this.
    pub fn page_to_fetch(&self) -> Option<&str> {
        match self {
            Self::AddWebSource { url, .. } | Self::AddYouTubeSource { url, .. } => Some(url),
            Self::ListNotebooks { .. }
            | Self::GetNotebook { .. }
            | Self::CreateNotebook { .. }
            | Self::RenameNotebook { .. }
            | Self::ListSources { .. }
            | Self::GetSource { .. }
            | Self::AddTextSource { .. }
            | Self::UploadFileSource { .. }
            | Self::BatchDeleteNotebooks { .. }
            | Self::ShareNotebook { .. }
            | Self::AddDriveSource { .. }
            | Self::BatchDeleteSources { .. }
            | Self::CreateAudioOverview { .. }
            | Self::DeleteAudioOverview { .. }
            | Self::InteractSources { .. } => None,
        }
    }

    /// Validates both mode compatibility and pure field rules before any network call.
    pub fn validate(&self, mode: NotebookLmMode) -> Result<(), NotebookLmError> {
        validate_mode_support(self, mode)?;
        match self {
            Self::ListNotebooks { .. } => Ok(()),
            Self::GetNotebook { notebook_id } | Self::ListSources { notebook_id, .. } => {
                validate_safe_id(notebook_id, "notebook ID")
            }
            Self::CreateNotebook { title } => validate_display_name(title, "notebook title"),
            Self::RenameNotebook { notebook_id, title } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_display_name(title, "notebook title")
            }
            Self::GetSource {
                notebook_id,
                source_id,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_safe_id(source_id, "source ID")
            }
            Self::AddWebSource {
                notebook_id,
                display_name,
                url,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_display_name(display_name, "source name")?;
                validate_https_url(url, mode)
            }
            Self::AddTextSource {
                notebook_id,
                display_name,
                content,
                mime_type,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_display_name(display_name, "source name")?;
                validate_text_content(content, mime_type)
            }
            Self::UploadFileSource {
                notebook_id,
                display_name,
                mime_type,
                local_path,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_display_name(display_name, "source name")?;
                validate_upload_mime(mime_type)?;
                if local_path.trim().is_empty() || local_path.chars().any(char::is_control) {
                    return Err(NotebookLmError::InvalidInput(
                        "Choose a valid local file path to upload.".into(),
                    ));
                }
                Ok(())
            }
            Self::BatchDeleteNotebooks { notebook_ids } => {
                validate_batch(notebook_ids, "notebook ID")
            }
            Self::ShareNotebook {
                notebook_id,
                entries,
                ..
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                if entries.is_empty() || entries.len() > MAX_BATCH_ITEMS {
                    return Err(NotebookLmError::InvalidInput(format!(
                        "Specify between 1 and {MAX_BATCH_ITEMS} people to share with."
                    )));
                }
                for entry in entries {
                    validate_email(&entry.email)?;
                }
                Ok(())
            }
            Self::AddDriveSource {
                notebook_id,
                display_name,
                document_id,
                mime_type,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_display_name(display_name, "source name")?;
                validate_safe_id(document_id, "Google Drive document ID")?;
                if mime_type.trim().is_empty() || mime_type.chars().any(char::is_control) {
                    return Err(NotebookLmError::InvalidInput(
                        "Provide the Google Drive file's MIME type.".into(),
                    ));
                }
                Ok(())
            }
            Self::AddYouTubeSource { notebook_id, url } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_youtube_url(url)
            }
            Self::BatchDeleteSources {
                notebook_id,
                source_ids,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_batch(source_ids, "source ID")
            }
            Self::CreateAudioOverview {
                notebook_id,
                source_ids,
                episode_focus,
                language_code,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                for id in source_ids {
                    validate_safe_id(id, "source ID")?;
                }
                if let Some(focus) = episode_focus
                    && (focus.chars().count() > 2000 || focus.chars().any(|c| c == '\0'))
                {
                    return Err(NotebookLmError::InvalidInput(
                        "Episode focus must be under 2,000 characters.".into(),
                    ));
                }
                if let Some(lang) = language_code
                    && !lang.trim().is_empty()
                    && (lang.len() > 32
                        || !lang
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
                {
                    return Err(NotebookLmError::InvalidInput(
                        "Language code should look like \"en\" or \"en-US\".".into(),
                    ));
                }
                Ok(())
            }
            Self::DeleteAudioOverview {
                notebook_id,
                audio_overview_id,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                validate_safe_id(audio_overview_id, "audio overview ID")
            }
            Self::InteractSources {
                notebook_id,
                user_query,
            } => {
                validate_safe_id(notebook_id, "notebook ID")?;
                if user_query.trim().is_empty() {
                    return Err(NotebookLmError::InvalidInput(
                        "Enter a question to ask the notebook's sources.".into(),
                    ));
                }
                if user_query.len() > MAX_INLINE_TEXT_BYTES {
                    return Err(NotebookLmError::InvalidInput(
                        "Question exceeds the maximum length.".into(),
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Checks whether the connected API mode officially supports `request`.
pub fn validate_mode_support(
    request: &NotebookLmRequest,
    mode: NotebookLmMode,
) -> Result<(), NotebookLmError> {
    match (mode, request) {
        (NotebookLmMode::Personal,
NotebookLmRequest::BatchDeleteNotebooks { .. } |
NotebookLmRequest::BatchDeleteSources { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Deleting notebooks or sources isn't available in Google's Personal Gemini Notebook API preview. Switch to Enterprise mode or delete it in notebooklm.google.com.".into(),
            ))
        }
        (NotebookLmMode::Personal, NotebookLmRequest::ShareNotebook { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Sharing notebooks via API requires NotebookLM Enterprise mode.".into(),
            ))
        }
        (NotebookLmMode::Personal, NotebookLmRequest::AddDriveSource { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Adding Google Drive sources directly requires NotebookLM Enterprise mode. Download the file and upload it instead.".into(),
            ))
        }
        (NotebookLmMode::Personal, NotebookLmRequest::AddYouTubeSource { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Use AddWebSource with the YouTube URL in Personal mode (public videos with captions).".into(),
            ))
        }
        (
            NotebookLmMode::Personal,
            NotebookLmRequest::CreateAudioOverview { .. }
            | NotebookLmRequest::DeleteAudioOverview { .. },
        ) => Err(NotebookLmError::NotAllowed(
            "Audio Overviews aren't available in Google's Personal Gemini Notebook API preview. Switch to Enterprise mode or use notebooklm.google.com.".into(),
        )),
        (NotebookLmMode::Personal, NotebookLmRequest::InteractSources { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Asking questions across notebook sources via API isn't available in Personal Gemini Notebook API preview. Switch to Enterprise mode or use notebooklm.google.com.".into(),
            ))
        }
        (NotebookLmMode::Enterprise, NotebookLmRequest::RenameNotebook { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Renaming notebooks via API is only defined in Personal Gemini Notebook API v1.".into(),
            ))
        }
        (NotebookLmMode::Enterprise, NotebookLmRequest::ListSources { .. }) => {
            Err(NotebookLmError::NotAllowed(
                "Listing sources directly isn't exposed on Enterprise Discovery Engine v1alpha; call get_notebook to inspect its sources.".into(),
            ))
        }
        _ => Ok(()),
    }
}

/// Clamps `page_size` to the official limit for `mode`.
pub fn default_page_size(requested: Option<u32>, mode: NotebookLmMode) -> u32 {
    match mode {
        NotebookLmMode::Personal => requested
            .unwrap_or(DEFAULT_PAGE_SIZE_PERSONAL)
            .clamp(1, MAX_PAGE_SIZE_PERSONAL),
        NotebookLmMode::Enterprise => requested
            .unwrap_or(DEFAULT_PAGE_SIZE_PERSONAL)
            .clamp(1, MAX_PAGE_SIZE_ENTERPRISE),
    }
}

/// Validates a Google Cloud project ID or project number.
pub fn validate_project_id(raw: &str) -> Result<(), NotebookLmError> {
    let project = raw.trim();
    if project.is_empty() {
        return Err(NotebookLmError::InvalidInput(
            "Enter your Google Cloud project ID (or project number for Enterprise).".into(),
        ));
    }
    if !(4..=63).contains(&project.len())
        || !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || project.starts_with('-')
        || project.ends_with('-')
    {
        return Err(NotebookLmError::InvalidInput(
            "A Google Cloud project ID or number uses 4–63 letters, digits or hyphens.".into(),
        ));
    }
    Ok(())
}

/// Validates a notebook, source, document, or audio overview identifier against path traversal.
pub fn validate_safe_id(raw: &str, label: &str) -> Result<(), NotebookLmError> {
    let id = raw.trim();
    if id.is_empty()
        || id.len() > 256
        || id.contains("..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(NotebookLmError::InvalidInput(format!(
            "Invalid {label}. Use only letters, digits, hyphens, underscores or single dots."
        )));
    }
    Ok(())
}

fn validate_batch(ids: &[String], label: &str) -> Result<(), NotebookLmError> {
    if ids.is_empty() || ids.len() > MAX_BATCH_ITEMS {
        return Err(NotebookLmError::InvalidInput(format!(
            "Specify between 1 and {MAX_BATCH_ITEMS} {label}s."
        )));
    }
    for id in ids {
        validate_safe_id(id, label)?;
    }
    Ok(())
}

pub fn validate_display_name(raw: &str, label: &str) -> Result<(), NotebookLmError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NotebookLmError::InvalidInput(format!("Provide a {label}.")));
    }
    if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err(NotebookLmError::InvalidInput(format!(
            "The {label} must be {MAX_DISPLAY_NAME_CHARS} characters or fewer."
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(NotebookLmError::InvalidInput(format!(
            "The {label} cannot contain control characters."
        )));
    }
    Ok(())
}

pub fn validate_email(raw: &str) -> Result<(), NotebookLmError> {
    let email = raw.trim();
    let Some((local, domain)) = email.split_once('@') else {
        return Err(NotebookLmError::InvalidInput(format!(
            "\"{email}\" is not a valid email address."
        )));
    };
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || email.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(NotebookLmError::InvalidInput(format!(
            "\"{email}\" is not a valid email address."
        )));
    }
    Ok(())
}

/// Validates an `https://` URL and blocks Google Drive/Docs links in Personal `webContent`.
pub fn validate_https_url(raw: &str, mode: NotebookLmMode) -> Result<(), NotebookLmError> {
    let url = raw.trim();
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(NotebookLmError::InvalidInput(
            "Only public https:// addresses can be added as web sources.".into(),
        ));
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(NotebookLmError::InvalidInput(
            "The web address cannot contain spaces or control characters.".into(),
        ));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(NotebookLmError::InvalidInput(
            "Enter a valid public https:// web address.".into(),
        ));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if mode == NotebookLmMode::Personal
        && matches!(host.as_str(), "drive.google.com" | "docs.google.com")
    {
        return Err(NotebookLmError::InvalidInput(
            "Personal Gemini Notebook API rejects Google Drive and Docs links as web sources. Download the file and upload it, or switch to Enterprise mode.".into(),
        ));
    }
    Ok(())
}

pub fn validate_youtube_url(raw: &str) -> Result<(), NotebookLmError> {
    let url = raw.trim();
    validate_https_url(url, NotebookLmMode::Enterprise)?;
    let rest = url.strip_prefix("https://").unwrap_or("");
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be"
    ) {
        return Err(NotebookLmError::InvalidInput(
            "Provide a valid https://youtube.com or https://youtu.be video address.".into(),
        ));
    }
    Ok(())
}

pub fn validate_text_content(content: &str, mime_type: &str) -> Result<(), NotebookLmError> {
    if content.trim().is_empty() {
        return Err(NotebookLmError::InvalidInput(
            "Text source content cannot be empty.".into(),
        ));
    }
    if content.len() > MAX_INLINE_TEXT_BYTES {
        return Err(NotebookLmError::InvalidInput(
            "Inline text sources are limited to 1 MB. Upload a larger file instead.".into(),
        ));
    }
    let mime = mime_type.trim().to_ascii_lowercase();
    if !matches!(mime.as_str(), "" | "text/plain" | "text/markdown") {
        return Err(NotebookLmError::InvalidInput(
            "Inline text sources only accept text/plain or text/markdown.".into(),
        ));
    }
    Ok(())
}

/// Returns true for every MIME type accepted by Google's `NotebookLM` upload endpoint.
pub fn is_supported_upload_mime(mime_type: &str) -> bool {
    let normalized = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    normalized.starts_with("audio/") || SUPPORTED_UPLOAD_MIME_TYPES.contains(&normalized.as_str())
}

pub fn validate_upload_mime(mime_type: &str) -> Result<(), NotebookLmError> {
    if is_supported_upload_mime(mime_type) {
        Ok(())
    } else {
        Err(NotebookLmError::InvalidInput(format!(
            "Unsupported NotebookLM file type \"{mime_type}\". Use PDF, DOCX, PPTX, ODT, EPUB, RTF, CSV, plain text, Markdown, audio, 3GPP video, or a supported image format."
        )))
    }
}
