//! Inline chat media cards, full-screen lightbox, and remote-control guards.

use std::time::{Duration, Instant};

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::artifacts::ArtifactKind;
use sovra_core::chat_media::{ChatMediaItem, ChatMediaKind, ChatMediaSource};
use sovra_core::development::UiRequest;
use sovra_core::group::DeviceId;
use sovra_core::media_playback::{LoadedMediaPreview, MediaPlaybackEvent, MediaPlaybackState};
use sovra_core::models::InterfaceScale;
use sovra_core::remote_control::{ErrorCode, PairedPhone, RemoteCommand, RemoteEvent, RemoteState};
use sovra_core::{AgUiEvent, AgUiWidget, Command, Event};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const PHONE_ID: DeviceId = DeviceId([7; 32]);

/// Minimal 1x1 valid PNG image bytes for inline image preview tests.
const TINY_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 0,
    5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

/// A click uses one point. The layout center of a clipped card misses, so
/// click the middle of the part that actually sits in the chat pane.
fn click_in_chat(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId> + Clone,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    for _ in 0..40 {
        window.render_frame(cx);
        let bounds = window.find(id.clone()).bounds();
        let mut pane = window.find("chat-scroll-area").bounds();
        // Only the exposed part of a card can receive the click.
        for overlay in ["chat-jump-latest", "chat-nav-pill"] {
            if let Some(control) = window.try_find(overlay)
                && control.bounds().intersects(&bounds)
            {
                pane.size.height = pane.size.height.min(control.bounds().top() - pane.top());
            }
        }
        let top = if bounds.top() > pane.top() {
            bounds.top()
        } else {
            pane.top()
        };
        let bottom = if bounds.bottom() < pane.bottom() {
            bounds.bottom()
        } else {
            pane.bottom()
        };
        let left = if bounds.left() > pane.left() {
            bounds.left()
        } else {
            pane.left()
        };
        let right = if bounds.right() < pane.right() {
            bounds.right()
        } else {
            pane.right()
        };
        let center_x = bounds.left() + bounds.size.width * 0.5;
        let center_y = bounds.top() + bounds.size.height * 0.5;
        let center_inside = center_x >= pane.left()
            && center_x <= pane.right()
            && center_y >= pane.top()
            && center_y <= pane.bottom();
        if center_inside {
            window.click(id, cx);
            return;
        }
        if bottom - top >= px(8.) && right - left >= px(8.) {
            let offset = point(
                (left - bounds.left()) + (right - left) * 0.5,
                (top - bounds.top()) + (bottom - top) * 0.5,
            );
            window.click_with_options(
                id,
                gpui_kit::test::ClickOptions::new().with_offset(offset),
                cx,
            );
            return;
        }
        let delta = pane.top() - bounds.top();
        window.scroll(
            "chat-scroll-area",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    let bounds = window.find(id.clone()).bounds();
    let pane = window.find("chat-scroll-area").bounds();
    panic!("could not click {id:?} bounds {bounds:?} inside chat pane {pane:?}");
}

fn push_widget(
    events: &async_channel::Sender<Event>,
    session_id: &str,
    message_id: &str,
    widget: AgUiWidget,
) {
    events
        .send_blocking(Event::AgUi {
            session_id: session_id.to_owned(),
            event: AgUiEvent::TextMessageStart {
                message_id: message_id.to_owned(),
                subagent_run_id: None,
            },
        })
        .expect("send TextMessageStart");
    events
        .send_blocking(Event::AgUiSurface {
            session_id: session_id.to_owned(),
            widget,
        })
        .expect("send AgUiSurface");
    events
        .send_blocking(Event::AgUi {
            session_id: session_id.to_owned(),
            event: AgUiEvent::TextMessageEnd {
                message_id: message_id.to_owned(),
            },
        })
        .expect("send TextMessageEnd");
}

fn audio_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "Standup recording".to_owned(),
        file_name: "standup.wav".to_owned(),
        mime_type: "audio/wav".to_owned(),
        media_kind: ChatMediaKind::Audio,
        size_bytes: Some(24_576),
        duration_ms: Some(45_000),
        language: None,
        preview_text: Some("Quick team check-in.".to_owned()),
        source: ChatMediaSource::Recording {
            project_id: "proj-1".to_owned(),
            name: "2026-12-27T01-00-00.000 UTC - Microphone.wav".to_owned(),
            recorded_at_ms: 1_700_000_000_000,
        },
    }
}

