//! Filling a workflow in by hand: the two tabs of the pane, the step editor
//! that opens from the picture and from the list, the one chooser for a new
//! step, and choosing a folder.
//!
//! The runtime is a loopback and the desk is scripted with the desk's own
//! pure functions, as in `workflow_building.rs`. Every change a person makes
//! is read back as the command the pane sent.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{App, Bounds, Pixels, Role, TestAppContext, Window, px};
use serde_json::Value as Json;
use sovra_core::development::UiRequest;
use sovra_core::group::DeviceId;
use sovra_core::models::InterfaceScale;
use sovra_core::remote_control::{PairedPhone, RemoteCommand, RemoteEvent, RemoteState};
use sovra_core::workflow_desk::{Asked, DeskCommand, DeskEvent, DeskRefusal, Proposer};
use sovra_core::workflows::{
    BuiltinAction, Comparison, Edit, Input, Reference, SequenceRef, Slot, Step, Template, Value,
    WaitFor, When,
};
use sovra_core::{Command, Event};
use sovra_ui::design;

use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, box_of, check_fits, desk, frames, label, press, press_box,
    reveal, settle, show_flow, step, stop, tab_reaches, there, unfinished, wait, wheel,
};
use super::workflow_sample::{act, ask, blank, branch, say, text};

/// A window wide enough for the editor to sit beside the list, and tall
/// enough to show the whole of any step at once, so every control can be
/// pressed where it is.
const TALL: (f32, f32, u16) = (2560., 3000., 100);

fn note(name: &str) -> Step {
    act(
        name,
        BuiltinAction::NoteSave,
        &[("title", text("Found")), ("text", text("Something"))],
    )
}

/// One of every kind: `note` (1) saves a note, `check` (2) is an **If** on
/// that note with `inside` (2.1) under Then, `sure` (3) asks, `pause` (4)
/// waits and `end` (5) stops.
fn one_of_each() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, note("note")),
            add(
                1,
                branch(
                    "check",
                    Reference::new("note", ["note"]),
                    vec![say("inside", "It was there")],
                    Vec::new(),
                ),
            ),
            add(2, ask("sure", "Carry on?")),
            add(3, wait("pause")),
            add(4, stop("end")),
        ],
    )
}

fn sentence(model: &Model, name: &str) -> String {
    model
        .view()
        .sentences
        .iter()
        .find(|line| line.step.as_ref() == Some(&step(name)))
        .unwrap()
        .text
        .clone()
}

fn value(window: &Window, id: &str) -> String {
    window
        .find(id.to_owned())
        .value()
        .unwrap_or_default()
        .to_owned()
}

/// Replaces what a text box holds, without leaving it.
fn type_into(window: &mut Window, cx: &mut App, id: &str, words: &str) {
    window.click(id.to_owned(), cx);
    window.press("secondary-a", cx);
    window.press("backspace", cx);
    window.input(words, cx);
    frames(window, cx);
}

/// Replaces what a text box holds and presses Enter.
fn fill(window: &mut Window, cx: &mut App, id: &str, words: &str) {
    type_into(window, cx, id, words);
    window.press("enter", cx);
    frames(window, cx);
}

/// Shows the Steps tab, as a person does in a pane that opened on the picture.
fn show_steps(desk: &Desk, cx: &mut TestAppContext) {
    desk.with(cx, |window, cx| press(window, "workflow-tab-steps", cx));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-steps-list"));
    });
}

/// Opens a step from its line in the step list.
fn open_from_list(desk: &Desk, cx: &mut TestAppContext, name: &str) {
    let line = format!("workflow-steps-sentence-{name}");
    desk.with(cx, |window, cx| window.click(line, cx));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-editor"), "{name} opens");
    });
}

/// Presses a plus of the picture. The picture draws only what is inside it,
/// so the whole of it is brought in first, as a person would with Fit.
fn press_plus(window: &mut Window, gap: usize, cx: &mut App) {
    reveal(window, "workflow-pane", "workflow-flow-fit", cx);
    window.click("workflow-flow-fit", cx);
    frames(window, cx);
    reveal(window, "workflow-pane", ("workflow-flow-add", gap), cx);
    window.click(("workflow-flow-add", gap), cx);
    frames(window, cx);
}

