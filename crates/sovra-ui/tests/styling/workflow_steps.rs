//! The step list: a workflow read as its sentences, and everything the
//! picture can do done from a list, by keyboard and by pointer. What a person
//! does is reported and never applied.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, MouseButton, Pixels,
    TestAppContext, Window, point, px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::workflows::{Definition, Edit, SequenceRef, Slot, Step};
use sovra_runtime::Client;
use sovra_ui::design;
use sovra_ui::workflow_panel::{FlowCanvas, StepsList, StepsListEvent};

use super::workflow_building::press_at;
use super::workflow_sample::{self as sample, Shown, step};

/// The runtime the views were given. Kept so that nothing sent to it fails.
struct Runtime(
    #[expect(dead_code, reason = "held open, never read")]
    async_channel::Receiver<sovra_core::Command>,
    #[expect(dead_code, reason = "held open, never written")]
    async_channel::Sender<sovra_core::Event>,
);

fn start(cx: &mut TestAppContext, scale: u16, mode: ThemeMode) -> Runtime {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    Runtime(commands, events)
}

struct Stage {
    window: AnyWindowHandle,
    list: Entity<StepsList>,
    seen: Rc<RefCell<Vec<StepsListEvent>>>,
}

impl Stage {
    fn open(cx: &mut TestAppContext, shown: &Shown, width: f32, height: f32) -> Self {
        let mut made = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let list = cx.new(|cx| {
                let mut list = StepsList::new(window, cx);
                list.set_workflow(
                    &shown.definition,
                    &shown.sentences,
                    &shown.report,
                    &shown.scene,
                    cx,
                );
                list
            });
            made = Some(list.clone());
            Root::new(list, window, cx)
        });
        let list = made.unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = seen.clone();
            cx.subscribe(&list, move |_, event: &StepsListEvent, _| {
                seen.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let stage = Self {
            window: window.into(),
            list,
            seen,
        };
        cx.run_until_parked();
        stage.with(cx, frames);
        stage
    }

    fn with<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| act(window, cx))
            .unwrap();
        cx.run_until_parked();
        result
    }

    /// Changes what the list was given, as the page that owns it would.
    fn give(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut StepsList, &mut Context<StepsList>),
    ) {
        cx.update(|cx| self.list.update(cx, change));
        self.with(cx, frames);
    }

    /// What the list has reported since this was last asked.
    fn reported(&self) -> Vec<StepsListEvent> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }

    /// The edits the list has reported since this was last asked, without
    /// the rows it said the keyboard or the pointer went to.
    fn edits(&self) -> Vec<Edit> {
        self.reported()
            .into_iter()
            .filter_map(|event| match event {
                StepsListEvent::Edits(edits) => Some(edits),
                StepsListEvent::SelectStep { .. }
                | StepsListEvent::OpenStep { .. }
                | StepsListEvent::OpenWhen
                | StepsListEvent::AddStepAt { .. } => None,
            })
            .flatten()
            .collect()
    }
}

/// The list measures its rows while it draws, then draws them where they go.
fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn id(prefix: &str, step: &str) -> String {
    format!("{prefix}-{step}")
}

/// Puts the keyboard on the list itself, on no row yet.
fn focus_list(window: &mut Window, cx: &mut App) {
    let status = window.find("workflow-steps-status").bounds();
    let list = window.find("workflow-steps-list").bounds();
    // The bottom edge of the list's own padding, where no row is.
    window.click_at(
        "workflow-steps-list",
        point(list.size.width / 2., list.size.height - px(2.)),
        cx,
    );
    assert!(status.top() >= list.bottom() - px(1.));
    assert_eq!(window.find("workflow-steps-list").focused(), Some(true));
}

/// Puts the keyboard on the row of the step called `name`.
fn go_to(stage: &Stage, name: &str, window: &mut Window, cx: &mut App) {
    focus_list(window, cx);
    window.press("home", cx);
    for _ in 0..400 {
        if stage.list.read(cx).keyboard_step() == Some(&step(name)) {
            frames(window, cx);
            return;
        }
        window.press("down", cx);
    }
    panic!("the keyboard never reached {name}");
}

fn inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    inner.left() >= outer.left() - slack
        && inner.top() >= outer.top() - slack
        && inner.right() <= outer.right() + slack
        && inner.bottom() <= outer.bottom() + slack
}

fn across(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    inner.left() >= outer.left() - slack && inner.right() <= outer.right() + slack
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    a.left() < b.right() - slack
        && b.left() < a.right() - slack
        && a.top() < b.bottom() - slack
        && b.top() < a.bottom() - slack
}

fn top() -> SequenceRef {
    SequenceRef::Top
}

fn then(of: &str) -> SequenceRef {
    SequenceRef::Then { of: step(of) }
}

