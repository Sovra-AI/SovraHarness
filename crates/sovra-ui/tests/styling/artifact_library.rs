//! Folder filters and framework source remain within their pane at every scale.
use super::*;
use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
};
use sovra_core::{Command, Event, NavTab, Timestamp};

/// What the bar over the page holds, and what opens from it.
const ON_BAR: [&str; 8] = [
    "artifact-search",
    "library-more",
    "library-scope",
    "artifact-back",
    "artifact-copy",
    "artifact-save-copy",
    "artifact-edit",
    "artifact-more",
];
const IN_PANEL: [&str; 5] = [
    "artifact-favorites",
    "artifact-folder-all",
    "artifact-kind-all",
    "artifact-kind",
    "artifact-sort",
];

fn reveal(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId> + Clone + std::fmt::Debug,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    let is = |name: &&str| match &id {
        gpui_kit::ElementId::Name(id) | gpui_kit::ElementId::NamedInteger(id, _) => id == *name,
        _ => false,
    };
    let (on_bar, in_panel) = (ON_BAR.iter().any(is), IN_PANEL.iter().any(is));
    let holder = if in_panel {
        "artifact-folders"
    } else {
        "sovra-artifacts-view"
    };
    for _ in 0..40 {
        window.render_frame(cx);
        let page = window.find(holder).bounds();
        let item = window.find(id.clone()).bounds();
        assert!(
            item.left() >= page.left() && item.right() <= page.right(),
            "{id:?} {item:?} exceeds {page:?}"
        );
        // What scrolls under the bar cannot be pressed there.
        let bar = window.try_find("artifact-bar").map(|bar| bar.bounds());
        let top = match bar {
            Some(bar)
                if !on_bar
                    && !in_panel
                    && item.top() < bar.bottom()
                    && item.bottom() > bar.top() =>
            {
                bar.bottom()
            }
            _ => page.top(),
        };
        if item.top() >= top && item.bottom() <= page.bottom() {
            return;
        }
        let delta = if item.top() < top {
            top - item.top()
        } else {
            page.bottom() - item.bottom()
        };
        window.scroll(
            holder,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id:?} must be reachable by scrolling");
}

/// Leaves the panel over the page, as a person does to see what it covers.
fn close_filters(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.press("escape", cx);
    window.render_frame(cx);
    assert!(window.try_find("artifact-folders").is_none());
}

/// Horizontally inside the artifacts page. Tall blocks may extend below the fold.
fn within_page(window: &gpui_kit::Window, id: &'static str) {
    let page = window.find("sovra-artifacts-view").bounds();
    let bounds = window.find(id).bounds();
    assert!(
        bounds.left() >= page.left() && bounds.right() <= page.right(),
        "{id} {bounds:?} exceeds {page:?}"
    );
}

/// The control is on the first view: fully inside the page width, and its box meets the page.
fn on_first_view(window: &gpui_kit::Window, id: impl Into<gpui_kit::ElementId> + Clone) {
    let id = id.into();
    let page = window.find("sovra-artifacts-view").bounds();
    let item = window.find(id.clone()).bounds();
    assert!(
        item.left() >= page.left()
            && item.right() <= page.right()
            && item.bottom() > page.top()
            && item.top() < page.bottom(),
        "{id:?} {item:?} misses the first view {page:?}"
    );
}

#[gpui_kit::test]
fn organized_library_and_project_fit_both_themes(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                window.render_frame(cx);
                within_page(window, "artifacts-empty");
                within_page(window, "artifacts-open-chat");
                reveal(window, "artifacts-open-chat", cx);
                window.click("artifacts-open-chat", cx);
                assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
            })
            .unwrap();
            let content = serde_json::json!({"files":{"package.json":"{\"scripts\":{\"build\":\"vite build\"}}","src/App.jsx":"export default () => <h1>Garden</h1>"}}).to_string();
            let mut artifact = Artifact::from_draft(
                "project".into(),
                ArtifactDraft {
                    title: "Garden project".into(),
                    kind: ArtifactKind::Project,
                    language: "website-project".into(),
                    content,
                    source: ArtifactSource::default(),
                },
                Timestamp(1),
            );
            artifact.collection = "Garden".into();
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![artifact])))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                window.render_frame(cx);
                let page = window.find("sovra-artifacts-view").bounds();
                assert!(window.try_find("artifact-page-next").is_none());
                reveal(window, "library-more", cx);
                window.click("library-more", cx);
                window.render_frame(cx);
                for id in ["artifact-folders", "artifact-grid", "artifact-search"] {
                    let bounds = window.find(id).bounds();
                    assert!(
                        bounds.left() >= page.left() && bounds.right() <= page.right(),
                        "{id} {bounds:?} exceeds {page:?}"
                    );
                }
                reveal(window, "artifact-favorites", cx);
                window.click("artifact-favorites", cx);
                window.render_frame(cx);
                within_page(window, "artifacts-no-results");
                close_filters(window, cx);
                reveal(window, "artifact-clear-filters", cx);
                window.click("artifact-clear-filters", cx);
                window.render_frame(cx);
                assert!(window.try_find("artifact-grid").is_some());
                assert!(window.try_find("artifact-clear-filters").is_none());
                shell.update(cx, |shell, cx| shell.open_artifact("project", cx));
                window.render_frame(cx);
                for id in [
                    "artifact-detail",
                    "artifact-title",
                    "artifact-build-project",
                    "artifact-project-source",
                    "artifact-move-folder",
                ] {
                    let bounds = window.find(id).bounds();
                    assert!(
                        bounds.left() >= page.left() && bounds.right() <= page.right(),
                        "{id} {bounds:?} exceeds {page:?}"
                    );
                }
                reveal(window, "artifact-edit", cx);
                window.click("artifact-edit", cx);
                reveal(window, "artifact-edit-title", cx);
                window.click("artifact-edit-title", cx);
                window.input(" draft", cx);
                reveal(window, "artifact-edit-cancel", cx);
                window.click("artifact-edit-cancel", cx);
                for id in ["artifact-keep-editing", "artifact-discard-changes"] {
                    reveal(window, id, cx);
                }
                window.click("artifact-discard-changes", cx);
                assert!(window.try_find("artifact-unsaved-choice").is_none());
                assert!(window.try_find("artifact-edit-form").is_none());
                reveal(window, "artifact-edit", cx);
                window.click("artifact-edit", cx);
                reveal(window, "artifact-edit-save", cx);
                window.click("artifact-edit-save", cx);
            })
            .unwrap();
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Error(
                    "The test folder is unavailable.".into(),
                )))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "artifact-save-error", cx);
                reveal(window, "artifact-edit-save", cx);
                reveal(window, "artifact-edit-cancel", cx);
                assert!(window.find("artifact-edit-form").bounds().size.height > px(0.));
            })
            .unwrap();
        }
    }
}

