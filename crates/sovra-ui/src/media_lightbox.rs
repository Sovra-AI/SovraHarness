//! Full-screen media preview overlay for inline chat media cards, recordings,
//! artifacts, project sources, and attachments.
//!
//! Security: HTML, SVG, and Mermaid are NEVER executed inside GPUI. They
//! display strictly as syntax-highlighted source with a local-only
//! **Open in browser** control.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FocusHandle, Image, ImageFormat, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Role, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, img, prelude::FluentBuilder as _,
};
use sovra_core::Command;
use sovra_core::chat_media::{ChatMediaItem, ChatMediaKind, ChatMediaSource};
use sovra_core::media_playback::LoadedMediaPreview;
use sovra_core::projects::{ProjectCommand, RecordingCommand};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;
use crate::widgets::media_card::{
    format_bytes, format_duration, media_icon, opens_in_browser, parse_table_data,
    preview_is_source, render_audio_controls, render_table_grid, safe_markdown,
};

/// Maximum entries retained in the in-memory lightbox preview cache.
const PREVIEW_CACHE_LIMIT: usize = 32;
/// Maximum in-flight inline image preview fetches at once.
const INLINE_PREFETCH_LIMIT: usize = 16;
const FULL_TABLE_MAX_ROWS: usize = 200;
const FULL_TABLE_MAX_COLS: usize = 32;

pub(crate) struct MediaLightbox {
    pub(crate) item: ChatMediaItem,
    pub(crate) request_id: Option<String>,
    pub(crate) loaded: Option<LoadedMediaPreview>,
    pub(crate) error: Option<String>,
    pub(crate) loading: bool,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) previous_focus: Option<FocusHandle>,
    pub(crate) cached_image: Option<Arc<Image>>,
}

impl Shell {
    /// Open the full-screen media lightbox for `item` and request full preview
    /// bytes/text if not already cached.
    pub(crate) fn open_media_lightbox(
        &mut self,
        item: ChatMediaItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous_focus = window.focused(cx);
        let focus_handle = cx.focus_handle();
        let cached = self.media_preview_cache.get(&item.id).cloned();
        let (loaded, cached_image, loading, request_id) = if let Some(preview) = cached {
            let image = self
                .media_inline_images
                .get(&item.id)
                .cloned()
                .or_else(|| decode_preview_image(&preview));
            (Some(preview), image, false, None)
        } else {
            let needs_load = matches!(
                item.media_kind,
                ChatMediaKind::Image
                    | ChatMediaKind::Document
                    | ChatMediaKind::Pdf
                    | ChatMediaKind::Code
                    | ChatMediaKind::Table
                    | ChatMediaKind::Webpage
                    | ChatMediaKind::Diagram
                    | ChatMediaKind::File
            );
            if needs_load {
                self.media_preview_seq = self.media_preview_seq.wrapping_add(1);
                let req_id = format!("media-preview-{}", self.media_preview_seq);
                let sent = cx
                    .global::<RuntimeClient>()
                    .0
                    .send(Command::LoadMediaPreview {
                        request_id: req_id.clone(),
                        source: item.source.clone(),
                    })
                    .is_ok();
                (None, None, sent, sent.then_some(req_id))
            } else {
                (None, None, false, None)
            }
        };
        self.media_lightbox = Some(MediaLightbox {
            item,
            request_id,
            loaded,
            error: None,
            loading,
            focus_handle: focus_handle.clone(),
            previous_focus,
            cached_image,
        });
        focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_media_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lightbox) = self.media_lightbox.take()
            && let Some(prev) = lightbox.previous_focus
        {
            prev.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn retry_media_lightbox(&mut self, cx: &mut Context<Self>) {
        let Some(lightbox) = self.media_lightbox.as_mut() else {
            return;
        };
        self.media_preview_seq = self.media_preview_seq.wrapping_add(1);
        let req_id = format!("media-preview-{}", self.media_preview_seq);
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::LoadMediaPreview {
                request_id: req_id.clone(),
                source: lightbox.item.source.clone(),
            })
            .is_ok();
        lightbox.loading = sent;
        lightbox.error = (!sent).then(|| "Couldn’t request the preview. Try again.".to_owned());
        lightbox.request_id = sent.then_some(req_id);
        cx.notify();
    }