fn otherwise(of: &str) -> SequenceRef {
    SequenceRef::Otherwise { of: step(of) }
}

fn moved(name: &str, sequence: SequenceRef, index: usize) -> Vec<Edit> {
    vec![Edit::MoveStep {
        step: step(name),
        to: Slot::new(sequence, index),
    }]
}

/// The names of the steps of `definition`, in reading order.
fn order(definition: &Definition) -> Vec<String> {
    definition
        .outline()
        .into_iter()
        .map(|row| row.step.id().to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_persons_own_name_for_a_step_is_shown_under_it(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let shown = sample::shown(&sample::after(
        &sample::with_a_question(),
        &[Edit::SetLabel {
            step: step("before"),
            label: "Say hello".to_owned(),
        }],
    ));
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.with(cx, |window, _| {
        let label = window.find(id("workflow-steps-label", "before"));
        assert_eq!(
            label.label(),
            Some("Your name for it: \u{201c}Say hello\u{201d}")
        );
        let sentence = window.find(id("workflow-steps-sentence", "before"));
        assert!(label.bounds().top() >= sentence.bounds().bottom() - px(1.));
        // A step that was given none has no empty line for it.
        assert!(
            window
                .try_find(id("workflow-steps-label", "after"))
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn the_list_reads_exactly_as_the_sentences_do(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let shown = sample::shown(&sample::family());
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.with(cx, |window, _| {
        assert_eq!(
            window.find("workflow-steps-list").label(),
            Some("Workflow steps")
        );
        // The When first, in the words the sentences give it.
        let when = window.find("workflow-steps-when-sentence");
        assert_eq!(when.label(), Some(shown.sentences[0].text.as_str()));
        let mut above = when.bounds().bottom();

        // Then every step, in reading order, with its number and its
        // sentence exactly as written.
        let steps: Vec<_> = shown
            .sentences
            .iter()
            .filter_map(|sentence| Some((sentence.step.as_ref()?, sentence)))
            .collect();
        assert_eq!(steps.len(), 8);
        for (name, sentence) in &steps {
            let name = name.as_str();
            let line = window.find(id("workflow-steps-sentence", name));
            assert_eq!(line.label(), Some(sentence.text.as_str()), "{name}");
            assert_eq!(
                window.find(id("workflow-steps-number", name)).label(),
                sentence.number.as_deref(),
                "{name}"
            );
            let row = window.find(id("workflow-steps-step", name));
            assert_eq!(
                row.label(),
                Some(
                    format!(
                        "Step {}. {}",
                        sentence.number.as_deref().unwrap(),
                        sentence.text
                    )
                    .as_str()
                ),
                "{name}"
            );
            assert!(
                line.bounds().top() >= above - px(1.),
                "{name} is drawn above the row before it"
            );
            above = line.bounds().bottom();
        }

        // The branches of the If are headed in words, and what is under one
        // sits further in than the If.
        let headings: Vec<_> = (0..2usize)
            .map(|at| window.find(("workflow-steps-heading", at)))
            .collect();
        assert_eq!(headings[0].label(), Some("Then"));
        assert_eq!(headings[1].label(), Some("Otherwise"));
        let check = window.find("workflow-steps-number-check").bounds();
        let sure = window.find("workflow-steps-number-sure").bounds();
        assert!(sure.left() > check.left() + px(4.));
        assert!(headings[0].bounds().top() < sure.top());
        assert!(headings[1].bounds().top() > sure.top());
        assert!(
            headings[1].bounds().top() < window.find("workflow-steps-number-tell").bounds().top()
        );
    });
}

#[gpui_kit::test]
fn blanks_findings_and_marks_are_said_in_words(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let shown = sample::shown(&sample::family());
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.with(cx, |window, _| {
        // A blank is a chip that says its question.
        let blank = window.find("workflow-steps-blank-tell-0");
        assert_eq!(blank.label(), Some("Still to fill in: What should it say?"));
        assert!(blank.visible());
        let row = window.find("workflow-steps-step-tell");
        assert!(inside(row.bounds(), blank.bounds()));
        assert!(
            row.description()
                .unwrap()
                .contains("Still to fill in: What should it say?")
        );
        // It is not also listed as a finding: the chip has said it.
        assert!(window.try_find("workflow-steps-finding-tell-0").is_none());

        // What the checker found is a sentence under its step, with a word
        // that says how much it matters.
        let missing = shown
            .report
            .findings
            .iter()
            .find(|finding| finding.step == Some(step("read")))
            .unwrap();
        let finding = window.find("workflow-steps-finding-read-0");
        assert_eq!(
            finding.label(),
            Some(format!("Needs fixing: {}", missing.message).as_str())
        );
        let read = window.find("workflow-steps-step-read");
        assert!(inside(read.bounds(), finding.bounds()));
        assert!(
            finding.bounds().top()
                >= window
                    .find("workflow-steps-sentence-read")
                    .bounds()
                    .bottom()
                    - px(1.)
        );

        // What the checker found about the workflow as a whole is under the When.
        let whole: Vec<_> = shown
            .report
            .findings
            .iter()
            .filter(|finding| finding.step.is_none())
            .collect();
        for (at, finding) in whole.iter().enumerate() {
            let line = window.find(format!("workflow-steps-when-finding-{at}"));
            assert!(line.label().unwrap().ends_with(finding.message.as_str()));
        }

        // The marks a person should know, as on the picture.
        let moved = window.find("workflow-steps-step-move");
        let said = moved.description().unwrap();
        assert!(said.contains("Cannot be undone"), "{said}");
        assert!(said.contains("Asks you first"), "{said}");
        let marks = window.find("workflow-steps-marks-move");
        assert!(inside(moved.bounds(), marks.bounds()));
        assert!(window.try_find("workflow-steps-marks-list").is_none());
    });
}

#[gpui_kit::test]
fn a_press_anywhere_in_a_row_opens_its_step_and_its_buttons_keep_their_own(
    cx: &mut TestAppContext,
) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let family = sample::after(
        &sample::family(),
        &[Edit::SetLabel {
            step: step("move"),
            label: "Into Paid".to_owned(),
        }],
    );
    let shown = sample::shown(&family);
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    let opens = |stage: &Stage| {
        let opened: Vec<_> = stage
            .reported()
            .into_iter()
            .filter_map(|event| match event {
                StepsListEvent::OpenStep { step } => Some(step.to_string()),
                StepsListEvent::OpenWhen => Some("when".to_owned()),
                StepsListEvent::SelectStep { .. } => None,
                other => panic!("{other:?}"),
            })
            .collect();
        opened
    };
    // The middle of every row, which is where a screen reader presses, with
    // marks, a name of the person's own, a blank, a finding or none of them.
    for name in order(&family) {
        stage.with(cx, |window, cx| {
            window.click(id("workflow-steps-step", &name), cx);
            frames(window, cx);
        });
        assert_eq!(opens(&stage), [name]);
    }
    stage.with(cx, |window, cx| window.click("workflow-steps-when", cx));
    assert_eq!(opens(&stage), ["when"]);
    // What is under the sentence, and the edge of the row.
    stage.with(cx, |window, cx| {
        let marks = window.find("workflow-steps-marks-move");
        assert!(marks.visible(), "the row has marks");
        window.click("workflow-steps-marks-move", cx);
    });
    assert_eq!(opens(&stage), ["move"]);
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-label-move", cx);
    });
    assert_eq!(opens(&stage), ["move"]);
    stage.with(cx, |window, cx| {
        let row = window.find("workflow-steps-step-move").bounds().size;
        let corner = point(row.width - px(3.), row.height - px(3.));
        window.click_at("workflow-steps-step-move", corner, cx);
    });
    assert_eq!(opens(&stage), ["move"]);
    // The second press of a double click means what was there at the first.
    stage.with(cx, |window, cx| {
        let row = window.find("workflow-steps-step-move").bounds().center();
        press_at(window, row, 2, cx);
    });
    assert_eq!(opens(&stage), [""; 0]);
    // A blank opens its step once, and not once more for the row it is in.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-blank-tell-0", cx);
    });
    assert_eq!(opens(&stage), ["tell"]);
    // The buttons of the row do what they say and nothing else.
    stage.with(cx, |window, cx| {
        go_to(&stage, "list", window, cx);
        window.click("workflow-steps-edit-list", cx);
    });
    assert_eq!(opens(&stage), ["list"]);
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-handle-list", cx);
        window.click("workflow-steps-move-list", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-target-name").is_some());
        window.press("escape", cx);
        frames(window, cx);
    });
    assert_eq!(opens(&stage), [""; 0], "Move opens nothing");
    stage.with(cx, |window, cx| {
        go_to(&stage, "check", window, cx);
        window.click("workflow-steps-remove-check", cx);
        frames(window, cx);
        window.click("workflow-steps-remove-no-check", cx);
    });
    assert_eq!(opens(&stage), [""; 0], "Remove opens nothing");
    stage.with(cx, |window, cx| {
        go_to(&stage, "list", window, cx);
        window.click("workflow-steps-remove-list", cx);
    });
    assert_eq!(
        stage
            .reported()
            .into_iter()
            .filter(|event| !matches!(event, StepsListEvent::SelectStep { .. }))
            .collect::<Vec<_>>(),
        [StepsListEvent::Edits(vec![Edit::RemoveStep {
            step: step("list")
        }])]
    );
}

