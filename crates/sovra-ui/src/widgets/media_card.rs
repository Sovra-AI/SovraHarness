//! Inline media cards for chat conversations (`AgUiWidget::MediaItem`,
//! upgraded `AgUiWidget::ArtifactSaved`, and clickable attachments).
//!
//! Security: HTML, SVG, and Mermaid are NEVER executed inside GPUI. They
//! preview strictly as syntax-highlighted source with a local-only
//! **Open in browser** control.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, text::TextView,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, ElementId, Image, ImageSource,
    InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, img,
    prelude::FluentBuilder as _, relative,
};
use sovra_core::artifacts::{Artifact, ArtifactKind};
use sovra_core::chat_media::{ChatMediaItem, ChatMediaKind, ChatMediaSource, parse_csv_preview};
use sovra_core::files::Attachment;
use sovra_core::media_playback::{LoadedMediaPreview, MediaPlaybackCommand, MediaPlaybackState};
use sovra_core::projects::{
    ProjectCommand, ProjectSource, RecordingCommand, SavedRecording, SourceKind,
};
use sovra_core::{Command, LocalZone};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

/// Maximum rows/columns rendered inline for a table/CSV card.
const INLINE_TABLE_MAX_ROWS: usize = 5;
const INLINE_TABLE_MAX_COLS: usize = 6;
/// Step size when using the keyboard-accessible seek buttons on audio cards.
const SEEK_STEP_MS: u64 = 10_000;

pub(crate) fn media_icon(kind: ChatMediaKind) -> IconName {
    match kind {
        ChatMediaKind::Audio => IconName::Music,
        ChatMediaKind::Video => IconName::Video,
        ChatMediaKind::Image => IconName::Image,
        ChatMediaKind::Pdf | ChatMediaKind::Document => IconName::FileText,
        ChatMediaKind::Code => IconName::Code,
        ChatMediaKind::Table => IconName::Table,
        ChatMediaKind::Webpage => IconName::Globe,
        ChatMediaKind::Diagram => IconName::Workflow,
        ChatMediaKind::Screen => IconName::AppWindow,
        ChatMediaKind::File => IconName::File,
    }
}

pub(crate) fn preview_is_source(kind: ChatMediaKind) -> bool {
    matches!(
        kind,
        ChatMediaKind::Code | ChatMediaKind::Webpage | ChatMediaKind::Diagram
    )
}

pub(crate) fn opens_in_browser(item: &ChatMediaItem) -> bool {
    if matches!(
        item.media_kind,
        ChatMediaKind::Webpage | ChatMediaKind::Diagram
    ) {
        return true;
    }
    matches!(
        &item.source,
        ChatMediaSource::Artifact { artifact_kind, .. }
            if artifact_kind.info().opens_in_browser && *artifact_kind != ArtifactKind::Project
    )
}

pub(crate) fn format_duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else if bytes < 1024 * 1024 * 1024 {
        let mb_tenths = (bytes * 10).div_ceil(1024 * 1024);
        format!("{}.{} MB", mb_tenths / 10, mb_tenths % 10)
    } else {
        let gb_tenths = (bytes * 10).div_ceil(1024 * 1024 * 1024);
        format!("{}.{} GB", gb_tenths / 10, gb_tenths % 10)
    }
}

pub(crate) fn infer_language(file_name: &str) -> Option<String> {
    let (_, ext) = file_name.rsplit_once('.')?;
    let lang = match ext.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "html" | "htm" => "html",
        "css" | "scss" => "css",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" | "svg" => "xml",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "go" => "go",
        "rb" => "ruby",
        "kt" => "kotlin",
        "swift" => "swift",
        "java" => "java",
        "c" | "h" => "c",
        "cpp" | "hpp" => "cpp",
        "mmd" | "mermaid" => "mermaid",
        _ => return None,
    };
    Some(lang.to_owned())
}