    pub(crate) fn prefetch_inline_media_images(&mut self, cx: &mut Context<Self>) {
        if self.media_inline_requests.len() >= INLINE_PREFETCH_LIMIT {
            return;
        }
        let mut to_fetch = Vec::new();
        for msg in self.state.messages.iter().rev() {
            for widget in &msg.widgets {
                let sovra_core::AgUiWidget::MediaItem(item) = widget else {
                    continue;
                };
                if item.media_kind != ChatMediaKind::Image || item.mime_type == "image/svg+xml" {
                    continue;
                }
                if self.media_inline_images.contains_key(&item.id)
                    || self.media_preview_cache.contains_key(&item.id)
                    || self.media_inline_requests.values().any(|id| id == &item.id)
                {
                    continue;
                }
                to_fetch.push((item.id.clone(), item.source.clone()));
                if self.media_inline_requests.len() + to_fetch.len() >= INLINE_PREFETCH_LIMIT {
                    break;
                }
            }
            if self.media_inline_requests.len() + to_fetch.len() >= INLINE_PREFETCH_LIMIT {
                break;
            }
        }
        for (item_id, source) in to_fetch {
            self.media_preview_seq = self.media_preview_seq.wrapping_add(1);
            let req_id = format!("media-preview-{}", self.media_preview_seq);
            let sent = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::LoadMediaPreview {
                    request_id: req_id.clone(),
                    source,
                })
                .is_ok();
            if sent {
                self.media_inline_requests.insert(req_id, item_id);
            }
        }
    }

    pub(crate) fn handle_media_preview_loaded(
        &mut self,
        request_id: &str,
        result: Result<LoadedMediaPreview, String>,
        cx: &mut Context<Self>,
    ) {
        let inline_item_id = self.media_inline_requests.remove(request_id);
        let lightbox_match = self
            .media_lightbox
            .as_ref()
            .is_some_and(|lb| lb.request_id.as_deref() == Some(request_id));
        if !lightbox_match && inline_item_id.is_none() {
            return;
        }
        match result {
            Ok(preview) => {
                let decoded = decode_preview_image(&preview);
                let cache_key = if lightbox_match {
                    self.media_lightbox
                        .as_ref()
                        .map(|lb| lb.item.id.clone())
                        .or(inline_item_id)
                } else {
                    inline_item_id
                };
                if let Some(key) = cache_key {
                    if self.media_preview_cache.len() >= PREVIEW_CACHE_LIMIT {
                        self.media_preview_cache.clear();
                    }
                    self.media_preview_cache
                        .insert(key.clone(), preview.clone());
                    if let Some(image) = decoded.clone() {
                        if self.media_inline_images.len() >= PREVIEW_CACHE_LIMIT {
                            self.media_inline_images.clear();
                        }
                        self.media_inline_images.insert(key.clone(), image);
                    }
                    if let Some(lightbox) = self.media_lightbox.as_mut()
                        && (lightbox_match || lightbox.item.id == key)
                    {
                        lightbox.loading = false;
                        lightbox.request_id = None;
                        lightbox.cached_image = decoded;
                        lightbox.loaded = Some(preview);
                        lightbox.error = None;
                    }
                }
                cx.notify();
            }
            Err(message) => {
                if lightbox_match && let Some(lightbox) = self.media_lightbox.as_mut() {
                    lightbox.loading = false;
                    lightbox.request_id = None;
                    lightbox.error = Some(message);
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn toggle_media_audio(&mut self, item: &ChatMediaItem, cx: &mut Context<Self>) {
        use sovra_core::media_playback::{MediaPlaybackCommand, MediaPlaybackState};
        let command = match &self.media_playback {
            MediaPlaybackState::Playing { item_id, .. } if item_id == &item.id => {
                MediaPlaybackCommand::Pause
            }
            MediaPlaybackState::Paused { item_id, .. } if item_id == &item.id => {
                MediaPlaybackCommand::Resume
            }
            _ => MediaPlaybackCommand::Play {
                item_id: item.id.clone(),
                source: item.source.clone(),
            },
        };
        let _ = Self::send_media_playback(command, cx);
    }

    pub(crate) fn send_media_playback(
        command: sovra_core::media_playback::MediaPlaybackCommand,
        cx: &mut Context<Self>,
    ) -> bool {
        if crate::remote_control_view::decline_phone_action(
            "Audio playback runs on your computer.",
            cx,
        ) {
            return false;
        }
        cx.global::<RuntimeClient>()
            .0
            .send(Command::MediaPlayback(command))
            .is_ok()
    }

    pub(crate) fn open_media_in_browser(item: &ChatMediaItem, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action(
            "Open webpages directly on your computer.",
            cx,
        ) {
            return;
        }
        if let ChatMediaSource::Artifact { artifact_id, .. } = &item.source {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Artifacts(
                sovra_core::artifacts::ArtifactCommand::Open {
                    id: artifact_id.clone(),
                },
            ));
        }
    }

    pub(crate) fn present_media_in_chat(&mut self, item: ChatMediaItem, cx: &mut Context<Self>) {
        let session_id = self.state.session_id.clone();
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::PresentInChat { session_id, item });
        self.select_tab(sovra_core::NavTab::Chat, cx);
    }
}

fn decode_preview_image(preview: &LoadedMediaPreview) -> Option<Arc<Image>> {
    if preview.image_bytes.is_empty() {
        return None;
    }
    let format = match preview.mime_type.as_str() {
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        "image/svg+xml" => return None,
        _ => ImageFormat::Png,
    };
    Some(Arc::new(Image::from_bytes(
        format,
        preview.image_bytes.clone(),
    )))
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let lightbox = shell.media_lightbox.as_ref()?;
    let t = design::tokens(cx);
    let theme = cx.theme();
    let item = &lightbox.item;
    let loaded = lightbox.loaded.as_ref();
    let text_content = loaded
        .and_then(|p| p.text.as_deref())
        .or(item.preview_text.as_deref());
    let size_bytes = loaded.and_then(|p| p.size_bytes).or(item.size_bytes);
    let duration_ms = loaded.and_then(|p| p.duration_ms).or(item.duration_ms);
    let mut subtitle_parts = vec![item.media_kind.label().to_owned()];
    if let Some(bytes) = size_bytes {
        subtitle_parts.push(format_bytes(bytes));
    }
    if let Some(duration) = duration_ms {
        subtitle_parts.push(format_duration(duration));
    }
    if loaded.is_some_and(|p| p.truncated) {
        subtitle_parts.push("Truncated preview".to_owned());
    }
    let subtitle = subtitle_parts.join(" · ");

    let mut header_actions = h_flex()
        .min_w_0()
        .max_w_full()
        .flex_wrap()
        .gap(t.space.compact);
    if matches!(
        item.media_kind,
        ChatMediaKind::Document
            | ChatMediaKind::Pdf
            | ChatMediaKind::Code
            | ChatMediaKind::Table
            | ChatMediaKind::Webpage
            | ChatMediaKind::Diagram
    ) && let Some(copy_text) = text_content
    {
        let copy_text = copy_text.to_owned();
        header_actions = header_actions.child(
            design::button("media-fullscreen-copy", "Copy", cx)
                .small()
                .ghost()
                .icon(Icon::new(IconName::Copy))
                .accessibility_label(format!("Copy {}", item.title))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                }),
        );
    }
    if let ChatMediaSource::Artifact { artifact_id, .. } = &item.source {
        let open_id = artifact_id.clone();
        header_actions = header_actions.child(
            design::button("media-fullscreen-artifacts", "Open in Artifacts", cx)
                .small()
                .ghost()
                .accessibility_label("Open in Artifacts")
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.close_media_lightbox(window, cx);
                    shell.open_artifact(&open_id, cx);
                })),
        );
    }
    if opens_in_browser(item) && matches!(item.source, ChatMediaSource::Artifact { .. }) {
        let open_item = item.clone();
        header_actions = header_actions.child(
            design::primary_button("media-fullscreen-browser", "Open in browser", cx)
                .small()
                .icon(Icon::new(IconName::ExternalLink))
                .accessibility_label(format!("Open {} in browser", item.title))
                .on_click(cx.listener(move |_shell, _, _, cx| {
                    Shell::open_media_in_browser(&open_item, cx);
                })),
        );
    }
    let close_button = design::button("media-fullscreen-close", "Close", cx)
        .small()
        .icon(Icon::new(IconName::X))
        .accessibility_label("Close full-screen preview")
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.close_media_lightbox(window, cx);
        }));

    let header = v_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap(t.space.compact)
        .px(t.space.medium)
        .py(t.space.small)
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap(t.space.small)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(Icon::new(media_icon(item.media_kind)).text_color(theme.primary))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(t.space.hair)
                                .child(
                                    div()
                                        .id("media-fullscreen-title")
                                        .test_support()
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .text_ellipsis()
                                        .child(item.title.clone()),
                                )
                                .child(
                                    div()
                                        .id("media-fullscreen-subtitle")
                                        .test_support()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .text_ellipsis()
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(div().flex_shrink_0().child(close_button)),
        )
        .child(header_actions);

    let body_content: AnyElement = if lightbox.loading
        && lightbox.loaded.is_none()
        && text_content.is_none()
        && lightbox.cached_image.is_none()
    {
        h_flex()
            .id("media-fullscreen-loading")
            .test_support()
            .role(Role::Status)
            .aria_label("Loading preview")
            .w_full()
            .p(t.space.large)
            .items_center()
            .justify_center()
            .gap(t.space.small)
            .child(design::status_icon(
                IconName::LoaderCircle,
                gpui_kit::component::Sizable::small,
            ))
            .child(
                div()
                    .sovra_text(TextRole::Body, cx)
                    .child("Loading preview…"),
            )
            .into_any_element()
    } else if let Some(error) = &lightbox.error {
        v_flex()
            .id("media-fullscreen-error")
            .test_support()
            .role(Role::Alert)
            .aria_label(error.clone())
            .w_full()
            .p(t.space.large)
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(theme.danger)
                    .child(error.clone()),
            )
            .child(
                design::button("media-fullscreen-retry", "Try again", cx)
                    .on_click(cx.listener(|shell, _, _, cx| shell.retry_media_lightbox(cx))),
            )
            .into_any_element()
    } else {
        render_lightbox_body(
            item,
            loaded,
            text_content,
            lightbox.cached_image.clone(),
            &shell.media_playback,
            cx,
        )
    };

    let dialog = v_flex()
        .id("media-fullscreen-dialog")
        .test_support()
        .w_full()
        .max_w(t.media.lightbox_max_width)
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .rounded(t.radius.panel)
        .border_1()
        .border_color(t.material_border_strong)
        .bg(t.media.lightbox_surface)
        .shadow(vec![t.elevated_shadow.clone()])
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(header)
        .child(
            v_flex()
                .id("media-fullscreen-body")
                .test_support()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p(t.space.medium)
                .gap(t.space.medium)
                .child(body_content),
        );

    Some(
        div()
            .id("media-fullscreen-overlay")
            .test_support()
            .role(Role::Dialog)
            .aria_label(format!("{}: {}", item.media_kind.label(), item.title))
            .track_focus(&lightbox.focus_handle)
            .key_context("MediaLightbox")
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        shell.close_media_lightbox(window, cx);
                        cx.stop_propagation();
                    }
                    "space" => {
                        if let Some(item) = shell.media_lightbox.as_ref().map(|lb| lb.item.clone())
                            && item.media_kind == ChatMediaKind::Audio
                        {
                            shell.toggle_media_audio(&item, cx);
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.close_media_lightbox(window, cx);
            }))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p(t.space.medium)
            .bg(t.media.lightbox_scrim)
            .child(dialog)
            .into_any_element(),
    )
}

