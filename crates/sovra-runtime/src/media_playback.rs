//! Desktop inline audio playback controller and bounded full-screen preview loader.
//!
//! Coordinates streaming WAV playback via [`AudioPlaybackDevice`] on a dedicated
//! blocking worker thread and ensures TTS and inline playback never talk over each other.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::MemoryStore;
use sovra_core::artifacts::ArtifactKind;
use sovra_core::chat_media::{
    ChatMediaKind, ChatMediaSource, MAX_IMAGE_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES,
};
use sovra_core::files::FileStore;
use sovra_core::media_playback::{
    AudioPlaybackDevice, LoadedMediaPreview, MediaPlaybackCommand, MediaPlaybackEvent,
    MediaPlaybackState, PlaybackControl, PlaybackProgress,
};
use sovra_core::projects::{RecordingSource, SavedRecording, SourceKind};
use sovra_core::remote_control::data::library as phone_library;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::artifacts::ArtifactRuntime;
use crate::chat_media::{
    MAX_PROJECT_SOURCE_BYTES, decode_preview_png, language_from_name, open_regular_nofollow,
    read_file_chunk, sniff_prefix, verify_mime, wav_duration_ms,
};
use crate::projects::Meetings;

struct ActivePlayback {
    item_id: String,
    controls: mpsc::Sender<PlaybackControl>,
    task: JoinHandle<()>,
}

pub(crate) struct MediaPlaybackRuntime {
    device: Option<Arc<dyn AudioPlaybackDevice>>,
    events: Sender<Event>,
    generation: u64,
    active: Option<ActivePlayback>,
}

impl MediaPlaybackRuntime {
    pub(crate) fn new(device: Option<Arc<dyn AudioPlaybackDevice>>, events: Sender<Event>) -> Self {
        Self {
            device,
            events,
            generation: 0,
            active: None,
        }
    }

    pub(crate) fn device(&self) -> Option<Arc<dyn AudioPlaybackDevice>> {
        self.device.clone()
    }

    /// Returns `true` if a new playback session was started (so the caller can stop TTS).
    pub(crate) async fn handle(
        &mut self,
        command: MediaPlaybackCommand,
        handle: &Handle,
        meetings: Option<&Meetings>,
        memory: Option<&Arc<dyn MemoryStore>>,
        files: Option<&Arc<dyn FileStore>>,
    ) -> bool {
        // Reap a finished playback task if one exited on its own.
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.task.is_finished())
        {
            self.active = None;
        }
        match command {
            MediaPlaybackCommand::Play { item_id, source } => {
                self.stop().await;
                let Some(device) = self.device.clone() else {
                    self.emit(MediaPlaybackState::Error {
                        item_id,
                        message: "Audio playback is unavailable on this computer.".into(),
                    })
                    .await;
                    return false;
                };
                self.emit(MediaPlaybackState::Loading {
                    item_id: item_id.clone(),
                })
                .await;
                let resolved = resolve_playable_path(source, meetings, memory, files).await;
                let (path, temp_guard) = match resolved {
                    Ok(ok) => ok,
                    Err(message) => {
                        self.emit(MediaPlaybackState::Error { item_id, message })
                            .await;
                        return false;
                    }
                };
                self.generation = self.generation.wrapping_add(1);
                let (tx, rx) = mpsc::channel();
                let events = self.events.clone();
                let item_for_task = item_id.clone();
                let task = handle.spawn(async move {
                    let progress_events = events.clone();
                    let progress_id = item_for_task.clone();
                    let outcome = tokio::task::spawn_blocking(move || {
                        let _keep_temp = temp_guard;
                        let mut cb = move |update: PlaybackProgress| {
                            let state = match update {
                                PlaybackProgress::Playing {
                                    position_ms,
                                    duration_ms,
                                } => MediaPlaybackState::Playing {
                                    item_id: progress_id.clone(),
                                    position_ms,
                                    duration_ms,
                                },
                                PlaybackProgress::Paused {
                                    position_ms,
                                    duration_ms,
                                } => MediaPlaybackState::Paused {
                                    item_id: progress_id.clone(),
                                    position_ms,
                                    duration_ms,
                                },
                            };
                            let _ = progress_events
                                .try_send(Event::MediaPlayback(MediaPlaybackEvent::State(state)));
                        };
                        device.play_file(&path, &rx, &mut cb)
                    })
                    .await;
                    let final_state = match outcome {
                        Ok(Ok(())) => MediaPlaybackState::Idle,
                        Ok(Err(message)) => MediaPlaybackState::Error {
                            item_id: item_for_task,
                            message,
                        },
                        Err(_) => MediaPlaybackState::Error {
                            item_id: item_for_task,
                            message: "Audio playback stopped unexpectedly.".into(),
                        },
                    };
                    let _ = events
                        .send(Event::MediaPlayback(MediaPlaybackEvent::State(final_state)))
                        .await;
                });
                self.active = Some(ActivePlayback {
                    item_id,
                    controls: tx,
                    task,
                });
                true
            }
            MediaPlaybackCommand::Pause => {
                if let Some(active) = &self.active {
                    let _ = active.controls.send(PlaybackControl::Pause);
                }
                false
            }
            MediaPlaybackCommand::Resume => {
                if let Some(active) = &self.active {
                    let _ = active.controls.send(PlaybackControl::Resume);
                }
                false
            }
            MediaPlaybackCommand::Seek { position_ms } => {
                if let Some(active) = &self.active {
                    let _ = active.controls.send(PlaybackControl::Seek { position_ms });
                }
                false
            }
            MediaPlaybackCommand::Stop => {
                self.stop().await;
                self.emit(MediaPlaybackState::Idle).await;
                false
            }
        }
    }

    pub(crate) async fn stop(&mut self) {
        if let Some(active) = self.active.take() {
            let _ = active.controls.send(PlaybackControl::Stop);
            if tokio::time::timeout(std::time::Duration::from_secs(2), active.task)
                .await
                .is_err()
            {
                tracing::warn!(item_id = %active.item_id, "audio playback stop timed out");
            }
        }
    }

    async fn emit(&self, state: MediaPlaybackState) {
        let _ = self
            .events
            .send(Event::MediaPlayback(MediaPlaybackEvent::State(state)))
            .await;
    }
}