/// The names a key leads through: the first place that is offered, and then
/// every place from the first to the last.
fn places(window: &mut Window, cx: &mut App, name: &str) -> (String, Vec<String>) {
    let offered = |window: &mut Window, cx: &mut App| {
        frames(window, cx);
        window.find(name.to_owned()).label().unwrap().to_owned()
    };
    let first = offered(window, cx);
    window.press("home", cx);
    let mut names = vec![offered(window, cx)];
    for _ in 0..40 {
        window.press("down", cx);
        let next = offered(window, cx);
        if names.last() == Some(&next) {
            break;
        }
        names.push(next);
    }
    (first, names)
}

#[gpui_kit::test]
fn m_and_a_lead_to_the_same_places_in_the_picture_and_in_the_list(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    for definition in [sample::family(), sample::with_an_empty_branch()] {
        let shown = sample::shown(&definition);
        for name in order(&definition) {
            let stage = Stage::open(cx, &shown, 1280., 1000.);
            let mut canvas = None;
            let scene = shown.scene.clone();
            let picture = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
                let view = cx.new(|cx| FlowCanvas::new(scene, cx));
                canvas = Some(view.clone());
                Root::new(view, window, cx)
            });
            let canvas = canvas.unwrap();
            cx.update(|cx| {
                canvas.update(cx, |canvas, cx| canvas.set_selected(Some(step(&name)), cx));
            });
            cx.run_until_parked();
            for key in ["m", "a"] {
                let in_the_list = stage.with(cx, |window, cx| {
                    go_to(&stage, &name, window, cx);
                    window.press(key, cx);
                    let found = places(window, cx, "workflow-steps-target-name");
                    window.press("escape", cx);
                    found
                });
                let in_the_picture = cx
                    .update_window(picture.into(), |_, window, cx| {
                        frames(window, cx);
                        if key == "m" {
                            window.click_at("workflow-flow-canvas", point(px(2.), px(2.)), cx);
                            // The first key only lands on the chosen step.
                            window.press(key, cx);
                        }
                        window.press(key, cx);
                        let found = places(window, cx, "workflow-flow-target-name");
                        window.press("escape", cx);
                        found
                    })
                    .unwrap();
                assert_eq!(in_the_picture, in_the_list, "{key} on {name}");
            }
            for window in [picture.into(), stage.window] {
                cx.update_window(window, |_, window, _| window.remove_window())
                    .unwrap();
            }
        }
    }
}