fn render_lightbox_body(
    item: &ChatMediaItem,
    loaded: Option<&LoadedMediaPreview>,
    text_content: Option<&str>,
    cached_image: Option<Arc<Image>>,
    playback: &sovra_core::media_playback::MediaPlaybackState,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    match item.media_kind {
        ChatMediaKind::Audio => v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(render_audio_controls(
                item,
                playback,
                "media-lb-audio",
                0,
                cx,
            ))
            .children(text_content.map(|note| {
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(note.to_owned())
            }))
            .into_any_element(),
        ChatMediaKind::Video => {
            let mut col = v_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.medium)
                .child(Icon::new(IconName::Video).text_color(cx.theme().primary))
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .child("Videos open in your computer’s media player."),
                );
            if let ChatMediaSource::Recording {
                project_id, name, ..
            } = &item.source
            {
                let project_id = project_id.clone();
                let name = name.clone();
                col = col.child(
                    design::primary_button(
                        "media-fullscreen-play-video",
                        "Play in media player",
                        cx,
                    )
                    .icon(Icon::new(IconName::Play))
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
            col.into_any_element()
        }
        ChatMediaKind::Image => {
            if let Some(image) = cached_image {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(image).max_w_full().rounded(t.radius.small))
                    .into_any_element()
            } else if item.mime_type == "image/svg+xml"
                && let Some(text) = text_content
            {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("SVG shown as source for safety."),
                    )
                    .child(crate::artifacts_view::coloured_source("xml", text, cx))
                    .into_any_element()
            } else {
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child("Image preview isn’t available.")
                    .into_any_element()
            }
        }
        ChatMediaKind::Table => {
            if let Some(text) = text_content
                && !text.trim().is_empty()
            {
                if let Some((headers, rows)) =
                    parse_table_data(text, FULL_TABLE_MAX_ROWS, FULL_TABLE_MAX_COLS)
                {
                    render_table_grid(&headers, &rows, "media-lb-table", cx)
                } else {
                    crate::artifacts_view::coloured_source("csv", text, cx)
                }
            } else {
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child("No table content available.")
                    .into_any_element()
            }
        }
        kind if preview_is_source(kind) => {
            let lang = loaded
                .and_then(|p| p.language.as_deref())
                .or(item.language.as_deref())
                .unwrap_or(match kind {
                    ChatMediaKind::Webpage => "html",
                    ChatMediaKind::Diagram => "mermaid",
                    _ => "",
                });
            let text = text_content.unwrap_or_default();
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .when(
                    matches!(kind, ChatMediaKind::Webpage | ChatMediaKind::Diagram),
                    |col| {
                        col.child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child("Source preview only. Scripts and live embeds are not executed here."),
                        )
                    },
                )
                .child(crate::artifacts_view::coloured_source(lang, text, cx))
                .into_any_element()
        }
        ChatMediaKind::Screen => {
            let artifact_id = match &item.source {
                ChatMediaSource::Artifact { artifact_id, .. } => Some(artifact_id.clone()),
                _ => None,
            };
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .children(
                    text_content
                        .map(|summary| safe_markdown("media-lb-screen-summary", summary, cx)),
                )
                .when_some(artifact_id, |col, id| {
                    col.child(
                        design::primary_button("media-fullscreen-open-screen", "Open screen", cx)
                            .icon(Icon::new(IconName::AppWindow))
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.close_media_lightbox(window, cx);
                                shell.open_screen(&id, cx);
                            })),
                    )
                })
                .into_any_element()
        }
        ChatMediaKind::Document
        | ChatMediaKind::Pdf
        | ChatMediaKind::File
        | ChatMediaKind::Code
        | ChatMediaKind::Webpage
        | ChatMediaKind::Diagram => {
            if let Some(text) = text_content
                && !text.trim().is_empty()
            {
                safe_markdown("media-lb-doc", text, cx).into_any_element()
            } else {
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child("No preview text available for this file.")
                    .into_any_element()
            }
        }
    }
}
