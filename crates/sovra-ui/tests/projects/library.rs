//! A project's library is a scoped view over existing work. Opening one row
//! must not implicitly copy it or add it to chat context.
use super::*;
use gpui_kit::component::{Theme, ThemeMode};
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactEvent, ArtifactSource};
use sovra_core::projects::{
    MeetingDraft, RecordingCommand, RecordingPhase, RecordingSource, RecordingStatus,
    SavedRecording,
};

fn clip(project: &str, name: &str) -> SavedRecording {
    SavedRecording {
        project_id: project.into(),
        name: name.into(),
        source: RecordingSource::Screen,
        recorded_at: Timestamp(7),
        bytes: 450_000,
    }
}

fn recordings() -> ProjectEvent {
    ProjectEvent::Recordings {
        items: vec![
            clip("garden", "elsewhere.mkv"),
            clip("kitchen", "sample.mkv"),
        ],
        notice: None,
    }
}

#[gpui_kit::test]
fn saved_banner_returns_to_the_recording_project_and_opens_only_that_clip(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 1200., vec![kitchen(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.tell(cx, recordings());
    page.tell(
        cx,
        ProjectEvent::Recording(RecordingStatus {
            id: "kitchen".into(),
            source: RecordingSource::Screen,
            phase: RecordingPhase::Saved("sample.mkv".into()),
        }),
    );
    page.click(cx, "recording-open");
    assert!(page.shows(cx, "project-artifact-search"));
    assert!(!page.shows(cx, ("project-library-source", 0usize)));
    assert!(!page.shows(cx, ("project-library-recording", 1usize)));
    page.asked();
    page.click(cx, ("project-library-recording", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::Recording(RecordingCommand::Open {
            id: "kitchen".into(),
            name: "sample.mkv".into()
        })]
    );
    page.tell(cx, ProjectEvent::RecordingProblem("File moved".into()));
    assert!(page.shows(cx, "project-recording-notice"));
    assert!(!page.shows(cx, "projects-notice"));
    page.tell(cx, recordings());
    assert!(!page.shows(cx, "project-recording-notice"));
    page.tell(
        cx,
        ProjectEvent::Recordings {
            items: vec![],
            notice: Some("No longer available".into()),
        },
    );
    assert!(page.shows(cx, "project-recording-notice"));
    assert!(!page.shows(cx, ("project-library-recording", 0usize)));
    page.click(cx, "project-refresh-recordings");
    assert_eq!(
        page.asked(),
        [ProjectCommand::Recording(RecordingCommand::Refresh)]
    );
}

#[gpui_kit::test]
fn project_artifacts_search_and_inline_reader_keep_the_original_link(cx: &mut TestAppContext) {
    let mut project = kitchen();
    project.artifact_ids.push("linked".into());
    project.chats.push("origin".into());
    let page = open(cx, 1600., 1450., vec![project.clone()]);
    let item = |id: &str, session: &str| {
        Artifact::from_draft(
            id.into(),
            ArtifactDraft {
                title: format!("Budget {id}"),
                content: format!("Read {id}"),
                kind: ArtifactKind::Document,
                language: String::new(),
                source: ArtifactSource {
                    session_id: session.into(),
                    ..Default::default()
                },
            },
            Timestamp(3),
        )
    };
    page.events
        .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![
            item("linked", "external"),
            item("private", "personal"),
            item("native", "origin"),
        ])))
        .unwrap();
    settle(cx);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-saved-tab");
    page.type_text(cx, "project-artifact-search", "budget");
    assert!(page.shows(cx, ("project-artifact", 1usize)));
    assert!(!page.shows(cx, ("project-artifact", 2usize)));
    assert!(!page.shows(cx, ("project-library-source", 0usize)));
    page.type_text(cx, "project-artifact-search", " linked");
    assert!(!page.shows(cx, ("project-artifact", 1usize)));
    page.click(cx, ("project-artifact", 0usize));
    assert!(page.shows(cx, "project-reader-body"));
    assert!(page.shows(cx, "chat-composer-input"));
    project.artifact_ids.clear();
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(!page.shows(cx, "project-reader-body"));
    page.click(cx, "project-reader-back");
    assert!(page.shows(cx, "project-no-match"));
    page.click(cx, "project-artifact-clear");
    assert!(page.shows(cx, ("project-artifact", 0usize)));
}

