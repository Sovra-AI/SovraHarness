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
use sovra_core::workflow_chat::is_workflow_chat;
use sovra_core::workflow_desk::{
    Asked, DeskCommand, DeskEvent, DeskFailure, DeskRefusal, PersonAt, Proposer,
};
use sovra_core::workflows::{
    BuiltinAction, Comparison, DoStep, Edit, Input, Reference, SequenceRef, Slot, Step, Template,
    Value, WaitFor, When,
};
use sovra_core::{Command, Event, NavTab};
use sovra_ui::design;

use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, box_of, check_fits, desk, frames, label, out_of_sight, press,
    press_box, reveal, settle, show_flow, step, stop, tab_reaches, there, unfinished, wait, wheel,
    wheel_over,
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

pub(super) fn value(window: &Window, id: &str) -> String {
    window
        .find(id.to_owned())
        .value()
        .unwrap_or_default()
        .to_owned()
}

/// Replaces what a text box holds, without leaving it.
pub(super) fn type_into(window: &mut Window, cx: &mut App, id: &str, words: &str) {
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
pub(super) fn show_steps(desk: &Desk, cx: &mut TestAppContext) {
    desk.with(cx, |window, cx| press(window, "workflow-tab-steps", cx));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-steps-list"));
    });
}

/// Opens a step from its line in the step list.
pub(super) fn open_from_list(desk: &Desk, cx: &mut TestAppContext, name: &str) {
    let line = format!("workflow-steps-sentence-{name}");
    desk.with(cx, |window, cx| press(window, line, cx));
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
            from: PersonAt::ThisComputer,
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
                check_fits(
                    window,
                    &[
                        "workflow-tab-flow",
                        "workflow-tab-steps",
                        "workflow-tab-runs",
                    ],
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
fn the_keyboard_never_goes_out_of_sight_in_the_smallest_window(cx: &mut TestAppContext) {
    // Each part with its fields and lists: a file and two folders, a question
    // and what is still blank.
    let mv = act(
        "mv",
        BuiltinAction::FilesMove,
        &[
            ("file", text("invoice.pdf")),
            ("from", blank("Which folder?")),
            ("into", blank("Where to?")),
        ],
    );
    let parts = [
        ("note", note("note")),
        ("sure", ask("sure", "Carry on?")),
        ("mv", mv),
        ("pause", wait("pause")),
    ];
    let round = |desk: &Desk, what: &str, at_least: usize, cx: &mut TestAppContext| {
        for key in ["tab", "shift-tab"] {
            let (came_to, hidden) = desk.with(cx, |window, cx| {
                out_of_sight(window, "workflow-pane", key, 70, cx)
            });
            assert!(hidden.is_empty(), "{what}: {hidden:#?}");
            assert!(
                came_to >= at_least,
                "{what}: {key} came to {came_to} controls"
            );
        }
    };
    let small = (640., 420., 200);
    for (name, one) in parts {
        let desk = desk(cx, small, ThemeMode::Light);
        desk.open(cx, &Model::new("w1", "Morning summary", &[add(0, one)]));
        show_flow(&desk, cx);
        round(&desk, "the picture", 8, cx);
        show_steps(&desk, cx);
        round(&desk, "the steps", 8, cx);
        desk.with(cx, |window, cx| {
            press(window, format!("workflow-steps-sentence-{name}"), cx);
        });
        desk.with(cx, |window, _| {
            assert!(there(window, "workflow-step-editor"), "{name} opens");
        });
        round(&desk, name, 12, cx);
        desk.with(cx, |window, _| window.remove_window());
    }

    // What a new step can do is a list that scrolls inside the pane.
    let desk = desk(cx, small, ThemeMode::Dark);
    desk.open(cx, &Model::new("w1", "Morning summary", &[]));
    show_steps(&desk, cx);
    desk.with(cx, |window, cx| {
        press(window, ("workflow-steps-add", 0usize), cx);
    });
    round(&desk, "a new step", 20, cx);
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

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
fn a_file_is_chosen_in_the_computers_own_file_window_and_brings_its_folder(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let mut model = lists_a_folder();
    let reads = Step::Do(DoStep {
        id: step("read"),
        action: "files.read_text".into(),
        connection: None,
        inputs: std::collections::BTreeMap::new(),
    });
    drop(model.edit(&[Edit::AddStep {
        at: Slot::new(SequenceRef::Top, 0),
        step: reads,
    }]));
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "read");
    desk.with(cx, |window, cx| {
        window.click("workflow-step-choose-file", cx);
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|asked| {
        assert!(asked.files && !asked.directories && !asked.multiple);
        Some(vec![PathBuf::from("/home/sam/Shortcut to Inbox/list.txt")])
    });
    settle(cx);
    let (request, location) = asked_for_folder(&desk);
    assert_eq!(location, "/home/sam/Shortcut to Inbox");
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    let chosen = [("folder", "/home/sam/Inbox"), ("file", "list.txt")].map(|(input, given)| {
        Edit::SetInput {
            step: step("read"),
            input: input.to_owned(),
            give: text(given),
        }
    });
    assert_eq!(sent_edits(&desk, &model), chosen);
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

/// `mv` (1) moves a file from one folder into another, both still to choose.
fn moves_a_file() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[
            add(
                0,
                act(
                    "mv",
                    BuiltinAction::FilesMove,
                    &[
                        ("file", text("invoice.pdf")),
                        ("from", blank("Folder to move from?")),
                        ("into", blank("Folder to move into?")),
                    ],
                ),
            ),
            add(1, note("note")),
            add(2, wait("pause")),
        ],
    )
}

/// Chooses `location` for `input` in the computer's folder window, and
/// returns the number of the look-up that follows.
fn choose(desk: &Desk, cx: &mut TestAppContext, input: &str, location: &str) -> u64 {
    let button = format!("workflow-step-choose-{input}");
    desk.with(cx, |window, cx| window.click(button, cx));
    let chosen = PathBuf::from(location);
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    settle(cx);
    let (request, asked) = asked_for_folder(desk);
    assert_eq!(asked, location);
    request
}

fn folder_given(input: &str, location: &str) -> Vec<Edit> {
    vec![Edit::SetInput {
        step: step("mv"),
        input: input.to_owned(),
        give: text(location),
    }]
}

/// A change Sovra's helper makes at once, as the desk tells it.
fn by_helper(model: &mut Model, edits: &[Edit]) -> DeskEvent {
    let DeskEvent::Changed {
        view,
        change,
        widened,
        ..
    } = model.edit(edits)
    else {
        panic!("an edit is told as a change");
    };
    DeskEvent::Changed {
        view,
        change,
        by: Proposer::Helper,
        widened,
    }
}

#[gpui_kit::test]
fn two_folders_can_be_looked_for_at_once_and_only_the_last_choice_counts(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "mv");

    // Each input has its own look-up, whichever is answered first.
    let from = choose(&desk, cx, "from", "/home/sam/Inbox");
    let into = choose(&desk, cx, "into", "/home/sam/Paid");
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-from-looking"));
        assert!(there(window, "workflow-step-folder-into-looking"));
    });
    desk.tell(cx, folder_answer(into, Ok("/home/sam/Paid")));
    let edits = folder_given("into", "/home/sam/Paid");
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-from-looking"));
        assert!(!there(window, "workflow-step-folder-into-looking"));
    });
    desk.tell(cx, folder_answer(from, Ok("/home/sam/Inbox")));
    let edits = folder_given("from", "/home/sam/Inbox");
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));

    // For one input the last choice counts, though the first is found later.
    let older = choose(&desk, cx, "into", "/media/slow/Old");
    let newer = choose(&desk, cx, "into", "/home/sam/New");
    desk.tell(cx, folder_answer(newer, Ok("/home/sam/New")));
    let edits = folder_given("into", "/home/sam/New");
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));
    desk.tell(cx, folder_answer(older, Ok("/media/slow/Old")));
    assert_eq!(desk.sent(), [], "a choice that was replaced is let go");

    // Leaving it for later while it is being looked for is the last choice.
    let given_up = choose(&desk, cx, "into", "/media/slow/Old");
    desk.with(cx, |window, cx| {
        window.click("workflow-step-later-into", cx);
    });
    let edits = sent_edits(&desk, &model);
    desk.tell(cx, model.edit(&edits));
    desk.tell(cx, folder_answer(given_up, Ok("/media/slow/Old")));
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-folder-into"),
            "Not chosen yet."
        );
        assert!(!there(window, "workflow-step-folder-into-looking"));
    });
}