pub(crate) fn subtitle_for(item: &ChatMediaItem) -> String {
    let mut parts = vec![item.media_kind.label().to_owned()];
    if let Some(lang) = &item.language
        && !lang.trim().is_empty()
        && item.media_kind == ChatMediaKind::Code
    {
        parts.push(lang.clone());
    }
    if let Some(bytes) = item.size_bytes {
        parts.push(format_bytes(bytes));
    }
    if let Some(duration_ms) = item.duration_ms {
        parts.push(format_duration(duration_ms));
    }
    parts.join(" · ")
}

/// Safe Markdown view for inline cards and the full-screen lightbox:
/// disables remote image fetches and link navigation.
pub(crate) fn safe_markdown(id: impl Into<ElementId>, text: &str, cx: &App) -> impl IntoElement {
    TextView::markdown(id, text.to_owned())
        .w_full()
        .min_w_0()
        .style(design::markdown_style(cx))
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .on_link_click(|_, _, _, _| {})
        .selectable(true)
        .scrollable(false)
}

/// Parse a simple pipe-delimited Markdown table into headers and rows.
pub(crate) fn parse_markdown_table(
    text: &str,
    max_rows: usize,
    max_cols: usize,
) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    if max_rows == 0 || max_cols == 0 {
        return None;
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() < 2 || !lines[0].contains('|') {
        return None;
    }
    let split_row = |line: &str| -> Vec<String> {
        line.trim_matches('|')
            .split('|')
            .take(max_cols)
            .map(|cell| cell.trim().to_owned())
            .collect()
    };
    let is_separator = |line: &str| {
        line.contains('|')
            && line
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
            && line.contains('-')
    };
    let headers = split_row(lines[0]);
    if headers.is_empty() || !is_separator(lines[1]) {
        return None;
    }
    let mut rows = Vec::new();
    for line in &lines[2..] {
        if !line.contains('|') || rows.len() >= max_rows {
            break;
        }
        rows.push(split_row(line));
    }
    Some((headers, rows))
}

/// Parse table data from either CSV/TSV or a Markdown pipe table.
pub(crate) fn parse_table_data(
    text: &str,
    max_rows: usize,
    max_cols: usize,
) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    parse_markdown_table(text, max_rows, max_cols)
        .or_else(|| parse_csv_preview(text, max_rows, max_cols))
}

/// Render a bounded, horizontally scrollable table grid using design tokens.
pub(crate) fn render_table_grid(
    headers: &[String],
    rows: &[Vec<String>],
    id_prefix: &str,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let border = cx.theme().border;
    let col_count = headers.len().max(1);
    let header_row = h_flex()
        .w_full()
        .min_w_0()
        .bg(t.subtle)
        .border_b_1()
        .border_color(border)
        .children(headers.iter().enumerate().map(|(col_idx, header)| {
            div()
                .id(SharedString::from(format!("{id_prefix}-h-{col_idx}")))
                .flex_1()
                .min_w(t.media.table_col_min_width)
                .max_w(t.media.table_col_max_width)
                .px(t.space.small)
                .py(t.space.compact)
                .border_r_1()
                .border_color(border)
                .sovra_text(TextRole::Caption, cx)
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .truncate()
                .child(header.clone())
        }));
    let body_rows = rows.iter().enumerate().map(|(row_idx, row)| {
        h_flex()
            .w_full()
            .min_w_0()
            .border_b_1()
            .border_color(border)
            .children((0..col_count).map(|col_idx| {
                let cell = row.get(col_idx).cloned().unwrap_or_default();
                div()
                    .id(SharedString::from(format!(
                        "{id_prefix}-r-{row_idx}-c-{col_idx}"
                    )))
                    .flex_1()
                    .min_w(t.media.table_col_min_width)
                    .max_w(t.media.table_col_max_width)
                    .px(t.space.small)
                    .py(t.space.compact)
                    .border_r_1()
                    .border_color(border)
                    .sovra_text(TextRole::Caption, cx)
                    .truncate()
                    .child(cell)
            }))
    });
    div()
        .id(SharedString::from(format!("{id_prefix}-grid")))
        .test_support()
        .role(Role::Table)
        .aria_label("Table preview")
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        .rounded(t.radius.small)
        .border_1()
        .border_color(border)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .child(header_row)
                .children(body_rows),
        )
        .into_any_element()
}

