//! A used skill is the same pill in History, on a message, and in the message box.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, ElementId, Pixels, ScrollDelta, TestAppContext, Window, point,
    px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::skills::SkillCatalog;
use sovra_core::{ChatMessage, ChatThread, Event, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

#[gpui_kit::test]
fn history_and_chat_show_a_used_skill_as_a_pill(cx: &mut TestAppContext) {
    let catalog = SkillCatalog::default();
    let skill = catalog
        .find("web-search")
        .expect("the built-in web search skill");
    assert!(catalog.find("web").is_some(), "web is an alias");
    assert!(catalog.find("not-a-skill").is_none());
    assert!(catalog.find("Users/shared/notes").is_none());
    let fixture = Fixture {
        pill_name: format!("Skill: {}", skill.title),
        shortcut: "/WeB".to_owned(),
        title: "/WeB orchid plans".to_owned(),
        preview: "/WeB kale tonight".to_owned(),
        message: "/WeB parsley for dinner".to_owned(),
        title_rest: "orchid plans",
        preview_rest: "kale tonight",
        message_rest: "parsley for dinner",
        ordinary: "Garden plans",
        unknown: "/not-a-skill leftover unknown",
        path: "/Users/shared/notes the folder",
        mid: "Please try /web later",
    };

    for (width, height, scale) in [(640., 420., 100u16), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            show_at(cx, width, height, scale, mode, &fixture);
        }
    }
}

struct Fixture {
    pill_name: String,
    shortcut: String,
    title: String,
    preview: String,
    message: String,
    title_rest: &'static str,
    preview_rest: &'static str,
    message_rest: &'static str,
    ordinary: &'static str,
    unknown: &'static str,
    path: &'static str,
    mid: &'static str,
}

fn show_at(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    scale: u16,
    mode: ThemeMode,
    fixture: &Fixture,
) {
    let where_ = format!("{width}×{height} at {scale}% {mode:?}");
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    let mut shell_entity = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.expect("shell");
    let now = unix_millis();
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![
                saved(
                    "skill-chat",
                    &fixture.title,
                    &fixture.preview,
                    &fixture.message,
                    now,
                ),
                saved(
                    "garden-chat",
                    fixture.ordinary,
                    "Water the tomatoes",
                    "Water the tomatoes",
                    now - 1_000,
                ),
                saved(
                    "unknown-chat",
                    fixture.unknown,
                    fixture.unknown,
                    fixture.unknown,
                    now - 2_000,
                ),
                saved(
                    "path-chat",
                    fixture.path,
                    fixture.path,
                    fixture.path,
                    now - 3_000,
                ),
                saved(
                    "mid-chat",
                    fixture.mid,
                    fixture.mid,
                    fixture.mid,
                    now - 4_000,
                ),
            ],
        })
        .expect("history event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        for _ in 0..4 {
            window.render_frame(cx);
        }
        show_history(window, cx);
        let skill = row_index(window, &fixture.title);
        super::nav::reveal_in_sidebar(window, ("chat-thread-row", skill), cx);
        assert_skill_row(window, skill, fixture, &where_);
        assert_plain(window, fixture.ordinary, &where_);
        assert_plain(window, fixture.unknown, &where_);
        assert_plain(window, fixture.path, &where_);
        assert_plain(window, fixture.mid, &where_);
        assert_eq!(
            label_of(window, ("chat-thread-row", skill)),
            format!("Open conversation {}", fixture.title),
            "{where_}"
        );
        assert_stored(cx, &shell, fixture);
        assert_fits(window, cx, skill, &where_);
        // The click proves the field is on screen. Typing follows keyboard
        // focus, and the frame's centre does not take that focus.
        super::nav::click_in_sidebar(window, "chat-history-search", cx);
        shell.update(cx, |shell, cx| {
            shell.focus_history_search(window, cx);
        });
        window.input("orchid", cx);
    })
    .expect("window");
    // A typed character updates the field at once. The change event that
    // copies those words into the saved search is delivered when this update
    // ends, so the filter is only visible on the next frame.
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("chat-history-search").value(),
            Some("orchid"),
            "{where_}"
        );
        assert_eq!(
            shell.read(cx).workspace().history_search,
            "orchid",
            "{where_}"
        );
        let skill = row_index(window, &fixture.title);
        assert_eq!(
            label_of(window, ("history-skill-pill", skill)),
            fixture.pill_name,
            "{where_}"
        );
        assert!(
            !has_row(window, fixture.ordinary),
            "search still showed {} at {where_}",
            fixture.ordinary
        );
        let query = shell.read(cx).workspace().history_search.clone();
        shell.update(cx, |shell, cx| {
            shell.focus_history_search(window, cx);
        });
        for _ in 0..query.len() {
            window.press("backspace", cx);
        }
    })
    .expect("window");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().history_search, "", "{where_}");
        assert_eq!(
            label_of(
                window,
                ("chat-thread-title", row_index(window, fixture.ordinary))
            ),
            fixture.ordinary,
            "{where_}"
        );
        let skill = row_index(window, &fixture.title);
        rename_keeps_the_shortcut(window, cx, &shell, skill, fixture, &where_);
        super::nav::click_in_sidebar(window, ("chat-thread-row", skill), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().session_id, "skill-chat");
        assert_stored(cx, &shell, fixture);
        assert_message_and_composer(window, cx, &shell, fixture, &where_);
        window.remove_window();
    })
    .expect("window");
}