#[gpui_kit::test]
fn an_open_folder_window_is_said_and_close_waits_for_the_folder(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "mv");
    desk.with(cx, |window, cx| {
        window.click("workflow-step-choose-from", cx);
    });
    desk.with(cx, |window, cx| {
        for input in ["from", "into"] {
            assert_eq!(
                label(window, format!("workflow-step-folder-{input}-window")),
                "The folder window is open. Choose the folder there, or close it first."
            );
        }
        // There is one folder window, and a second press opens no other.
        window.click("workflow-step-choose-into", cx);
    });
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/home/sam/Inbox")]));
    settle(cx);
    assert!(!cx.did_prompt_for_paths());
    let (request, _) = asked_for_folder(&desk);
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-folder-from-window"));
        // Close waits: a folder that cannot be used has to be seen.
        window.click("workflow-step-close", cx);
    });
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-closing"),
            "Looking at the folder you chose, then closing…"
        );
    });
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    let edits = folder_given("from", "/home/sam/Inbox");
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });

    // One that cannot be used keeps the step open, with the reason.
    open_from_list(&desk, cx, "mv");
    let request = choose(&desk, cx, "into", "/media/usb/Gone");
    desk.with(cx, |window, cx| window.click("workflow-step-close", cx));
    desk.tell(cx, folder_answer(request, Err("There is no folder there.")));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-closing"));
        assert_eq!(
            label(window, "workflow-step-how-into-problem"),
            "There is no folder there."
        );
    });
}