pub(crate) fn item_from_attachment(chat_id: &str, file: &Attachment) -> ChatMediaItem {
    let media_kind = ChatMediaKind::from_mime_and_name(&file.mime_type, &file.name);
    let language = infer_language(&file.name);
    ChatMediaItem {
        id: format!("attachment-{chat_id}-{}", file.id),
        title: file.name.clone(),
        file_name: file.name.clone(),
        mime_type: file.mime_type.clone(),
        media_kind,
        size_bytes: Some(file.size_bytes),
        duration_ms: None,
        language,
        preview_text: file
            .note
            .clone()
            .map(|n| ChatMediaItem::truncate_preview(&n)),
        source: ChatMediaSource::Attachment {
            chat_id: chat_id.to_owned(),
            attachment_id: file.id.clone(),
        },
    }
}

pub(crate) fn item_from_artifact(artifact: &Artifact) -> ChatMediaItem {
    let info = artifact.kind.info();
    // A workflow is read as its steps. The runtime writes those, with the
    // names of the connected apps, when the card or the viewer asks for them.
    let read_as_steps = artifact.kind == ArtifactKind::Workflow;
    let preview_source = if artifact.kind == ArtifactKind::Screen {
        sovra_core::screens::summary_of(&artifact.content)
    } else if read_as_steps {
        String::new()
    } else {
        artifact.content.clone()
    };
    let preview_text = (!preview_source.trim().is_empty())
        .then(|| ChatMediaItem::truncate_preview(&preview_source));
    let file_name = format!(
        "{}.{}",
        slugify_title(&artifact.title, info.label),
        if read_as_steps { "md" } else { info.extension }
    );
    ChatMediaItem {
        id: artifact.id.clone(),
        title: artifact.title.clone(),
        file_name,
        mime_type: if read_as_steps {
            "text/markdown"
        } else {
            info.mime
        }
        .to_owned(),
        media_kind: ChatMediaKind::from_artifact_kind(artifact.kind),
        size_bytes: (!read_as_steps)
            .then(|| u64::try_from(artifact.content.len()).unwrap_or(u64::MAX)),
        duration_ms: None,
        language: (!artifact.language.trim().is_empty()).then(|| artifact.language.clone()),
        preview_text,
        source: ChatMediaSource::Artifact {
            artifact_id: artifact.id.clone(),
            artifact_kind: artifact.kind,
            updated_at_ms: Some(artifact.updated_at.0),
        },
    }
}

pub(crate) fn item_from_recording(recording: &SavedRecording, zone: &LocalZone) -> ChatMediaItem {
    ChatMediaItem {
        id: format!("recording-{}-{}", recording.project_id, recording.name),
        title: recording.title_in(zone),
        file_name: recording.name.clone(),
        mime_type: recording.source.mime_type().to_owned(),
        media_kind: recording.source.media_kind(),
        size_bytes: Some(recording.bytes),
        duration_ms: None,
        language: None,
        preview_text: None,
        source: ChatMediaSource::Recording {
            project_id: recording.project_id.clone(),
            name: recording.name.clone(),
            recorded_at_ms: recording.recorded_at.0,
        },
    }
}