fn drain(commands: &async_channel::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn garden_note() -> Artifact {
    Artifact::from_draft(
        "garden".into(),
        ArtifactDraft {
            title: "Garden note".into(),
            kind: ArtifactKind::Document,
            language: String::new(),
            content: "Tomatoes go in the sunny bed.".into(),
            source: ArtifactSource::default(),
        },
        Timestamp(1),
    )
}

/// One short saved piece, with no group-shared section, leads the minimum window.
#[gpui_kit::test]
fn saved_work_leads_the_minimum_window(cx: &mut TestAppContext) {
    let writing = "Tomatoes go in the sunny bed.";
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(mode, None, cx);
            design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(100), cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        events
            .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![garden_note()])))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
            window.render_frame(cx);
            assert!(
                window.try_find("shared-artifacts").is_none(),
                "this library has no group-shared section"
            );
            on_first_view(window, ("artifact-card", 0usize));
            on_first_view(window, "artifact-search");
            on_first_view(window, "library-more");
            assert!(
                window.try_find("artifact-folders").is_none(),
                "the saved work comes before the ways to narrow it"
            );
            window.click("library-more", cx);
            window.render_frame(cx);
            for id in [
                "artifact-folders",
                "artifact-folder-all",
                "artifact-favorites",
            ] {
                on_first_view(window, id);
            }
            reveal(window, ("artifact-kind", 0usize), cx);
            reveal(window, ("artifact-sort", 0usize), cx);
            reveal(window, "artifact-favorites", cx);
            window.click("artifact-favorites", cx);
            window.render_frame(cx);
            assert!(
                window.find_all(("artifact-card", 0usize)).is_empty(),
                "favorites hides the unpinned note"
            );
            assert!(window.try_find("artifact-grid").is_none());
            on_first_view(window, "artifact-search");
            close_filters(window, cx);
            reveal(window, "artifact-clear-filters", cx);
            window.click("artifact-clear-filters", cx);
            window.render_frame(cx);
            assert!(window.try_find("artifact-clear-filters").is_none());
            reveal(window, "artifact-search", cx);
            on_first_view(window, "artifact-grid");
            on_first_view(window, ("artifact-card", 0usize));
            reveal(window, ("artifact-open", 0usize), cx);
            window.click(("artifact-open", 0usize), cx);
            window.render_frame(cx);
            on_first_view(window, "artifact-title");
            on_first_view(window, "artifact-preview");
            assert_eq!(window.find("artifact-title").label(), Some("Garden note"));
            let preview = window
                .find("artifact-preview")
                .label()
                .map(str::to_owned)
                .unwrap_or_default();
            assert!(
                preview.contains(writing),
                "the writing stays source text, got {preview:?}"
            );
            assert!(
                window.try_find("artifact-open-browser").is_none(),
                "a document is not run as a page"
            );
            for id in [
                "artifact-back",
                "artifact-copy",
                "artifact-save-copy",
                "artifact-edit",
                "artifact-more",
            ] {
                reveal(window, id, cx);
            }
            window.click("artifact-more", cx);
            window.render_frame(cx);
            assert_eq!(window.find("artifact-delete").label(), Some("Delete"));
            window.click("artifact-delete", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("artifact-delete").label(),
                Some("Click again to delete")
            );
            assert_eq!(
                window
                    .find("artifact-preview")
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(writing)
            );
            assert_eq!(window.find("artifact-title").label(), Some("Garden note"));
            // Leaving the menu takes the first press on Delete back.
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("artifact-more-menu").is_none());
            window.click("artifact-more", cx);
            window.render_frame(cx);
            assert_eq!(window.find("artifact-delete").label(), Some("Delete"));
            window.press("escape", cx);
            window.render_frame(cx);
            reveal(window, "artifact-favorite", cx);
            window.click("artifact-favorite", cx);
        })
        .unwrap();
        let sent = drain(&commands);
        assert!(
            !sent.iter().any(|command| matches!(
                command,
                Command::Artifacts(ArtifactCommand::Delete { .. })
            )),
            "the first delete only asks again: {sent:?}"
        );
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Artifacts(ArtifactCommand::Organize {
                    id,
                    pinned: true,
                    ..
                }) if id == "garden"
            )),
            "favorite still updates the piece: {sent:?}"
        );
    }
}

