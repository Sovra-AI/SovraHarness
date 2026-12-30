//! Shared chat-media helpers, authorization checks, and the runtime
//! [`ChatMediaProvider`] adapter used by ADK tools and `Command::PresentInChat`.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use sovra_core::MemoryStore;
use sovra_core::artifacts::{Artifact, ArtifactKind, CODE_PREVIEW_MESSAGE};
use sovra_core::chat_media::{
    ChatMediaItem, ChatMediaKind, ChatMediaProvider, ChatMediaSource, ViewableItemSummary,
};
use sovra_core::files::FileStore;
use sovra_core::media_playback::AudioPlaybackDevice;
use sovra_core::projects::{ProjectBook, SavedRecording, SourceKind};
use sovra_core::remote_control::data::library as phone_library;

use crate::artifacts::ArtifactRuntime;
use crate::projects::Meetings;

/// Hard size cap for streaming/reading a linked project source file.
pub(crate) const MAX_PROJECT_SOURCE_BYTES: u64 = 50 * 1024 * 1024;
/// Maximum raw decoded size accepted for an embedded PNG code preview.
pub(crate) const MAX_DECODED_PREVIEW_PNG_BYTES: usize = 8 * 1024 * 1024;

/// Decode embedded PNG bytes from a `CODE_PREVIEW_MESSAGE` SVG picture artifact.
pub(crate) fn decode_preview_png(item: &Artifact) -> Option<Vec<u8>> {
    if item.kind != ArtifactKind::Picture || item.source.message_id != CODE_PREVIEW_MESSAGE {
        return None;
    }
    let encoded = item
        .content
        .split_once("href=\"data:image/png;base64,")?
        .1
        .strip_suffix("\"/></svg>")?;
    // Bound encoded input before allocating the decoded buffer.
    if encoded.len() > MAX_DECODED_PREVIEW_PNG_BYTES * 2 {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.as_bytes())
        .ok()?;
    if decoded.len() > MAX_DECODED_PREVIEW_PNG_BYTES || !decoded.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    Some(decoded)
}

/// Open a regular file without following symlinks and enforce a hard byte cap.
pub(crate) fn open_regular_nofollow(path: &Path, max_bytes: u64) -> Result<(File, u64), String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits());
    }
    let file = options
        .open(path)
        .map_err(|_| "This file could not be opened. Check that it still exists.".to_owned())?;
    let meta = file
        .metadata()
        .map_err(|_| "This file could not be inspected.".to_owned())?;
    if !meta.is_file() {
        return Err("Only regular files can be opened here.".into());
    }
    if meta.len() > max_bytes {
        return Err("This file is too large to stream here.".into());
    }
    Ok((file, meta.len()))
}

/// Read at most `max_bytes` from `file` starting at `offset` using `seek` + `take`.
pub(crate) fn read_file_chunk(
    file: &mut File,
    total_len: u64,
    offset: usize,
    max_bytes: usize,
) -> Result<(Vec<u8>, Option<usize>), String> {
    let start = offset as u64;
    if start > total_len {
        return Err("Requested file offset is out of range.".into());
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|_| "Could not seek in this file.".to_owned())?;
    let remaining = total_len - start;
    let take_len = remaining.min(max_bytes as u64);
    let mut bytes = Vec::with_capacity(usize::try_from(take_len).unwrap_or(0));
    file.take(take_len)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read this file.".to_owned())?;
    let next_offset = start.saturating_add(bytes.len() as u64);
    let next = (next_offset < total_len)
        .then(|| usize::try_from(next_offset).ok())
        .flatten();
    Ok((bytes, next))
}

/// Read a small prefix from `file` for magic-byte MIME verification, then rewind.
pub(crate) fn sniff_prefix(file: &mut File, max_bytes: usize) -> Vec<u8> {
    let mut buf = vec![0u8; max_bytes];
    let _ = file.seek(SeekFrom::Start(0));
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    let _ = file.seek(SeekFrom::Start(0));
    buf
}

/// Derive a safe MIME type from magic bytes and filename extension.
pub(crate) fn verify_mime(file_name: &str, prefix: &[u8]) -> String {
    if prefix.len() >= 12 && prefix.starts_with(b"RIFF") && &prefix[8..12] == b"WAVE" {
        return "audio/wav".into();
    }
    if prefix.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return "video/x-matroska".into();
    }
    if prefix.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png".into();
    }
    if prefix.starts_with(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg".into();
    }
    if prefix.len() >= 12 && prefix.starts_with(b"RIFF") && &prefix[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    if prefix.starts_with(b"GIF87a") || prefix.starts_with(b"GIF89a") {
        return "image/gif".into();
    }
    if prefix.starts_with(b"%PDF-") {
        return "application/pdf".into();
    }
    if prefix.starts_with(b"ID3")
        || (prefix.len() >= 2 && prefix[0] == 0xff && prefix[1] & 0xe0 == 0xe0)
    {
        return "audio/mpeg".into();
    }
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "md" | "markdown" => "text/markdown",
        "mmd" | "mermaid" => "text/vnd.mermaid",
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "swift" | "kt" | "java" | "c" | "h" | "cpp"
        | "hpp" | "go" | "rb" | "sh" | "sql" | "css" | "scss" | "txt" | "log" => "text/plain",
        _ => "application/octet-stream",
    }
    .to_owned()
}

/// Pure, bounded WAV header duration parser on an already-opened file.
/// Reads only RIFF/fmt/data chunk headers (O(1) memory, skips payload).
pub(crate) fn wav_duration_from_file(file: &mut File) -> Option<u64> {
    let total_len = file.metadata().ok()?.len();
    if !(44..=sovra_core::projects::MAX_RECORDING_BYTES).contains(&total_len) {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let mut offset = 12u64;
    let mut byte_rate: Option<u64> = None;
    let mut data_bytes: Option<u64> = None;
    for _ in 0..64 {
        if offset.saturating_add(8) > total_len {
            break;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut chunk_hdr = [0u8; 8];
        file.read_exact(&mut chunk_hdr).ok()?;
        let kind = &chunk_hdr[0..4];
        let size = u64::from(u32::from_le_bytes([
            chunk_hdr[4],
            chunk_hdr[5],
            chunk_hdr[6],
            chunk_hdr[7],
        ]));
        let body_start = offset.saturating_add(8);
        if kind == b"fmt " && size >= 16 {
            let mut fmt = [0u8; 16];
            file.read_exact(&mut fmt).ok()?;
            let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let br = u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            // PCM (1), IEEE float (3), or WAVE_FORMAT_EXTENSIBLE (0xFFFE).
            if matches!(audio_format, 1 | 3 | 0xfffe)
                && (1..=2).contains(&channels)
                && (8_000..=192_000).contains(&sample_rate)
                && matches!(bits, 8 | 16 | 24 | 32)
                && br > 0
            {
                byte_rate = Some(u64::from(br));
            } else {
                return None;
            }
        } else if kind == b"data" {
            let clamped = size.min(total_len.saturating_sub(body_start));
            data_bytes = Some(clamped);
            if byte_rate.is_some() {
                break;
            }
        }
        let padded = size.saturating_add(size & 1);
        offset = body_start.saturating_add(padded);
    }
    let _ = file.seek(SeekFrom::Start(0));
    let br = byte_rate?;
    let bytes = data_bytes?;
    bytes.checked_mul(1_000).map(|ms| ms / br)
}

/// Optional WAV duration using the desktop playback device if available,
/// falling back to the pure header parser.
pub(crate) fn wav_duration_ms(
    playback: Option<&Arc<dyn AudioPlaybackDevice>>,
    path: &Path,
    file: &mut File,
) -> Option<u64> {
    if let Some(device) = playback
        && let Some(ms) = device.wav_duration_ms(path)
    {
        return Some(ms);
    }
    wav_duration_from_file(file)
}

/// Derive a display language tag for code files from extension.
pub(crate) fn language_from_name(name: &str) -> Option<String> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    let lang = match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" => "javascript",
        "ts" => "typescript",
        "tsx" => "tsx",
        "jsx" => "jsx",
        "swift" => "swift",
        "kt" => "kotlin",
        "java" => "java",
        "c" | "h" => "c",
        "cpp" | "hpp" => "cpp",
        "go" => "go",
        "rb" => "ruby",
        "sh" => "bash",
        "sql" => "sql",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "html" | "htm" => "html",
        "css" | "scss" => "css",
        "md" | "markdown" => "markdown",
        "csv" => "csv",
        "mmd" | "mermaid" => "mermaid",
        _ => return None,
    };
    Some(lang.to_owned())
}