fn document_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "Project Plan".to_owned(),
        file_name: "plan.md".to_owned(),
        mime_type: "text/markdown".to_owned(),
        media_kind: ChatMediaKind::Document,
        size_bytes: Some(1280),
        duration_ms: None,
        language: None,
        preview_text: Some("# Plan\n\nShip inline media cards safely.".to_owned()),
        source: ChatMediaSource::Artifact {
            artifact_id: id.to_owned(),
            artifact_kind: ArtifactKind::Document,
            updated_at_ms: Some(1_700_000_000_000),
        },
    }
}

fn code_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "main.rs".to_owned(),
        file_name: "main.rs".to_owned(),
        mime_type: "text/plain".to_owned(),
        media_kind: ChatMediaKind::Code,
        size_bytes: Some(420),
        duration_ms: None,
        language: Some("rust".to_owned()),
        preview_text: Some("fn main() {\n    println!(\"hello\");\n}".to_owned()),
        source: ChatMediaSource::Artifact {
            artifact_id: id.to_owned(),
            artifact_kind: ArtifactKind::Code,
            updated_at_ms: Some(1_700_000_000_000),
        },
    }
}

fn table_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "budget.csv".to_owned(),
        file_name: "budget.csv".to_owned(),
        mime_type: "text/csv".to_owned(),
        media_kind: ChatMediaKind::Table,
        size_bytes: Some(256),
        duration_ms: None,
        language: None,
        preview_text: Some("Item,Cost\nDomain,12\nHosting,20".to_owned()),
        source: ChatMediaSource::Artifact {
            artifact_id: id.to_owned(),
            artifact_kind: ArtifactKind::Table,
            updated_at_ms: Some(1_700_000_000_000),
        },
    }
}

fn image_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "logo.png".to_owned(),
        file_name: "logo.png".to_owned(),
        mime_type: "image/png".to_owned(),
        media_kind: ChatMediaKind::Image,
        size_bytes: Some(u64::try_from(TINY_PNG.len()).expect("png len fits in u64")),
        duration_ms: None,
        language: None,
        preview_text: Some("App icon preview".to_owned()),
        source: ChatMediaSource::Attachment {
            chat_id: "default".to_owned(),
            attachment_id: id.to_owned(),
        },
    }
}

fn webpage_item(id: &str) -> ChatMediaItem {
    ChatMediaItem {
        id: id.to_owned(),
        title: "landing.html".to_owned(),
        file_name: "landing.html".to_owned(),
        mime_type: "text/html".to_owned(),
        media_kind: ChatMediaKind::Webpage,
        size_bytes: Some(512),
        duration_ms: None,
        language: Some("html".to_owned()),
        preview_text: Some("<html><script>alert(1)</script><h1>Hi</h1></html>".to_owned()),
        source: ChatMediaSource::Artifact {
            artifact_id: id.to_owned(),
            artifact_kind: ArtifactKind::Webpage,
            updated_at_ms: Some(1_700_000_000_000),
        },
    }
}