fn bed_program() -> Artifact {
    Artifact::from_draft(
        "bed".into(),
        ArtifactDraft {
            title: "Sunny bed".into(),
            kind: ArtifactKind::Code,
            language: "rust".into(),
            content: "fn main() { let bed = \"sunny\"; }\n\n// full preview".into(),
            source: ArtifactSource::default(),
        },
        Timestamp(1),
    )
}

fn theme_role(theme: &gpui_kit::component::highlighter::HighlightTheme, name: &str) -> Hsla {
    theme
        .style(name)
        .and_then(|style| style.color)
        .unwrap_or_else(|| panic!("{name} has a colour in the code theme"))
}

/// The colour the saved-work highlighter gave the whole needle.
fn colour_covering(sample: &sovra_ui::SavedWorkHighlight, needle: &str) -> Hsla {
    let start = sample
        .code
        .find(needle)
        .unwrap_or_else(|| panic!("highlighter saw {:?}, which has no {needle}", sample.code));
    let end = start + needle.len();
    sample
        .styles
        .iter()
        .find(|(range, style)| range.start <= start && range.end >= end && style.color.is_some())
        .and_then(|(_, style)| style.color)
        .unwrap_or_else(|| panic!("{needle} is not one coloured run in {:?}", sample.styles))
}

fn assert_rust_colours(
    sample: &sovra_ui::SavedWorkHighlight,
    theme: &gpui_kit::component::highlighter::HighlightTheme,
    place: &str,
) {
    assert_eq!(
        sample.language, "rust",
        "{place} must carry the rust fence so colouring runs, got {:?}",
        sample.language
    );
    assert!(
        sample.code.contains("fn main") && sample.code.contains("\"sunny\""),
        "{place} coloured something else: {:?}",
        sample.code
    );
    let keyword = colour_covering(sample, "fn");
    let string = colour_covering(sample, "\"sunny\"");
    assert_ne!(
        keyword, string,
        "{place} paints the keyword and the quoted string with one colour"
    );
    assert_eq!(keyword, theme_role(theme, "keyword"), "{place} keyword");
    assert_eq!(string, theme_role(theme, "string"), "{place} string");
}