#[gpui_kit::test]
fn the_keyboard_moves_a_step_within_a_list_and_into_a_branch(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let family = sample::family();
    let shown = sample::shown(&family);
    let stage = Stage::open(cx, &shown, 1280., 1400.);

    // Within a list: step 1 goes after step 2.
    let after_read = Slot::new(top(), 2);
    stage.with(cx, |window, cx| {
        go_to(&stage, "list", window, cx);
        window.press("m", cx);
        frames(window, cx);
        let name = shown.name(&after_read);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(name)
        );
        let status = window.find("workflow-steps-status");
        assert_eq!(
            status.label(),
            Some(
                format!(
                    "Moving step 1: {name}. Press Enter to put it here, or Escape to leave it \
                     where it was."
                )
                .as_str()
            )
        );
        // The place is lit where it is, and read as chosen.
        let gap = window.find(("workflow-steps-gap", shown.target(&after_read)));
        assert_eq!(gap.selected(), Some(true));
        assert_eq!(gap.label(), Some(name));
        window.press("enter", cx);
    });
    let edits = stage.edits();
    assert_eq!(edits, moved("list", top(), 2));
    assert_eq!(
        order(&sample::after(&family, &edits))[..2],
        ["read".to_owned(), "list".to_owned()]
    );

    // Into a branch: from step 2, the next place down is the top of Then.
    stage.with(cx, |window, cx| {
        go_to(&stage, "read", window, cx);
        window.press("m", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(shown.name(&Slot::new(then("check"), 0)))
        );
        window.press("enter", cx);
    });
    let edits = stage.edits();
    assert_eq!(edits, moved("read", then("check"), 0));
    let now = sample::after(&family, &edits);
    match now.find(&step("check")).unwrap() {
        Step::If(inner) => assert_eq!(inner.then[0].id(), &step("read")),
        other => panic!("{other:?}"),
    }

    // Escape leaves the step where it was and reports nothing.
    stage.with(cx, |window, cx| {
        go_to(&stage, "pause", window, cx);
        window.press("m", cx);
        window.press("up", cx);
        window.press("escape", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-target-name").is_none());
    });
    assert_eq!(stage.edits(), Vec::new());

    // A place inside the step itself is never offered: every place the If
    // can go is outside it, whichever way the arrows go.
    stage.with(cx, |window, cx| {
        go_to(&stage, "check", window, cx);
        window.press("m", cx);
        let mut names = Vec::new();
        window.press("home", cx);
        for _ in 0..12 {
            frames(window, cx);
            names.push(
                window
                    .find("workflow-steps-target-name")
                    .label()
                    .unwrap()
                    .to_owned(),
            );
            window.press("down", cx);
        }
        names.dedup();
        let expected: Vec<String> = [0, 1, 4, 5]
            .into_iter()
            .map(|index| shown.name(&Slot::new(top(), index)).to_owned())
            .collect();
        assert_eq!(names, expected);
        window.press("escape", cx);
    });
}