#[gpui_kit::test]
fn inline_media_cards_render_and_expand_lightbox_closes(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let mut shell_handle = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_handle = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let session_id = shell_handle
        .as_ref()
        .unwrap()
        .read_with(cx, |s, _| s.workspace().session_id.clone());

    push_widget(
        &events,
        &session_id,
        "m-audio",
        AgUiWidget::MediaItem(audio_item("a1")),
    );
    settle(cx);
    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("media-card", 0usize)).is_some());
        assert!(window.try_find("media-audio-toggle-0").is_some());
        assert!(window.try_find("media-audio-progress-0").is_some());
    });

    // Verify audio playback state updates UI while audio card 0 is in view.
    events
        .send_blocking(Event::MediaPlayback(MediaPlaybackEvent::State(
            MediaPlaybackState::Playing {
                item_id: "a1".to_owned(),
                position_ms: 12_000,
                duration_ms: 45_000,
            },
        )))
        .expect("send MediaPlayback");
    settle(cx);

    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let time = window.find("media-audio-time-0");
        assert!(
            time.label().is_some_and(|l| l.contains("0:12 / 0:45")),
            "expected playback time label"
        );
        assert!(window.try_find("media-audio-stop-0").is_some());
    });

    push_widget(
        &events,
        &session_id,
        "m-doc",
        AgUiWidget::MediaItem(document_item("d1")),
    );
    push_widget(
        &events,
        &session_id,
        "m-code",
        AgUiWidget::MediaItem(code_item("c1")),
    );
    push_widget(
        &events,
        &session_id,
        "m-table",
        AgUiWidget::MediaItem(table_item("t1")),
    );
    push_widget(
        &events,
        &session_id,
        "m-img",
        AgUiWidget::MediaItem(image_item("i1")),
    );
    settle(cx);

    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Verify cards render for doc, code, table, image in tail view.
        for key in [10usize, 20, 30, 40] {
            assert!(
                window.try_find(("media-card", key)).is_some(),
                "expected media-card key {key}"
            );
        }
        assert!(window.try_find(("media-doc-preview", 10usize)).is_some());
        assert!(window.try_find(("media-source-preview", 20usize)).is_some());
        assert!(window.try_find("media-table-30-grid").is_some());

        // Click Expand on the document card -> opens full-screen overlay.
        let expand_bounds = window.find(("media-expand", 10usize)).bounds();
        click_in_chat(window, ("media-expand", 10usize), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("media-fullscreen-overlay").is_some(),
            "overlay missing after clicking expand at {expand_bounds:?}"
        );
        assert!(window.try_find("media-fullscreen-close").is_some());
    });

    // Runtime should have received LoadMediaPreview.
    let mut load_request_id = None;
    while let Ok(cmd) = commands.try_recv() {
        if let Command::LoadMediaPreview { request_id, .. } = cmd {
            load_request_id = Some(request_id);
        }
    }
    let req_id = load_request_id.expect("Expand dispatches LoadMediaPreview");

    events
        .send_blocking(Event::MediaPreviewLoaded {
            request_id: req_id,
            result: Ok(LoadedMediaPreview {
                title: "Project Plan".to_owned(),
                file_name: "plan.md".to_owned(),
                mime_type: "text/markdown".to_owned(),
                media_kind: ChatMediaKind::Document,
                size_bytes: Some(1280),
                duration_ms: None,
                language: None,
                text: Some("# Full Plan\n\nEverything loaded.".to_owned()),
                image_bytes: Vec::new(),
                truncated: false,
            }),
        })
        .unwrap();
    settle(cx);

    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Close with Close button.
        window.click("media-fullscreen-close", cx);
        window.render_frame(cx);
        assert!(window.try_find("media-fullscreen-overlay").is_none());

        // Reopen and close with Escape key.
        click_in_chat(window, ("media-expand", 20usize), cx);
        window.render_frame(cx);
        assert!(window.try_find("media-fullscreen-overlay").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("media-fullscreen-overlay").is_none());
    });
}

#[gpui_kit::test]
fn remote_phone_click_refuses_audio_and_browser_and_exposes_media_items(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_handle = None;
    let _window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_handle = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let session_id = shell_handle
        .as_ref()
        .unwrap()
        .read_with(cx, |s, _| s.workspace().session_id.clone());

    push_widget(
        &events,
        &session_id,
        "m-audio",
        AgUiWidget::MediaItem(audio_item("a1")),
    );
    push_widget(
        &events,
        &session_id,
        "m-web",
        AgUiWidget::MediaItem(webpage_item("w1")),
    );
    events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::State(
            RemoteState {
                generation: Some(PHONE_ID),
                connected_phone: Some(PHONE_ID),
                session: Some(PHONE_ID),
                phones: vec![PairedPhone {
                    device: PHONE_ID,
                    name: "Phone".into(),
                }],
                ..RemoteState::default()
            },
        ))))
        .unwrap();
    settle(cx);

    let remote_call = |cx: &mut TestAppContext, revision: Option<&str>, req: UiRequest| {
        events
            .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
                generation: PHONE_ID,
                phone: PHONE_ID,
                session: PHONE_ID,
                request_id: 1,
                revision: revision.map(str::to_owned),
                request: req,
                deadline: Instant::now() + Duration::from_secs(3),
            })))
            .unwrap();
        settle(cx);
        let mut forwarded = Vec::new();
        loop {
            match commands.try_recv().expect("remote reply") {
                Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => {
                    return (result, forwarded);
                }
                other => forwarded.push(other),
            }
        }
    };

    let (snapshot, _) = remote_call(cx, None, UiRequest::Inspect {});
    let snapshot = snapshot.expect("inspect succeeds");
    let elements = snapshot["elements"].as_array().unwrap();
    assert!(
        elements.iter().any(|el| {
            el["media_items"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        }),
        "Inspect projection must include media_items"
    );

    let play_target = elements
        .iter()
        .find(|el| {
            el["label"]
                .as_str()
                .is_some_and(|l| l.contains("Play Standup recording"))
        })
        .expect("audio Play button visible to phone")["target"]
        .as_str()
        .unwrap()
        .to_owned();
    let rev = snapshot["revision"].as_str().unwrap().to_owned();
    let (res, forwarded) = remote_call(
        cx,
        Some(&rev),
        UiRequest::Click {
            target: play_target,
        },
    );
    let err = res.expect_err("phone click on desktop audio Play must be declined");
    assert_eq!(err.code, ErrorCode::InvalidRequest);
    assert!(
        !forwarded
            .iter()
            .any(|c| matches!(c, Command::MediaPlayback(_))),
        "declined phone click must never send MediaPlayback"
    );

    let (snapshot2, _) = remote_call(cx, None, UiRequest::Inspect {});
    let snapshot2 = snapshot2.expect("inspect 2");
    let browser_target = snapshot2["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|el| {
            el["label"]
                .as_str()
                .is_some_and(|l| l.contains("Open landing.html in browser"))
        })
        .expect("Open in browser button visible to phone")["target"]
        .as_str()
        .unwrap()
        .to_owned();
    let rev2 = snapshot2["revision"].as_str().unwrap().to_owned();
    let (res2, forwarded2) = remote_call(
        cx,
        Some(&rev2),
        UiRequest::Click {
            target: browser_target,
        },
    );
    let err2 = res2.expect_err("phone click on Open in browser must be declined");
    assert_eq!(err2.code, ErrorCode::InvalidRequest);
    assert!(
        !forwarded2
            .iter()
            .any(|c| matches!(c, Command::Artifacts(_))),
        "declined phone click must never send ArtifactCommand::Open"
    );
}