#[gpui_kit::test]
fn a_step_taken_out_while_it_is_open_closes_and_loses_nothing_typed_elsewhere(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    open_from_list(&desk, cx, "mv");
    let request = choose(&desk, cx, "from", "/home/sam/Inbox");

    // Sovra's helper takes the step out while its folder is looked for.
    let gone = by_helper(&mut model, &[Edit::RemoveStep { step: step("mv") }]);
    desk.tell(cx, gone);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert_eq!(
            label(window, "workflow-happened"),
            "Sovra's helper changed this workflow. Saved. The step you had open is no longer in \
             it."
        );
    });
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), [], "a step that is gone is given nothing");

    // What was typed in another step is still there, and still asked about.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        window.click("workflow-step-close", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-step-leave"));
        window.click("workflow-step-leave-yes", cx);
    });

    // A step the person takes out themselves closes with no such line.
    open_from_list(&desk, cx, "note");
    desk.with(cx, |window, cx| window.click("workflow-step-remove", cx));
    let edits = sent_edits(&desk, &model);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert_eq!(label(window, "workflow-happened"), "Saved.");
    });
}

#[gpui_kit::test]
fn a_step_being_added_outlives_a_change_by_sovras_helper(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let mut model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    desk.with(cx, |window, cx| {
        window.click(("workflow-steps-add", 0usize), cx);
    });
    desk.with(cx, |window, cx| window.click("workflow-step-new-wait", cx));
    let edits = sent_edits(&desk, &model);
    // The helper's own change arrives first, and again.
    for words in ["Tidied", "Tidied up"] {
        let change = by_helper(
            &mut model,
            &[Edit::SetInput {
                step: step("note"),
                input: "title".to_owned(),
                give: text(words),
            }],
        );
        desk.tell(cx, change);
        desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-step-sentence"), "Adding the step…");
        });
    }
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 1");
        assert!(there(window, "workflow-step-wait-for"));
        let [Edit::AddStep { step: added, .. }] = edits.as_slice() else {
            panic!("one step was added: {edits:?}");
        };
        assert_eq!(
            window
                .find(format!("workflow-steps-step-{}", added.id()))
                .selected(),
            Some(true)
        );
    });
}

#[gpui_kit::test]
fn a_save_that_fails_says_so_and_the_same_box_can_be_saved_again(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let mut model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "note");
    desk.with(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-title", "Kept");
    });
    let edits = sent_edits(&desk, &model);
    desk.tell(
        cx,
        DeskEvent::Failed {
            id: Some(model.id()),
            request_id: None,
            kind: DeskFailure::NotDone,
            message: "Sovra could not save that. Try again.".to_owned(),
        },
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-problem"),
            "Sovra could not save that. Try again."
        );
        assert_eq!(value(window, "workflow-step-input-title"), "Kept");
        assert!(there(window, "workflow-step-input-title-unsaved"));
        window.click("workflow-step-input-title", cx);
        window.press("enter", cx);
    });
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-problem"));
        assert!(!there(window, "workflow-step-input-title-unsaved"));
    });
}