/// Known-language source is coloured on the open piece, and plain in the gallery.
/// A letter stays ordinary writing. The short library still leads the window.
#[gpui_kit::test]
fn coloured_rust_leads_the_minimum_window(cx: &mut TestAppContext) {
    let program = "fn main() { let bed = \"sunny\"; }";
    let dark = gpui_kit::component::highlighter::HighlightTheme::default_dark();
    let light = gpui_kit::component::highlighter::HighlightTheme::default_light();
    assert_ne!(
        theme_role(dark.as_ref(), "keyword"),
        theme_role(light.as_ref(), "keyword"),
        "dark mode must use the dark code colours"
    );
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = if mode == ThemeMode::Dark {
            dark.clone()
        } else {
            light.clone()
        };
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(mode, None, cx);
            design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(100), cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        events
            .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![bed_program()])))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
            window.render_frame(cx);
            assert!(
                sovra_ui::take_saved_work_highlight()
                    .is_none_or(|card| card.language.is_empty()),
                "every item in the gallery looks alike, a program too"
            );
            assert!(window.try_find("shared-artifacts").is_none());
            on_first_view(window, ("artifact-card", 0usize));
            on_first_view(window, "artifact-search");
            window.click("library-more", cx);
            window.render_frame(cx);
            for id in [
                "artifact-folders",
                "artifact-folder-all",
                "artifact-favorites",
            ] {
                on_first_view(window, id);
            }
            let code_kind = sovra_core::artifacts::KINDS
                .iter()
                .position(|info| info.kind == ArtifactKind::Code)
                .unwrap();
            reveal(window, ("artifact-kind", code_kind), cx);
            reveal(window, ("artifact-sort", 0usize), cx);
            reveal(window, "artifact-favorites", cx);
            window.click("artifact-favorites", cx);
            window.render_frame(cx);
            assert!(
                window.find_all(("artifact-card", 0usize)).is_empty(),
                "favorites hides the unpinned program"
            );
            on_first_view(window, "artifact-search");
            close_filters(window, cx);
            reveal(window, "artifact-clear-filters", cx);
            window.click("artifact-clear-filters", cx);
            window.render_frame(cx);
            on_first_view(window, ("artifact-card", 0usize));
            reveal(window, ("artifact-open", 0usize), cx);
            window.click(("artifact-open", 0usize), cx);
            // The click paints the library before it opens the piece. Drop that
            // card sample so the next frames have to be the open preview.
            let _ = sovra_ui::take_saved_work_highlight();
            let mut preview = None;
            for _ in 0..3 {
                window.render_frame(cx);
                if let Some(sample) = sovra_ui::take_saved_work_highlight() {
                    preview = Some(sample);
                    break;
                }
            }
            let preview = preview.unwrap_or_else(|| {
                panic!(
                    "opening the program runs the rust highlighter (title {:?}, preview {:?}, calls {})",
                    window
                        .try_find("artifact-title")
                        .map(|item| item.label().map(str::to_owned)),
                    window
                        .try_find("artifact-preview")
                        .map(|item| item.label().map(str::to_owned)),
                    sovra_ui::saved_work_highlight_calls()
                )
            });
            assert_rust_colours(&preview, theme.as_ref(), "open piece");
            assert!(
                preview.code.contains("\n\n// full preview"),
                "full source preserves the blank line omitted by the card"
            );
            on_first_view(window, "artifact-title");
            on_first_view(window, "artifact-preview");
            assert_eq!(window.find("artifact-title").label(), Some("Sunny bed"));
            let shown = window
                .find("artifact-preview")
                .label()
                .map(str::to_owned)
                .unwrap_or_default();
            assert!(
                shown.contains(program),
                "the open piece shows the program, got {shown:?}"
            );
            for id in [
                "artifact-back",
                "artifact-copy",
                "artifact-save-copy",
                "artifact-edit",
                "artifact-more",
            ] {
                reveal(window, id, cx);
            }
            window.click("artifact-more", cx);
            window.render_frame(cx);
            assert_eq!(window.find("artifact-delete").label(), Some("Delete"));
            window.click("artifact-delete", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("artifact-delete").label(),
                Some("Click again to delete")
            );
            assert_eq!(window.find("artifact-title").label(), Some("Sunny bed"));
            window.remove_window();
        })
        .unwrap();
        let sent = drain(&commands);
        assert!(
            !sent.iter().any(|command| matches!(
                command,
                Command::Artifacts(ArtifactCommand::Delete { .. })
            )),
            "the first delete only asks again: {sent:?}"
        );

        let _ = sovra_ui::take_saved_work_highlight();
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(mode, None, cx);
            design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(100), cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let writing = "Tomatoes go in the sunny bed.";
        events
            .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![garden_note()])))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
            window.render_frame(cx);
            assert!(
                sovra_ui::take_saved_work_highlight().is_none(),
                "a letter on a card is ordinary writing"
            );
            reveal(window, ("artifact-open", 0usize), cx);
            window.click(("artifact-open", 0usize), cx);
            let _ = sovra_ui::take_saved_work_highlight();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                sovra_ui::take_saved_work_highlight().is_none(),
                "opening a letter does not fence it as code"
            );
            let shown = window
                .find("artifact-preview")
                .label()
                .map(str::to_owned)
                .unwrap_or_default();
            assert_eq!(shown, writing);
            assert!(window.try_find("artifact-open-browser").is_none());
            window.remove_window();
        })
        .unwrap();
    }
}