async fn resolve_playable_path(
    source: ChatMediaSource,
    meetings: Option<&Meetings>,
    memory: Option<&Arc<dyn MemoryStore>>,
    files: Option<&Arc<dyn FileStore>>,
) -> Result<(PathBuf, Option<tempfile::NamedTempFile>), String> {
    match source {
        ChatMediaSource::Recording {
            project_id,
            name,
            recorded_at_ms,
        } => {
            let meetings = meetings.ok_or("Recordings are unavailable on this computer.")?;
            let book = meetings.book().await?;
            let project = book
                .get(&project_id)
                .filter(|p| p.is_active())
                .ok_or("This project is no longer available.")?;
            let (rec_source, parsed_ts) =
                SavedRecording::parse_name(&name).ok_or("This recording reference is invalid.")?;
            if parsed_ts.0 != recorded_at_ms {
                return Err("This recording changed. Refresh and try again.".into());
            }
            if rec_source == RecordingSource::Screen {
                return Err("Screen recordings are video files, not audio-only tracks.".into());
            }
            let pid = project.id.clone();
            let meetings_bg = meetings.clone();
            let path = tokio::task::spawn_blocking(move || {
                let (_file, _src, _len, path) = meetings_bg.open_recording(&pid, &name)?;
                Ok::<_, String>(path)
            })
            .await
            .map_err(|_| "Could not open this recording.".to_owned())??;
            // Re-verify project is still active right before starting playback.
            if !meetings
                .book()
                .await?
                .get(&project_id)
                .is_some_and(sovra_core::projects::Project::is_active)
            {
                return Err("This project is no longer available.".into());
            }
            Ok((path, None))
        }
        ChatMediaSource::Attachment {
            chat_id,
            attachment_id,
        } => {
            let memory = memory.ok_or("Chat history is unavailable on this computer.")?;
            let store = files
                .ok_or("Attachment storage is unavailable on this computer.")?
                .clone();
            let thread = memory
                .chat_thread(&chat_id)
                .await
                .map_err(|_| "Could not verify this attachment.".to_owned())?
                .filter(sovra_core::ChatThread::is_active)
                .ok_or("This conversation is no longer available.")?;
            let att = thread
                .messages
                .iter()
                .flat_map(|m| &m.attachments)
                .find(|a| a.id == attachment_id)
                .ok_or("This attachment is not available in this chat.")?;
            if !att.mime_type.starts_with("audio/wav")
                && !att.name.to_ascii_lowercase().ends_with(".wav")
            {
                return Err("Only WAV audio attachments can be played inline here.".into());
            }
            let key = attachment_id;
            let (temp_path, temp) = tokio::task::spawn_blocking(move || {
                use std::io::Write as _;
                let content = store.load(&key).map_err(|e| e.to_string())?;
                let bytes = content
                    .media
                    .first()
                    .map(|m| m.data.as_slice())
                    .ok_or("No playable audio was stored for this attachment.")?;
                let mut temp = tempfile::NamedTempFile::new()
                    .map_err(|_| "Could not prepare audio playback.".to_owned())?;
                temp.write_all(bytes)
                    .map_err(|_| "Could not prepare audio playback.".to_owned())?;
                temp.flush()
                    .map_err(|_| "Could not prepare audio playback.".to_owned())?;
                let path = temp.path().to_owned();
                Ok::<_, String>((path, temp))
            })
            .await
            .map_err(|_| "Could not prepare audio playback.".to_owned())??;
            Ok((temp_path, Some(temp)))
        }
        ChatMediaSource::Artifact { .. } | ChatMediaSource::ProjectSource { .. } => {
            Err("This item cannot be played as inline audio.".into())
        }
    }
}