/// Scrolls the step editor until a part of it is in sight, with the wheel
/// over the part of the editor that is itself in sight. Where the editor has
/// no more to scroll, the wheel moves the pane, as it does for a person.
fn reveal_in_editor(window: &mut Window, id: impl Into<gpui_kit::ElementId>, cx: &mut App) {
    use gpui_kit::InputEvent as _;
    let id = id.into();
    if !there(window, "workflow-step-scroll") {
        // Where the editor has the tab's place to itself it is as tall as
        // its form, and the pane is what scrolls.
        reveal(window, "workflow-pane", id, cx);
        return;
    }
    for _ in 0..160 {
        window.render_frame(cx);
        let part = window.find(id.clone()).bounds();
        let pane = window.find("workflow-pane").bounds();
        let editor = window.find("workflow-step-scroll").bounds();
        let top = editor.top().max(pane.top());
        let bottom = editor.bottom().min(pane.bottom());
        if part.top() >= top - px(1.) && part.bottom() <= bottom + px(1.) {
            return;
        }
        let delta = if part.top() < top {
            top - part.top()
        } else {
            bottom - part.bottom()
        };
        let position = gpui_kit::point(editor.left() + px(2.), (top + bottom) / 2.);
        window.pointer_move(position, None, cx);
        window.dispatch_event(
            gpui_kit::ScrollEvent {
                position,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
                modifiers: window.modifiers(),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    }
    panic!(
        "{id:?} must be reachable by scrolling the step editor: it is at {:?}, the editor at \
         {:?}, in the pane at {:?}",
        window.find(id.clone()).bounds(),
        window.find("workflow-step-scroll").bounds(),
        window.find("workflow-pane").bounds()
    );
}

/// The one change the person just made, as the pane sent it.
fn sent_edits(desk: &Desk, model: &Model) -> Vec<Edit> {
    let sent = desk.sent();
    let [
        DeskCommand::ApplyEdits {
            id,
            edits,
            by: Proposer::Person,
        },
    ] = sent.as_slice()
    else {
        panic!("one change by the person: {sent:?}");
    };
    assert_eq!(*id, model.id());
    edits.clone()
}

fn refused(model: &Model, why: &str) -> DeskEvent {
    DeskEvent::Refused {
        id: Some(model.id()),
        request_id: None,
        refusal: DeskRefusal::plain(Asked::Edit, Proposer::Person, why),
    }
}

fn within(part: Bounds<Pixels>, frame: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    part.left() >= frame.left() - slack
        && part.right() <= frame.right() + slack
        && part.top() >= frame.top() - slack
        && part.bottom() <= frame.bottom() + slack
}

// ---------------------------------------------------------------------------
// The tabs
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_list_is_shown_first_where_the_picture_reads_badly_and_the_choice_is_kept(
    cx: &mut TestAppContext,
) {
    for size in SIZES {
        for mode in MODES {
            let (width, _, scale) = size;
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = Model::new(
                "w1",
                "Morning summary",
                &[add(0, unfinished("tell")), add(1, wait("pause"))],
            );
            desk.open(cx, &model);
            // The picture in a wide pane at the usual text size. The list in
            // a narrow pane, and wherever the text is large.
            let picture_first = width >= 2560. && scale == 100;
            desk.with(cx, |window, cx| {
                let tabs = window.find("workflow-tabs");
                assert_eq!(tabs.role(), Some(Role::TabList), "{where_}");
                assert_eq!(
                    tabs.label(),
                    Some("Ways to look at this workflow"),
                    "{where_}"
                );
                assert_eq!(
                    there(window, "workflow-flow-canvas"),
                    picture_first,
                    "{where_}"
                );
                assert_eq!(
                    there(window, "workflow-steps-list"),
                    !picture_first,
                    "{where_}"
                );
                let (shown, other) = if picture_first {
                    ("workflow-tab-flow", "workflow-tab-steps")
                } else {
                    ("workflow-tab-steps", "workflow-tab-flow")
                };
                // Which one is showing is said in words, not by colour alone.
                assert!(label(window, shown).ends_with(". Showing"), "{where_}");
                assert!(!label(window, other).ends_with(". Showing"), "{where_}");
                // There is no tab for runs: nothing shows a run yet.
                assert!(!there(window, "workflow-tab-runs"), "{where_}");
                check_fits(
                    window,
                    &["workflow-tab-flow", "workflow-tab-steps"],
                    &where_,
                );
                // What is shown has room: it is never squeezed to a strip.
                reveal(window, "workflow-pane", "workflow-tab-body", cx);
                let body = window.find("workflow-tab-body").bounds();
                assert!(
                    body.size.height >= px(200.) && body.size.width >= px(200.),
                    "the tab's content has no room at {where_}: {body:?}"
                );
                // The other tab shows the other way of looking at it.
                press(window, other, cx);
            });
            desk.with(cx, |window, cx| {
                assert_eq!(
                    there(window, "workflow-flow-canvas"),
                    !picture_first,
                    "{where_}"
                );
                assert_eq!(
                    there(window, "workflow-steps-list"),
                    picture_first,
                    "{where_}"
                );
                check_fits(
                    window,
                    &["workflow-tab-flow", "workflow-tab-steps"],
                    &format!("the other tab {where_}"),
                );
                // The keyboard reaches both tabs and what the tab shows.
                let showing = if picture_first {
                    "workflow-steps-list"
                } else {
                    "workflow-flow-canvas"
                };
                let wanted = ["workflow-tab-flow", "workflow-tab-steps", showing];
                let reached = tab_reaches(window, &wanted, cx);
                assert_eq!(reached.len(), wanted.len(), "{where_}: reached {reached:?}");
            });
            assert_eq!(desk.sent(), [], "looking changes nothing at {where_}");

            // The choice is kept for another workflow, opened afterwards.
            let other = Model::new("w2", "Evening summary", &[add(0, wait("pause"))]);
            desk.with(cx, |window, cx| press(window, "workflow-close", cx));
            let _ = desk.sent();
            desk.list(cx, vec![model.row(), other.row()]);
            desk.with(cx, |window, cx| {
                reveal(
                    window,
                    "sovra-workflows-view",
                    ("workflows-row", 0usize),
                    cx,
                );
                window.click(("workflows-row", 0usize), cx);
            });
            let _ = desk.sent();
            desk.tell(cx, other.opened());
            desk.with(cx, |window, _| {
                assert_eq!(
                    there(window, "workflow-flow-canvas"),
                    !picture_first,
                    "the tab chosen is not kept at {where_}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// ---------------------------------------------------------------------------
// Opening a step
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_step_opens_in_the_editor_from_the_list_and_from_the_picture_at_every_size(
    cx: &mut TestAppContext,
) {
    for (at, size) in SIZES.into_iter().enumerate() {
        let (width, _, scale) = size;
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, MODES[at % 2]);
        let model = Model::new(
            "w1",
            "Morning summary",
            &[add(0, unfinished("tell")), add(1, wait("pause"))],
        );
        desk.open(cx, &model);
        // Beside the picture or the list where the pane has room for both.
        let beside = width >= 2560. && scale == 100;
        if beside {
            show_steps(&desk, cx);
        }

        // From the list.
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-tell", cx);
            window.click("workflow-steps-sentence-tell", cx);
        });
        desk.with(cx, |window, cx| {
            let editor = window.find("workflow-step-editor");
            assert_eq!(editor.label(), Some("Step editor"), "{where_}");
            assert_eq!(label(window, "workflow-step-title"), "Step 1", "{where_}");
            assert_eq!(
                label(window, "workflow-step-sentence"),
                sentence(&model, "tell"),
                "{where_}"
            );
            // The lines that said a step could not be changed are gone.
            assert!(!there(window, "workflow-step-later"), "{where_}");
            assert!(!there(window, "workflow-step-sheet"), "{where_}");
            // The editor has the keyboard, and is in sight.
            assert_eq!(editor.focused(), Some(true), "{where_}");
            let pane = window.find("workflow-pane").bounds();
            let frame = window.find("workflow-editor").bounds();
            assert!(
                frame.top() >= pane.top() - px(1.) && frame.top() < pane.bottom(),
                "the editor opened out of sight at {where_}: {frame:?} in {pane:?}"
            );
            assert!(
                frame.size.height >= px(200.) && frame.size.width >= px(200.),
                "the editor has no room at {where_}: {frame:?}"
            );
            if beside {
                // The list stays, with the step marked, and the editor is
                // to its right. Neither covers the other.
                let list = window.find("workflow-steps-tab").bounds();
                assert!(
                    list.right() <= frame.left() + px(1.),
                    "{where_}: {list:?} {frame:?}"
                );
                assert!(
                    list.size.width >= px(300.),
                    "the list is squeezed at {where_}: {list:?}"
                );
                assert_eq!(
                    window.find("workflow-steps-step-tell").selected(),
                    Some(true),
                    "{where_}"
                );
                assert!(there(window, "workflow-tabs"), "{where_}");
                assert!(!there(window, "workflow-editor-back"), "{where_}");
            } else {
                // The editor takes the list's place, under the way back.
                assert!(!there(window, "workflow-steps-list"), "{where_}");
                assert!(!there(window, "workflow-tabs"), "{where_}");
                assert_eq!(
                    label(window, "workflow-editor-back"),
                    "Back to the steps",
                    "{where_}"
                );
            }
            check_fits(window, &["workflow-step-close"], &where_);
            // Escape closes it and gives the keyboard back to the list.
            window.press("escape", cx);
        });
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-step-editor"), "{where_}");
            assert_eq!(
                window.find("workflow-steps-list").focused(),
                Some(true),
                "{where_}"
            );
        });

        // From the picture: the same editor on the same step.
        show_flow(&desk, cx);
        let scene = model.scene();
        desk.with(cx, |window, cx| {
            press_box(window, box_of(&scene, "tell"), cx);
        });
        desk.with(cx, |window, cx| {
            assert_eq!(label(window, "workflow-step-title"), "Step 1", "{where_}");
            if beside {
                let picture = window.find("workflow-picture").bounds();
                let frame = window.find("workflow-editor").bounds();
                assert!(picture.right() <= frame.left() + px(1.), "{where_}");
                assert_eq!(
                    window
                        .find(("workflow-flow-box", box_of(&scene, "tell")))
                        .selected(),
                    Some(true),
                    "{where_}"
                );
            } else {
                assert!(!there(window, "workflow-flow-canvas"), "{where_}");
                assert_eq!(
                    label(window, "workflow-editor-back"),
                    "Back to the picture",
                    "{where_}"
                );
                // The way back is a button a person can see and press.
                press(window, "workflow-editor-back", cx);
            }
        });
        if beside {
            desk.with(cx, |window, cx| window.click("workflow-step-close", cx));
        }
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-step-editor"), "{where_}");
            assert_eq!(
                window.find("workflow-flow-canvas").focused(),
                Some(true),
                "the keyboard goes back to the picture at {where_}"
            );
        });

        // What starts the workflow opens in the same editor.
        desk.with(cx, |window, cx| press_box(window, 0, cx));
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-step-title"),
                "What starts this workflow",
                "{where_}"
            );
            assert_eq!(
                label(window, "workflow-step-sentence"),
                model.view().sentences[0].text,
                "{where_}"
            );
            assert!(!there(window, "workflow-when-later"), "{where_}");
            assert!(!there(window, "workflow-when-sheet"), "{where_}");
            check_fits(window, &["workflow-step-close"], &format!("when {where_}"));
            window.remove_window();
        });
        assert_eq!(desk.sent(), [], "reading changes nothing at {where_}");
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_editor_follows_the_keyboard_down_the_list_beside_it(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "note");
    // Back in the list, the arrow keys move from step to step, and the editor
    // beside it shows the step the keyboard is on.
    desk.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-note", cx);
        frames(window, cx);
        window.press("down", cx);
    });
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 2");
        assert_eq!(
            label(window, "workflow-step-sentence"),
            sentence(&model, "check")
        );
    });
    assert_eq!(desk.sent(), []);
}