pub(crate) fn item_from_project_source(
    project_id: &str,
    project_revision: u64,
    source_index: usize,
    source: &ProjectSource,
    updated_at_ms: i64,
) -> ChatMediaItem {
    let title = source.label();
    let file_name = source
        .path
        .file_name()
        .map_or_else(|| title.clone(), |n| n.to_string_lossy().into_owned());
    let media_kind = match source.kind {
        SourceKind::Note => ChatMediaKind::Document,
        SourceKind::Folder => ChatMediaKind::File,
        SourceKind::File => ChatMediaKind::from_mime_and_name("", &file_name),
    };
    let mime_type = match media_kind {
        ChatMediaKind::Pdf => "application/pdf",
        ChatMediaKind::Table => "text/csv",
        ChatMediaKind::Webpage => "text/html",
        ChatMediaKind::Diagram => "text/vnd.mermaid",
        ChatMediaKind::Document | ChatMediaKind::Code => "text/plain",
        ChatMediaKind::Audio => "audio/wav",
        ChatMediaKind::Video => "video/mp4",
        ChatMediaKind::Image => "image/png",
        ChatMediaKind::Screen | ChatMediaKind::File => "application/octet-stream",
    }
    .to_owned();
    let source_id =
        sovra_core::remote_control::data::library::source_id(project_revision, source_index);
    ChatMediaItem {
        id: format!("source-{project_id}-{source_id}"),
        title,
        file_name: file_name.clone(),
        mime_type,
        media_kind,
        size_bytes: None,
        duration_ms: None,
        language: infer_language(&file_name),
        preview_text: None,
        source: ChatMediaSource::ProjectSource {
            project_id: project_id.to_owned(),
            source_id,
            updated_at_ms,
        },
    }
}