fn garden_picture() -> Artifact {
    Artifact::from_draft(
        "picture".into(),
        ArtifactDraft {
            title: "Garden picture".into(),
            kind: ArtifactKind::Picture,
            language: "svg".into(),
            content: "<svg xmlns='http://www.w3.org/2000/svg'></svg>".into(),
            source: ArtifactSource::default(),
        },
        Timestamp(2),
    )
}

/// Written work has an "OK to train on" switch that starts off; a picture has none.
#[gpui_kit::test]
fn written_work_can_be_marked_ok_to_train_on_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let mut marked = garden_note();
            marked.train_ok = true;
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![
                    garden_note(),
                    garden_picture(),
                ])))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                window.render_frame(cx);
                shell.update(cx, |shell, cx| shell.open_artifact("garden", cx));
                window.render_frame(cx);
                reveal(window, "artifact-train-ok", cx);
                assert_eq!(
                    window.find("artifact-train-ok").label(),
                    Some("OK to train on")
                );
                window.click("artifact-train-ok", cx);
                window.render_frame(cx);
            })
            .unwrap();
            assert!(
                drain(&commands).iter().any(|command| matches!(
                    command,
                    Command::Artifacts(ArtifactCommand::SetTrainOk { id, enabled: true })
                        if id == "garden"
                )),
                "the switch asks the library to mark it"
            );
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Saved(Box::new(marked))))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal(window, "artifact-train-ok", cx);
                window.click("artifact-train-ok", cx);
                window.render_frame(cx);
                shell.update(cx, |shell, cx| shell.open_artifact("picture", cx));
                window.render_frame(cx);
                assert!(
                    window.try_find("artifact-train-ok").is_none(),
                    "a picture cannot teach a model, so it has no switch"
                );
            })
            .unwrap();
            assert!(
                drain(&commands).iter().any(|command| matches!(
                    command,
                    Command::Artifacts(ArtifactCommand::SetTrainOk { id, enabled: false })
                        if id == "garden"
                )),
                "a marked piece can be unmarked"
            );
        }
    }
}