fn saved(id: &str, title: &str, preview: &str, message: &str, at: i64) -> ChatThread {
    let mut thread = ChatThread::new(id, Timestamp(at));
    title.clone_into(&mut thread.title);
    preview.clone_into(&mut thread.last_message_preview);
    thread.updated_at = Timestamp(at);
    thread
        .messages
        .push(ChatMessage::user(format!("{id}-user"), message, "Earlier"));
    thread
}

fn unix_millis() -> i64 {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after the unix epoch")
        .as_millis();
    i64::try_from(millis).expect("unix milliseconds fit in i64")
}

fn show_history(window: &mut Window, cx: &mut App) {
    window.render_frame(cx);
    if window.try_find("chat-history-rail").is_none() {
        super::nav::click_in_sidebar(window, "chat-history-expand-btn", cx);
        window.render_frame(cx);
    }
    // A short window lays the conversations below the pages. Scroll that column
    // until the history block itself is on screen.
    super::nav::reveal_in_sidebar(window, "chat-history-rail", cx);
    assert!(
        window.find("chat-history-rail").visible(),
        "history did not open"
    );
}

fn row_index(window: &Window, title: &str) -> usize {
    (0..12)
        .find(|&index| {
            label_of_maybe(window, ("chat-thread-title", index)).as_deref() == Some(title)
        })
        .unwrap_or_else(|| panic!("missing conversation {title}"))
}