/// Opens `next` from the Workflows page while another workflow is open.
fn open_other(desk: &Desk, cx: &mut TestAppContext, rows: &[&Model], next: &Model) {
    desk.list(cx, rows.iter().map(|model| model.row()).collect());
    let at = desk.with(cx, |window, _| {
        (0..rows.len())
            .find(|at| {
                label(window, ("workflows-row", *at)).starts_with(&next.view().definition.title)
            })
            .unwrap()
    });
    desk.with(cx, |window, cx| {
        reveal(window, "sovra-workflows-view", ("workflows-row", at), cx);
        window.click(("workflows-row", at), cx);
    });
    let _ = desk.sent();
    desk.tell(cx, next.opened());
}

#[gpui_kit::test]
fn closing_the_workflow_asks_about_words_that_are_not_saved(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let mut model = one_of_each();
    desk.open(cx, &model);
    show_steps(&desk, cx);

    // Words that cannot be saved are asked about before the pane goes.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
        window.click("workflow-close", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-step-leave"));
        window.click("workflow-step-leave-no", cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        // Keeping it here undid the whole of that press: closing the step
        // now closes the step, not the workflow.
        window.click("workflow-step-close", cx);
    });
    desk.with(cx, |window, cx| window.click("workflow-step-leave-yes", cx));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert!(there(window, "workflow-pane"));
    });

    // The question is seen though a sheet stood in front of the editor.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "later");
        window.click("workflow-can-do", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-card"));
        window.click("workflow-close", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-card"));
        window.click("workflow-step-leave-yes", cx);
    });
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
    assert_eq!(desk.sent(), []);

    // Words that can be saved are saved, and the pane goes once they are.
    open_other(&desk, cx, &[&model], &model);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "7");
        window.click("workflow-close", cx);
    });
    let edits = sent_edits(&desk, &model);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-closing"));
    });
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
}

#[gpui_kit::test]
fn words_typed_in_one_workflow_are_there_again_after_another_was_open(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = one_of_each();
    let other = Model::new("w2", "Evening summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });

    open_other(&desk, cx, &[&model, &other], &other);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });
    // The other workflow has a step of the same name. It holds its own.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-wait-for"), "1");
        window.click("workflow-step-close", cx);
    });

    open_other(&desk, cx, &[&model, &other], &model);
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 4");
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        assert!(there(window, "workflow-step-wait-for-unsaved"));
        // The list marks the step that is open again.
        assert_eq!(
            window.find("workflow-steps-step-pause").selected(),
            Some(true)
        );
    });
}

#[gpui_kit::test]
fn a_folder_found_after_the_workflow_was_closed_changes_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = moves_a_file();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    open_from_list(&desk, cx, "mv");
    let request = choose(&desk, cx, "from", "/home/sam/Inbox");
    // Text that cannot be saved is asked about, and left: the pane goes at
    // once, with the folder still being looked for.
    desk.with(cx, |window, cx| window.click("workflow-close", cx));
    desk.with(cx, |window, cx| window.click("workflow-step-leave-yes", cx));
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), []);
    // Nor once it is open again.
    open_other(&desk, cx, &[&model], &model);
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), []);
}

const PHONE: DeviceId = DeviceId([9; 32]);

/// One request from a paired phone, answered the way the phone receives it,
/// and what the window sent before it answered.
pub(super) fn phone(
    desk: &Desk,
    cx: &mut TestAppContext,
    revision: Option<&str>,
    request: UiRequest,
) -> (Json, Vec<Command>) {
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
    let mut sent = Vec::new();
    loop {
        match desk.commands.try_recv().expect("a reply to the phone") {
            Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => {
                let reply =
                    result.unwrap_or_else(|failure| panic!("the phone was refused: {failure:?}"));
                return (reply, sent);
            }
            command => sent.push(command),
        }
    }
}