fn slugify_title(title: &str, fallback: &str) -> String {
    let base = if title.trim().is_empty() {
        fallback
    } else {
        title.trim()
    };
    let slug: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "artifact".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Snapshot of playback state scoped to one media item.
pub(crate) struct ItemPlayback {
    pub(crate) loading: bool,
    pub(crate) playing: bool,
    pub(crate) paused: bool,
    pub(crate) position_ms: u64,
    pub(crate) duration_ms: u64,
    pub(crate) error: Option<String>,
}

impl ItemPlayback {
    pub(crate) fn for_item(state: &MediaPlaybackState, item: &ChatMediaItem) -> Self {
        let fallback_duration = item.duration_ms.unwrap_or(0);
        match state {
            MediaPlaybackState::Loading { item_id } if item_id == &item.id => Self {
                loading: true,
                playing: false,
                paused: false,
                position_ms: 0,
                duration_ms: fallback_duration,
                error: None,
            },
            MediaPlaybackState::Playing {
                item_id,
                position_ms,
                duration_ms,
            } if item_id == &item.id => Self {
                loading: false,
                playing: true,
                paused: false,
                position_ms: *position_ms,
                duration_ms: (*duration_ms).max(fallback_duration),
                error: None,
            },
            MediaPlaybackState::Paused {
                item_id,
                position_ms,
                duration_ms,
            } if item_id == &item.id => Self {
                loading: false,
                playing: false,
                paused: true,
                position_ms: *position_ms,
                duration_ms: (*duration_ms).max(fallback_duration),
                error: None,
            },
            MediaPlaybackState::Error { item_id, message } if item_id == &item.id => Self {
                loading: false,
                playing: false,
                paused: false,
                position_ms: 0,
                duration_ms: fallback_duration,
                error: Some(message.clone()),
            },
            _ => Self {
                loading: false,
                playing: false,
                paused: false,
                position_ms: 0,
                duration_ms: fallback_duration,
                error: None,
            },
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.loading || self.playing || self.paused
    }
}

/// Shared audio transport bar used by both inline cards and the full-screen lightbox.
pub(crate) fn render_audio_controls(
    item: &ChatMediaItem,
    playback: &MediaPlaybackState,
    id_prefix: &str,
    key: usize,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let pb = ItemPlayback::for_item(playback, item);
    let progress_ratio = if pb.duration_ms > 0 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "progress bar ratio only needs visual precision"
        )]
        let ratio = (pb.position_ms as f32 / pb.duration_ms as f32).clamp(0.0, 1.0);
        ratio
    } else {
        0.0
    };
    let time_readout = if pb.duration_ms > 0 {
        format!(
            "{} / {}",
            format_duration(pb.position_ms),
            format_duration(pb.duration_ms)
        )
    } else if pb.loading {
        "Loading…".to_owned()
    } else {
        format_duration(pb.position_ms)
    };
    let play_item = item.clone();
    let toggle_label = if pb.playing {
        "Pause"
    } else if pb.paused {
        "Resume"
    } else {
        "Play"
    };
    let toggle_icon = if pb.playing {
        IconName::Pause
    } else {
        IconName::Play
    };
    let mut row = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(
            design::primary_button(
                SharedString::from(format!("{id_prefix}-toggle-{key}")),
                toggle_label,
                cx,
            )
            .small()
            .icon(Icon::new(toggle_icon))
            .accessibility_label(format!("{toggle_label} {}", item.title))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.toggle_media_audio(&play_item, cx);
            })),
        );
    if pb.active() {
        row = row.child(
            design::button(
                SharedString::from(format!("{id_prefix}-stop-{key}")),
                "Stop",
                cx,
            )
            .small()
            .ghost()
            .icon(Icon::new(IconName::Square))
            .accessibility_label(format!("Stop {}", item.title))
            .on_click(cx.listener(|_shell, _, _, cx| {
                Shell::send_media_playback(MediaPlaybackCommand::Stop, cx);
            })),
        );
    }
    if (pb.playing || pb.paused) && pb.duration_ms > 0 {
        let back_pos = pb.position_ms.saturating_sub(SEEK_STEP_MS);
        let fwd_pos = (pb.position_ms.saturating_add(SEEK_STEP_MS)).min(pb.duration_ms);
        row = row
            .child(
                design::button(
                    SharedString::from(format!("{id_prefix}-back-{key}")),
                    "-10s",
                    cx,
                )
                .xsmall()
                .ghost()
                .accessibility_label("Seek back 10 seconds")
                .on_click(cx.listener(move |_shell, _, _, cx| {
                    Shell::send_media_playback(
                        MediaPlaybackCommand::Seek {
                            position_ms: back_pos,
                        },
                        cx,
                    );
                })),
            )
            .child(
                design::button(
                    SharedString::from(format!("{id_prefix}-forward-{key}")),
                    "+10s",
                    cx,
                )
                .xsmall()
                .ghost()
                .accessibility_label("Seek forward 10 seconds")
                .on_click(cx.listener(move |_shell, _, _, cx| {
                    Shell::send_media_playback(
                        MediaPlaybackCommand::Seek {
                            position_ms: fwd_pos,
                        },
                        cx,
                    );
                })),
            );
    }
    row = row.child(
        div()
            .id(SharedString::from(format!("{id_prefix}-time-{key}")))
            .test_support()
            .role(Role::Status)
            .aria_label(format!("Playback time: {time_readout}"))
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(time_readout),
    );
    let reduce_motion = cx.reduce_motion();
    let bar = div()
        .id(SharedString::from(format!("{id_prefix}-progress-{key}")))
        .test_support()
        .role(Role::ProgressIndicator)
        .aria_label(format!("Audio progress for {}", item.title))
        .w_full()
        .h(t.media.audio_bar_height)
        .rounded(t.radius.pill)
        .bg(t.subtle)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(if reduce_motion && pb.loading {
                    0.5
                } else {
                    progress_ratio
                }))
                .rounded(t.radius.pill)
                .bg(if pb.error.is_some() {
                    theme.danger
                } else {
                    t.accent.violet
                }),
        );
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(row)
        .child(bar)
        .when_some(pb.error, |col, message| {
            col.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-error-{key}")))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(theme.danger)
                    .child(message),
            )
        })
        .into_any_element()
}

