//! A saved workflow on the Artifacts page: it is listed as its own kind, shown
//! as the sentences its own page uses, opened from there, and not typed over.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource, KINDS,
};
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_desk::{DeskCommand, saved_text};
use sovra_core::workflows::{
    ActionName, Definition, DoStep, Input, Step, StepId, Value, WorkflowId,
};
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

/// A workflow as the desk saves it: one step that says hello.
fn workflow() -> Artifact {
    let mut definition = Definition::draft(WorkflowId::from("art-2-0"), "Say hello");
    definition.steps.push(Step::Do(DoStep {
        id: StepId::from("hello"),
        action: ActionName::from("chat.say"),
        connection: None,
        inputs: [(
            "text".to_owned(),
            Input::Value(Value::text("Hello from a workflow")),
        )]
        .into(),
    }));
    Artifact::from_draft(
        "art-2-0".into(),
        ArtifactDraft {
            title: definition.title.clone(),
            kind: ArtifactKind::Workflow,
            language: "json".into(),
            content: saved_text(&definition).expect("a workflow can be written down"),
            source: ArtifactSource::default(),
        },
        Timestamp(2),
    )
}

fn note() -> Artifact {
    Artifact::from_draft(
        "note".into(),
        ArtifactDraft {
            title: "Reminder".into(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: "Remember the bins tomorrow morning.".into(),
            source: ArtifactSource::default(),
        },
        Timestamp(1),
    )
}

#[gpui_kit::test]
fn a_saved_workflow_reads_as_its_steps_and_opens_in_its_own_place(cx: &mut TestAppContext) {
    let kind_index = KINDS
        .iter()
        .position(|info| info.kind == ArtifactKind::Workflow)
        .expect("the workflow kind has its row");
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let where_ = format!("{width}×{height} at {scale}% {mode:?}");
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("the shell is built with its window");
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![
                    workflow(),
                    note(),
                ])))
                .expect("the scripted runtime is listening");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                window.render_frame(cx);

                // Listed under its own kind, with the plain word for it.
                let chip = window.find(("artifact-kind", kind_index));
                assert_eq!(chip.label(), Some("Workflows (1)"), "{where_}");
                // At double size in the smallest window the chips wrap below
                // the first screenful, as every kind's chip does.
                let chip_in_view = chip.visible();

                // The card says what the workflow does, inside the card.
                let card = window.find(("artifact-card", 0usize)).bounds();
                let blurb = window.find(("artifact-blurb", 0usize));
                let lines = blurb.label().unwrap_or_default().to_owned();
                assert!(
                    lines.contains("Hello from a workflow") && !lines.contains('{'),
                    "the card should say the steps at {where_}: {lines}"
                );
                let drawn = blurb.bounds();
                assert!(
                    drawn.left() >= card.left() - px(1.) && drawn.right() <= card.right() + px(1.),
                    "the steps run outside the card at {where_}: {drawn:?} in {card:?}"
                );

                if chip_in_view {
                    window.click(("artifact-kind", kind_index), cx);
                    window.render_frame(cx);
                    assert!(
                        window.find_all(("artifact-card", 1usize)).is_empty(),
                        "the filter leaves only the workflow at {where_}"
                    );
                }

                // Opening it shows its steps. Nothing runs it from here.
                shell.update(cx, |shell, cx| shell.open_artifact("art-2-0", cx));
                window.render_frame(cx);
                let page = window.find("sovra-artifacts-view").bounds();
                let preview = window.find("artifact-preview");
                let steps = preview.label().unwrap_or_default().to_owned();
                assert!(
                    steps.contains("Hello from a workflow") && !steps.contains("schema_version"),
                    "the open workflow should be its steps at {where_}: {steps}"
                );
                // When it starts, and its one step.
                for line in 0..2_usize {
                    let row = window.find(("artifact-workflow-line", line));
                    let words = row.label().unwrap_or_default();
                    assert!(
                        !words.is_empty() && steps.contains(words),
                        "line {line} at {where_}: {words}"
                    );
                }
                let drawn = preview.bounds();
                assert!(
                    drawn.left() >= page.left() && drawn.right() <= page.right(),
                    "the steps run off the page at {where_}: {drawn:?} in {page:?}"
                );
                assert!(
                    window.try_find("artifact-open-browser").is_none(),
                    "a workflow is not opened in the browser at {where_}"
                );
                assert!(
                    window.try_find("artifact-edit").is_none(),
                    "a workflow is not typed over on this page at {where_}"
                );
                // Copying and deleting are still offered. In the smallest
                // window they sit below the steps, reached by scrolling.
                for id in ["artifact-copy", "artifact-delete"] {
                    assert!(window.try_find(id).is_some(), "{id} at {where_}");
                }
                // The button that stands out is above the steps. At double size
                // in the smallest window only its top is in sight at first.
                let way_in = window.find("artifact-open-workflow");
                assert_eq!(way_in.label(), Some("Open workflow"), "{where_}");
                assert!(way_in.visible(), "{where_}");
                assert!(
                    way_in.bounds().bottom() <= window.find("artifact-preview").bounds().top(),
                    "{where_}"
                );
                let below = way_in.bounds().bottom() - page.bottom();
                if below > px(0.) {
                    window.scroll(
                        "sovra-artifacts-view",
                        ScrollDelta::Pixels(point(px(0.), -below)),
                        cx,
                    );
                    window.render_frame(cx);
                }
                window.click("artifact-open-workflow", cx);
                window.render_frame(cx);
                assert!(
                    window.try_find("sovra-artifacts-view").is_none(),
                    "the workflow opens in its own place at {where_}"
                );
                window.remove_window();
            })
            .expect("the window is open");
            let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            let opened = sent
                .iter()
                .filter(|command| {
                    matches!(
                        command,
                        Command::WorkflowDesk(DeskCommand::Open { id })
                            if *id == WorkflowId::from("art-2-0")
                    )
                })
                .count();
            assert_eq!(opened, 1, "{where_}: {sent:?}");
            assert!(
                !sent.iter().any(|command| matches!(
                    command,
                    Command::Artifacts(
                        ArtifactCommand::Open { .. }
                            | ArtifactCommand::Edit { .. }
                            | ArtifactCommand::RunProject { .. }
                            | ArtifactCommand::Deploy { .. }
                    )
                )),
                "looking at a workflow asked the runtime to run or change it at {where_}"
            );
        }
    }
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