fn clamp_utf8(bytes: &[u8], max_bytes: usize) -> (String, bool) {
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let text = match std::str::from_utf8(slice) {
        Ok(s) => s.to_owned(),
        Err(err) => String::from_utf8_lossy(&slice[..err.valid_up_to()]).into_owned(),
    };
    (text, truncated)
}

/// Load a bounded preview payload for the desktop full-screen media lightbox.
pub(crate) async fn load_media_preview(
    source: ChatMediaSource,
    meetings: Option<&Meetings>,
    artifacts: Option<&ArtifactRuntime>,
    memory: Option<&Arc<dyn MemoryStore>>,
    files: Option<&Arc<dyn FileStore>>,
    live_attachments: Option<&crate::chat_media::LiveChatAttachments>,
    playback: Option<&Arc<dyn AudioPlaybackDevice>>,
) -> Result<LoadedMediaPreview, String> {
    match source {
        ChatMediaSource::Recording {
            project_id,
            name,
            recorded_at_ms,
        } => {
            let meetings = meetings.ok_or("Recordings are unavailable on this computer.")?;
            let book = meetings.book().await?;
            let project = book
                .get(&project_id)
                .filter(|p| p.is_active())
                .ok_or("This project is no longer available.")?;
            let (rec_source, parsed_ts) =
                SavedRecording::parse_name(&name).ok_or("This recording reference is invalid.")?;
            if parsed_ts.0 != recorded_at_ms {
                return Err("This recording changed. Refresh and try again.".into());
            }
            let pid = project.id.clone();
            let file_name = name.clone();
            let meetings_bg = meetings.clone();
            let playback_bg = playback.cloned();
            let (size_bytes, duration_ms) = tokio::task::spawn_blocking(move || {
                let (mut file, src, len, path) = meetings_bg.open_recording(&pid, &file_name)?;
                let duration = (src != RecordingSource::Screen)
                    .then(|| wav_duration_ms(playback_bg.as_ref(), &path, &mut file))
                    .flatten();
                Ok::<_, String>((len, duration))
            })
            .await
            .map_err(|_| "Could not inspect this recording.".to_owned())??;
            if !meetings
                .book()
                .await?
                .get(&project_id)
                .is_some_and(sovra_core::projects::Project::is_active)
            {
                return Err("This project is no longer available.".into());
            }
            Ok(LoadedMediaPreview {
                title: format!("{} · {name}", rec_source.label()),
                file_name: name,
                mime_type: rec_source.mime_type().to_owned(),
                media_kind: rec_source.media_kind(),
                size_bytes: Some(size_bytes),
                duration_ms,
                language: None,
                text: None,
                image_bytes: Vec::new(),
                truncated: false,
            })
        }
        ChatMediaSource::Artifact {
            artifact_id,
            artifact_kind: _,
            updated_at_ms,
        } => {
            let artifacts = artifacts.ok_or("Artifacts are unavailable on this computer.")?;
            let item = artifacts
                .get(&artifact_id)
                .await
                .ok_or("This artifact is no longer available.")?;
            if let Some(expected) = updated_at_ms
                && item.updated_at.0 != expected
            {
                return Err("This artifact changed. Refresh and try again.".into());
            }
            if let Some(png) = decode_preview_png(&item) {
                if png.len() > MAX_IMAGE_PREVIEW_BYTES {
                    return Err("This picture is too large to preview inline.".into());
                }
                return Ok(LoadedMediaPreview {
                    title: item.title,
                    file_name: "preview.png".into(),
                    mime_type: "image/png".into(),
                    media_kind: ChatMediaKind::Image,
                    size_bytes: Some(png.len() as u64),
                    duration_ms: None,
                    language: None,
                    text: None,
                    image_bytes: png,
                    truncated: false,
                });
            }
            let steps = crate::chat_media::workflow_as_text(artifacts, &item);
            let (raw_text, mime_type, file_name) = match (steps, item.kind) {
                (Some((name, steps)), _) => (steps, "text/markdown".to_owned(), name),
                (None, ArtifactKind::Table) => {
                    (item.export_text(), "text/csv".to_owned(), item.file_name())
                }
                (None, ArtifactKind::Screen) => (
                    sovra_core::screens::summary_of(&item.content),
                    "text/markdown".to_owned(),
                    "screen.md".to_owned(),
                ),
                (None, _) => (
                    item.content.clone(),
                    item.kind.info().mime.to_owned(),
                    item.file_name(),
                ),
            };
            let total = raw_text.len() as u64;
            let (text, truncated) = clamp_utf8(raw_text.as_bytes(), MAX_TEXT_PREVIEW_BYTES);
            Ok(LoadedMediaPreview {
                title: item.title,
                file_name,
                mime_type,
                media_kind: ChatMediaKind::from_artifact_kind(item.kind),
                size_bytes: Some(total),
                duration_ms: None,
                language: (!item.language.is_empty()).then_some(item.language),
                text: Some(text),
                image_bytes: Vec::new(),
                truncated,
            })
        }
        ChatMediaSource::ProjectSource {
            project_id,
            source_id,
            updated_at_ms,
        } => {
            let meetings = meetings.ok_or("Projects are unavailable on this computer.")?;
            let book = meetings.book().await?;
            let project = book
                .get(&project_id)
                .filter(|p| p.is_active())
                .ok_or("This project is no longer available.")?;
            if project.updated_at.0 != updated_at_ms {
                return Err("This project changed. Refresh and try again.".into());
            }
            let (_, src) = project
                .sources
                .iter()
                .enumerate()
                .find(|(i, s)| s.on && phone_library::source_id(project.revision, *i) == source_id)
                .ok_or("This project source is no longer available.")?;
            match src.kind {
                SourceKind::Note => {
                    let body = meetings.note_text(project, src).await?;
                    if meetings.book().await?.get(&project.id) != Some(project) {
                        return Err("This project changed. Refresh and try again.".into());
                    }
                    let label = src.label();
                    let file_name = if std::path::Path::new(&label)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                    {
                        label.clone()
                    } else {
                        format!("{label}.md")
                    };
                    let total = body.len() as u64;
                    let (text, truncated) = clamp_utf8(body.as_bytes(), MAX_TEXT_PREVIEW_BYTES);
                    Ok(LoadedMediaPreview {
                        title: label,
                        file_name,
                        mime_type: "text/markdown".into(),
                        media_kind: ChatMediaKind::Document,
                        size_bytes: Some(total),
                        duration_ms: None,
                        language: Some("markdown".into()),
                        text: Some(text),
                        image_bytes: Vec::new(),
                        truncated,
                    })
                }
                SourceKind::File => {
                    let path = src.path.clone();
                    let file_name = src.label();
                    let name_for_bg = file_name.clone();
                    let playback_bg = playback.cloned();
                    let preview = tokio::task::spawn_blocking(move || {
                        let (mut file, len) =
                            open_regular_nofollow(&path, MAX_PROJECT_SOURCE_BYTES)?;
                        let prefix = sniff_prefix(&mut file, 512);
                        let mime = verify_mime(&name_for_bg, &prefix);
                        let media_kind = ChatMediaKind::from_mime_and_name(&mime, &name_for_bg);
                        let language = language_from_name(&name_for_bg);
                        let mut duration_ms = None;
                        let mut text = None;
                        let mut image_bytes = Vec::new();
                        let mut truncated = false;
                        match media_kind {
                            ChatMediaKind::Audio => {
                                if mime == "audio/wav" {
                                    duration_ms =
                                        wav_duration_ms(playback_bg.as_ref(), &path, &mut file);
                                }
                            }
                            ChatMediaKind::Image if mime != "image/svg+xml" => {
                                if len <= MAX_IMAGE_PREVIEW_BYTES as u64 {
                                    let (bytes, _) = read_file_chunk(
                                        &mut file,
                                        len,
                                        0,
                                        MAX_IMAGE_PREVIEW_BYTES,
                                    )?;
                                    image_bytes = bytes;
                                } else {
                                    truncated = true;
                                }
                            }
                            ChatMediaKind::Document
                            | ChatMediaKind::Code
                            | ChatMediaKind::Table
                            | ChatMediaKind::Webpage
                            | ChatMediaKind::Diagram => {
                                let (bytes, next) =
                                    read_file_chunk(&mut file, len, 0, MAX_TEXT_PREVIEW_BYTES)?;
                                let (decoded, utf8_trunc) =
                                    clamp_utf8(&bytes, MAX_TEXT_PREVIEW_BYTES);
                                text = Some(decoded);
                                truncated = next.is_some() || utf8_trunc;
                            }
                            _ => {}
                        }
                        Ok::<_, String>(LoadedMediaPreview {
                            title: name_for_bg.clone(),
                            file_name: name_for_bg,
                            mime_type: mime,
                            media_kind,
                            size_bytes: Some(len),
                            duration_ms,
                            language,
                            text,
                            image_bytes,
                            truncated,
                        })
                    })
                    .await
                    .map_err(|_| "Could not read this file.".to_owned())??;
                    if meetings.book().await?.get(&project.id) != Some(project) {
                        return Err("This project changed. Refresh and try again.".into());
                    }
                    Ok(preview)
                }
                SourceKind::Folder => Err("Folders cannot be previewed as a single file.".into()),
            }
        }
        ChatMediaSource::Attachment {
            chat_id,
            attachment_id,
        } => {
            let store = files
                .ok_or("Attachment storage is unavailable on this computer.")?
                .clone();
            let resolved = crate::chat_media::resolve_chat_attachment(
                &chat_id,
                &attachment_id,
                memory,
                live_attachments,
            )
            .await?;
            let widget_title = match &resolved {
                crate::chat_media::ResolvedChatAttachment::MediaWidget(item) => {
                    Some(item.title.clone())
                }
                crate::chat_media::ResolvedChatAttachment::Attachment(_) => None,
            };
            let key = attachment_id;
            let loaded = tokio::task::spawn_blocking(move || store.load(&key))
                .await
                .map_err(|_| "Could not read this attachment.".to_owned())?
                .map_err(|e| e.to_string())?;
            let att = loaded.attachment;
            let title = widget_title.unwrap_or_else(|| att.name.clone());
            let media_kind = ChatMediaKind::from_mime_and_name(&att.mime_type, &att.name);
            let duration_ms = loaded.media.first().and_then(|m| m.duration_millis);
            let (image_bytes, text, truncated) = match media_kind {
                ChatMediaKind::Image => {
                    if let Some(part) = loaded
                        .media
                        .iter()
                        .find(|m| m.mime_type.starts_with("image/"))
                        && part.data.len() <= MAX_IMAGE_PREVIEW_BYTES
                    {
                        (part.data.clone(), None, false)
                    } else if !att.thumbnail.is_empty()
                        && att.thumbnail.len() <= MAX_IMAGE_PREVIEW_BYTES
                    {
                        (att.thumbnail, None, true)
                    } else {
                        (Vec::new(), None, true)
                    }
                }
                ChatMediaKind::Audio | ChatMediaKind::Video => (Vec::new(), None, false),
                _ => {
                    if loaded.text.is_empty() {
                        (Vec::new(), None, false)
                    } else {
                        let (t, trunc) = clamp_utf8(loaded.text.as_bytes(), MAX_TEXT_PREVIEW_BYTES);
                        (Vec::new(), Some(t), trunc)
                    }
                }
            };
            Ok(LoadedMediaPreview {
                title,
                file_name: att.name.clone(),
                mime_type: att.mime_type,
                media_kind,
                size_bytes: Some(att.size_bytes),
                duration_ms,
                language: language_from_name(&att.name),
                text,
                image_bytes,
                truncated,
            })
        }
    }
}