// ---------------------------------------------------------------------------
// Changing each kind of step
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn each_kind_of_step_is_changed_in_the_editor_and_sends_exactly_its_edit(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let mut model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    let found = |model: &Model, name: &str| model.definition.find(&step(name)).unwrap().clone();

    // A Do: one input, typed.
    open_from_list(&desk, cx, "note");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-input-title"), "Found");
        fill(window, cx, "workflow-step-input-title", "Kept");
    });
    let edits = sent_edits(&desk, &model);
    assert_eq!(
        edits,
        [Edit::SetInput {
            step: step("note"),
            input: "title".to_owned(),
            give: text("Kept"),
        }]
    );
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        // The sentence follows, in the editor and in the list beside it.
        let now = sentence(&model, "note");
        assert!(now.contains("Kept"), "{now}");
        assert_eq!(label(window, "workflow-step-sentence"), now);
        assert_eq!(label(window, "workflow-steps-sentence-note"), now);
        assert!(!there(window, "workflow-step-input-title-unsaved"));
        assert_eq!(label(window, "workflow-happened"), "Saved.");
    });

    // An If: what it checks.
    open_from_list(&desk, cx, "check");
    desk.with(cx, |window, cx| {
        window.click("workflow-step-compare-contains", cx);
    });
    let edits = sent_edits(&desk, &model);
    let Step::If(mut expected) = found(&model, "check") else {
        panic!("check is an If");
    };
    expected.test = Comparison::Contains {
        value: blank("Compare it with what?"),
    };
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("check"),
            with: Step::If(expected),
        }]
    );
    desk.tell(cx, model.edit(&edits));

    // An Ask me first: its question.
    open_from_list(&desk, cx, "sure");
    desk.with(cx, |window, cx| {
        fill(window, cx, "workflow-step-question-words-0", "Go on?");
    });
    let edits = sent_edits(&desk, &model);
    let Step::AskMeFirst(mut expected) = found(&model, "sure") else {
        panic!("sure is a question");
    };
    expected.question = Template::plain("Go on?");
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("sure"),
            with: Step::AskMeFirst(expected),
        }]
    );
    desk.tell(cx, model.edit(&edits));

    // A Wait: how long.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "1");
        fill(window, cx, "workflow-step-wait-for", "5");
    });
    let edits = sent_edits(&desk, &model);
    let Step::Wait(mut expected) = found(&model, "pause") else {
        panic!("pause is a Wait");
    };
    expected.wait = WaitFor::Duration { ms: 300_000 };
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("pause"),
            with: Step::Wait(expected),
        }]
    );
    desk.tell(cx, model.edit(&edits));

    // A Stop: what it says.
    open_from_list(&desk, cx, "end");
    desk.with(cx, |window, cx| {
        fill(window, cx, "workflow-step-message-words-0", "Finished");
    });
    let edits = sent_edits(&desk, &model);
    let Step::Stop(mut expected) = found(&model, "end") else {
        panic!("end is a Stop");
    };
    expected.message = Template::plain("Finished");
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("end"),
            with: Step::Stop(expected),
        }]
    );
    desk.tell(cx, model.edit(&edits));

    // What starts it: at a time, and back to a press of Run.
    desk.with(cx, |window, cx| {
        window.click("workflow-steps-when-sentence", cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "When: I press Run."
        );
        window.click("workflow-step-start-at-a-time", cx);
    });
    let edits = sent_edits(&desk, &model);
    assert!(
        matches!(edits.as_slice(), [Edit::SetWhen { when }] if *when != When::ByHand),
        "{edits:?}"
    );
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            model.view().sentences[0].text
        );
        assert_eq!(
            label(window, "workflow-steps-when-sentence"),
            model.view().sentences[0].text
        );
        window.click("workflow-step-start-by-hand", cx);
    });
    assert_eq!(
        sent_edits(&desk, &model),
        [Edit::SetWhen { when: When::ByHand }]
    );
}