/// A workflow Sovra cannot read is not hidden: it shows the text it was saved as.
#[gpui_kit::test]
fn a_workflow_sovra_cannot_read_shows_its_saved_text(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let mut shell = None;
    let window = cx.open_window(size(px(1100.), px(800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("the shell is built with its window");
    let mut damaged = workflow();
    damaged.content = "{ \"half\": a file".into();
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![damaged])))
        .expect("the scripted runtime is listening");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Artifacts, cx);
            shell.open_artifact("art-2-0", cx);
        });
        window.render_frame(cx);
        let preview = window.find("artifact-preview");
        assert_eq!(preview.label(), Some("{ \"half\": a file"));
        // Its own page says what is wrong with it.
        assert!(window.try_find("artifact-open-workflow").is_some());

        // Before the last press of Delete, what goes with it is said.
        assert!(window.try_find("artifact-delete-history").is_none());
        window.click("artifact-delete", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("artifact-delete-history").label(),
            Some(
                "The history of its runs is deleted too. The files, folders and notes they made \
                 stay, and so does its chat."
            )
        );
        window.click("artifact-delete", cx);
    })
    .expect("the window is open");
    let deletes = std::iter::from_fn(|| commands.try_recv().ok())
        .filter(|command| {
            matches!(command, Command::Artifacts(ArtifactCommand::Delete { id }) if id == "art-2-0")
        })
        .count();
    assert_eq!(deletes, 1, "the first press deletes nothing");
}