#[gpui_kit::test]
fn documents_and_meetings_open_in_the_project(cx: &mut TestAppContext) {
    let project = ProjectBook::new(vec![kitchen()])
        .save_meeting(
            "kitchen",
            MeetingDraft {
                id: "shop".into(),
                revision: 0,
                title: "Shop visit".into(),
                notes: "Measure fridge".into(),
                add_actions: false,
                board_id: None,
            },
            Timestamp(5),
        )
        .unwrap();
    let page = open(cx, 1500., 1400., vec![project]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-saved-tab");
    page.asked();
    page.click(cx, ("project-library-source", 1usize));
    assert!(
        matches!(page.asked().as_slice(),[ProjectCommand::ReadSource{ id, path,.. }] if id=="kitchen" && path.ends_with("plan.pdf"))
    );
    page.click(cx, "project-reader-back");
    page.click(cx, ("project-library-meeting", 0usize));
    assert!(page.shows(cx, "meeting-editor"));
    assert!(page.shows(cx, "chat-composer-input"));
    page.click(cx, "project-overview");
    assert!(
        page.shows(cx, ("project-library-meeting", 0usize)),
        "it leads back to the artifacts it was opened from"
    );
}

#[gpui_kit::test]
fn project_library_fits_its_panel_in_either_theme(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200), (2560., 1440., 100)] {
        let page = open(cx, width, height, vec![kitchen()]);
        page.tell(cx, recordings());
        page.go(cx);
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            if window.try_find("project-inspector").is_none() {
                window.click("project-tools", cx);
                window.render_frame(cx);
            }
            // The last part of the page: in a low window it is further down.
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-3000.))),
                cx,
            );
            window.render_frame(cx);
            window.click("project-saved-tab", cx);
            window.render_frame(cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let area = window.find("projects-page").bounds();
                for id in [
                    "project-artifact-search",
                    "project-build-view",
                    "project-filter-recordings",
                    "project-overview",
                ] {
                    let bounds = window.find(id).bounds();
                    assert!(
                        bounds.left() >= area.left() && bounds.right() <= area.right(),
                        "{id} {bounds:?} {area:?} {scale}%"
                    );
                }
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn escape_closes_project_panel_and_switched_off_source_cannot_open(cx: &mut TestAppContext) {
    let mut project = kitchen();
    project.sources[0].on = false;
    let page = open(cx, 1440., 1000., vec![project]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-context");
    assert!(page.shows(cx, "project-sources"));
    cx.update_window(page.window.into(), |_, window, cx| {
        let open_btn = window.find(("project-source-open", 0usize));
        assert_eq!(
            open_btn.disabled(),
            Some(true),
            "switched-off source must be disabled"
        );
        window.click("project-overview", cx);
        window.render_frame(cx);
        window.click("project-saved-tab", cx);
        window.render_frame(cx);
        assert!(window.try_find("project-artifact-search").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("project-artifact-search").is_none(),
            "escape must close the open project panel"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn staging_a_skill_from_skills_tab_leaves_project_chat_for_regular_chat(cx: &mut TestAppContext) {
    let page = open(cx, 2560., 1440., vec![kitchen()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            assert!(shell.workspace().chat_project().is_some());
            shell.select_tab(NavTab::Skills, cx);
        });
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("easy questions", cx);
        window.render_frame(cx);
        window.click(("skill-use", 0usize), cx);
        window.render_frame(cx);
        window.render_frame(cx);
        let state = page.shell.read(cx).workspace();
        assert_eq!(state.active_tab, NavTab::Chat);
        assert!(state.chat_project().is_none());
    })
    .unwrap();
}