#[gpui_kit::test]
fn a_refusal_is_shown_beside_the_field_it_was_made_in_and_the_field_is_put_back(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "note");
    desk.with(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-title", "Nope");
    });
    let _ = sent_edits(&desk, &model);
    desk.tell(cx, refused(&model, "A note cannot be called that."));
    desk.with(cx, |window, _| {
        let said = window.find("workflow-step-input-title-refused");
        assert_eq!(said.role(), Some(Role::Alert));
        assert_eq!(
            said.label(),
            Some("Not changed. A note cannot be called that.")
        );
        // Directly under the box it is about, which holds what the workflow
        // holds again.
        let field = window.find("workflow-step-input-title").bounds();
        assert!(said.bounds().top() >= field.bottom() - px(1.));
        assert_eq!(value(window, "workflow-step-input-title"), "Found");
        assert!(!there(window, "workflow-step-input-title-unsaved"));
        // It is said once: not again under the list.
        assert!(!there(window, "workflow-refusal"));
        assert_eq!(
            label(window, "workflow-step-sentence"),
            sentence(&model, "note")
        );
    });

    // A change made in the list is refused under the list, as before.
    desk.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-pause", cx);
        frames(window, cx);
        window.click("workflow-steps-up-pause", cx);
    });
    let edits = sent_edits(&desk, &model);
    assert!(
        matches!(edits.as_slice(), [Edit::MoveStep { step: moved, .. }] if *moved == step("pause")),
        "{edits:?}"
    );
    desk.tell(cx, refused(&model, "Step 4 cannot go there."));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-refusal"), "Step 4 cannot go there.");
        assert!(!there(window, "workflow-step-refused"));
        // The list shows the workflow as it is.
        assert_eq!(
            label(window, "workflow-steps-sentence-pause"),
            sentence(&model, "pause")
        );
        assert_eq!(label(window, "workflow-steps-number-pause"), "4");
    });
}