fn label_of(window: &Window, id: impl Into<ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

fn assert_skill_row(window: &Window, index: usize, fixture: &Fixture, where_: &str) {
    assert_eq!(
        label_of(window, ("chat-thread-title", index)),
        fixture.title,
        "{where_}"
    );
    let pill = label_of(window, ("history-skill-pill", index));
    assert_eq!(pill, fixture.pill_name, "{where_}");
    assert!(
        !pill.contains(&fixture.shortcut),
        "history pill showed the shortcut at {where_}: {pill}"
    );
    assert_eq!(
        label_of(window, ("history-title-rest", index)),
        fixture.title_rest,
        "{where_}"
    );
    let preview = label_of(window, ("history-preview-skill-pill", index));
    assert_eq!(preview, fixture.pill_name, "{where_}");
    assert!(
        !preview.contains(&fixture.shortcut),
        "preview pill showed the shortcut at {where_}: {preview}"
    );
    assert_eq!(
        label_of(window, ("chat-thread-preview", index)),
        fixture.preview,
        "{where_}"
    );
    assert_eq!(
        label_of(window, ("history-preview-rest", index)),
        fixture.preview_rest,
        "{where_}"
    );
}

fn assert_plain(window: &Window, title: &str, where_: &str) {
    let index = row_index(window, title);
    assert_eq!(
        label_of(window, ("chat-thread-title", index)),
        title,
        "{where_}"
    );
    assert!(
        window.try_find(("history-skill-pill", index)).is_none(),
        "{title} drew a skill pill at {where_}"
    );
    assert!(
        window
            .try_find(("history-preview-skill-pill", index))
            .is_none(),
        "{title} preview drew a skill pill at {where_}"
    );
}

fn assert_stored(cx: &App, shell: &gpui_kit::Entity<Shell>, fixture: &Fixture) {
    let stored = shell
        .read(cx)
        .workspace()
        .threads
        .iter()
        .find(|thread| thread.id == "skill-chat")
        .expect("skill conversation");
    assert_eq!(stored.title, fixture.title);
    assert_eq!(stored.last_message_preview, fixture.preview);
    assert_eq!(
        stored.messages.first().map(|message| message.text.as_str()),
        Some(fixture.message.as_str())
    );
}

fn assert_fits(window: &mut Window, cx: &mut App, index: usize, where_: &str) {
    reveal_history(window, ("history-skill-pill", index), cx);
    reveal_history(window, ("history-preview-rest", index), cx);
    let rail = window.find("chat-history-rail").bounds();
    let row = window.find(("chat-thread-row", index)).bounds();
    assert!(
        row.left() >= rail.left() - px(1.) && row.right() <= rail.right() + px(1.),
        "history row runs past the sidebar at {where_}: row {row:?} rail {rail:?}"
    );
    assert_pill_in_row(
        window,
        ("history-skill-pill", index),
        ("chat-thread-time", index),
        index,
        where_,
    );
    assert_pill_in_row(
        window,
        ("history-preview-skill-pill", index),
        ("chat-thread-time", index),
        index,
        where_,
    );
    let title_rest = window.find(("history-title-rest", index)).bounds();
    let preview_rest = window.find(("history-preview-rest", index)).bounds();
    let line = window.rem_size();
    assert!(
        title_rest.size.width > line && preview_rest.size.width > line,
        "leftover words were squeezed out at {where_}: title {title_rest:?} preview {preview_rest:?} line {line:?}"
    );
}

/// Scrolls the history list until `id` sits inside it, the way a person would.
fn reveal_history(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..40 {
        window.render_frame(cx);
        let list = window.find("chat-history-list").bounds();
        let bounds = window.find(id.clone()).bounds();
        if bounds.top() >= list.top() - px(1.) && bounds.bottom() <= list.bottom() + px(1.) {
            return;
        }
        let dy = if bounds.top() < list.top() { 48. } else { -48. };
        window.scroll(
            "chat-history-list",
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    }
}

fn assert_pill_in_row(
    window: &Window,
    pill_id: impl Into<ElementId>,
    time_id: impl Into<ElementId>,
    index: usize,
    where_: &str,
) {
    let pill_id = pill_id.into();
    let pill = window.find(pill_id).bounds();
    assert!(
        pill.size.width > px(0.) && pill.size.height > px(0.),
        "skill pill has no size at {where_}: {pill:?}"
    );
    let row = window.find(("chat-thread-row", index)).bounds();
    assert!(
        contains(pill, row),
        "skill pill leaves the history row at {where_}: pill {pill:?} row {row:?}"
    );
    let time = window.find(time_id).bounds();
    let stacked = pill.bottom() > time.top() + px(1.) && pill.top() < time.bottom() - px(1.);
    assert!(
        !stacked || pill.right() <= time.left() + px(1.),
        "skill pill covers the time at {where_}: pill {pill:?} time {time:?}"
    );
}

fn contains(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(1.)
        && inner.right() <= outer.right() + px(1.)
        && inner.top() >= outer.top() - px(1.)
        && inner.bottom() <= outer.bottom() + px(1.)
}

fn label_of_maybe(window: &Window, id: impl Into<ElementId>) -> Option<String> {
    window
        .try_find(id)
        .and_then(|node| node.label().map(str::to_owned))
}

fn has_row(window: &Window, title: &str) -> bool {
    (0..12usize)
        .any(|index| label_of_maybe(window, ("chat-thread-title", index)).as_deref() == Some(title))
}

fn rename_keeps_the_shortcut(
    window: &mut Window,
    cx: &mut App,
    shell: &gpui_kit::Entity<Shell>,
    index: usize,
    fixture: &Fixture,
    where_: &str,
) {
    shell.update(cx, |shell, cx| {
        shell.begin_rename_thread("skill-chat", window, cx);
    });
    window.render_frame(cx);
    assert_eq!(
        window.find("chat-rename-input").value(),
        Some(fixture.title.as_str()),
        "{where_}"
    );
    window.press("escape", cx);
    window.render_frame(cx);
    assert!(
        shell.read(cx).workspace().renaming_thread_id.is_none(),
        "{where_}"
    );
    assert_eq!(
        label_of(window, ("history-skill-pill", index)),
        fixture.pill_name,
        "renaming cancelled without the pill at {where_}"
    );
    assert_stored(cx, shell, fixture);
}

/// Scrolls the conversation until `id` is on screen.
fn reveal_in_chat(window: &mut Window, id: impl Into<ElementId> + Clone, cx: &mut App) {
    let id = id.into();
    for _ in 0..30 {
        window.render_frame(cx);
        let target = window.find(id.clone());
        if target.visible() {
            return;
        }
        let area = window.find("chat-scroll-area").bounds();
        let item = target.bounds();
        let dy = if item.center().y <= area.center().y {
            80.
        } else {
            -80.
        };
        window.scroll(
            "chat-scroll-area",
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    }
    let target = window.find(id.clone());
    panic!(
        "{id:?} never became visible: item {:?} scroll {:?}",
        target.bounds(),
        window.find("chat-scroll-area").bounds()
    );
}

fn assert_message_and_composer(
    window: &mut Window,
    cx: &mut App,
    shell: &gpui_kit::Entity<Shell>,
    fixture: &Fixture,
    where_: &str,
) {
    let message_pill = label_of(window, ("message-skill-pill", 0usize));
    assert_eq!(message_pill, fixture.pill_name, "{where_}");
    assert!(
        !message_pill.contains(&fixture.shortcut),
        "message pill showed the shortcut at {where_}: {message_pill}"
    );
    assert_eq!(
        label_of(window, ("user-text-body", 0usize)),
        fixture.message_rest,
        "{where_}"
    );
    assert!(
        !label_of(window, ("user-text-body", 0usize)).contains('/'),
        "the drawn message still shows a shortcut at {where_}"
    );
    assert_eq!(
        label_of(window, ("user-text", 0usize)),
        fixture.message,
        "{where_}"
    );
    // The copy control sits beside the message. A short window keeps that row
    // below the conversation's first paint, so scroll it into view first.
    reveal_in_chat(window, ("copy-user-message", 0usize), cx);
    window.click(("copy-user-message", 0usize), cx);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(fixture.message.as_str()),
        "{where_}"
    );
    let draft = format!("{} composer words", fixture.shortcut);
    shell.update(cx, |shell, cx| {
        shell.fill_composer_draft(&draft, window, cx);
    });
    window.render_frame(cx);
    assert_eq!(
        label_of(window, "composer-skill-pill"),
        fixture.pill_name,
        "{where_}"
    );
    assert_eq!(
        window.find_by_label("Message Sovra").value(),
        Some(draft.as_str()),
        "{where_}"
    );
    assert_eq!(
        shell.read(cx).workspace().messages[0].text,
        fixture.message,
        "{where_}"
    );
}