#[gpui_kit::test]
fn the_keyboard_moves_a_step_out_of_a_branch_and_into_an_empty_one(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let family = sample::family();
    let shown = sample::shown(&family);
    let stage = Stage::open(cx, &shown, 1280., 1400.);

    // Out of a branch: the step under Otherwise goes after the whole If.
    stage.with(cx, |window, cx| {
        go_to(&stage, "tell", window, cx);
        window.press("m", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(shown.name(&Slot::new(top(), 3)))
        );
        window.press("enter", cx);
    });
    let edits = stage.edits();
    assert_eq!(edits, moved("tell", top(), 3));
    let now = sample::after(&family, &edits);
    assert_eq!(now.steps[3].id(), &step("tell"));

    // Into an empty branch.
    let empty = sample::with_an_empty_branch();
    let shown = sample::shown(&empty);
    let stage = Stage::open(cx, &shown, 1280., 1000.);
    let into = Slot::new(otherwise("check"), 0);
    stage.with(cx, |window, cx| {
        go_to(&stage, "last", window, cx);
        window.press("m", cx);
        frames(window, cx);
        // Nothing is below the last step, so the nearest place above it is
        // where the move starts: the empty Otherwise.
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(shown.name(&into))
        );
        window.press("enter", cx);
    });
    let edits = stage.edits();
    assert_eq!(edits, moved("last", otherwise("check"), 0));
    match sample::after(&empty, &edits).find(&step("check")).unwrap() {
        Step::If(inner) => assert_eq!(inner.otherwise[0].id(), &step("last")),
        other => panic!("{other:?}"),
    }
}

#[gpui_kit::test]
fn move_up_and_move_down_say_where_the_step_will_land(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let family = sample::family();
    let shown = sample::shown(&family);
    let stage = Stage::open(cx, &shown, 1280., 1400.);

    // Pressing a step opens it, and shows what can be done to it in words.
    stage.with(cx, |window, cx| {
        assert!(window.try_find("workflow-steps-down-read").is_none());
        window.click("workflow-steps-sentence-read", cx);
        frames(window, cx);
    });
    assert_eq!(
        stage.reported(),
        vec![
            StepsListEvent::SelectStep { step: step("read") },
            StepsListEvent::OpenStep { step: step("read") },
        ]
    );
    stage.with(cx, |window, cx| {
        let down = window.find("workflow-steps-down-read");
        assert_eq!(
            down.label(),
            Some(
                format!(
                    "Move down. It will go here: {}",
                    shown.name(&Slot::new(then("check"), 0))
                )
                .as_str()
            )
        );
        let up = window.find("workflow-steps-up-read");
        assert_eq!(
            up.label(),
            Some(
                format!(
                    "Move up. It will go here: {}",
                    shown.name(&Slot::new(top(), 0))
                )
                .as_str()
            )
        );
        window.click("workflow-steps-down-read", cx);
    });
    assert_eq!(stage.edits(), moved("read", then("check"), 0));
    stage.with(cx, |window, cx| window.click("workflow-steps-up-read", cx));
    let edits = stage.edits();
    assert_eq!(edits, moved("read", top(), 0));
    assert_eq!(order(&sample::after(&family, &edits))[0], "read");

    // The first step has nowhere to go up to, and its button says so and
    // does nothing.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-list", cx);
        frames(window, cx);
        let up = window.find("workflow-steps-up-list");
        assert_eq!(up.disabled(), Some(true));
        assert_eq!(up.label(), Some("Move up. There is nowhere to move it up"));
        window.click("workflow-steps-up-list", cx);
    });
    assert_eq!(stage.edits(), Vec::new());

    // Down from the last step under Then leaves Then for Otherwise, and up
    // from the step under Otherwise goes back into Then.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-move", cx);
        frames(window, cx);
        window.click("workflow-steps-down-move", cx);
    });
    assert_eq!(stage.edits(), moved("move", otherwise("check"), 0));
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-tell", cx);
        frames(window, cx);
        window.click("workflow-steps-up-tell", cx);
    });
    assert_eq!(stage.edits(), moved("tell", then("check"), 2));

    // "Move to" starts the same choosing the M key does.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-move-tell", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-target-name").is_some());
        assert_eq!(window.find("workflow-steps-list").focused(), Some(true));
        window.press("enter", cx);
    });
    assert_eq!(stage.edits(), moved("tell", top(), 3));
}