/// The phone presses the control with this name, against a fresh look.
/// Returns what that sent to the desk.
fn phone_presses(desk: &Desk, cx: &mut TestAppContext, name: &str) -> Vec<DeskCommand> {
    phone_sends(desk, cx, name)
        .into_iter()
        .filter_map(|command| match command {
            Command::WorkflowDesk(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// The same, with everything that was sent.
pub(super) fn phone_sends(desk: &Desk, cx: &mut TestAppContext, name: &str) -> Vec<Command> {
    let (look, _) = phone(desk, cx, None, UiRequest::Inspect {});
    let target = look["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["visible"] == true && element["label"] == name)
        .unwrap_or_else(|| panic!("a phone sees no {name:?}"))["target"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, mut sent) = phone(
        desk,
        cx,
        look["revision"].as_str(),
        UiRequest::Click { target },
    );
    sent.extend(std::iter::from_fn(|| desk.commands.try_recv().ok()));
    sent
}

/// The phone called "Test phone" connects.
pub(super) fn connect_phone(desk: &Desk, cx: &mut TestAppContext) {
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
}

#[gpui_kit::test]
fn a_workflow_turned_on_from_a_phone_is_recorded_as_turned_on_there(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    connect_phone(&desk, cx);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    let turn_on = |model: &Model, by: PersonAt| DeskCommand::TurnOn {
        id: model.id(),
        seen: model.view().hash,
        by,
        agreed: true,
    };
    let phone = PersonAt::Phone {
        device: "Test phone".to_owned(),
    };
    assert_eq!(
        phone_presses(&desk, cx, "This workflow is off. Turn it on"),
        [turn_on(&model, phone.clone())]
    );
    desk.tell(cx, model.turned_on());

    // So is a changed version that is put into use from there, and the same
    // press at the computer is the computer's, with the phone still connected.
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    assert_eq!(
        phone_presses(&desk, cx, "Use this version"),
        [turn_on(&model, phone)]
    );
    desk.with(cx, |window, cx| {
        press(window, "workflow-use-version", cx);
    });
    assert_eq!(desk.sent(), [turn_on(&model, PersonAt::ThisComputer)]);

    // Turned off there, it is said to be turned off there too: the runs it
    // stops say in their history where that was done.
    desk.tell(cx, model.turned_on());
    assert_eq!(
        phone_presses(&desk, cx, "This workflow is on. Turn it off"),
        [DeskCommand::TurnOff {
            id: model.id(),
            by: PersonAt::Phone {
                device: "Test phone".to_owned(),
            },
        }]
    );
}

#[gpui_kit::test]
fn from_a_phone_the_folder_window_never_opens_and_the_location_is_typed(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    connect_phone(&desk, cx);
    let mut model = lists_a_folder();
    desk.open(cx, &model);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "list");
    let _ = desk.sent();

    assert_eq!(phone_presses(&desk, cx, "Choose a folder…"), []);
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

/// A long step is scrolled to the field that is changed. Why the change was not made
/// stands under that field, so the pane goes there and not to the start of the step.
#[gpui_kit::test]
fn why_a_change_far_down_in_a_step_was_not_made_is_in_sight(cx: &mut TestAppContext) {
    for size in [(1500., 1050., 100), (640., 420., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = moves_a_file();
        desk.open(cx, &model);
        show_steps(&desk, cx);
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-mv", cx);
        });
        open_from_list(&desk, cx, "mv");
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-switch-replace", cx);
            window.click("workflow-step-switch-replace", cx);
        });
        let _ = sent_edits(&desk, &model);
        desk.tell(cx, refused(&model, "Step 1 needs a question before it."));
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let pane = window.find("workflow-pane").bounds();
            let said = window.find("workflow-step-how-replace-refused").bounds();
            assert!(
                within(said, pane) || said.size.height > pane.size.height,
                "why it was not made is out of sight at {where_}: {said:?} in {pane:?}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// The end of a long step has its own way back. When it has to ask first, the
/// question is where the person can see it.
#[gpui_kit::test]
fn a_step_is_closed_from_its_end_too(cx: &mut TestAppContext) {
    for size in SIZES {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = Model::new(
            "w1",
            "Morning summary",
            &[add(0, wait("pause")), add(1, stop("end"))],
        );
        desk.open(cx, &model);
        show_steps(&desk, cx);
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-pause", cx);
            window.click("workflow-steps-sentence-pause", cx);
        });
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-wait-for", cx);
            type_into(window, cx, "workflow-step-wait-for", "soon");
        });
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-done", cx);
            assert_eq!(
                label(window, "workflow-step-done"),
                "Done with this step",
                "{where_}"
            );
            window.click("workflow-step-done", cx);
        });
        desk.with(cx, frames);
        desk.with(cx, |window, cx| {
            let pane = window.find("workflow-pane").bounds();
            let asked = window.find("workflow-step-leave").bounds();
            assert!(
                asked.top() >= pane.top() - px(1.) && asked.top() < pane.bottom() - px(40.),
                "the question is out of sight at {where_}: {asked:?} in {pane:?}"
            );
            reveal_in_editor(window, "workflow-step-leave-yes", cx);
            window.click("workflow-step-leave-yes", cx);
        });
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-step-editor"), "{where_}");
        });
        // With nothing to ask, it closes at once.
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-steps-sentence-pause", cx);
            window.click("workflow-steps-sentence-pause", cx);
        });
        desk.with(cx, |window, cx| {
            reveal_in_editor(window, "workflow-step-done", cx);
            window.click("workflow-step-done", cx);
        });
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-step-editor"), "{where_}");
            window.remove_window();
        });
        assert_eq!(desk.sent(), [], "{where_}");
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_pane_that_shows_everything_does_not_slide(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 1440., 100), ThemeMode::Light);
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    show_steps(&desk, cx);
    let top = |window: &Window| window.find("workflow-name").bounds().top();
    let before = desk.with(cx, |window, _| top(window));
    // Opening a step brings it into view, and it is in view already.
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        assert_eq!(top(window), before, "opening a step slid the pane");
        wheel(window, "workflow-pane", px(-200.), cx);
        frames(window, cx);
        assert_eq!(top(window), before, "there is nothing more to scroll to");
    });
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