/// A saved workflow as chats and phones show it: the name of a text file and
/// the lines of its steps. `None` for anything else.
pub(crate) fn workflow_as_text(
    artifacts: &ArtifactRuntime,
    item: &Artifact,
) -> Option<(String, String)> {
    let steps = artifacts.as_steps(item)?;
    let name = item.file_name();
    let name = name
        .strip_suffix(item.kind.info().extension)
        .map_or_else(|| "workflow.md".to_owned(), |stem| format!("{stem}md"));
    Some((name, steps))
}

/// Read the `preview_text` excerpt for a text-like artifact or note.
fn artifact_preview_text(artifacts: &ArtifactRuntime, item: &Artifact) -> Option<String> {
    match item.kind {
        ArtifactKind::Workflow => artifacts
            .as_steps(item)
            .map(|steps| ChatMediaItem::truncate_preview(&steps)),
        ArtifactKind::Picture if decode_preview_png(item).is_some() => None,
        ArtifactKind::Screen => {
            let summary = sovra_core::screens::summary_of(&item.content);
            (!summary.trim().is_empty()).then(|| ChatMediaItem::truncate_preview(&summary))
        }
        ArtifactKind::Table => {
            let exported = item.export_text();
            (!exported.trim().is_empty()).then(|| ChatMediaItem::truncate_preview(&exported))
        }
        _ => (!item.content.trim().is_empty())
            .then(|| ChatMediaItem::truncate_preview(&item.content)),
    }
}

/// Maximum live (not-yet-persisted) attachments tracked per chat.
const MAX_LIVE_ATTACHMENTS_PER_CHAT: usize = 64;
/// Maximum chats retained in [`LiveChatAttachments`].
const MAX_LIVE_ATTACHMENT_CHATS: usize = 32;

type LiveAttachmentList = Vec<(String, Vec<sovra_core::files::Attachment>)>;

/// Bounded in-memory index of managed attachments emitted during an active turn
/// (such as Chrome step screenshots) before `SaveChatThread` persists the message.
#[derive(Clone, Default)]
pub(crate) struct LiveChatAttachments(Arc<std::sync::RwLock<LiveAttachmentList>>);

impl LiveChatAttachments {
    pub(crate) fn insert(&self, chat_id: &str, attachment: sovra_core::files::Attachment) {
        let mut guard = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, list)) = guard.iter_mut().find(|(id, _)| id == chat_id) {
            if let Some(existing) = list.iter_mut().find(|a| a.id == attachment.id) {
                *existing = attachment;
            } else {
                if list.len() >= MAX_LIVE_ATTACHMENTS_PER_CHAT {
                    list.remove(0);
                }
                list.push(attachment);
            }
            return;
        }
        if guard.len() >= MAX_LIVE_ATTACHMENT_CHATS {
            guard.remove(0);
        }
        guard.push((chat_id.to_owned(), vec![attachment]));
    }

    pub(crate) fn get(
        &self,
        chat_id: &str,
        attachment_id: &str,
    ) -> Option<sovra_core::files::Attachment> {
        let guard = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .iter()
            .find(|(id, _)| id == chat_id)
            .and_then(|(_, list)| list.iter().find(|a| a.id == attachment_id).cloned())
    }

    pub(crate) fn remove_chat(&self, chat_id: &str) {
        let mut guard = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.retain(|(id, _)| id != chat_id);
    }
}

pub(crate) enum ResolvedChatAttachment {
    Attachment(sovra_core::files::Attachment),
    MediaWidget(ChatMediaItem),
}

/// Authorize a chat attachment from persisted `message.attachments`, persisted
/// `AgUiWidget::MediaItem` cards referencing `ChatMediaSource::Attachment`, or
/// live in-flight turn attachments (never allowing inactive/deleted chats).
pub(crate) async fn resolve_chat_attachment(
    chat_id: &str,
    attachment_id: &str,
    memory: Option<&Arc<dyn MemoryStore>>,
    live: Option<&LiveChatAttachments>,
) -> Result<ResolvedChatAttachment, String> {
    if let Some(memory) = memory
        && let Some(thread) = memory
            .chat_thread(chat_id)
            .await
            .map_err(|_| "Could not verify this attachment.".to_owned())?
    {
        if !thread.is_active() {
            return Err("This conversation is no longer available.".into());
        }
        if let Some(att) = thread
            .messages
            .iter()
            .flat_map(|m| &m.attachments)
            .find(|a| a.id == attachment_id)
        {
            return Ok(ResolvedChatAttachment::Attachment(att.clone()));
        }
        if let Some(item) = thread
            .messages
            .iter()
            .flat_map(|m| &m.widgets)
            .find_map(|w| match w {
                sovra_core::AgUiWidget::MediaItem(item) => match &item.source {
                    ChatMediaSource::Attachment {
                        chat_id: c,
                        attachment_id: a,
                    } if c == chat_id && a == attachment_id => Some(item),
                    _ => None,
                },
                _ => None,
            })
        {
            return Ok(ResolvedChatAttachment::MediaWidget(item.clone()));
        }
    }
    if let Some(att) = live.and_then(|cache| cache.get(chat_id, attachment_id)) {
        return Ok(ResolvedChatAttachment::Attachment(att));
    }
    Err("This attachment is not available in this chat.".into())
}