// ---------------------------------------------------------------------------
// A new step
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_step_is_added_from_the_list_and_from_the_picture_through_one_chooser(cx: &mut TestAppContext) {
    for size in SIZES {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Light);
        let mut model = Model::new("w1", "Morning summary", &[]);
        desk.open(cx, &model);
        show_steps(&desk, cx);

        // From the list: the chooser says where the step goes, and lists
        // what it can do in plain words.
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", ("workflow-steps-add", 0usize), cx);
            window.click(("workflow-steps-add", 0usize), cx);
        });
        desk.with(cx, |window, cx| {
            assert_eq!(
                label(window, "workflow-step-title"),
                "New step. The first step",
                "{where_}"
            );
            assert_eq!(
                window.find("workflow-step-new").label(),
                Some("Choose what the new step does"),
                "{where_}"
            );
            // The pane's old chooser is gone: there is one.
            assert!(!there(window, "workflow-add-sheet"), "{where_}");
            check_fits(window, &["workflow-step-close"], &where_);
            // An If has nothing to look at yet, and says so when it is tried.
            reveal_in_editor(window, "workflow-step-new-if", cx);
            window.click("workflow-step-new-if", cx);
        });
        assert_eq!(desk.sent(), [], "{where_}");
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-action-problem", cx);
            assert!(
                label(window, "workflow-step-action-problem")
                    .starts_with("An If looks at what an earlier step found"),
                "{where_}"
            );
            reveal_in_editor(window, "workflow-step-new-wait", cx);
            window.click("workflow-step-new-wait", cx);
        });
        let edits = sent_edits(&desk, &model);
        let [
            Edit::AddStep {
                at,
                step: Step::Wait(waits),
            },
        ] = edits.as_slice()
        else {
            panic!("a Wait was added at {where_}: {edits:?}");
        };
        assert_eq!(*at, Slot::new(SequenceRef::Top, 0), "{where_}");
        let first = waits.id.clone();
        desk.tell(cx, model.edit(&edits));
        desk.with(cx, |window, cx| {
            // The new step is open to be filled in, with the keyboard.
            assert_eq!(label(window, "workflow-step-title"), "Step 1", "{where_}");
            assert!(there(window, "workflow-step-wait-for"), "{where_}");
            assert_eq!(
                window.find("workflow-step-editor").focused(),
                Some(true),
                "{where_}"
            );
            window.press("escape", cx);
        });

        // From the picture: the same chooser, for the gap after it.
        show_flow(&desk, cx);
        let scene = model.scene();
        let after = scene
            .drop_targets
            .iter()
            .position(|target| target.slot == Slot::new(SequenceRef::Top, 1))
            .unwrap();
        desk.with(cx, |window, cx| {
            // The step added from the list is the one marked in the picture.
            assert_eq!(
                window.find(("workflow-flow-box", 1usize)).selected(),
                Some(true),
                "{where_}"
            );
            press_plus(window, after, cx);
        });
        desk.with(cx, |window, cx| {
            assert_eq!(
                label(window, "workflow-step-title"),
                "New step. After step 1",
                "{where_}"
            );
            assert!(there(window, "workflow-step-new"), "{where_}");
            reveal_in_editor(window, "workflow-step-action-notify.show", cx);
            assert_eq!(
                label(window, "workflow-step-action-notify.show"),
                "Show a notification. Shows a short message in Sovra's notifications on this \
                 computer.",
                "{where_}"
            );
            window.click("workflow-step-action-notify.show", cx);
        });
        let edits = sent_edits(&desk, &model);
        let [
            Edit::AddStep {
                at,
                step: Step::Do(does),
            },
        ] = edits.as_slice()
        else {
            panic!("a Do was added at {where_}: {edits:?}");
        };
        assert_eq!(*at, Slot::new(SequenceRef::Top, 1), "{where_}");
        assert_ne!(does.id, first, "{where_}");
        let second = does.id.clone();
        assert!(
            does.inputs
                .values()
                .all(|input| matches!(input, Input::Blank { .. })),
            "{where_}: {:?}",
            does.inputs
        );
        desk.tell(cx, model.edit(&edits));
        desk.with(cx, |window, _| {
            // It opens with what it still needs said at the top.
            assert_eq!(label(window, "workflow-step-title"), "Step 2", "{where_}");
            assert!(
                label(window, "workflow-step-blanks").starts_with("Still to fill in: "),
                "{where_}"
            );
        });

        // A new step the desk refuses is chosen again, with the reason.
        desk.with(cx, |window, cx| window.press("escape", cx));
        // This time by keyboard alone, from the list: A, then Enter on the
        // place it offers.
        show_steps(&desk, cx);
        // The step added last is the one the list has brought into sight.
        let line = format!("workflow-steps-sentence-{second}");
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", line.clone(), cx);
            window.click(line.clone(), cx);
        });
        desk.with(cx, |window, cx| window.press("escape", cx));
        desk.with(cx, |window, cx| {
            // Closing the editor gave the keyboard back to the list.
            assert_eq!(
                window.find("workflow-steps-list").focused(),
                Some(true),
                "{where_}"
            );
            window.press("a", cx);
            window.press("enter", cx);
        });
        desk.with(cx, |window, _| {
            assert!(
                label(window, "workflow-step-title").starts_with("New step. "),
                "{where_}"
            );
        });
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-new-stop", cx);
            window.click("workflow-step-new-stop", cx);
        });
        let _ = sent_edits(&desk, &model);
        desk.tell(cx, refused(&model, "Nothing can come after a Stop."));
        desk.with(cx, |window, cx| {
            assert!(there(window, "workflow-step-new"), "{where_}");
            reveal_in_editor(window, "workflow-step-action-refused", cx);
            assert_eq!(
                label(window, "workflow-step-action-refused"),
                "Not changed. Nothing can come after a Stop.",
                "{where_}"
            );
            assert!(!there(window, "workflow-refusal"), "{where_}");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// Leaving the editor
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn another_step_asks_nothing_and_close_asks_once_about_text_that_cannot_be_saved(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let mut model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);

    // Text that is not a length of time, typed and left unsaved.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    // Another step: nothing is asked, and nothing is lost.
    open_from_list(&desk, cx, "note");
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 1");
        assert!(!there(window, "workflow-step-leave"));
    });
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        assert!(there(window, "workflow-step-wait-for-unsaved"));
        // Close asks, once, naming the box and its step.
        window.click("workflow-step-close", cx);
    });
    desk.with(cx, |window, cx| {
        let asked = window.find("workflow-step-leave");
        assert_eq!(asked.role(), Some(Role::Alert));
        let words = asked.label().unwrap().to_owned();
        assert!(
            words.starts_with("You have not saved what you typed in \u{201c}")
                && words.ends_with("\u{201d} (step 4)."),
            "{words}"
        );
        assert_eq!(label(window, "workflow-step-leave-no"), "Keep editing");
        assert_eq!(
            label(window, "workflow-step-leave-yes"),
            "Leave it. What you typed is not saved"
        );
        window.click("workflow-step-leave-no", cx);
    });
    desk.with(cx, |window, cx| {
        // Still open, with what was typed.
        assert!(!there(window, "workflow-step-leave"));
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        // Escape asks the same question, and Leave it closes the editor.
        window.press("escape", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-step-leave"));
        window.click("workflow-step-leave-yes", cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });
    assert_eq!(desk.sent(), [], "nothing that could not be saved was sent");

    // Text that can be saved is saved by Close, and the editor closes once
    // the desk has answered.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "1");
        type_into(window, cx, "workflow-step-wait-for", "7");
        window.click("workflow-step-close", cx);
    });
    let edits = sent_edits(&desk, &model);
    let Step::Wait(mut expected) = model.definition.find(&step("pause")).unwrap().clone() else {
        panic!("pause is a Wait");
    };
    expected.wait = WaitFor::Duration { ms: 420_000 };
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("pause"),
            with: Step::Wait(expected),
        }]
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-leave"));
        assert_eq!(
            label(window, "workflow-step-closing"),
            "Saving what you typed, then closing…"
        );
    });
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert!(sentence(&model, "pause").contains('7'));
    });
    assert_eq!(desk.sent(), []);
}