/// A change makes every row of the list be measured again, and only the rows in sight are.
/// The wheel still goes all the way to both ends, also past rows it has never shown.
#[gpui_kit::test]
fn the_wheel_reaches_both_ends_of_a_long_list_after_a_change(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 700., 100), ThemeMode::Dark);
    let waits = |count: usize| {
        let steps: Vec<_> = (0..count)
            .map(|at| add(at, wait(&format!("pause-{at}"))))
            .collect();
        Model::new("w1", "Morning summary", &steps)
    };
    let (mut model, last) = (waits(40), "workflow-steps-sentence-pause-39");
    let first = "workflow-steps-sentence-pause-0";
    desk.open(cx, &model);
    show_steps(&desk, cx);
    let turn = |cx: &mut TestAppContext, by: f32, to: &'static str| {
        desk.with(cx, |window, cx| {
            for _ in 0..200 {
                if there(window, to) {
                    return;
                }
                wheel_over(window, "workflow-steps-list", px(by), cx);
            }
            panic!("the wheel never came to {to}");
        });
    };
    turn(cx, -60., last);
    desk.tell(cx, by_helper(&mut model, &[add(40, stop("end"))]));
    turn(cx, 60., first);
    turn(cx, -60., last);
}

/// A workflow's own chat is about that workflow. A new one is planned in a chat of its own.
#[gpui_kit::test]
fn a_new_workflow_is_not_planned_in_another_workflows_chat(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 1050., 100), ThemeMode::Dark);
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    let open_chat = |cx: &mut TestAppContext| {
        desk.with(cx, |_, cx| {
            desk.shell.read(cx).workspace().session_id.clone()
        })
    };
    assert!(is_workflow_chat(&open_chat(cx)));
    desk.with(cx, |_, cx| {
        desk.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Workflows, cx));
    });
    desk.with(cx, |window, cx| window.click("workflows-describe", cx));
    let planned_in = open_chat(cx);
    assert!(!is_workflow_chat(&planned_in), "{planned_in}");

    // In the person's own chat it stays there.
    desk.with(cx, |_, cx| {
        desk.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Workflows, cx));
    });
    desk.with(cx, |window, cx| window.click("workflows-describe", cx));
    assert_eq!(open_chat(cx), planned_in);
}