/// Validate that a `ChatMediaItem` referenced by `Command::PresentInChat` points
/// to an authorized, existing item in `session_id`'s scope.
pub(crate) async fn validate_present_in_chat(
    session_id: &str,
    item: &ChatMediaItem,
    meetings: Option<&Meetings>,
    artifacts: Option<&ArtifactRuntime>,
    memory: Option<&Arc<dyn MemoryStore>>,
    live_attachments: Option<&LiveChatAttachments>,
    playback: Option<&Arc<dyn AudioPlaybackDevice>>,
) -> Result<ChatMediaItem, String> {
    match &item.source {
        ChatMediaSource::Recording {
            project_id,
            name,
            recorded_at_ms,
        } => {
            let meetings = meetings.ok_or("Projects are unavailable on this computer.")?;
            let book = meetings.book().await?;
            let project = book
                .get(project_id)
                .filter(|p| p.is_active())
                .ok_or("This project is no longer available.")?;
            if let Some(chat_project) = book.of_chat(session_id)
                && chat_project.id != project.id
            {
                return Err("This recording belongs to a different project.".into());
            }
            let (source, parsed_ts) =
                SavedRecording::parse_name(name).ok_or("This recording reference is invalid.")?;
            if parsed_ts.0 != *recorded_at_ms {
                return Err("This recording changed. Refresh and try again.".into());
            }
            let meetings = meetings.clone();
            let project_id_owned = project_id.clone();
            let name_owned = name.clone();
            let playback = playback.cloned();
            let (bytes, duration_ms) = tokio::task::spawn_blocking(move || {
                let (mut file, rec_source, len, path) =
                    meetings.open_recording(&project_id_owned, &name_owned)?;
                let duration = (rec_source != sovra_core::projects::RecordingSource::Screen)
                    .then(|| wav_duration_ms(playback.as_ref(), &path, &mut file))
                    .flatten();
                Ok::<_, String>((len, duration))
            })
            .await
            .map_err(|_| "Could not check this recording.".to_owned())??;
            let mut validated = item.clone();
            source.mime_type().clone_into(&mut validated.mime_type);
            validated.media_kind = source.media_kind();
            validated.size_bytes = Some(bytes);
            if duration_ms.is_some() {
                validated.duration_ms = duration_ms;
            }
            Ok(validated)
        }
        ChatMediaSource::Artifact {
            artifact_id,
            artifact_kind: _,
            updated_at_ms,
        } => {
            let artifacts = artifacts.ok_or("Artifacts are unavailable on this computer.")?;
            let found = artifacts
                .get(artifact_id)
                .await
                .ok_or("This artifact is no longer available.")?;
            if let Some(expected) = updated_at_ms
                && found.updated_at.0 != *expected
            {
                return Err("This artifact changed. Refresh and try again.".into());
            }
            if let Some(meetings) = meetings {
                let book = meetings.book().await?;
                if !book.may_read_artifact(session_id, &found) {
                    return Err("This artifact is not available in this chat.".into());
                }
            }
            let mut validated = item.clone();
            validated.media_kind = ChatMediaKind::from_artifact_kind(found.kind);
            validated.preview_text = artifact_preview_text(artifacts, &found);
            Ok(validated)
        }
        ChatMediaSource::ProjectSource {
            project_id,
            source_id,
            updated_at_ms,
        } => {
            let meetings = meetings.ok_or("Projects are unavailable on this computer.")?;
            let book = meetings.book().await?;
            let project = book
                .get(project_id)
                .filter(|p| p.is_active())
                .ok_or("This project is no longer available.")?;
            if project.updated_at.0 != *updated_at_ms {
                return Err("This project changed. Refresh and try again.".into());
            }
            if let Some(chat_project) = book.of_chat(session_id)
                && chat_project.id != project.id
            {
                return Err("This file belongs to a different project.".into());
            }
            let exists =
                project.sources.iter().enumerate().any(|(i, s)| {
                    s.on && phone_library::source_id(project.revision, i) == *source_id
                });
            if !exists {
                return Err("This project source is no longer available.".into());
            }
            Ok(item.clone())
        }
        ChatMediaSource::Attachment {
            chat_id,
            attachment_id,
        } => {
            let resolved =
                resolve_chat_attachment(chat_id, attachment_id, memory, live_attachments).await?;
            let mut validated = item.clone();
            match resolved {
                ResolvedChatAttachment::Attachment(att) => {
                    validated.size_bytes = Some(att.size_bytes);
                    validated.mime_type = att.mime_type;
                    validated.media_kind =
                        ChatMediaKind::from_mime_and_name(&validated.mime_type, &att.name);
                }
                ResolvedChatAttachment::MediaWidget(widget) => {
                    validated.size_bytes = widget.size_bytes;
                    validated.mime_type = widget.mime_type;
                    validated.media_kind = widget.media_kind;
                }
            }
            Ok(validated)
        }
    }
}

/// Runtime implementation of [`ChatMediaProvider`] for ADK tools.
/// Never reads full audio/video bytes into memory during listing or resolution.
#[derive(Clone)]
pub(crate) struct RuntimeChatMediaProvider {
    pub(crate) meetings: Option<Meetings>,
    pub(crate) artifacts: Option<ArtifactRuntime>,
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    pub(crate) files: Option<Arc<dyn FileStore>>,
    pub(crate) live_attachments: LiveChatAttachments,
    pub(crate) playback: Option<Arc<dyn AudioPlaybackDevice>>,
}