// ---------------------------------------------------------------------------
// A folder
// ---------------------------------------------------------------------------

fn lists_a_folder() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[add(
            0,
            act(
                "list",
                BuiltinAction::FilesList,
                &[("folder", blank("Folder?"))],
            ),
        )],
    )
}

/// The one folder the pane just asked the desk to look for: the number of
/// the request, and the location.
fn asked_for_folder(desk: &Desk) -> (u64, String) {
    let sent = desk.sent();
    let [
        DeskCommand::ResolveFolder {
            request_id,
            location,
        },
    ] = sent.as_slice()
    else {
        panic!("one folder to look for: {sent:?}");
    };
    (*request_id, location.clone())
}

fn folder_answer(request_id: u64, folder: Result<&str, &str>) -> DeskEvent {
    DeskEvent::FolderResolved {
        request_id,
        folder: folder.map(str::to_owned).map_err(str::to_owned),
    }
}

#[gpui_kit::test]
fn a_folder_is_chosen_in_the_computers_own_folder_window_and_its_real_place_is_kept(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let mut model = lists_a_folder();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "list");
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-folder-folder"),
            "Not chosen yet."
        );
        // No box to type a location in while the folder window can open.
        assert!(!there(window, "workflow-step-folder-input-folder"));
        window.click("workflow-step-choose-folder", cx);
    });
    // The window asks for one folder, and no file.
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|asked| {
        assert!(asked.directories && !asked.files && !asked.multiple);
        Some(vec![PathBuf::from("/home/sam/Shortcut to Inbox")])
    });
    settle(cx);
    // Nothing is changed yet: the desk is asked where the folder really is,
    // and the step says it is looking.
    let (first, location) = asked_for_folder(&desk);
    assert_eq!(location, "/home/sam/Shortcut to Inbox");
    desk.with(cx, |window, _| {
        let looking = window.find("workflow-step-folder-folder-looking");
        assert_eq!(looking.role(), Some(Role::Status));
        assert_eq!(looking.label(), Some("Looking at that folder…"));
    });
    // The real location is what the step is given.
    desk.tell(cx, folder_answer(first, Ok("/home/sam/Inbox")));
    let chosen = vec![Edit::SetInput {
        step: step("list"),
        input: "folder".to_owned(),
        give: text("/home/sam/Inbox"),
    }];
    assert_eq!(sent_edits(&desk, &model), chosen);
    desk.tell(cx, model.edit(&chosen));
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-folder-folder-looking"));
        assert_eq!(
            label(window, "workflow-step-folder-folder"),
            "Chosen: /home/sam/Inbox"
        );
        assert!(sentence(&model, "list").contains("Inbox"));
        // Closing the window without choosing changes nothing.
        window.click("workflow-step-choose-folder", cx);
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    settle(cx);
    assert_eq!(desk.sent(), []);

    // A folder the desk cannot use: its reason is beside the input, in its
    // own words, and the step keeps the folder it had.
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-how-folder-problem"));
        window.click("workflow-step-choose-folder", cx);
    });
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/media/usb/Gone")]));
    settle(cx);
    let (second, location) = asked_for_folder(&desk);
    assert_eq!(location, "/media/usb/Gone");
    assert_ne!(second, first, "each look-up has a number of its own");
    // An answer to the look-up before it is not taken for this one.
    desk.tell(cx, folder_answer(first, Ok("/home/sam/Other")));
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-folder-looking"));
    });
    let why = "Sovra could not find that folder in time. It may be on a disk that is slow or \
               not connected. Try again.";
    desk.tell(cx, folder_answer(second, Err(why)));
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-folder-folder-looking"));
        let said = window.find("workflow-step-how-folder-problem");
        assert_eq!(said.role(), Some(Role::Alert));
        assert_eq!(said.label(), Some(why));
        assert_eq!(
            label(window, "workflow-step-folder-folder"),
            "Chosen: /home/sam/Inbox"
        );
    });
}