#[gpui_kit::test]
fn a_step_is_dragged_by_its_handle_to_a_named_place(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let family = sample::family();
    let shown = sample::shown(&family);
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    let after_read = Slot::new(top(), 2);
    stage.with(cx, |window, cx| {
        let handle = window.find("workflow-steps-handle-list");
        assert_eq!(handle.label(), Some("Drag to move step 1"));
        let from = handle.bounds().center();
        let to = window
            .find(("workflow-steps-gap", shown.target(&after_read)))
            .bounds()
            .center();
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(point(from.x, from.y + px(30.)), Some(MouseButton::Left), cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        frames(window, cx);
        // While it is carried, the place it would go to is named on screen
        // and in the line that is read out.
        let name = shown.name(&after_read);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(name)
        );
        assert_eq!(
            window.find("workflow-steps-status").label(),
            Some(format!("Moving step 1. Let go to put it here: {name}.").as_str())
        );
        window.pointer_up(to, MouseButton::Left, cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-target-name").is_none());
    });
    assert_eq!(stage.edits(), moved("list", top(), 2));

    // Escape in the middle of a drag puts the step back.
    stage.with(cx, |window, cx| {
        focus_list(window, cx);
        let from = window.find("workflow-steps-handle-pause").bounds().center();
        let to = window
            .find(("workflow-steps-gap", shown.target(&Slot::new(top(), 0))))
            .bounds()
            .center();
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.press("escape", cx);
        window.pointer_up(to, MouseButton::Left, cx);
        frames(window, cx);
    });
    assert_eq!(stage.edits(), Vec::new());
}

#[gpui_kit::test]
fn steps_are_added_in_every_gap_and_removed_with_one_question_for_an_if(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let empty = sample::with_an_empty_branch();
    let shown = sample::shown(&empty);
    let stage = Stage::open(cx, &shown, 1280., 1000.);

    // Between two steps, at the end, and in a branch with nothing in it.
    let between = Slot::new(top(), 1);
    let end = Slot::new(top(), 3);
    let hollow = Slot::new(otherwise("check"), 0);
    stage.with(cx, |window, cx| {
        let add = window.find(("workflow-steps-add", shown.target(&between)));
        assert_eq!(
            add.label(),
            Some(format!("Add a step: {}", shown.name(&between)).as_str())
        );
        let last = window.find(("workflow-steps-add", shown.target(&end)));
        assert_eq!(
            last.label(),
            Some(format!("Add a step: {}", shown.name(&end)).as_str())
        );
        let first = window.find(("workflow-steps-add", shown.target(&hollow)));
        assert_eq!(
            first.label(),
            Some("Add the first step in Otherwise of step 2")
        );
        for slot in [&between, &end, &hollow] {
            window.click(("workflow-steps-add", shown.target(slot)), cx);
        }
    });
    assert_eq!(
        stage.reported(),
        vec![
            StepsListEvent::AddStepAt {
                slot: between.clone()
            },
            StepsListEvent::AddStepAt { slot: end },
            StepsListEvent::AddStepAt { slot: hollow },
        ]
    );

    // With the keyboard: A, then the place, then Enter.
    stage.with(cx, |window, cx| {
        go_to(&stage, "first", window, cx);
        window.press("a", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-status").label(),
            Some(
                format!(
                    "New step: {}. Press Enter to add it here, or Escape to stop.",
                    shown.name(&between)
                )
                .as_str()
            )
        );
        window.press("enter", cx);
    });
    assert!(
        stage
            .reported()
            .contains(&StepsListEvent::AddStepAt { slot: between })
    );

    // A workflow with no steps says where the first one goes.
    let nothing = sample::shown(&sample::built(Vec::new()));
    let bare = Stage::open(cx, &nothing, 900., 600.);
    bare.with(cx, |window, cx| {
        let first = window.find(("workflow-steps-add", 0usize));
        assert_eq!(first.label(), Some("Add the first step"));
        window.click(("workflow-steps-add", 0usize), cx);
    });
    assert_eq!(
        bare.reported(),
        vec![StepsListEvent::AddStepAt {
            slot: Slot::new(top(), 0)
        }]
    );

    // A step by itself is removed at once.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-last", cx);
        frames(window, cx);
        window.click("workflow-steps-remove-last", cx);
    });
    assert_eq!(stage.edits(), vec![Edit::RemoveStep { step: step("last") }]);

    // An If with a step under it asks once, and says how many go with it.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-check", cx);
        frames(window, cx);
        window.click("workflow-steps-remove-check", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-remove-question-check").label(),
            Some("Remove step 2 and the 1 step inside it?")
        );
        window.click("workflow-steps-remove-no-check", cx);
        frames(window, cx);
        assert!(
            window
                .try_find("workflow-steps-remove-question-check")
                .is_none()
        );
    });
    assert_eq!(stage.edits(), Vec::new());
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-remove-check", cx);
        frames(window, cx);
        window.click("workflow-steps-remove-yes-check", cx);
    });
    let edits = stage.edits();
    assert_eq!(
        edits,
        vec![Edit::RemoveStep {
            step: step("check")
        }]
    );
    assert_eq!(order(&sample::after(&empty, &edits)), ["first", "last"]);

    // The family's If holds three steps.
    let shown = sample::shown(&sample::family());
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-sentence-check", cx);
        frames(window, cx);
        window.click("workflow-steps-remove-check", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-remove-question-check").label(),
            Some("Remove step 3 and the 3 steps inside it?")
        );
    });
}