#[gpui_kit::test]
fn media_cards_and_lightbox_fit_supported_sizes(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell_handle = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell_handle = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            let session_id = shell_handle
                .as_ref()
                .unwrap()
                .read_with(cx, |s, _| s.workspace().session_id.clone());
            push_widget(
                &events,
                &session_id,
                "m-table",
                AgUiWidget::MediaItem(table_item("t1")),
            );
            settle(cx);

            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let card = window.find(("media-card", 0usize));
                assert!(
                    card.bounds().right() <= px(width) + px(1.),
                    "media card overflows at {mode:?} {width}x{height} {scale}%"
                );
                let expand_bounds = window.find(("media-expand", 0usize)).bounds();
                click_in_chat(window, ("media-expand", 0usize), cx);
                window.render_frame(cx);
                let close = window.find("media-fullscreen-close");
                assert!(
                    close.visible()
                        && close.bounds().right() <= px(width) + px(1.)
                        && close.bounds().bottom() <= px(height) + px(1.),
                    "lightbox Close button out of bounds at {mode:?} {width}x{height} {scale}% after expand at {expand_bounds:?}"
                );
            });
        }
    }
}

#[gpui_kit::test]
fn image_media_card_prefetches_thumbnail_and_expands_on_click(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_handle = None;
    let window = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_handle = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let session_id = shell_handle
        .as_ref()
        .unwrap()
        .read_with(cx, |s, _| s.workspace().session_id.clone());

    let chrome_shot = ChatMediaItem {
        id: format!("attachment-{session_id}-chrome-1-1"),
        title: "Chrome · Example".to_owned(),
        file_name: "chrome-step-1.png".to_owned(),
        mime_type: "image/png".to_owned(),
        media_kind: ChatMediaKind::Image,
        size_bytes: Some(TINY_PNG.len() as u64),
        duration_ms: None,
        language: None,
        preview_text: Some("https://example.com".to_owned()),
        source: ChatMediaSource::Attachment {
            chat_id: session_id.clone(),
            attachment_id: "chrome-1-1".to_owned(),
        },
    };
    push_widget(
        &events,
        &session_id,
        "m-chrome",
        AgUiWidget::MediaItem(chrome_shot),
    );
    settle(cx);

    let mut req_id = None;
    while let Ok(cmd) = commands.try_recv() {
        if let Command::LoadMediaPreview { request_id, .. } = cmd {
            req_id = Some(request_id);
        }
    }
    let req_id = req_id.expect("image card eagerly dispatches LoadMediaPreview");

    events
        .send_blocking(Event::MediaPreviewLoaded {
            request_id: req_id,
            result: Ok(LoadedMediaPreview {
                title: "Chrome · Example".to_owned(),
                file_name: "chrome-step-1.png".to_owned(),
                mime_type: "image/png".to_owned(),
                media_kind: ChatMediaKind::Image,
                size_bytes: Some(TINY_PNG.len() as u64),
                duration_ms: None,
                language: None,
                text: None,
                image_bytes: TINY_PNG.to_vec(),
                truncated: false,
            }),
        })
        .unwrap();
    settle(cx);

    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("media-image-preview", 0usize)).is_some());
        click_in_chat(window, ("media-image-preview", 0usize), cx);
        window.render_frame(cx);
        assert!(window.try_find("media-fullscreen-overlay").is_some());
        assert!(window.try_find("media-fullscreen-close").is_some());
    });
}