const PHONE: DeviceId = DeviceId([9; 32]);

/// One request from a paired phone, answered the way the phone receives it.
fn phone(desk: &Desk, cx: &mut TestAppContext, revision: Option<&str>, request: UiRequest) -> Json {
    desk.events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
            generation: PHONE,
            phone: PHONE,
            session: PHONE,
            request_id: 1,
            revision: revision.map(str::to_owned),
            request,
            deadline: Instant::now() + Duration::from_secs(3),
        })))
        .unwrap();
    settle(cx);
    loop {
        if let Command::RemoteControl(RemoteCommand::UiReply { result, .. }) =
            desk.commands.try_recv().expect("a reply to the phone")
        {
            return result.unwrap_or_else(|failure| panic!("the phone was refused: {failure:?}"));
        }
    }
}

/// The phone presses the control with this name, against a fresh look.
fn phone_presses(desk: &Desk, cx: &mut TestAppContext, name: &str) {
    let look = phone(desk, cx, None, UiRequest::Inspect {});
    let target = look["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["visible"] == true && element["label"] == name)
        .unwrap_or_else(|| panic!("a phone sees no {name:?}"))["target"]
        .as_str()
        .unwrap()
        .to_owned();
    phone(
        desk,
        cx,
        look["revision"].as_str(),
        UiRequest::Click { target },
    );
}

#[gpui_kit::test]
fn from_a_phone_the_folder_window_never_opens_and_the_location_is_typed(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    desk.events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::State(
            RemoteState {
                generation: Some(PHONE),
                connected_phone: Some(PHONE),
                session: Some(PHONE),
                phones: vec![PairedPhone {
                    device: PHONE,
                    name: "Test phone".into(),
                }],
                ..RemoteState::default()
            },
        ))))
        .unwrap();
    settle(cx);
    let mut model = lists_a_folder();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "list");
    let _ = desk.sent();

    phone_presses(&desk, cx, "Choose a folder…");
    assert!(
        !cx.did_prompt_for_paths(),
        "a window nobody at the phone could see or close"
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-how-folder-problem"),
            "The folder window opens on the computer itself, where a phone cannot see it. Type \
             where the folder is instead."
        );
        // A location that is not a whole one is never looked for.
        assert_eq!(
            window.find("workflow-step-folder-input-folder").label(),
            Some("Where the folder is")
        );
        fill(
            window,
            cx,
            "workflow-step-folder-input-folder",
            "Inbox/../etc",
        );
    });
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, cx| {
        assert!(
            label(window, "workflow-step-how-folder-problem")
                .starts_with("That folder cannot be used, because "),
        );
        fill(
            window,
            cx,
            "workflow-step-folder-input-folder",
            "/home/sam/Inbox",
        );
    });
    // A typed location is looked for the same way as a chosen one.
    let (asked, location) = asked_for_folder(&desk);
    assert_eq!(location, "/home/sam/Inbox");
    desk.tell(cx, folder_answer(asked, Ok("/home/sam/Inbox")));
    let typed = vec![Edit::SetInput {
        step: step("list"),
        input: "folder".to_owned(),
        give: Input::Value(Value::text("/home/sam/Inbox")),
    }];
    assert_eq!(sent_edits(&desk, &model), typed);
    desk.tell(cx, model.edit(&typed));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-folder-folder"),
            "Chosen: /home/sam/Inbox"
        );
        assert!(!there(window, "workflow-step-how-folder-problem"));
        assert!(!there(window, "workflow-step-folder-input-folder-unsaved"));
    });
}