impl std::fmt::Debug for RuntimeChatMediaProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeChatMediaProvider")
            .field("has_meetings", &self.meetings.is_some())
            .field("has_artifacts", &self.artifacts.is_some())
            .field("has_memory", &self.memory.is_some())
            .field("has_files", &self.files.is_some())
            .field("has_playback", &self.playback.is_some())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl ChatMediaProvider for RuntimeChatMediaProvider {
    async fn list_viewable(
        &self,
        session_id: &str,
        kind_filter: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<ViewableItemSummary>, String> {
        let book = match &self.meetings {
            Some(meetings) => meetings.book().await.ok(),
            None => None,
        };
        let chat_project = book
            .as_deref()
            .and_then(|b| b.of_chat(session_id))
            .filter(|p| p.is_active());
        let needle = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_ascii_lowercase);
        let filter_kind = kind_filter
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_ascii_lowercase);
        let mut results = Vec::new();

        // 1. Recordings (metadata only — never read audio bytes).
        if let Some(meetings) = &self.meetings {
            let scope = chat_project.map(|p| p.id.as_str());
            if let Ok((recordings, _)) = meetings.list_recordings(scope).await {
                for rec in recordings {
                    let mime = rec.source.mime_type().to_owned();
                    let kind = rec.source.media_kind();
                    results.push(ViewableItemSummary {
                        source_kind: "recording".into(),
                        id: rec.name.clone(),
                        scope_id: Some(rec.project_id.clone()),
                        title: format!("{} · {}", rec.source.label(), rec.name),
                        file_name: rec.name.clone(),
                        media_kind: kind,
                        mime_type: mime,
                        size_bytes: Some(rec.bytes),
                        duration_ms: None,
                        detail: rec.size_label(),
                    });
                }
            }
        }

        // 2. Permitted artifacts.
        if let Some(artifacts) = &self.artifacts {
            let held = artifacts.library().await;
            if let Some(library) = held.as_ref() {
                for item in library.values() {
                    let allowed = book
                        .as_deref()
                        .is_none_or(|b| b.may_read_artifact(session_id, item));
                    if !allowed {
                        continue;
                    }
                    let is_preview_png = decode_preview_png(item).is_some();
                    let steps = workflow_as_text(artifacts, item);
                    let size = steps.as_ref().map_or(item.content.len(), |(_, s)| s.len());
                    let mime = if is_preview_png {
                        "image/png".to_owned()
                    } else if steps.is_some() {
                        "text/markdown".to_owned()
                    } else {
                        item.kind.info().mime.to_owned()
                    };
                    let file_name = if is_preview_png {
                        "preview.png".to_owned()
                    } else {
                        steps.map_or_else(|| item.file_name(), |(name, _)| name)
                    };
                    results.push(ViewableItemSummary {
                        source_kind: "artifact".into(),
                        id: item.id.clone(),
                        scope_id: Some(session_id.to_owned()),
                        title: item.title.clone(),
                        file_name,
                        media_kind: ChatMediaKind::from_artifact_kind(item.kind),
                        mime_type: mime,
                        size_bytes: Some(size as u64),
                        duration_ms: None,
                        detail: item.kind.label().to_owned(),
                    });
                }
            }
        }

        // 3. Enabled project sources.
        if let Some(project) = chat_project {
            for (idx, source) in project.sources.iter().enumerate() {
                if !source.on || source.kind == SourceKind::Folder {
                    continue;
                }
                let file_name = match source.kind {
                    SourceKind::Note => {
                        let label = source.label();
                        if Path::new(&label)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                        {
                            label
                        } else {
                            format!("{label}.md")
                        }
                    }
                    SourceKind::File => source.label(),
                    SourceKind::Folder => continue,
                };
                let mime = if source.kind == SourceKind::Note {
                    "text/markdown".to_owned()
                } else {
                    verify_mime(&file_name, &[])
                };
                results.push(ViewableItemSummary {
                    source_kind: "project_source".into(),
                    id: phone_library::source_id(project.revision, idx),
                    scope_id: Some(project.id.clone()),
                    title: source.label(),
                    file_name: file_name.clone(),
                    media_kind: ChatMediaKind::from_mime_and_name(&mime, &file_name),
                    mime_type: mime,
                    size_bytes: None,
                    duration_ms: None,
                    detail: match source.kind {
                        SourceKind::Note => "Project note".into(),
                        SourceKind::File => "Project file".into(),
                        SourceKind::Folder => "Folder".into(),
                    },
                });
            }
        }

        // 4. Attachments on the current conversation.
        if let Some(memory) = &self.memory
            && let Ok(Some(thread)) = memory.chat_thread(session_id).await
            && thread.is_active()
        {
            for att in thread.messages.iter().flat_map(|m| &m.attachments) {
                results.push(ViewableItemSummary {
                    source_kind: "attachment".into(),
                    id: att.id.clone(),
                    scope_id: Some(session_id.to_owned()),
                    title: att.name.clone(),
                    file_name: att.name.clone(),
                    media_kind: ChatMediaKind::from_mime_and_name(&att.mime_type, &att.name),
                    mime_type: att.mime_type.clone(),
                    size_bytes: Some(att.size_bytes),
                    duration_ms: None,
                    detail: "Chat attachment".into(),
                });
            }
        }

        results.retain(|row| {
            let kind_ok = filter_kind
                .as_deref()
                .is_none_or(|k| row.source_kind == k || row.media_kind.as_wire() == k);
            let query_ok = needle.as_deref().is_none_or(|q| {
                row.title.to_ascii_lowercase().contains(q)
                    || row.file_name.to_ascii_lowercase().contains(q)
                    || row.detail.to_ascii_lowercase().contains(q)
            });
            kind_ok && query_ok
        });

        Ok(results)
    }

    async fn resolve_for_chat(
        &self,
        session_id: &str,
        source_kind: &str,
        id: &str,
        scope_id: Option<&str>,
    ) -> Result<ChatMediaItem, String> {
        let book = match &self.meetings {
            Some(meetings) => Some(meetings.book().await?),
            None => None,
        };
        match source_kind {
            "recording" => {
                let meetings = self
                    .meetings
                    .as_ref()
                    .ok_or("Recordings are unavailable on this computer.")?;
                let book = book.as_deref().ok_or("Projects are unavailable.")?;
                let project_id = scope_id
                    .or_else(|| book.of_chat(session_id).map(|p| p.id.as_str()))
                    .ok_or("Choose a project for this recording.")?;
                let project = book
                    .get(project_id)
                    .filter(|p| p.is_active())
                    .ok_or("This project is no longer available.")?;
                if let Some(chat_project) = book.of_chat(session_id)
                    && chat_project.id != project.id
                {
                    return Err("This recording belongs to a different project.".into());
                }
                let (source, recorded_at) =
                    SavedRecording::parse_name(id).ok_or("This recording reference is invalid.")?;
                let meetings = meetings.clone();
                let pid = project_id.to_owned();
                let name = id.to_owned();
                let playback = self.playback.clone();
                let (bytes, duration_ms) = tokio::task::spawn_blocking(move || {
                    let (mut file, rec_source, len, path) = meetings.open_recording(&pid, &name)?;
                    let duration = (rec_source != sovra_core::projects::RecordingSource::Screen)
                        .then(|| wav_duration_ms(playback.as_ref(), &path, &mut file))
                        .flatten();
                    Ok::<_, String>((len, duration))
                })
                .await
                .map_err(|_| "Could not open this recording.".to_owned())??;
                Ok(ChatMediaItem {
                    id: format!("recording-{}-{}", project_id, recorded_at.0),
                    title: format!("{} · {}", source.label(), id),
                    file_name: id.to_owned(),
                    mime_type: source.mime_type().to_owned(),
                    media_kind: source.media_kind(),
                    size_bytes: Some(bytes),
                    duration_ms,
                    language: None,
                    preview_text: None,
                    source: ChatMediaSource::Recording {
                        project_id: project_id.to_owned(),
                        name: id.to_owned(),
                        recorded_at_ms: recorded_at.0,
                    },
                })
            }
            "artifact" => {
                let artifacts = self
                    .artifacts
                    .as_ref()
                    .ok_or("Artifacts are unavailable on this computer.")?;
                let item = artifacts
                    .get(id)
                    .await
                    .ok_or("This artifact is no longer available.")?;
                if let Some(b) = book.as_deref()
                    && !b.may_read_artifact(session_id, &item)
                {
                    return Err("This artifact is not available in this chat.".into());
                }
                let is_preview_png = decode_preview_png(&item).is_some();
                let steps = workflow_as_text(artifacts, &item);
                let mime = if is_preview_png {
                    "image/png".to_owned()
                } else if steps.is_some() {
                    "text/markdown".to_owned()
                } else {
                    item.kind.info().mime.to_owned()
                };
                let size_bytes = if is_preview_png {
                    decode_preview_png(&item).map(|b| b.len() as u64)
                } else {
                    let size = steps.as_ref().map_or(item.content.len(), |(_, s)| s.len());
                    Some(size as u64)
                };
                let file_name = if is_preview_png {
                    "preview.png".to_owned()
                } else {
                    steps.map_or_else(|| item.file_name(), |(name, _)| name)
                };
                let preview_text = artifact_preview_text(artifacts, &item);
                let language = (!item.language.is_empty()).then(|| item.language.clone());
                Ok(ChatMediaItem {
                    id: item.id.clone(),
                    title: item.title.clone(),
                    file_name,
                    mime_type: mime,
                    media_kind: ChatMediaKind::from_artifact_kind(item.kind),
                    size_bytes,
                    duration_ms: None,
                    language,
                    preview_text,
                    source: ChatMediaSource::Artifact {
                        artifact_id: item.id,
                        artifact_kind: item.kind,
                        updated_at_ms: Some(item.updated_at.0),
                    },
                })
            }
            "project_source" => {
                let meetings = self
                    .meetings
                    .as_ref()
                    .ok_or("Projects are unavailable on this computer.")?;
                let book = book.as_deref().ok_or("Projects are unavailable.")?;
                let project_id = scope_id
                    .or_else(|| book.of_chat(session_id).map(|p| p.id.as_str()))
                    .ok_or("Choose a project for this file.")?;
                let project = book
                    .get(project_id)
                    .filter(|p| p.is_active())
                    .ok_or("This project is no longer available.")?;
                if let Some(chat_project) = book.of_chat(session_id)
                    && chat_project.id != project.id
                {
                    return Err("This file belongs to a different project.".into());
                }
                let (_, source) = project
                    .sources
                    .iter()
                    .enumerate()
                    .find(|(i, s)| s.on && phone_library::source_id(project.revision, *i) == id)
                    .ok_or("This project source is no longer available.")?;
                if source.kind == SourceKind::Folder {
                    return Err("Folders cannot be shown as a single card.".into());
                }
                match source.kind {
                    SourceKind::Note => {
                        let text = meetings.note_text(project, source).await?;
                        let label = source.label();
                        let file_name = if Path::new(&label)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                        {
                            label.clone()
                        } else {
                            format!("{label}.md")
                        };
                        Ok(ChatMediaItem {
                            id: format!("source-{project_id}-{id}"),
                            title: label,
                            file_name,
                            mime_type: "text/markdown".into(),
                            media_kind: ChatMediaKind::Document,
                            size_bytes: Some(text.len() as u64),
                            duration_ms: None,
                            language: Some("markdown".into()),
                            preview_text: Some(ChatMediaItem::truncate_preview(&text)),
                            source: ChatMediaSource::ProjectSource {
                                project_id: project.id.clone(),
                                source_id: id.to_owned(),
                                updated_at_ms: project.updated_at.0,
                            },
                        })
                    }
                    SourceKind::File => {
                        let path = source.path.clone();
                        let file_name = source.label();
                        let playback = self.playback.clone();
                        let (len, mime, duration_ms, preview_text) =
                            tokio::task::spawn_blocking(move || {
                                let (mut file, len) =
                                    open_regular_nofollow(&path, MAX_PROJECT_SOURCE_BYTES)?;
                                let prefix = sniff_prefix(&mut file, 512);
                                let mime = verify_mime(&file_name, &prefix);
                                let kind = ChatMediaKind::from_mime_and_name(&mime, &file_name);
                                let duration = if mime == "audio/wav" {
                                    wav_duration_ms(playback.as_ref(), &path, &mut file)
                                } else {
                                    None
                                };
                                let preview = if matches!(
                                    kind,
                                    ChatMediaKind::Document
                                        | ChatMediaKind::Code
                                        | ChatMediaKind::Table
                                        | ChatMediaKind::Webpage
                                        | ChatMediaKind::Diagram
                                ) {
                                    let (chunk, _) = read_file_chunk(&mut file, len, 0, 8 * 1024)?;
                                    String::from_utf8(chunk)
                                        .ok()
                                        .map(|s| ChatMediaItem::truncate_preview(&s))
                                } else {
                                    None
                                };
                                Ok::<_, String>((len, mime, duration, preview))
                            })
                            .await
                            .map_err(|_| "Could not read this file.".to_owned())??;
                        // Re-verify authorization after read.
                        let latest = meetings.book().await?;
                        if latest.get(&project.id) != Some(project) {
                            return Err("This project changed. Try again.".into());
                        }
                        let file_name = source.label();
                        let media_kind = ChatMediaKind::from_mime_and_name(&mime, &file_name);
                        let language = language_from_name(&file_name);
                        Ok(ChatMediaItem {
                            id: format!("source-{project_id}-{id}"),
                            title: file_name.clone(),
                            file_name,
                            mime_type: mime,
                            media_kind,
                            size_bytes: Some(len),
                            duration_ms,
                            language,
                            preview_text,
                            source: ChatMediaSource::ProjectSource {
                                project_id: project.id.clone(),
                                source_id: id.to_owned(),
                                updated_at_ms: project.updated_at.0,
                            },
                        })
                    }
                    SourceKind::Folder => Err("Folders cannot be shown as a single card.".into()),
                }
            }
            "attachment" => {
                let chat_id = scope_id.unwrap_or(session_id);
                if chat_id != session_id {
                    return Err("This attachment belongs to a different chat.".into());
                }
                let resolved = resolve_chat_attachment(
                    chat_id,
                    id,
                    self.memory.as_ref(),
                    Some(&self.live_attachments),
                )
                .await?;
                let (title, file_name, mime_type, size_bytes, media_kind) = match resolved {
                    ResolvedChatAttachment::Attachment(att) => {
                        let kind = ChatMediaKind::from_mime_and_name(&att.mime_type, &att.name);
                        (
                            att.name.clone(),
                            att.name,
                            att.mime_type,
                            Some(att.size_bytes),
                            kind,
                        )
                    }
                    ResolvedChatAttachment::MediaWidget(item) => (
                        item.title,
                        item.file_name,
                        item.mime_type,
                        item.size_bytes,
                        item.media_kind,
                    ),
                };
                let mut duration_ms = None;
                let mut preview_text = None;
                if let Some(store) = &self.files {
                    let store = store.clone();
                    let key = id.to_owned();
                    if let Ok(Ok(content)) =
                        tokio::task::spawn_blocking(move || store.load(&key)).await
                    {
                        duration_ms = content.media.first().and_then(|m| m.duration_millis);
                        if !content.text.trim().is_empty() {
                            preview_text = Some(ChatMediaItem::truncate_preview(&content.text));
                        }
                    }
                }
                let language = language_from_name(&file_name);
                Ok(ChatMediaItem {
                    id: id.to_owned(),
                    title,
                    file_name,
                    mime_type,
                    media_kind,
                    size_bytes,
                    duration_ms,
                    language,
                    preview_text,
                    source: ChatMediaSource::Attachment {
                        chat_id: chat_id.to_owned(),
                        attachment_id: id.to_owned(),
                    },
                })
            }
            _ => Err("Unknown media source kind.".into()),
        }
    }
}