/// Tiles stand side by side where there is room, never run off the page or into
/// each other, and the details stand beside an open piece only in a wide pane.
#[gpui_kit::test]
fn the_gallery_and_its_details_follow_the_room_there_is(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale, columns, beside) in [
            (640., 420., 100, 2, false),
            (1280., 820., 100, 4, true),
            (2560., 1440., 100, 4, true),
            (640., 420., 200, 1, false),
        ] {
            let where_ = format!("{width}×{height} at {scale}% {mode:?}");
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let pieces = (0..6)
                .map(|index| {
                    let mut piece = garden_note();
                    piece.id = format!("piece-{index}");
                    piece.title = "A very long name for a plan of the whole garden".into();
                    piece
                })
                .collect();
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(pieces)))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                let page = window.find("sovra-artifacts-view").bounds();
                let tiles: Vec<_> = (0..6usize)
                    .map(|index| window.find(("artifact-card", index)).bounds())
                    .collect();
                let first_row = tiles
                    .iter()
                    .filter(|tile| tile.top() == tiles[0].top())
                    .count();
                assert_eq!(first_row, columns, "{where_}: {tiles:?}");
                for (index, tile) in tiles.iter().enumerate() {
                    assert!(
                        tile.left() >= page.left() && tile.right() <= page.right(),
                        "{where_}: {tile:?} leaves {page:?}"
                    );
                    for other in &tiles[index + 1..] {
                        assert!(!tile.intersects(other), "{where_}: {tile:?} on {other:?}");
                    }
                }
                // The bar stays while the page runs on under it, except where it
                // would take too much of a low window: there it scrolls away.
                let scroll = |window: &mut gpui_kit::Window, down, cx: &mut gpui_kit::App| {
                    window.scroll(
                        "sovra-artifacts-view",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(down))),
                        cx,
                    );
                    window.render_frame(cx);
                };
                let bar = window.find("artifact-bar").bounds();
                assert!(
                    bar.left() >= page.left() && bar.right() <= page.right(),
                    "{where_}"
                );
                assert!(
                    tiles[0].top() >= bar.bottom(),
                    "{where_}: {bar:?} hides a tile"
                );
                scroll(window, -60., cx);
                let moved = window.find(("artifact-card", 0usize)).bounds().top() < tiles[0].top();
                let stays = window.find("artifact-bar").bounds().top() == bar.top();
                if moved {
                    assert_eq!(stays, height > 800., "{where_}: {bar:?}");
                }
                if stays {
                    assert!(
                        (bar.size.height + (bar.top() - page.top()) * 2.) * 4.
                            <= page.size.height + px(16.),
                        "{where_}: {bar:?} takes too much of {page:?}"
                    );
                }
                scroll(window, 4000., cx);
                assert!(
                    window.find("page-title").bounds().top()
                        >= window.find("artifact-bar").bounds().bottom(),
                    "{where_}: the title starts clear of the bar"
                );
                // The panel opens over the page and moves nothing in it.
                reveal(window, "library-more", cx);
                let before = window.find("artifact-grid").bounds();
                window.click("library-more", cx);
                window.render_frame(cx);
                let panel = window.find("artifact-folders").bounds();
                assert!(
                    panel.left() >= page.left()
                        && panel.right() <= page.right()
                        && panel.top() >= page.top()
                        && panel.bottom() <= page.bottom(),
                    "{where_}: the panel {panel:?} leaves {page:?}"
                );
                assert_eq!(window.find("artifact-grid").bounds(), before, "{where_}");
                window.click("library-panel-done", cx);
                window.render_frame(cx);
                assert!(window.try_find("artifact-folders").is_none(), "{where_}");
                shell.update(cx, |shell, cx| shell.open_artifact("piece-0", cx));
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                let writing = window.find("artifact-preview").bounds();
                let side = window.find("artifact-side").bounds();
                assert_eq!(side.left() >= writing.right(), beside, "{where_}");
                assert!(
                    !side.intersects(&writing),
                    "{where_}: {side:?} on {writing:?}"
                );
                assert!(
                    side.left() >= page.left() && side.right() <= page.right(),
                    "{where_}: {side:?} leaves {page:?}"
                );
                reveal(window, "artifact-more", cx);
                window.click("artifact-more", cx);
                window.render_frame(cx);
                let menu = window.find("artifact-more-menu").bounds();
                assert!(
                    menu.left() >= page.left()
                        && menu.right() <= page.right()
                        && menu.top() >= page.top()
                        && menu.bottom() <= page.bottom(),
                    "{where_}: the menu {menu:?} leaves {page:?}"
                );
                window.remove_window();
            })
            .unwrap();
        }
    }
    cx.update(|cx| design::set_interface_scale(sovra_core::models::InterfaceScale::default(), cx));
}

/// With the keyboard alone: a panel shows what Tab comes to, and closing it goes
/// back to its button.
#[gpui_kit::test]
fn a_panel_follows_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let pieces = (0..30)
        .map(|index| {
            let mut piece = garden_note();
            piece.id = format!("piece-{index}");
            piece.collection = format!("Folder number {index}");
            piece
        })
        .collect();
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(pieces)))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
        for _ in 0..3 {
            window.render_frame(cx);
        }
        reveal(window, "library-more", cx);
        window.click("library-more", cx);
        window.render_frame(cx);
        let start = window.find("library-panel-done").bounds().top();
        for _ in 0..30 {
            window.press("tab", cx);
            window.render_frame(cx);
            window.render_frame(cx);
        }
        assert!(
            window.find("library-panel-done").bounds().top() < start,
            "the panel scrolls to what the keyboard comes to"
        );
        for close in ["escape", "done"] {
            if close == "done" {
                window.click("library-panel-done", cx);
            } else {
                window.press(close, cx);
            }
            window.render_frame(cx);
            assert!(window.try_find("artifact-folders").is_none());
            assert_eq!(window.find("library-more").focused(), Some(true), "{close}");
            window.press("enter", cx);
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("artifact-folders").is_some(), "{close}");
        }
    })
    .unwrap();
}