// ---------------------------------------------------------------------------
// A short pane
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn what_just_appeared_is_brought_into_view_in_a_short_pane(cx: &mut TestAppContext) {
    // The smallest window, at both text sizes: the pane is shorter than its
    // header and its list together, so it scrolls.
    for size in [(640., 420., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = Model::new(
            "w1",
            "Morning summary",
            &[add(0, wait("pause")), add(1, stop("end"))],
        );
        desk.open(cx, &model);
        let in_view = |window: &Window, id: &'static str| {
            let pane = window.find("workflow-pane").bounds();
            let part = window.find(id).bounds();
            part.top() >= pane.top() - px(1.) && part.bottom() <= pane.bottom() + px(1.)
        };

        // Why a move was refused is under the list. It is scrolled to.
        desk.tell(
            cx,
            refused(&model, "Step 2 cannot be moved into its own branch."),
        );
        desk.with(cx, |window, _| {
            assert!(
                in_view(window, "workflow-refusal"),
                "the refusal is out of sight at {where_}: {:?} in {:?}",
                window.find("workflow-refusal").bounds(),
                window.find("workflow-pane").bounds()
            );
        });

        // The editor opens where the list was, which is above the fold once
        // the pane is scrolled down. Its top is scrolled to as well.
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-pause", cx);
            window.click("workflow-steps-sentence-pause", cx);
        });
        desk.with(cx, |window, cx| {
            wheel(window, "workflow-pane", px(-2000.), cx);
            frames(window, cx);
            window.press("escape", cx);
        });
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-pause", cx);
            window.click("workflow-steps-sentence-pause", cx);
        });
        desk.with(cx, |window, _| {
            let pane = window.find("workflow-pane").bounds();
            let editor = window.find("workflow-editor").bounds();
            assert!(
                editor.top() >= pane.top() - px(1.) && editor.top() < pane.bottom() - px(40.),
                "the editor opened out of sight at {where_}: {editor:?} in {pane:?}"
            );
            assert!(
                within(window.find("workflow-step-close").bounds(), pane),
                "Close is out of sight at {where_}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_wheel_scrolls_the_pane_once_the_picture_has_no_more_to_show(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let desk = desk(cx, (640., 420., 100), ThemeMode::Dark);
    let model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, wait("pause")), add(1, stop("end"))],
    );
    desk.open(cx, &model);
    show_flow(&desk, cx);
    desk.with(cx, |window, cx| {
        // Fitted, the whole picture is in sight: a turn of the wheel over it
        // has nothing more of the picture to show, so the pane moves.
        wheel(window, "workflow-pane", px(2000.), cx);
        window.click("workflow-flow-fit", cx);
        frames(window, cx);
        let before = window.find("workflow-name").bounds().top();
        let canvas = window.find("workflow-flow-canvas").bounds();
        let position = gpui_kit::point(canvas.center().x, canvas.top() + px(20.));
        window.pointer_move(position, None, cx);
        window.dispatch_event(
            gpui_kit::ScrollEvent {
                position,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-60.))),
                modifiers: window.modifiers(),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        frames(window, cx);
        let after = window.find("workflow-name").bounds().top();
        assert!(
            after < before - px(30.),
            "the pane did not scroll under the wheel: {before:?} then {after:?}"
        );
    });
}