#[gpui_kit::test]
fn the_largest_workflow_builds_only_the_rows_in_sight(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let largest = sample::largest();
    let shown = sample::shown(&largest);
    let names = order(&largest);
    assert_eq!(names.len(), 200);
    let stage = Stage::open(cx, &shown, 900., 700.);
    let built = |window: &Window| {
        names
            .iter()
            .filter(|name| window.try_find(id("workflow-steps-step", name)).is_some())
            .count()
    };
    stage.with(cx, |window, cx| {
        let first = built(window);
        assert!(first > 0 && first < 40, "{first} rows were built");
        let pane = window.find("workflow-steps-list").bounds();

        // The keyboard walks every row in reading order, and each row it
        // lands on is brought into sight.
        focus_list(window, cx);
        window.press("home", cx);
        for name in names.iter().take(60) {
            window.press("down", cx);
            assert_eq!(stage.list.read(cx).keyboard_step(), Some(&step(name)));
        }
        frames(window, cx);
        let row = window.find(id("workflow-steps-sentence", &names[59]));
        assert!(row.visible());
        assert!(inside(pane, row.bounds()), "{:?} in {pane:?}", row.bounds());
        assert!(built(window) < 40);

        // End goes to the last step, far out of sight until then.
        window.press("end", cx);
        frames(window, cx);
        assert_eq!(stage.list.read(cx).keyboard_step(), Some(&step("d39")));
        let last = window.find("workflow-steps-sentence-d39");
        assert!(inside(pane, last.bounds()));
        assert!(window.try_find("workflow-steps-step-a0").is_none());

        // A move from there still names the right place: out of its branch,
        // to the very end.
        window.press("m", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(shown.name(&Slot::new(top(), 80)))
        );
        // And the far end of the places is the very first gap.
        window.press("home", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-steps-target-name").label(),
            Some(shown.name(&Slot::new(top(), 0)))
        );
        assert!(window.try_find("workflow-steps-step-a0").is_some());
        window.press("end", cx);
        window.press("enter", cx);
    });
    assert_eq!(stage.edits(), moved("d39", top(), 80));
}