/// Checks whether a book authorizes reading `artifact` from `scope_id` (which may
/// be either a project ID or a chat session ID).
pub(crate) fn may_read_artifact_for_scope(
    book: &ProjectBook,
    scope_id: Option<&str>,
    artifact: &Artifact,
) -> bool {
    match scope_id {
        Some(scope) => {
            if let Some(project) = book.get(scope) {
                project.includes_artifact(artifact)
            } else {
                book.may_read_artifact(scope, artifact)
            }
        }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::artifacts::{ArtifactDraft, ArtifactSource};
    use sovra_core::chat_history::ChatThread;
    use sovra_core::files::{Attachment, FileContent, FileError, ModelPurpose};
    use sovra_core::media_playback::{
        MediaPlaybackCommand, MediaPlaybackEvent, MediaPlaybackState, PlaybackControl,
        PlaybackProgress,
    };
    use sovra_core::projects::{ProjectSource, RecordingSource};
    use sovra_core::remote_control::ErrorCode;
    use sovra_core::remote_control::data::MEDIA_CHUNK_BYTES;
    use sovra_core::{ChatMessage, Event, MemoryError, Timestamp};
    use std::sync::Mutex;

    fn make_wav_bytes(sample_rate: u32, channels: u16, frames: usize) -> Vec<u8> {
        let bits_per_sample: u16 = 16;
        let block_align = channels * (bits_per_sample / 8);
        let byte_rate = sample_rate * u32::from(block_align);
        let data_bytes =
            u32::try_from(frames * usize::from(block_align)).expect("test wav fits in u32");
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits_per_sample.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(44 + data_bytes as usize, 0);
        out
    }

    fn make_png_bytes() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(b"\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01");
        png
    }

    struct TestMemory {
        threads: Mutex<Vec<ChatThread>>,
        artifacts: Mutex<Vec<Artifact>>,
    }

    fn unused<T>() -> Result<T, MemoryError> {
        Err(MemoryError::Backend("unused in test".into()))
    }

    #[async_trait]
    impl MemoryStore for TestMemory {
        async fn health(&self) -> Result<(), MemoryError> {
            Ok(())
        }
        async fn memory_policy(&self) -> Result<sovra_core::MemoryPolicy, MemoryError> {
            Ok(sovra_core::MemoryPolicy {
                enabled: true,
                generation: 0,
            })
        }
        async fn set_memory_enabled(
            &self,
            _: bool,
        ) -> Result<sovra_core::MemoryPolicy, MemoryError> {
            unused()
        }
        async fn enqueue_memory(
            &self,
            _: sovra_core::MemoryInput,
        ) -> Result<sovra_core::EpisodeId, MemoryError> {
            unused()
        }
        async fn claim_memory(
            &self,
            _: Timestamp,
        ) -> Result<Option<sovra_core::MemoryClaim>, MemoryError> {
            unused()
        }
        async fn save_memory_extraction(
            &self,
            _: &sovra_core::MemoryClaim,
            _: &sovra_core::MemoryExtractedChunk,
            _: Timestamp,
        ) -> Result<(), MemoryError> {
            unused()
        }
        async fn complete_memory(
            &self,
            _: &sovra_core::MemoryClaim,
            _: Vec<sovra_core::MemoryCandidate>,
            _: &str,
            _: Timestamp,
        ) -> Result<Vec<sovra_core::FactId>, MemoryError> {
            unused()
        }
        async fn fail_memory(
            &self,
            _: &sovra_core::MemoryClaim,
            _: &str,
            _: Timestamp,
        ) -> Result<(), MemoryError> {
            unused()
        }
        async fn memory_job(
            &self,
            _: &sovra_core::EpisodeId,
        ) -> Result<sovra_core::MemoryJob, MemoryError> {
            unused()
        }
        async fn record_episode(
            &self,
            _: sovra_core::NewEpisode,
        ) -> Result<sovra_core::EpisodeId, MemoryError> {
            unused()
        }
        async fn episode(
            &self,
            _: &sovra_core::EpisodeId,
        ) -> Result<sovra_core::Episode, MemoryError> {
            unused()
        }
        async fn recent_episodes(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<sovra_core::Episode>, MemoryError> {
            Ok(Vec::new())
        }
        async fn save_fact(
            &self,
            _: sovra_core::NewFact,
        ) -> Result<sovra_core::FactId, MemoryError> {
            unused()
        }
        async fn invalidate_fact(
            &self,
            _: &sovra_core::FactId,
            _: Timestamp,
        ) -> Result<(), MemoryError> {
            unused()
        }
        async fn recall(
            &self,
            _: sovra_core::RecallQuery,
        ) -> Result<Vec<sovra_core::RecalledFact>, MemoryError> {
            Ok(Vec::new())
        }
        async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
            let mut threads = self.threads.lock().unwrap();
            threads.retain(|t| t.id != thread.id);
            threads.push(thread.clone());
            Ok(())
        }
        async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
            Ok(self.threads.lock().unwrap().clone())
        }
        async fn chat_thread(&self, id: &str) -> Result<Option<ChatThread>, MemoryError> {
            Ok(self
                .threads
                .lock()
                .unwrap()
                .iter()
                .find(|t| t.id == id)
                .cloned())
        }
        async fn delete_chat_thread(&self, _: &str, _: Timestamp) -> Result<(), MemoryError> {
            Ok(())
        }
        async fn save_artifact(&self, artifact: &Artifact) -> Result<(), MemoryError> {
            let mut list = self.artifacts.lock().unwrap();
            list.retain(|a| a.id != artifact.id);
            list.push(artifact.clone());
            Ok(())
        }
        async fn list_artifacts(&self) -> Result<Vec<Artifact>, MemoryError> {
            Ok(self.artifacts.lock().unwrap().clone())
        }
        async fn delete_artifact(&self, id: &str, _: Timestamp) -> Result<(), MemoryError> {
            self.artifacts.lock().unwrap().retain(|a| a.id != id);
            Ok(())
        }
    }

    struct TestFileStore(Vec<(String, Vec<u8>, String)>);

    impl FileStore for TestFileStore {
        fn prepare(&self, _: &str, _: &Path) -> Result<Attachment, FileError> {
            Err(FileError("unused".into()))
        }
        fn load(&self, id: &str) -> Result<FileContent, FileError> {
            let (_, bytes, mime) = self
                .0
                .iter()
                .find(|(k, _, _)| k == id)
                .ok_or_else(|| FileError("missing".into()))?;
            Ok(FileContent {
                raw: None,
                attachment: Attachment {
                    id: id.to_owned(),
                    name: format!("{id}.bin"),
                    mime_type: mime.clone(),
                    size_bytes: bytes.len() as u64,
                    purpose: ModelPurpose::Documents,
                    sections: 1,
                    note: None,
                    thumbnail: if mime == "image/png" {
                        bytes.clone()
                    } else {
                        Vec::new()
                    },
                },
                text: String::from_utf8(bytes.clone()).unwrap_or_default(),
                media: vec![sovra_core::files::MediaPart {
                    mime_type: mime.clone(),
                    data: bytes.clone(),
                    duration_millis: None,
                }],
            })
        }
        fn attachment_chunk(
            &self,
            id: &str,
            offset: usize,
        ) -> Result<(String, Vec<u8>, bool), FileError> {
            let (_, bytes, mime) = self
                .0
                .iter()
                .find(|(k, _, _)| k == id)
                .ok_or_else(|| FileError("missing".into()))?;
            if offset > bytes.len() {
                return Err(FileError("range".into()));
            }
            let end = (offset + 48 * 1024).min(bytes.len());
            let ext = if mime == "audio/wav" { "wav" } else { "bin" };
            Ok((
                format!("{id}.{ext}"),
                bytes[offset..end].to_vec(),
                end < bytes.len(),
            ))
        }
        fn discard(&self, _: &str) -> Result<(), FileError> {
            Ok(())
        }
    }

    struct FakePlayback;

    impl AudioPlaybackDevice for FakePlayback {
        fn wav_duration_ms(&self, path: &Path) -> Option<u64> {
            let mut file = File::open(path).ok()?;
            wav_duration_from_file(&mut file)
        }
        fn play_file(
            &self,
            path: &Path,
            controls: &std::sync::mpsc::Receiver<PlaybackControl>,
            progress: &mut (dyn FnMut(PlaybackProgress) + Send),
        ) -> Result<(), String> {
            let duration_ms = self.wav_duration_ms(path).unwrap_or(1_000);
            progress(PlaybackProgress::Playing {
                position_ms: 0,
                duration_ms,
            });
            loop {
                match controls.recv_timeout(std::time::Duration::from_millis(20)) {
                    Ok(PlaybackControl::Stop)
                    | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    Ok(PlaybackControl::Pause) => {
                        progress(PlaybackProgress::Paused {
                            position_ms: 250,
                            duration_ms,
                        });
                    }
                    Ok(PlaybackControl::Resume) => {
                        progress(PlaybackProgress::Playing {
                            position_ms: 250,
                            duration_ms,
                        });
                    }
                    Ok(PlaybackControl::Seek { position_ms }) => {
                        progress(PlaybackProgress::Playing {
                            position_ms: position_ms.min(duration_ms),
                            duration_ms,
                        });
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            Ok(())
        }
    }

    fn setup_meetings(root: &Path, book: ProjectBook) -> Meetings {
        Meetings::for_test(root, book)
    }

    #[test]
    fn mime_duration_and_preview_png_helpers_validate_strictly() {
        let wav = make_wav_bytes(16_000, 1, 32_000);
        assert_eq!(verify_mime("clip.bin", &wav), "audio/wav");
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("clip.wav");
        std::fs::write(&wav_path, &wav).unwrap();
        let mut f = File::open(&wav_path).unwrap();
        assert_eq!(wav_duration_from_file(&mut f), Some(2_000));

        let (chunk, next) = read_file_chunk(&mut f, wav.len() as u64, 0, 100).unwrap();
        assert_eq!(chunk.len(), 100);
        assert_eq!(next, Some(100));
        assert!(read_file_chunk(&mut f, wav.len() as u64, wav.len() + 1, 100).is_err());

        let png = make_png_bytes();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        let art = Artifact::from_draft(
            "prev".into(),
            ArtifactDraft {
                title: "Preview".into(),
                kind: ArtifactKind::Picture,
                language: "svg".into(),
                content: format!(r#"<svg><image href="data:image/png;base64,{encoded}"/></svg>"#),
                source: ArtifactSource {
                    session_id: "chat-1".into(),
                    message_id: CODE_PREVIEW_MESSAGE.into(),
                    ..Default::default()
                },
            },
            Timestamp(10),
        );
        assert_eq!(decode_preview_png(&art), Some(png));

        let not_preview = Artifact::from_draft(
            "other".into(),
            ArtifactDraft {
                title: "Other".into(),
                kind: ArtifactKind::Picture,
                language: "svg".into(),
                content: "<svg/>".into(),
                source: ArtifactSource::default(),
            },
            Timestamp(10),
        );
        assert!(decode_preview_png(&not_preview).is_none());
    }

    #[tokio::test]
    async fn data_query_media_streams_all_four_sources_and_enforces_security() {
        let tmp = tempfile::tempdir().unwrap();
        let projects_root = tmp.path().join("projects");
        std::fs::create_dir_all(&projects_root).unwrap();

        let rec_dir = tmp.path().join("recordings").join("project-kitchen");
        std::fs::create_dir_all(&rec_dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(
                tmp.path().join("recordings"),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            std::fs::set_permissions(&rec_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let rec_ts = Timestamp(1_798_219_998_000);
        let rec_name = RecordingSource::System.file_name(rec_ts);
        // > MEDIA_CHUNK_BYTES (512 KiB) so streaming pagination is exercised.
        let large_wav = make_wav_bytes(16_000, 1, 300_000);
        assert!(large_wav.len() > MEDIA_CHUNK_BYTES);
        std::fs::write(rec_dir.join(&rec_name), &large_wav).unwrap();

        let source_file = tmp.path().join("notes.md");
        std::fs::write(&source_file, "# Kitchen plan\nBuild cabinets.").unwrap();
        let project_home = projects_root.join("kitchen");
        std::fs::create_dir_all(&project_home).unwrap();
        // Notes are read only from the canonical project folder. On macOS the
        // temp directory is `/var`, which canonicalizes to `/private/var`.
        let project_home = std::fs::canonicalize(&project_home).unwrap();
        let note_file = project_home.join("note.md");
        std::fs::write(&note_file, "Project note body").unwrap();

        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", Timestamp(1)).unwrap();
        book.add_chat("kitchen", "chat-k", Timestamp(2)).unwrap();
        let mut proj = book.get("kitchen").unwrap().clone();
        proj.home = Some(project_home.clone());
        proj.sources.push(ProjectSource {
            path: source_file.clone(),
            kind: SourceKind::File,
            on: true,
            shared: false,
        });
        proj.sources.push(ProjectSource {
            path: note_file.clone(),
            kind: SourceKind::Note,
            on: true,
            shared: false,
        });
        let proj_updated = proj.updated_at.0;
        let file_src_id = phone_library::source_id(proj.revision, 0);
        let note_src_id = phone_library::source_id(proj.revision, 1);
        book.put(proj);
        book.create("deleted", "Deleted", Timestamp(1)).unwrap();
        book.delete("deleted", Timestamp(2)).unwrap();

        let meetings = setup_meetings(&projects_root, book);

        let png = make_png_bytes();
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let preview_art = Artifact::from_draft(
            "art-img".into(),
            ArtifactDraft {
                title: "Preview".into(),
                kind: ArtifactKind::Picture,
                language: "svg".into(),
                content: format!(r#"<svg><image href="data:image/png;base64,{png_b64}"/></svg>"#),
                source: ArtifactSource {
                    session_id: "chat-k".into(),
                    message_id: CODE_PREVIEW_MESSAGE.into(),
                    ..Default::default()
                },
            },
            Timestamp(50),
        );
        let screen_art = Artifact::from_draft(
            "art-screen".into(),
            ArtifactDraft {
                title: "Screen".into(),
                kind: ArtifactKind::Screen,
                language: String::new(),
                content: r#"{"html":"<script>alert(1)</script>"}"#.into(),
                source: ArtifactSource {
                    session_id: "chat-k".into(),
                    ..Default::default()
                },
            },
            Timestamp(60),
        );

        let mut thread = ChatThread::new("chat-k", Timestamp(10));
        let mut msg = ChatMessage::user("m1", "See file", "10:00");
        msg.attachments.push(Attachment {
            id: "att-1".into(),
            name: "clip.wav".into(),
            mime_type: "audio/wav".into(),
            size_bytes: 1000,
            purpose: ModelPurpose::Audio,
            sections: 1,
            note: None,
            thumbnail: png.clone(),
        });
        thread.messages.push(msg);

        let memory: Arc<dyn MemoryStore> = Arc::new(TestMemory {
            threads: Mutex::new(vec![thread]),
            artifacts: Mutex::new(vec![preview_art, screen_art]),
        });
        let (ev_tx, _ev_rx) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(Some(memory.clone()), ev_tx, tmp.path().into(), None);
        let att_wav = make_wav_bytes(16_000, 1, 16_000);
        let files: Arc<dyn FileStore> = Arc::new(TestFileStore(vec![(
            "att-1".into(),
            att_wav.clone(),
            "audio/wav".into(),
        )]));
        let playback: Arc<dyn AudioPlaybackDevice> = Arc::new(FakePlayback);

        // 1. Recording streamed in 2 chunks matching media-response.json.
        let p1 = crate::remote_control::answer_media_query(
            "recording",
            Some("kitchen"),
            &rec_name,
            Some(rec_ts.0),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(p1["source_kind"], "recording");
        assert_eq!(p1["mime"], "audio/wav");
        assert_eq!(p1["media_kind"], "audio");
        assert_eq!(p1["total_bytes"], large_wav.len() as u64);
        assert_eq!(p1["duration_ms"], 18_750);
        assert_eq!(p1["next"], MEDIA_CHUNK_BYTES);
        let mut reassembled = base64::engine::general_purpose::STANDARD
            .decode(p1["data"].as_str().unwrap())
            .unwrap();
        let p2 = crate::remote_control::answer_media_query(
            "recording",
            Some("kitchen"),
            &rec_name,
            Some(rec_ts.0),
            MEDIA_CHUNK_BYTES,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert!(p2["next"].is_null());
        reassembled.extend(
            base64::engine::general_purpose::STANDARD
                .decode(p2["data"].as_str().unwrap())
                .unwrap(),
        );
        assert_eq!(reassembled, large_wav);

        // Offset past EOF & deleted project & path traversal refused.
        assert!(
            crate::remote_control::answer_media_query(
                "recording",
                Some("kitchen"),
                &rec_name,
                None,
                large_wav.len() + 1,
                false,
                Some(&meetings),
                Some(&artifacts),
                Some(&memory),
                Some(&files),
                None,
                Some(&playback),
            )
            .await
            .is_err()
        );
        assert!(
            crate::remote_control::answer_media_query(
                "recording",
                Some("deleted"),
                &rec_name,
                None,
                0,
                false,
                Some(&meetings),
                Some(&artifacts),
                Some(&memory),
                Some(&files),
                None,
                Some(&playback),
            )
            .await
            .is_err()
        );
        assert!(
            crate::remote_control::answer_media_query(
                "recording",
                Some("kitchen"),
                &format!("../project-other/{rec_name}"),
                None,
                0,
                false,
                Some(&meetings),
                Some(&artifacts),
                Some(&memory),
                Some(&files),
                None,
                Some(&playback),
            )
            .await
            .is_err()
        );

        // 2. Artifact: decoded PNG preview & safe Screen summary.
        let art_resp = crate::remote_control::answer_media_query(
            "artifact",
            Some("chat-k"),
            "art-img",
            Some(50),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(art_resp["mime"], "image/png");
        assert_eq!(art_resp["media_kind"], "image");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(art_resp["data"].as_str().unwrap())
                .unwrap(),
            png
        );

        let screen_resp = crate::remote_control::answer_media_query(
            "artifact",
            Some("chat-k"),
            "art-screen",
            Some(60),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(screen_resp["media_kind"], "screen");
        let summary_bytes = base64::engine::general_purpose::STANDARD
            .decode(screen_resp["data"].as_str().unwrap())
            .unwrap();
        assert!(!String::from_utf8_lossy(&summary_bytes).contains("<script>"));

        // Stale artifact version rejected.
        let err = crate::remote_control::answer_media_query(
            "artifact",
            Some("chat-k"),
            "art-img",
            Some(999),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::StaleObservation);

        // 3. Project source: file and note (with stale version rejection).
        let file_resp = crate::remote_control::answer_media_query(
            "project_source",
            Some("kitchen"),
            &file_src_id,
            Some(proj_updated),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(file_resp["file_name"], "notes.md");
        assert_eq!(file_resp["media_kind"], "document");

        let note_resp = crate::remote_control::answer_media_query(
            "project_source",
            Some("kitchen"),
            &note_src_id,
            Some(proj_updated),
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        let note_text = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(note_resp["data"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(note_text, "Project note body");

        assert!(
            crate::remote_control::answer_media_query(
                "project_source",
                Some("kitchen"),
                &file_src_id,
                Some(proj_updated + 1),
                0,
                false,
                Some(&meetings),
                Some(&artifacts),
                Some(&memory),
                Some(&files),
                None,
                Some(&playback),
            )
            .await
            .is_err()
        );

        // 4. Attachment chunk & thumbnail.
        let att_resp = crate::remote_control::answer_media_query(
            "attachment",
            Some("chat-k"),
            "att-1",
            None,
            0,
            false,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(att_resp["media_kind"], "audio");
        let got_att = base64::engine::general_purpose::STANDARD
            .decode(att_resp["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(got_att, att_wav);

        let thumb_resp = crate::remote_control::answer_media_query(
            "attachment",
            Some("chat-k"),
            "att-1",
            None,
            0,
            true,
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(thumb_resp["mime"], "image/png");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(thumb_resp["data"].as_str().unwrap())
                .unwrap(),
            png
        );

        // Wrong chat cannot read attachment.
        assert!(
            crate::remote_control::answer_media_query(
                "attachment",
                Some("other-chat"),
                "att-1",
                None,
                0,
                false,
                Some(&meetings),
                Some(&artifacts),
                Some(&memory),
                Some(&files),
                None,
                Some(&playback),
            )
            .await
            .is_err()
        );

        // Verify LoadMediaPreview for recording does not load audio bytes.
        let preview = crate::media_playback::load_media_preview(
            ChatMediaSource::Recording {
                project_id: "kitchen".into(),
                name: rec_name.clone(),
                recorded_at_ms: rec_ts.0,
            },
            Some(&meetings),
            Some(&artifacts),
            Some(&memory),
            Some(&files),
            None,
            Some(&playback),
        )
        .await
        .unwrap();
        assert_eq!(preview.duration_ms, Some(18_750));
        assert_eq!(preview.image_bytes, [] as [u8; 0]);
        assert!(preview.text.is_none());

        // Verify MediaPlaybackRuntime lifecycle with FakePlayback.
        let (pb_tx, pb_rx) = async_channel::unbounded();
        let mut pb = crate::media_playback::MediaPlaybackRuntime::new(Some(playback), pb_tx);
        let handle = tokio::runtime::Handle::current();
        assert!(
            pb.handle(
                MediaPlaybackCommand::Play {
                    item_id: "rec-1".into(),
                    source: ChatMediaSource::Recording {
                        project_id: "kitchen".into(),
                        name: rec_name,
                        recorded_at_ms: rec_ts.0,
                    },
                },
                &handle,
                Some(&meetings),
                Some(&memory),
                Some(&files),
            )
            .await
        );
        pb.handle(
            MediaPlaybackCommand::Pause,
            &handle,
            Some(&meetings),
            Some(&memory),
            Some(&files),
        )
        .await;
        pb.handle(
            MediaPlaybackCommand::Seek { position_ms: 5_000 },
            &handle,
            Some(&meetings),
            Some(&memory),
            Some(&files),
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        pb.handle(
            MediaPlaybackCommand::Stop,
            &handle,
            Some(&meetings),
            Some(&memory),
            Some(&files),
        )
        .await;
        let mut saw_playing = false;
        while let Ok(Event::MediaPlayback(MediaPlaybackEvent::State(state))) = pb_rx.try_recv() {
            if matches!(state, MediaPlaybackState::Playing { .. }) {
                saw_playing = true;
            }
        }
        assert!(saw_playing);

        // Verify unix symlink refusal on open_regular_nofollow.
        #[cfg(unix)]
        {
            let link = tmp.path().join("link.md");
            std::os::unix::fs::symlink(&source_file, &link).unwrap();
            assert!(open_regular_nofollow(&link, MAX_PROJECT_SOURCE_BYTES).is_err());
        }
    }

    #[tokio::test]
    async fn live_and_widget_backed_chrome_attachments_work_and_deny_deleted_chats() {
        let png = vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207,
            192, 240, 31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
            96, 130,
        ];
        let files: Arc<dyn FileStore> = Arc::new(TestFileStore(vec![(
            "chrome-1-1".into(),
            png.clone(),
            "image/png".into(),
        )]));
        let live = LiveChatAttachments::default();
        let att = Attachment {
            id: "chrome-1-1".into(),
            name: "chrome-step-1.png".into(),
            mime_type: "image/png".into(),
            size_bytes: png.len() as u64,
            purpose: ModelPurpose::Images,
            sections: 1,
            note: None,
            thumbnail: png.clone(),
        };
        live.insert("chat-live", att);

        let memory: Arc<dyn MemoryStore> = Arc::new(TestMemory {
            threads: Mutex::new(vec![]),
            artifacts: Mutex::new(vec![]),
        });

        // 1. Live in-flight attachment (chat not saved yet) serves thumbnail & full image.
        let live_thumb = crate::remote_control::answer_media_query(
            "attachment",
            Some("chat-live"),
            "chrome-1-1",
            None,
            0,
            true,
            None,
            None,
            Some(&memory),
            Some(&files),
            Some(&live),
            None,
        )
        .await
        .unwrap();
        assert_eq!(live_thumb["mime"], "image/png");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(live_thumb["data"].as_str().unwrap())
                .unwrap(),
            png
        );

        let live_full = crate::remote_control::answer_media_query(
            "attachment",
            Some("chat-live"),
            "chrome-1-1",
            None,
            0,
            false,
            None,
            None,
            Some(&memory),
            Some(&files),
            Some(&live),
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(live_full["data"].as_str().unwrap())
                .unwrap(),
            png
        );

        // 2. After restart (live empty), persisted widget-backed attachment serves thumbnail & preview.
        let widget_item = ChatMediaItem {
            id: "attachment-chat-saved-chrome-1-1".into(),
            title: "Chrome · Example".into(),
            file_name: "chrome-step-1.png".into(),
            mime_type: "image/png".into(),
            media_kind: ChatMediaKind::Image,
            size_bytes: Some(png.len() as u64),
            duration_ms: None,
            language: None,
            preview_text: Some("https://example.com".into()),
            source: ChatMediaSource::Attachment {
                chat_id: "chat-saved".into(),
                attachment_id: "chrome-1-1".into(),
            },
        };
        let mut saved_thread = ChatThread::new("chat-saved", Timestamp(10));
        saved_thread.title = "Browse".into();
        saved_thread.messages.push(ChatMessage::assistant(
            "m1",
            "Opened example.com",
            "Now",
            vec![sovra_core::AgUiWidget::MediaItem(widget_item)],
        ));
        let mut deleted_thread = ChatThread::new("chat-live", Timestamp(20));
        deleted_thread.title = "Deleted".into();
        deleted_thread.deleted_at = Some(Timestamp(21));
        let memory_after: Arc<dyn MemoryStore> = Arc::new(TestMemory {
            threads: Mutex::new(vec![saved_thread, deleted_thread]),
            artifacts: Mutex::new(vec![]),
        });

        let saved_thumb = crate::remote_control::answer_media_query(
            "attachment",
            Some("chat-saved"),
            "chrome-1-1",
            None,
            0,
            true,
            None,
            None,
            Some(&memory_after),
            Some(&files),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(saved_thumb["data"].as_str().unwrap())
                .unwrap(),
            png
        );

        let preview = crate::media_playback::load_media_preview(
            ChatMediaSource::Attachment {
                chat_id: "chat-saved".into(),
                attachment_id: "chrome-1-1".into(),
            },
            None,
            None,
            Some(&memory_after),
            Some(&files),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(preview.title, "Chrome · Example");
        assert_eq!(preview.image_bytes, png);

        // 3. Deleted chat is denied even if still present in LiveChatAttachments.
        assert!(
            crate::remote_control::answer_media_query(
                "attachment",
                Some("chat-live"),
                "chrome-1-1",
                None,
                0,
                false,
                None,
                None,
                Some(&memory_after),
                Some(&files),
                Some(&live),
                None,
            )
            .await
            .is_err()
        );
    }
}