/// Render a type-aware inline card for a [`ChatMediaItem`].
pub(crate) fn render_media_card(
    item: &ChatMediaItem,
    key: usize,
    playback: &MediaPlaybackState,
    cached_preview: Option<&LoadedMediaPreview>,
    thumbnail: Option<Arc<Image>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let subtitle = subtitle_for(item);
    let preview_text = cached_preview
        .and_then(|p| p.text.as_deref())
        .or(item.preview_text.as_deref());
    let mut card = v_flex()
        .id(("media-card", key))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{}: {}", item.media_kind.label(), item.title))
        .w_full()
        .max_w(t.media.card_max_width)
        .min_w_0()
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.small)
        .gap(t.space.small)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(
                    h_flex()
                        .size(t.layout.icon_medium)
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.small)
                        .bg(t.subtle)
                        .child(
                            Icon::new(media_icon(item.media_kind))
                                .small()
                                .text_color(theme.primary),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .id(("media-card-title", key))
                                .test_support()
                                .sovra_text(TextRole::Body, cx)
                                .text_ellipsis()
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .id(("media-card-subtitle", key))
                                .test_support()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .text_ellipsis()
                                .child(subtitle),
                        ),
                ),
        );

    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact);

    match item.media_kind {
        ChatMediaKind::Audio => {
            card = card.child(render_audio_controls(
                item,
                playback,
                "media-audio",
                key,
                cx,
            ));
        }
        ChatMediaKind::Video => {
            if let ChatMediaSource::Recording {
                project_id, name, ..
            } = &item.source
            {
                let project_id = project_id.clone();
                let name = name.clone();
                actions = actions.child(
                    design::primary_button(("media-video-play", key), "Play in media player", cx)
                        .small()
                        .icon(Icon::new(IconName::Play))
                        .accessibility_label(format!("Play {} in media player", item.title))
                        .on_click(move |_, _, cx| {
                            if crate::remote_control_view::decline_phone_action(
                                "Video playback opens on your computer.",
                                cx,
                            ) {
                                return;
                            }
                            let _ = cx.global::<RuntimeClient>().0.send(Command::Projects(
                                ProjectCommand::Recording(RecordingCommand::Open {
                                    id: project_id.clone(),
                                    name: name.clone(),
                                }),
                            ));
                        }),
                );
            }
        }
        ChatMediaKind::Image => {
            if let Some(image) = thumbnail {
                let click_item = item.clone();
                card = card.child(
                    div()
                        .id(("media-image-preview", key))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Expand {}", item.title))
                        .cursor_pointer()
                        .w_full()
                        .max_h(t.media.inline_image_max_height)
                        .overflow_hidden()
                        .rounded(t.radius.small)
                        .bg(t.subtle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.open_media_lightbox(click_item.clone(), window, cx);
                        }))
                        .child(
                            img(image)
                                .max_h(t.media.inline_image_max_height)
                                .max_w_full()
                                .rounded(t.radius.small),
                        ),
                );
            }
            if let Some(note) = preview_text
                && !note.trim().is_empty()
            {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .text_ellipsis()
                        .child(note.to_owned()),
                );
            }
        }
        ChatMediaKind::Document | ChatMediaKind::Pdf => {
            if let Some(text) = preview_text
                && !text.trim().is_empty()
            {
                let snippet = ChatMediaItem::truncate_preview(text);
                card = card.child(
                    div()
                        .id(("media-doc-preview", key))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .max_h(t.media.inline_preview_max_height)
                        .overflow_hidden()
                        .p(t.space.small)
                        .rounded(t.radius.small)
                        .bg(t.subtle)
                        .child(safe_markdown(("media-doc-md", key), &snippet, cx)),
                );
            }
        }
        ChatMediaKind::Table => {
            if let Some(text) = preview_text
                && !text.trim().is_empty()
            {
                if let Some((headers, rows)) =
                    parse_table_data(text, INLINE_TABLE_MAX_ROWS, INLINE_TABLE_MAX_COLS)
                {
                    card = card.child(render_table_grid(
                        &headers,
                        &rows,
                        &format!("media-table-{key}"),
                        cx,
                    ));
                } else {
                    card = card.child(
                        div()
                            .id(("media-table-fallback", key))
                            .test_support()
                            .w_full()
                            .max_h(t.media.inline_preview_max_height)
                            .overflow_hidden()
                            .child(crate::artifacts_view::coloured_source("csv", text, cx)),
                    );
                }
            }
            if let Some(text) = preview_text {
                let copy = text.to_owned();
                actions = actions.child(
                    design::button(("media-copy", key), "Copy", cx)
                        .small()
                        .ghost()
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        }),
                );
            }
        }
        ChatMediaKind::Code | ChatMediaKind::Webpage | ChatMediaKind::Diagram => {
            let lang = item.language.as_deref().unwrap_or(match item.media_kind {
                ChatMediaKind::Webpage => "html",
                ChatMediaKind::Diagram => "mermaid",
                _ => "",
            });
            if let Some(text) = preview_text
                && !text.trim().is_empty()
            {
                card = card.child(
                    div()
                        .id(("media-source-preview", key))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .max_h(t.media.inline_preview_max_height)
                        .overflow_hidden()
                        .child(crate::artifacts_view::coloured_source(lang, text, cx)),
                );
            }
            if matches!(
                item.media_kind,
                ChatMediaKind::Webpage | ChatMediaKind::Diagram
            ) {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Source preview · open in browser to run or view live."),
                );
            }
            if let Some(text) = preview_text {
                let copy = text.to_owned();
                actions = actions.child(
                    design::button(("media-copy", key), "Copy", cx)
                        .small()
                        .ghost()
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        }),
                );
            }
            if opens_in_browser(item) && matches!(item.source, ChatMediaSource::Artifact { .. }) {
                let open_item = item.clone();
                actions = actions.child(
                    design::primary_button(("media-open-browser", key), "Open in browser", cx)
                        .small()
                        .icon(Icon::new(IconName::ExternalLink))
                        .accessibility_label(format!("Open {} in browser", item.title))
                        .on_click(cx.listener(move |_shell, _, _, cx| {
                            Shell::open_media_in_browser(&open_item, cx);
                        })),
                );
            }
        }
        ChatMediaKind::Screen => {
            if let Some(summary) = preview_text
                && !summary.trim().is_empty()
            {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(summary.to_owned()),
                );
            }
            if let ChatMediaSource::Artifact { artifact_id, .. } = &item.source {
                let screen_id = artifact_id.clone();
                actions = actions.child(
                    design::primary_button(("media-open-screen", key), "Open", cx)
                        .small()
                        .icon(Icon::new(IconName::AppWindow))
                        .accessibility_label(format!("Open screen {}", item.title))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.open_screen(&screen_id, cx);
                        })),
                );
            }
        }
        ChatMediaKind::File => {
            if let Some(note) = preview_text
                && !note.trim().is_empty()
            {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(note.to_owned()),
                );
            }
        }
    }

    if item.media_kind != ChatMediaKind::Screen {
        let expand_item = item.clone();
        actions = actions.child(
            design::button(("media-expand", key), "Expand", cx)
                .small()
                .ghost()
                .icon(Icon::new(IconName::Maximize2))
                .accessibility_label(format!("Expand {}", item.title))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_media_lightbox(expand_item.clone(), window, cx);
                })),
        );
    }

    if let ChatMediaSource::Artifact { artifact_id, .. } = &item.source
        && item.media_kind != ChatMediaKind::Screen
    {
        let open_id = artifact_id.clone();
        actions = actions.child(
            design::button(("media-open-artifact", key), "Open in Artifacts", cx)
                .small()
                .ghost()
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_artifact(&open_id, cx);
                })),
        );
    }

    card.child(actions).into_any_element()
}