#[gpui_kit::test]
fn a_read_only_list_shows_everything_and_offers_no_change(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let shown = sample::shown(&sample::family());
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.give(cx, |list, cx| list.set_editable(false, cx));
    stage.with(cx, |window, cx| {
        // Every sentence, blank, finding and mark is still there.
        for sentence in &shown.sentences {
            if let Some(name) = &sentence.step {
                assert_eq!(
                    window
                        .find(id("workflow-steps-sentence", name.as_str()))
                        .label(),
                    Some(sentence.text.as_str())
                );
            }
        }
        assert!(window.try_find("workflow-steps-blank-tell-0").is_some());
        assert!(window.try_find("workflow-steps-finding-read-0").is_some());
        assert!(window.try_find("workflow-steps-marks-move").is_some());

        // Nothing to drag, nowhere to add, and no way to move or remove.
        assert!(window.try_find("workflow-steps-handle-list").is_none());
        for at in 0..shown.scene.drop_targets.len() {
            assert!(window.try_find(("workflow-steps-gap", at)).is_none());
            assert!(window.try_find(("workflow-steps-add", at)).is_none());
        }
        window.click("workflow-steps-sentence-read", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-edit-read").is_some());
        for control in ["up", "down", "move", "remove"] {
            assert!(
                window
                    .try_find(format!("workflow-steps-{control}-read"))
                    .is_none(),
                "{control}"
            );
        }
        window.press("m", cx);
        window.press("a", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-steps-target-name").is_none());
        assert!(
            window
                .find("workflow-steps-status")
                .label()
                .unwrap()
                .starts_with("This workflow cannot be changed here.")
        );
        window.press("enter", cx);
    });
    assert_eq!(
        stage.reported(),
        vec![
            StepsListEvent::SelectStep { step: step("read") },
            StepsListEvent::OpenStep { step: step("read") },
            StepsListEvent::OpenStep { step: step("read") },
        ]
    );
}

#[gpui_kit::test]
fn the_selected_step_is_marked_and_the_when_opens(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let shown = sample::shown(&sample::family());
    let stage = Stage::open(cx, &shown, 1280., 1400.);
    stage.give(cx, |list, cx| list.set_selected(Some(step("pause")), cx));
    stage.with(cx, |window, cx| {
        assert_eq!(
            window.find("workflow-steps-step-pause").selected(),
            Some(true)
        );
        assert_eq!(
            window.find("workflow-steps-step-read").selected(),
            Some(false)
        );
        // Its buttons are there without a press, and the keyboard starts
        // from it.
        assert!(window.try_find("workflow-steps-up-pause").is_some());
        focus_list(window, cx);
        window.press("up", cx);
        assert_eq!(stage.list.read(cx).keyboard_step(), Some(&step("tell")));
    });
    stage.reported();

    // A new workflow keeps the row the keyboard is on by its step, not by
    // where it stood.
    let family = sample::family();
    let next = sample::after(&family, &moved("tell", top(), 0));
    let next = sample::shown(&next);
    stage.give(cx, |list, cx| {
        list.set_workflow(
            &next.definition,
            &next.sentences,
            &next.report,
            &next.scene,
            cx,
        );
    });
    stage.with(cx, |_, cx| {
        assert_eq!(stage.list.read(cx).keyboard_step(), Some(&step("tell")));
    });

    // The When is the first row, and opens as the When.
    stage.with(cx, |window, cx| {
        window.click("workflow-steps-when-sentence", cx);
    });
    assert_eq!(stage.reported(), vec![StepsListEvent::OpenWhen]);
    stage.with(cx, |_, cx| {
        assert_eq!(stage.list.read(cx).keyboard_step(), None);
    });
}

#[gpui_kit::test]
fn the_list_fits_every_size_in_both_themes_and_every_control_is_reached(cx: &mut TestAppContext) {
    let shown = sample::shown(&sample::family());
    let names = order(&shown.definition);
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let context = format!("{width}x{height} at {scale}% in {mode:?}");
            let _runtime = start(cx, scale, mode);
            let stage = Stage::open(cx, &shown, width, height);
            stage.with(cx, |window, cx| {
                let everything = Bounds::new(point(px(0.), px(0.)), size(px(width), px(height)));
                let pane = window.find("workflow-steps-list").bounds();
                let status = window.find("workflow-steps-status").bounds();
                assert!(inside(everything, pane), "{context}");
                assert!(inside(everything, status), "{context}");
                assert!(!overlap(pane, status), "{context}");
                assert!(pane.size.height > px(80.), "{pane:?} ({context})");

                focus_list(window, cx);
                window.press("home", cx);
                for name in &names {
                    window.press("down", cx);
                    frames(window, cx);
                    assert_eq!(
                        stage.list.read(cx).keyboard_step(),
                        Some(&step(name)),
                        "{context}"
                    );
                    // The row is in sight from its first line, and nothing in
                    // it runs out of the pane sideways.
                    let row = window.find(id("workflow-steps-step", name)).bounds();
                    let line = window.find(id("workflow-steps-sentence", name));
                    assert!(line.visible(), "{name} ({context})");
                    assert!(across(pane, row), "{name}: {row:?} in {pane:?} ({context})");
                    assert!(across(row, line.bounds()), "{name} ({context})");
                    let number = window.find(id("workflow-steps-number", name)).bounds();
                    assert!(inside(line.bounds(), number), "{name} ({context})");

                    // Its buttons are whole, apart, and reached with Tab.
                    let buttons: Vec<_> = ["edit", "up", "down", "move", "remove"]
                        .iter()
                        .map(|control| format!("workflow-steps-{control}-{name}"))
                        .collect();
                    for (index, button) in buttons.iter().enumerate() {
                        let drawn = window.find(button.clone()).bounds();
                        assert!(across(row, drawn), "{button}: {drawn:?} ({context})");
                        assert!(drawn.size.width > px(20.), "{button} ({context})");
                        for other in &buttons[index + 1..] {
                            assert!(
                                !overlap(drawn, window.find(other.clone()).bounds()),
                                "{button} and {other} overlap ({context})"
                            );
                        }
                    }
                }
                // From the list, Tab goes on to the buttons of the row the
                // keyboard is on, in the order they read.
                let last = names.last().unwrap();
                window.press("tab", cx);
                frames(window, cx);
                assert_eq!(
                    window.find(format!("workflow-steps-edit-{last}")).focused(),
                    Some(true),
                    "{context}"
                );
                // The last step can go up and not down, so Tab passes over
                // the button that does nothing.
                window.press("tab", cx);
                frames(window, cx);
                assert_eq!(
                    window.find(format!("workflow-steps-up-{last}")).focused(),
                    Some(true),
                    "{context}"
                );
                window.press("enter", cx);
            });
            assert_eq!(stage.edits().len(), 1, "{context}");
        }
    }
}
