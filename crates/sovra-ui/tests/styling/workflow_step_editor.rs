//! The step editor: every field reports the exact edit a person meant, and
//! making those edits gives the workflow they meant. Nothing is applied by the
//! editor itself: these tests play the page that owns it.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, ElementId, Entity, Focusable as _,
    Pixels, TestAppContext, Window, point, px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_desk::{Asked, DeskRefusal, Proposer};
use sovra_core::workflows::{
    AskKind, AskStep, BuiltinAction, ClockTime, Comparison, Definition, Edit, FieldKind,
    FindingKind, FormField, IfStep, Input, Limits, OnExpiry, Overlap, Part, Reference, Refusal,
    RefusalKind, SequenceRef, Slot, StartDay, StartTime, Step, StopStep, Template, Value, WaitFor,
    WaitStep, When, Who, apply_edits, check, sentences,
};
use sovra_core::{LocalZone, Timestamp};
use sovra_runtime::Client;
use sovra_ui::design;
use sovra_ui::workflow_panel::{EditorSubject, StepEditor, StepEditorEvent};

use super::notifications::hold_enter;
use super::workflow_sample::{self as sample, INBOX, PAID, blank, step, text};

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

/// A moment on a clock with no zone, as an instant in UTC.
fn at(written: &str) -> Timestamp {
    LocalZone::utc().instant(ClockTime::parse(written).unwrap().local_time().unwrap())
}

/// The time these tests say it is: ten in the morning on 25 December 2026.
fn now() -> Timestamp {
    at("2026-12-25T10:00")
}

struct Stage {
    window: AnyWindowHandle,
    editor: Entity<StepEditor>,
    seen: Rc<RefCell<Vec<StepEditorEvent>>>,
    /// The workflow, as the page that owns the editor would hold it.
    definition: RefCell<Definition>,
}

impl Stage {
    fn open(
        cx: &mut TestAppContext,
        definition: &Definition,
        subject: EditorSubject,
        width: f32,
        height: f32,
    ) -> Self {
        let mut made = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let editor = cx.new(|cx| {
                let mut editor = StepEditor::new(Rc::default(), cx);
                editor.set_clock(LocalZone::utc(), now(), cx);
                editor.set_workflow(definition, &check(definition, &sample::catalogue()), cx);
                editor.edit(subject, cx);
                editor
            });
            made = Some(editor.clone());
            Root::new(editor, window, cx)
        });
        let editor = made.unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = seen.clone();
            cx.subscribe(&editor, move |_, event: &StepEditorEvent, _| {
                seen.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let stage = Self {
            window: window.into(),
            editor,
            seen,
            definition: RefCell::new(definition.clone()),
        };
        cx.run_until_parked();
        // A box is only told that the keyboard left it in a window that is
        // the one in use, as a person's window is.
        stage.with(cx, |window, cx| {
            window.activate_window();
            frames(window, cx);
        });
        stage.with(cx, frames);
        stage
    }

    /// A window tall enough to show the whole of any step at once, so every
    /// control can be pressed where it is.
    fn tall(cx: &mut TestAppContext, definition: &Definition, subject: EditorSubject) -> Self {
        Self::open(cx, definition, subject, 1000., 3600.)
    }

    fn with<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        // What a text box reports arrives once the step before has
        // returned, so every step starts from a frame drawn after it.
        let result = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        result
    }

    fn give(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut StepEditor, &mut Context<StepEditor>),
    ) {
        cx.update(|cx| self.editor.update(cx, change));
        self.with(cx, frames);
    }

    fn show(&self, cx: &mut TestAppContext, subject: EditorSubject) {
        self.give(cx, |editor, cx| editor.edit(subject, cx));
    }

    fn reported(&self) -> Vec<StepEditorEvent> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }

    /// Does something that must report exactly one change, and returns its
    /// edits without making them.
    fn asked(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) -> Vec<Edit> {
        self.with(cx, act);
        // Leaving a box is noticed when the next frame is drawn.
        self.with(cx, frames);
        let mut changes: Vec<Vec<Edit>> = self
            .reported()
            .into_iter()
            .filter_map(|event| match event {
                StepEditorEvent::Edits(edits) => Some(edits),
                StepEditorEvent::Close
                | StepEditorEvent::Remove(_)
                | StepEditorEvent::Move(..)
                | StepEditorEvent::AskSovra(_)
                | StepEditorEvent::Leave
                | StepEditorEvent::Asks
                | StepEditorEvent::PickFolder { .. }
                | StepEditorEvent::PickFile { .. }
                | StepEditorEvent::FolderTyped { .. }
                | StepEditorEvent::AskApp(_)
                | StepEditorEvent::OpenConnections
                | StepEditorEvent::GoTo(_) => None,
            })
            .collect();
        assert_eq!(changes.len(), 1, "one deliberate change: {changes:?}");
        changes.pop().unwrap()
    }

    /// Does something that must report exactly one change, makes its edits
    /// as the page would, and hands the editor the new workflow. Returns the
    /// edits. The engine must accept them.
    fn change(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Window, &mut App),
    ) -> Vec<Edit> {
        let edits = self.asked(cx, act);
        let applied = apply_edits(&self.definition.borrow(), &edits, &sample::catalogue())
            .unwrap_or_else(|refusal| panic!("refused: {refusal} for {edits:?}"));
        *self.definition.borrow_mut() = applied.definition.clone();
        self.give(cx, |editor, cx| {
            editor.change_made(&applied.definition, &applied.report, cx);
        });
        edits
    }

    /// Does something whose change the engine must refuse, and shows the
    /// editor the refusal as the page would.
    fn refused(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) -> Refusal {
        let edits = self.asked(cx, act);
        let refusal = apply_edits(&self.definition.borrow(), &edits, &sample::catalogue())
            .expect_err("the engine should refuse this");
        let shown = DeskRefusal::from_core(Asked::Edit, Proposer::Person, refusal.clone());
        self.give(cx, |editor, cx| editor.show_refusal(&shown, cx));
        refusal
    }

    /// Types `typed` into the box called `id` and presses Enter. Nothing may
    /// be reported, the box says `why`, and what was typed is kept.
    fn rejects(&self, cx: &mut TestAppContext, id: &str, typed: &str, why: &str) {
        self.nothing(cx, |window, cx| fill(window, cx, id, typed));
        self.with(cx, |window, _| {
            assert_eq!(label(window, &format!("{id}-problem")), why, "{typed:?}");
            assert_eq!(value(window, id), typed);
            assert!(there(window, &format!("{id}-unsaved")), "{typed:?}");
        });
    }

    /// Types what the workflow already holds back into the box called `id`:
    /// nothing is reported, and nothing is said against the box any more.
    fn settles(&self, cx: &mut TestAppContext, id: &str, typed: &str) {
        self.nothing(cx, |window, cx| fill(window, cx, id, typed));
        self.with(cx, |window, _| {
            assert!(!there(window, &format!("{id}-problem")));
            assert!(!there(window, &format!("{id}-unsaved")));
        });
    }

    /// Does something that must report no change at all.
    fn nothing(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) {
        self.with(cx, act);
        self.with(cx, frames);
        let reported = self.reported();
        assert!(
            reported.is_empty(),
            "nothing should be reported: {reported:?}"
        );
    }

    fn definition(&self) -> Definition {
        self.definition.borrow().clone()
    }

    fn found(&self, name: &str) -> Step {
        self.definition.borrow().find(&step(name)).unwrap().clone()
    }

    /// The sentence the engine writes for the step called `name` now.
    fn sentence(&self, name: &str) -> String {
        sentences(
            &self.definition.borrow(),
            &sample::catalogue(),
            &LocalZone::utc(),
        )
        .into_iter()
        .find(|sentence| sentence.step == Some(step(name)))
        .unwrap()
        .text
    }
}

fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// Replaces what a text box holds, without leaving it.
fn type_into(window: &mut Window, cx: &mut App, id: &str, words: &str) {
    window.click(id.to_owned(), cx);
    window.press("secondary-a", cx);
    window.press("backspace", cx);
    window.input(words, cx);
}

/// Replaces what a text box holds and presses Enter.
fn fill(window: &mut Window, cx: &mut App, id: &str, words: &str) {
    type_into(window, cx, id, words);
    window.press("enter", cx);
    frames(window, cx);
}

fn press(window: &mut Window, cx: &mut App, id: &str) {
    window.click(id.to_owned(), cx);
    frames(window, cx);
}

fn label(window: &Window, id: &str) -> String {
    window.find(id.to_owned()).label().unwrap().to_owned()
}

fn value(window: &Window, id: &str) -> String {
    window
        .find(id.to_owned())
        .value()
        .unwrap_or_default()
        .to_owned()
}

fn there(window: &Window, id: &str) -> bool {
    window.try_find(id.to_owned()).is_some()
}

fn given(name: &str, input: &str, give: Input) -> Vec<Edit> {
    vec![Edit::SetInput {
        step: step(name),
        input: input.to_owned(),
        give,
    }]
}

fn replaced(with: Step) -> Vec<Edit> {
    vec![Edit::ReplaceStep {
        step: with.id().clone(),
        with,
    }]
}

fn of(name: &str) -> EditorSubject {
    EditorSubject::Step(step(name))
}

fn from(name: &str, field: &str) -> Reference {
    Reference::new(name, [field])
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

// ---------------------------------------------------------------------------
// Do
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_typed_input_reports_one_edit_and_the_sentence_follows(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::family(), of("list"));
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 1");
        assert_eq!(
            label(window, "workflow-step-sentence"),
            stage.sentence("list")
        );
        // Each input has its label, a word for whether it is needed, and
        // one line of help.
        assert_eq!(
            label(window, "workflow-step-part-ending"),
            "Ending (optional)"
        );
        assert_eq!(
            label(window, "workflow-step-part-folder"),
            "Folder (needed)"
        );
        assert!(label(window, "workflow-step-part-ending-help").starts_with("Only files whose"));
        assert_eq!(value(window, "workflow-step-input-ending"), ".pdf");
    });

    // Typing alone reports nothing; Enter reports one edit.
    stage.nothing(cx, |window, cx| {
        type_into(window, cx, "workflow-step-input-ending", ".txt");
        frames(window, cx);
        assert!(there(window, "workflow-step-input-ending-unsaved"));
    });
    let edits = stage.change(cx, |window, cx| window.press("enter", cx));
    assert_eq!(edits, given("list", "ending", text(".txt")));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-input-ending-unsaved"));
        let sentence = stage.sentence("list");
        assert!(sentence.contains(".txt"), "{sentence}");
        assert_eq!(label(window, "workflow-step-sentence"), sentence);
    });

    // Leaving the box saves it too.
    let edits = stage.change(cx, |window, cx| {
        type_into(window, cx, "workflow-step-input-ending", ".md");
        window.press("tab", cx);
    });
    assert_eq!(edits, given("list", "ending", text(".md")));

    // An optional input can be cleared, by its button or by emptying it.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-clear-ending");
    });
    assert_eq!(
        edits,
        vec![Edit::ClearInput {
            step: step("list"),
            input: "ending".to_owned()
        }]
    );
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-clear-ending"));
        assert!(!stage.sentence("list").contains("end in"));
    });
    stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-ending", ".csv");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-ending", "");
    });
    assert_eq!(
        edits,
        vec![Edit::ClearInput {
            step: step("list"),
            input: "ending".to_owned()
        }]
    );
}

#[gpui_kit::test]
fn a_file_is_one_name_and_the_engines_own_words_say_why_not(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::family(), of("read"));
    stage.with(cx, |window, _| {
        // What is still blank is said once at the top, and the finding about
        // the file sits beside the file.
        assert_eq!(
            label(window, "workflow-step-blanks"),
            "Still to fill in: File."
        );
        assert_eq!(
            label(window, "workflow-step-part-file-finding-0"),
            "Needs fixing: Step 2 is missing its \"File\"."
        );
        assert!(!there(window, "workflow-step-finding-0"));
        assert!(
            label(window, "workflow-step-part-file-help")
                .contains("One name, with no folder in it.")
        );
        let part = window.find("workflow-step-part-file").bounds();
        let finding = window.find("workflow-step-part-file-finding-0").bounds();
        assert!(inside(part, finding));
    });

    // A name with a folder in it is refused here, in the engine's words, and
    // nothing is reported.
    let spec = BuiltinAction::FilesReadText.spec();
    for wrong in ["a/b.txt", "..", "C:\\x.txt"] {
        let why = spec.inputs["file"].refuses(&Value::text(wrong)).unwrap();
        stage.rejects(
            cx,
            "workflow-step-input-file",
            wrong,
            &format!("This cannot be used, because {why}."),
        );
    }
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-file", "notes.txt");
    });
    assert_eq!(edits, given("read", "file", text("notes.txt")));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-input-file-problem"));
        assert!(!there(window, "workflow-step-blanks"));
        assert!(!there(window, "workflow-step-part-file-finding-0"));
    });
    assert!(
        check(&stage.definition(), &sample::catalogue())
            .findings
            .iter()
            .all(|finding| finding.step != Some(step("read")))
    );

    // Something the step needs cannot be emptied, only left for later.
    stage.rejects(
        cx,
        "workflow-step-input-file",
        "",
        "This step needs this. To decide later, choose \"Leave it for later\".",
    );
    stage.settles(cx, "workflow-step-input-file", "notes.txt");
}

/// A move with `given` among what it is told, as a saved file could hold it.
fn a_move_given(name: &str, given: Input) -> Definition {
    let mut definition = sample::built(vec![sample::act(
        "mv",
        BuiltinAction::FilesMove,
        &[
            ("file", text("invoice.pdf")),
            ("from", text(INBOX)),
            ("into", text(PAID)),
        ],
    )]);
    let Some(Step::Do(moves)) = definition.steps.first_mut() else {
        panic!("expected a Do");
    };
    moves.inputs.insert(name.to_owned(), given);
    definition
}

/// The file is a result whose name is spelled like the label of another field,
/// and the words say that name.
#[gpui_kit::test]
fn a_word_spelled_like_another_label_does_not_move_what_is_wrong_to_that_field(
    cx: &mut TestAppContext,
) {
    const ALIKE: &str = "Folder to move into";
    let _runtime = start(cx, 100, ThemeMode::Light);
    assert_eq!(BuiltinAction::FilesMove.spec().inputs["into"].label, ALIKE);
    let mut definition = a_move_given("file", Input::From(Reference::new("read", [ALIKE])));
    let inputs = [("folder", text(INBOX)), ("file", text("a.pdf"))];
    let read = sample::act("read", BuiltinAction::FilesReadText, &inputs);
    definition.steps.insert(0, read);
    let stage = Stage::tall(cx, &definition, of("mv"));
    stage.with(cx, |window, _| {
        let said = label(window, "workflow-step-part-file-finding-0");
        assert!(said.contains(ALIKE), "{said}");
        assert!(!there(window, "workflow-step-part-into-finding-0"));
        assert!(!there(window, "workflow-step-finding-0"));
    });
}

/// Something the action does not take has no field, so what is wrong with it is
/// said with the step.
#[gpui_kit::test]
fn what_is_wrong_with_something_that_has_no_field_stays_with_the_step(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let definition = a_move_given("colour", text("red"));
    let report = check(&definition, &sample::catalogue());
    let found = report
        .findings
        .iter()
        .find(|finding| finding.input.as_deref() == Some("colour"))
        .expect("the action takes no colour");
    let stage = Stage::tall(cx, &definition, of("mv"));
    stage.with(cx, |window, _| {
        let said = label(window, "workflow-step-finding-0");
        assert!(said.contains(&found.message), "{said}");
        assert!(there(window, "workflow-step-extra-colour"));
        for field in ["file", "from", "into", "replace"] {
            assert!(!there(
                window,
                &format!("workflow-step-part-{field}-finding-0")
            ));
        }
    });
}

// ---------------------------------------------------------------------------
// While an answer is on its way
// ---------------------------------------------------------------------------

/// Every change reported since this was last asked, in order.
fn changes(stage: &Stage) -> Vec<Vec<Edit>> {
    stage
        .reported()
        .into_iter()
        .filter_map(|event| match event {
            StepEditorEvent::Edits(edits) => Some(edits),
            StepEditorEvent::Close
            | StepEditorEvent::Remove(_)
            | StepEditorEvent::Move(..)
            | StepEditorEvent::AskSovra(_)
            | StepEditorEvent::Leave
            | StepEditorEvent::Asks
            | StepEditorEvent::PickFolder { .. }
            | StepEditorEvent::PickFile { .. }
            | StepEditorEvent::FolderTyped { .. }
            | StepEditorEvent::AskApp(_)
            | StepEditorEvent::OpenConnections
            | StepEditorEvent::GoTo(_) => None,
        })
        .collect()
}

/// Makes `edits`, as the page does for a change the editor reported.
fn made(stage: &Stage, cx: &mut TestAppContext, edits: &[Edit]) {
    let applied = apply_edits(&stage.definition(), edits, &sample::catalogue()).unwrap();
    *stage.definition.borrow_mut() = applied.definition.clone();
    stage.give(cx, |editor, cx| {
        editor.change_made(&applied.definition, &applied.report, cx);
    });
}

/// Sovra's helper makes `edits` while the person is in the editor.
fn helper_makes(stage: &Stage, cx: &mut TestAppContext, edits: &[Edit]) {
    let applied = apply_edits(&stage.definition(), edits, &sample::catalogue()).unwrap();
    *stage.definition.borrow_mut() = applied.definition.clone();
    stage.give(cx, |editor, cx| {
        editor.set_workflow(&applied.definition, &applied.report, cx);
    });
}

fn no(stage: &Stage, cx: &mut TestAppContext, why: &str) {
    let refusal = DeskRefusal::plain(Asked::Edit, Proposer::Person, why);
    stage.give(cx, |editor, cx| editor.show_refusal(&refusal, cx));
}

#[gpui_kit::test]
fn a_change_made_before_the_last_one_is_answered_keeps_the_last_one(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-one-of");
    });

    // A choice is typed, and another is added without leaving the box or
    // waiting. A question is replaced whole, so the second change must hold
    // what the first one said.
    stage.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-choice-1", "Not today");
        press(window, cx, "workflow-step-choice-add");
    });
    stage.with(cx, frames);
    let sent = changes(&stage);
    let options = |words: &[&str]| {
        replaced(Step::AskMeFirst(question(|asked| {
            asked.answer = AskKind::Choice {
                options: words.iter().map(|word| (*word).to_owned()).collect(),
            };
        })))
    };
    assert_eq!(
        sent,
        [
            options(&["First choice", "Not today"]),
            options(&["First choice", "Not today", "Choice 3"]),
        ]
    );
    made(&stage, cx, &sent[0]);
    made(&stage, cx, &sent[1]);
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-choice-1"), "Not today");
        assert_eq!(value(window, "workflow-step-choice-2"), "Choice 3");
        assert!(!there(window, "workflow-step-choice-1-unsaved"));
    });

    // Taking one out saves what is typed in the others first.
    stage.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-choice-2", "Ask again");
        window.click(("workflow-step-choice-remove", 0usize), cx);
        frames(window, cx);
    });
    stage.with(cx, frames);
    let sent = changes(&stage);
    assert_eq!(
        sent,
        [
            options(&["First choice", "Not today", "Ask again"]),
            options(&["Not today", "Ask again"]),
        ]
    );
    made(&stage, cx, &sent[0]);
    made(&stage, cx, &sent[1]);
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-choice-0"), "Not today");
        assert_eq!(value(window, "workflow-step-choice-1"), "Ask again");
        assert!(!there(window, "workflow-step-choice-2"));
    });
    assert!(
        !stage
            .editor
            .read_with(cx, |editor, _| editor.has_unsaved_text())
    );
}

/// Goes to a button that takes a row out, and holds Enter on it. Makes the change,
/// then holds Enter again where the next row came to.
fn takes_out_one(stage: &Stage, cx: &mut TestAppContext, button: impl Into<ElementId>) {
    let button = button.into();
    changes(stage);
    // There is no shell here that keeps the keyboard when a button goes.
    stage.with(cx, |window, cx| {
        stage.editor.read(cx).focus_handle(cx).focus(window, cx);
        frames(window, cx);
    });
    let mut stops = 0;
    while stage.with(cx, |window, _| window.find(button.clone()).focused()) != Some(true) {
        stops += 1;
        assert!(stops < 80, "Tab reaches {button:?}");
        stage.with(cx, |window, cx| {
            window.press("tab", cx);
            frames(window, cx);
        });
    }
    assert_eq!(changes(stage), Vec::<Vec<Edit>>::new());
    stage.with(cx, hold_enter);
    let sent = changes(stage);
    assert_eq!(sent.len(), 1, "{button:?}: held is one press");
    made(stage, cx, &sent[0]);
    stage.with(cx, |window, cx| {
        let next = window.find(button.clone());
        assert_eq!(next.focused(), Some(false), "{button:?} is another row now");
        hold_enter(window, cx);
    });
    assert!(
        changes(stage).is_empty(),
        "{button:?}: two presses take out one"
    );
}

#[gpui_kit::test]
fn enter_pressed_twice_takes_out_one_row(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let answered = |answer| replaced(Step::AskMeFirst(question(|asked| asked.answer = answer)));
    // Choices, two of them the same, and the details of a form.
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    let options = ["Paid", "Later", "Later", "Never"]
        .map(str::to_owned)
        .to_vec();
    helper_makes(&stage, cx, &answered(AskKind::Choice { options }));
    takes_out_one(&stage, cx, ("workflow-step-choice-remove", 0usize));
    takes_out_one(&stage, cx, ("workflow-step-choice-remove", 0usize));
    stage.with(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-details");
    });
    let sent = changes(&stage);
    made(&stage, cx, &sent[0]);
    for _ in 0..2 {
        stage.with(cx, |window, cx| {
            press(window, cx, "workflow-step-detail-add");
        });
        let sent = changes(&stage);
        made(&stage, cx, &sent[0]);
    }
    takes_out_one(&stage, cx, ("workflow-step-detail-remove", 0usize));

    // The values an If compares with.
    let stage = Stage::tall(cx, &sample::pipeline(), of("check"));
    stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-one-of");
    });
    for _ in 0..2 {
        stage.change(cx, |window, cx| {
            press(window, cx, "workflow-step-one-of-add");
        });
    }
    takes_out_one(&stage, cx, ("workflow-step-one-of-remove", 0usize));

    // Earlier results in a text, the same one three times.
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    let found = || Part::From(from("read", "text"));
    let space = || Part::Text(" ".to_owned());
    let parts = vec![found(), space(), found(), space(), found()];
    let text = Input::Template(Template(parts));
    helper_makes(&stage, cx, &given("say", "text", text));
    takes_out_one(
        &stage,
        cx,
        ElementId::Name("workflow-step-text-text-piece-0-remove".into()),
    );
}

#[gpui_kit::test]
fn words_typed_after_enter_are_kept_when_the_answer_comes(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    let first = stage.asked(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-text", "Done");
    });
    stage.with(cx, |window, cx| {
        window.input(" and dusted", cx);
        frames(window, cx);
    });
    made(&stage, cx, &first);
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-text"), "Done and dusted");
        // Nobody else changed it, so nothing says so.
        assert_eq!(
            label(window, "workflow-step-input-text-unsaved"),
            "Not saved yet. Press Enter or leave this box to save it."
        );
    });
    let edits = stage.change(cx, |window, cx| window.press("enter", cx));
    assert_eq!(edits, given("say", "text", text("Done and dusted")));
}

#[gpui_kit::test]
fn what_sovras_helper_changes_meanwhile_takes_nothing_typed_away(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    stage.nothing(cx, |window, cx| {
        type_into(window, cx, "workflow-step-input-text", "My own words");
        frames(window, cx);
    });
    // The very box a person is typing in is changed under them. Their words
    // stay, and it is said what they would replace.
    helper_makes(
        &stage,
        cx,
        &given("say", "text", text("The helper's words")),
    );
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-text"), "My own words");
        assert_eq!(
            label(window, "workflow-step-input-text-unsaved"),
            "Not saved yet. This was changed to \u{201c}The helper's words\u{201d} while you \
             were typing. What you typed replaces that when you press Enter or leave this box."
        );
    });
    // It is said just the same after a look at another step.
    stage.show(cx, of("read"));
    stage.show(cx, of("say"));
    stage.with(cx, |window, _| {
        assert!(
            label(window, "workflow-step-input-text-unsaved").contains("while you were typing")
        );
    });

    // A change by the helper that arrives before the answer to the person's
    // own is not taken for that answer: a refusal still finds its field.
    let mine = stage.asked(cx, |window, cx| {
        window.click("workflow-step-input-text", cx);
        window.press("enter", cx);
    });
    assert_eq!(mine, given("say", "text", text("My own words")));
    helper_makes(&stage, cx, &given("read", "file", text("other.txt")));
    assert!(
        stage
            .editor
            .read_with(cx, |editor, _| editor.awaits_answer())
    );
    no(&stage, cx, "Those words cannot be used.");
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-input-text-refused"),
            "Not changed. Those words cannot be used."
        );
        assert_eq!(
            value(window, "workflow-step-input-text"),
            "The helper's words"
        );
    });
}

#[gpui_kit::test]
fn words_that_do_not_show_are_refused_beside_the_box_they_were_typed_in(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(
        cx,
        &sample::built(vec![sample::act(
            "tell",
            BuiltinAction::NotifyShow,
            &[("title", text("Paid")), ("text", text("Ready"))],
        )]),
        of("tell"),
    );
    let refusal = stage.refused(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-text", "Re\u{200B}ady");
    });
    assert_eq!(refusal.kind, RefusalKind::HiddenCharacters);
    stage.with(cx, |window, _| {
        let said = label(window, "workflow-step-input-text-refused");
        assert!(said.starts_with("Not changed. "), "{said}");
        assert!(!there(window, "workflow-step-refused"));
        assert!(!there(window, "workflow-step-input-title-refused"));
        assert_eq!(value(window, "workflow-step-input-text"), "Ready");
    });
}

#[gpui_kit::test]
fn a_refusal_that_comes_after_moving_on_says_which_step_it_is_about(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("read"));
    stage.asked(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-file", "other.txt");
    });
    stage.show(cx, of("say"));
    no(&stage, cx, "That file cannot be read.");
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 6");
        let said = window.find("workflow-step-refused-elsewhere");
        assert_eq!(said.role(), Some(gpui_kit::Role::Alert));
        assert_eq!(
            said.label(),
            Some("Your change to step 2 was not made. That file cannot be read.")
        );
        // Nothing on this step is blamed for it.
        assert!(!there(window, "workflow-step-refused"));
        assert!(!there(window, "workflow-step-input-text-refused"));
    });
    // Back in step 2 it is beside the field, which holds what it held.
    stage.show(cx, of("read"));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-refused-elsewhere"));
        assert_eq!(
            label(window, "workflow-step-input-file-refused"),
            "Not changed. That file cannot be read."
        );
        assert_eq!(value(window, "workflow-step-input-file"), "notes.txt");
    });

    // The same for a new step that is refused after the person moved on: they
    // stay where they are, and are told.
    let slot = Slot::new(SequenceRef::Top, 6);
    stage.show(cx, EditorSubject::NewStep(slot));
    stage.asked(cx, |window, cx| {
        press(window, cx, "workflow-step-new-wait");
    });
    stage.show(cx, of("say"));
    no(&stage, cx, "There are too many steps.");
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 6");
        assert_eq!(
            label(window, "workflow-step-refused-elsewhere"),
            "The new step was not added. There are too many steps."
        );
    });
}

#[gpui_kit::test]
fn a_change_that_could_not_be_saved_can_be_tried_again(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    stage.asked(cx, |window, cx| {
        type_into(window, cx, "workflow-step-input-text", "Done");
        press(window, cx, "workflow-step-close");
    });
    stage.with(cx, |window, _| {
        assert!(there(window, "workflow-step-closing"));
    });
    stage.give(cx, StepEditor::unanswered);
    stage.with(cx, |window, _| {
        // It is open again with the words in their box, not waiting for an
        // answer that is not coming.
        assert!(!there(window, "workflow-step-closing"));
        assert_eq!(value(window, "workflow-step-input-text"), "Done");
        assert!(there(window, "workflow-step-input-text-unsaved"));
    });
    let edits = stage.change(cx, |window, cx| {
        window.click("workflow-step-input-text", cx);
        window.press("enter", cx);
    });
    assert_eq!(edits, given("say", "text", text("Done")));
}

#[gpui_kit::test]
fn choosing_a_file_fills_in_its_folder_and_its_name_in_one_change(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("mv"));
    stage.with(cx, |window, cx| {
        // The folder stands before the name of a file in it.
        let top = |id: &str| window.find(id.to_owned()).bounds().origin.y;
        assert!(top("workflow-step-choose-file") < top("workflow-step-part-from"));
        assert!(top("workflow-step-part-from") < top("workflow-step-part-file"));
        press(window, cx, "workflow-step-choose-file");
    });
    assert_eq!(
        stage.reported(),
        vec![StepEditorEvent::PickFile {
            step: step("mv"),
            folder: "from".to_owned(),
            file: "file".to_owned(),
        }]
    );
    let pick = |name: &'static str| {
        let editor = stage.editor.clone();
        move |cx: &mut App| {
            editor.update(cx, |editor, cx| {
                let folder = ("from", "/home/sam/Scans");
                editor.file_picked(&step("mv"), folder, ("file", name), cx);
            });
        }
    };
    let edits = stage.change(cx, |_, cx| pick("a b.pdf")(cx));
    let mut both = given("mv", "from", text("/home/sam/Scans"));
    both.extend(given("mv", "file", text("a b.pdf")));
    assert_eq!(edits, both);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-folder-from"),
            "Chosen: /home/sam/Scans"
        );
        assert_eq!(value(window, "workflow-step-input-file"), "a b.pdf");
    });
    // A name no step can use changes neither of the two.
    stage.nothing(cx, |window, cx| {
        pick("a/b.pdf")(cx);
        frames(window, cx);
        assert!(
            label(window, "workflow-step-how-from-problem")
                .starts_with("That file cannot be used, because ")
        );
    });
}

#[gpui_kit::test]
fn a_folder_is_chosen_or_left_for_later_and_nothing_else(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("mv"));
    stage.with(cx, |window, cx| {
        for folder in ["from", "into"] {
            // The whole location is shown, and why it has to be chosen here.
            assert!(there(window, &format!("workflow-step-choose-{folder}")));
            assert!(there(window, &format!("workflow-step-later-{folder}")));
            assert_eq!(
                label(window, &format!("workflow-step-part-{folder}-why")),
                "A folder has to be chosen here, so you can see exactly where this workflow \
                 reaches."
            );
            // No typing, no earlier step, no text with results.
            for way in ["type", "earlier", "text", "later"] {
                assert!(
                    !there(window, &format!("workflow-step-how-{folder}-{way}")),
                    "{folder} offers {way}"
                );
            }
            assert!(!there(window, &format!("workflow-step-input-{folder}")));
            assert!(!there(window, &format!("workflow-step-pick-{folder}")));
        }
        assert_eq!(
            label(window, "workflow-step-folder-from"),
            format!("Chosen: {INBOX}")
        );
        assert_eq!(
            label(window, "workflow-step-folder-into"),
            format!("Chosen: {PAID}")
        );
        // A file name, beside them, has every way.
        for way in ["type", "earlier", "text", "later"] {
            assert!(there(window, &format!("workflow-step-how-file-{way}")));
        }
        press(window, cx, "workflow-step-choose-into");
    });
    // The editor opens no dialog: it asks the page to.
    assert_eq!(
        stage.reported(),
        vec![StepEditorEvent::PickFolder {
            step: step("mv"),
            input: "into".to_owned()
        }]
    );

    // The page calls back with where the folder is.
    let edits = stage.change(cx, |_, cx| {
        stage.editor.update(cx, |editor, cx| {
            editor.folder_picked(&step("mv"), "into", "/home/sam/Archive", cx);
        });
    });
    assert_eq!(edits, given("mv", "into", text("/home/sam/Archive")));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-folder-into"),
            "Chosen: /home/sam/Archive"
        );
    });

    // A location the engine would not take is not sent on.
    stage.nothing(cx, |window, cx| {
        stage.editor.update(cx, |editor, cx| {
            editor.folder_picked(&step("mv"), "into", "Archive/../../etc", cx);
        });
        frames(window, cx);
        assert!(
            label(window, "workflow-step-how-into-problem")
                .starts_with("That folder cannot be used, because ")
        );
    });

    // Left for later, it is a blank with a question that can be reworded.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-later-into");
    });
    assert_eq!(edits, given("mv", "into", blank("Folder to move into?")));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-folder-into"),
            "Not chosen yet."
        );
        assert!(!there(window, "workflow-step-later-into"));
        assert_eq!(
            value(window, "workflow-step-ask-into"),
            "Folder to move into?"
        );
        assert_eq!(
            label(window, "workflow-step-blanks"),
            "Still to fill in: Folder to move into."
        );
    });
    let edits = stage.change(cx, |window, cx| {
        fill(
            window,
            cx,
            "workflow-step-ask-into",
            "Where do paid invoices go?",
        );
    });
    assert_eq!(
        edits,
        given("mv", "into", blank("Where do paid invoices go?"))
    );
}

/// Every result of every step of `definition`, usable or not: each named part
/// of what a **Do** gives back, and each part of an answer. With `whole`, the
/// whole of what each step gives back as well: an input never takes that, and
/// an **If** could, where the editor offers the parts only.
fn every_result(definition: &Definition, whole: bool) -> Vec<Reference> {
    let catalogue = sample::catalogue();
    let mut all = Vec::new();
    for row in definition.outline() {
        let name = row.step.id().as_str();
        match row.step {
            Step::Do(found) => {
                let spec = catalogue.get(&found.action).unwrap();
                all.extend(spec.output.keys().map(|field| from(name, field)));
            }
            Step::AskMeFirst(_) => {
                all.extend(["answered", "approved", "choice"].map(|field| from(name, field)));
            }
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
        if whole {
            all.push(Reference::new(name, []));
        }
    }
    all
}

/// Whether the engine takes `edits` and then has nothing to say against how
/// the step called `user` uses earlier results.
fn accepted(definition: &Definition, edits: &[Edit], user: &str) -> bool {
    apply_edits(definition, edits, &sample::catalogue()).is_ok_and(|applied| {
        applied.report.findings.iter().all(|finding| {
            finding.step != Some(step(user))
                || !matches!(
                    finding.kind,
                    FindingKind::Reference | FindingKind::Input | FindingKind::Comparison
                )
        })
    })
}

fn source_id(reference: &Reference) -> String {
    format!(
        "workflow-step-source-{}-{}",
        reference.step,
        reference.field.join(".")
    )
}

/// Whether `reference` is the mark of a file, which no list shows.
fn is_a_mark(reference: &Reference) -> bool {
    reference.field == ["fingerprint"]
}

/// Opens a list of earlier results and checks it against the engine: it
/// offers every result the engine accepts, but for the marks of files, and
/// none the engine would refuse. Returns what it offers.
fn check_offers(
    stage: &Stage,
    cx: &mut TestAppContext,
    user: &str,
    open: &[&str],
    whole: bool,
    edit: impl Fn(&Reference) -> Vec<Edit>,
) -> Vec<Reference> {
    let definition = stage.definition();
    stage.with(cx, |window, cx| {
        for control in open {
            press(window, cx, control);
        }
        let mut offered = Vec::new();
        for reference in every_result(&definition, whole) {
            let shown = there(window, &source_id(&reference));
            let takes = accepted(&definition, &edit(&reference), user) && !is_a_mark(&reference);
            assert_eq!(
                shown, takes,
                "{user} and {reference:?}: offered is {shown}, accepted is {takes}"
            );
            if shown {
                offered.push(reference);
            }
        }
        offered
    })
}

#[gpui_kit::test]
fn the_list_of_earlier_results_is_exactly_what_the_checker_accepts(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let pipeline = sample::pipeline();

    // Text for the last step: the text that was read, and nothing from the
    // branch that may not have run, a later step, or another kind of value.
    let stage = Stage::tall(cx, &pipeline, of("say"));
    let offered = check_offers(
        &stage,
        cx,
        "say",
        &["workflow-step-how-text-earlier"],
        true,
        |reference| given("say", "text", Input::From(reference.clone())),
    );
    assert_eq!(offered, vec![from("read", "text"), from("mv", "file")]);
    // It is named in the engine's own words, and picking it is one edit.
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, &source_id(&from("read", "text"))),
            "the text from step 2"
        );
        assert!(
            label(window, "workflow-step-source-step-read")
                .starts_with("Step 2. Do: read the text")
        );
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, &source_id(&from("read", "text")));
    });
    assert_eq!(
        edits,
        given("say", "text", Input::From(from("read", "text")))
    );
    assert!(stage.sentence("say").contains("[the text from step 2]"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-from-text"),
            "Uses the text from step 2."
        );
        assert!(!there(window, "workflow-step-sources"));
    });

    // Every result offered anywhere reads as the engine then writes it.
    for reference in every_result(&pipeline, true) {
        let edits = given("say", "text", Input::From(reference.clone()));
        if !accepted(&pipeline, &edits, "say") || is_a_mark(&reference) {
            continue;
        }
        let stage = Stage::tall(cx, &pipeline, of("say"));
        let words = stage.with(cx, |window, cx| {
            press(window, cx, "workflow-step-how-text-earlier");
            label(window, &source_id(&reference))
        });
        stage.change(cx, |window, cx| press(window, cx, &source_id(&reference)));
        assert!(
            stage.sentence("say").contains(&format!("[{words}]")),
            "{words} is not what the sentence says: {}",
            stage.sentence("say")
        );
    }

    // A yes or no for the step directly after its question: never that
    // question's own answer.
    let stage = Stage::tall(cx, &pipeline, of("mv"));
    let offered = check_offers(
        &stage,
        cx,
        "mv",
        &["workflow-step-how-replace-earlier"],
        true,
        |reference| given("mv", "replace", Input::From(reference.clone())),
    );
    assert_eq!(
        offered,
        vec![from("list", "shortened"), from("read", "shortened")]
    );

    // A step inside a branch may use what ran before the If.
    let stage = Stage::tall(cx, &pipeline, of("inner"));
    let offered = check_offers(
        &stage,
        cx,
        "inner",
        &["workflow-step-how-text-earlier"],
        true,
        |reference| given("inner", "text", Input::From(reference.clone())),
    );
    assert_eq!(offered, vec![from("read", "text")]);

    // Pieces to put into text: anything that reads as words.
    let stage = Stage::tall(cx, &pipeline, of("say"));
    let offered = check_offers(
        &stage,
        cx,
        "say",
        &["workflow-step-how-text-text", "workflow-step-text-text-add"],
        true,
        |reference| {
            given(
                "say",
                "text",
                Input::Template(Template(vec![Part::From(reference.clone())])),
            )
        },
    );
    assert!(offered.contains(&from("list", "count")));
    assert!(offered.contains(&from("sure", "approved")));
    assert!(!offered.contains(&from("list", "files")));
    assert!(!offered.contains(&from("inner", "note")));

    // What an If can look at.
    let stage = Stage::tall(cx, &pipeline, of("check"));
    let was = match pipeline.find(&step("check")).unwrap() {
        Step::If(inner) => inner.clone(),
        other => panic!("{other:?}"),
    };
    let offered = check_offers(
        &stage,
        cx,
        "check",
        &["workflow-step-look-choose"],
        false,
        |reference| {
            replaced(Step::If(IfStep {
                left: reference.clone(),
                test: Comparison::IsEmpty,
                ..was.clone()
            }))
        },
    );
    assert_eq!(
        offered,
        vec![
            from("list", "count"),
            from("list", "files"),
            from("list", "shortened"),
            from("read", "shortened"),
            from("read", "text"),
        ]
    );
}

#[gpui_kit::test]
fn text_with_earlier_results_is_words_and_pieces(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    let words = |parts: Vec<Part>| given("say", "text", Input::Template(Template(parts)));
    let piece = || Part::From(from("read", "text"));

    // Choosing this way changes nothing until something is written.
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-text");
        // What was typed before is where the words start.
        assert_eq!(
            value(window, "workflow-step-text-text-words-0"),
            "Done for today"
        );
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-text-text-words-0", "Found ");
    });
    assert_eq!(edits, words(vec![Part::Text("Found ".to_owned())]));

    // A piece from an earlier step goes in at the end, as a chip.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-add");
        press(window, cx, &source_id(&from("read", "text")));
    });
    assert_eq!(edits, words(vec![Part::Text("Found ".to_owned()), piece()]));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-text-text-piece-0"),
            "the text from step 2"
        );
        assert_eq!(value(window, "workflow-step-text-text-words-1"), "");
    });

    // Words after it.
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-text-text-words-1", " today");
    });
    assert_eq!(
        edits,
        words(vec![
            Part::Text("Found ".to_owned()),
            piece(),
            Part::Text(" today".to_owned())
        ])
    );
    assert_eq!(
        stage.sentence("say"),
        "Do: say \"Found [the text from step 2] today\" in this workflow's chat."
    );

    // The piece moves past the words before it, and back.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-piece-0-earlier");
    });
    assert_eq!(
        edits,
        words(vec![piece(), Part::Text("Found  today".to_owned())])
    );
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-piece-0-earlier");
        assert_eq!(
            label(window, "workflow-step-text-text-pieces-problem"),
            "It is already at the start of the text."
        );
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-piece-0-later");
    });
    assert_eq!(
        edits,
        words(vec![Part::Text("Found  today".to_owned()), piece()])
    );

    // And it is taken out.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-piece-0-remove");
    });
    assert_eq!(edits, words(vec![Part::Text("Found  today".to_owned())]));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-text-text-piece-0"));
    });

    // Two pieces one after the other do not run into one word.
    stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-add");
        press(window, cx, &source_id(&from("read", "text")));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-text-text-add");
        press(window, cx, &source_id(&from("read", "text")));
    });
    assert_eq!(
        edits,
        words(vec![
            Part::Text("Found  today".to_owned()),
            piece(),
            Part::Text(" ".to_owned()),
            piece()
        ])
    );
}

#[gpui_kit::test]
fn an_input_is_left_for_later_and_a_stricter_switch_says_so(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-later");
    });
    assert_eq!(edits, given("say", "text", blank("What to say?")));
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-ask-text"), "What to say?");
        assert_eq!(
            label(window, "workflow-step-blanks"),
            "Still to fill in: What to say."
        );
    });
    let edits = stage.change(cx, |window, cx| {
        fill(
            window,
            cx,
            "workflow-step-ask-text",
            "What should the chat be told?",
        );
    });
    assert_eq!(
        edits,
        given("say", "text", blank("What should the chat be told?"))
    );
    // Pressing the way it is already given changes nothing.
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-later");
    });
    // Typing fills it in again.
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-type");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-text", "All moved");
    });
    assert_eq!(edits, given("say", "text", text("All moved")));

    // A yes or no that makes the step one that cannot be undone says so
    // beside its switch, from what the action declares.
    let stage = Stage::tall(cx, &sample::pipeline(), of("mv"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-part-replace"),
            "Replace a file of the same name (optional)"
        );
        assert_eq!(
            label(window, "workflow-step-part-replace-stricter"),
            "Turning this on means the step cannot be undone, so it will need a yes-or-no \
             question before it."
        );
        assert_eq!(
            window.find("workflow-step-switch-replace").checked(),
            Some(false)
        );
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-switch-replace");
    });
    assert_eq!(
        edits,
        given("mv", "replace", Input::Value(Value::YesNo(true)))
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            window.find("workflow-step-switch-replace").checked(),
            Some(true)
        );
    });
    assert!(
        stage
            .sentence("mv")
            .contains("replacing any file of that name")
    );
}

#[gpui_kit::test]
fn a_blank_opens_ready_to_be_filled_in_and_later_is_one_press_away(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let slot = Slot::new(SequenceRef::Top, 2);
    let stage = Stage::tall(cx, &sample::pipeline(), EditorSubject::NewStep(slot));
    stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-action-chat.say");
    });
    let said = "say-something-in-the-chat";
    // The box to type in is there at once, empty, and what is missing is said.
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-text"), "");
        assert!(there(window, "workflow-step-how-text-later"));
        assert!(!there(window, "workflow-step-ask-text"));
        assert_eq!(
            label(window, "workflow-step-blanks"),
            "Still to fill in: What to say."
        );
    });
    // Leaving the box as it is changes nothing: it stays a blank.
    stage.nothing(cx, |window, cx| {
        window.click("workflow-step-input-text", cx);
        window.press("tab", cx);
    });
    // Left for later, it stays so however often the step is opened again, and
    // nothing is sent for it: it was a blank already.
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-later");
    });
    stage.show(cx, of("list"));
    stage.show(cx, of(said));
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-ask-text"), "What to say?");
        assert!(!there(window, "workflow-step-input-text"));
    });
    // And typed after all.
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-type");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-text", "All moved");
    });
    assert_eq!(edits, given(said, "text", text("All moved")));
}

#[gpui_kit::test]
fn a_blank_says_its_own_question_and_a_yes_or_no_is_never_shown_as_a_no(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let asked = sample::after(
        &sample::pipeline(),
        &[
            given("say", "text", blank("What should Sam be told?")),
            given("mv", "replace", blank("Take the place of the old one?")),
        ]
        .concat(),
    );
    let stage = Stage::tall(cx, &asked, of("say"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-part-text-asks"),
            "What should Sam be told?"
        );
        assert_eq!(value(window, "workflow-step-input-text"), "");
    });
    stage.show(cx, of("mv"));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-switch-replace"));
        let answers = window.find("workflow-step-yes-no-replace");
        assert_eq!(answers.label(), Some("Yes or no"));
        // What a yes would do to the step is said before it is pressed.
        assert!(there(window, "workflow-step-part-replace-stricter"));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-yes-no-replace-no");
    });
    assert_eq!(
        edits,
        given("mv", "replace", Input::Value(Value::YesNo(false)))
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            window.find("workflow-step-switch-replace").checked(),
            Some(false)
        );
    });
}

#[gpui_kit::test]
fn a_finding_put_right_in_another_part_has_a_button_that_opens_it(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    // A move that replaces needs a question directly before it.
    // No edit can take the question away, and a workflow can arrive
    // without one.
    let mut unsafe_move = sample::family();
    for one in &mut unsafe_move.steps {
        if let Step::If(inner) = one {
            inner.then.retain(|step| step.id().as_str() != "sure");
        }
    }
    let stage = Stage::tall(cx, &unsafe_move, of("move"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-finding-0-go-0"),
            "Add the question"
        );
    });
    // The question is put there, and does not have to be made by the person.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-finding-0-go-0");
    });
    let before = Slot::new(SequenceRef::Then { of: step("check") }, 0);
    let [
        Edit::AddStep {
            at,
            step: Step::AskMeFirst(_),
        },
    ] = edits.as_slice()
    else {
        panic!("one question: {edits:?}");
    };
    assert_eq!(*at, before);
    // A wait longer than a run may take: the step is on screen, and the
    // time a run may take is in another part.
    let long = Step::Wait(WaitStep {
        id: step("long"),
        wait: WaitFor::Duration { ms: 172_800_000 },
    });
    let stage = Stage::tall(cx, &sample::built(vec![long]), of("long"));
    stage.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-finding-0-go-0"),
            "Open its limits"
        );
        assert!(!there(window, "workflow-step-finding-0-go-1"));
        press(window, cx, "workflow-step-finding-0-go-0");
    });
    assert_eq!(
        stage.reported(),
        vec![StepEditorEvent::GoTo(EditorSubject::Limits)]
    );
    // What is put right in the step itself has no button to it.
    let stage = Stage::tall(cx, &sample::family(), of("read"));
    stage.with(cx, |window, _| {
        assert!(there(window, "workflow-step-part-file-finding-0"));
        assert!(!there(window, "workflow-step-part-file-finding-0-go-0"));
    });
}

#[gpui_kit::test]
fn a_refusal_is_shown_beside_its_field_and_the_field_goes_back(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    // A move with no question before it: replacing would need one.
    let alone = sample::built(vec![
        sample::act(
            "mv",
            BuiltinAction::FilesMove,
            &[
                ("file", text("invoice.pdf")),
                ("from", text(INBOX)),
                ("into", text(PAID)),
            ],
        ),
        sample::say("say", "Done for today"),
    ]);
    let stage = Stage::tall(cx, &alone, of("mv"));
    let refusal = stage.refused(cx, |window, cx| {
        press(window, cx, "workflow-step-switch-replace");
    });
    assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst);
    stage.with(cx, |window, _| {
        // The reason and the way out, where the change was made.
        assert_eq!(
            label(window, "workflow-step-how-replace-refused"),
            format!(
                "Not changed. {} {}",
                refusal.reason,
                refusal.fix.clone().unwrap()
            )
        );
        let part = window.find("workflow-step-part-replace").bounds();
        assert!(inside(
            part,
            window.find("workflow-step-how-replace-refused").bounds()
        ));
        assert!(!there(window, "workflow-step-refused"));
        // The switch is as the workflow holds it.
        assert_eq!(
            window.find("workflow-step-switch-replace").checked(),
            Some(false)
        );
    });
    assert_eq!(stage.definition(), alone);

    // One press adds the question it needs and makes the change, as one.
    let edits = stage.change(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-add-question"),
            "Add the question before this step, and make the change"
        );
        press(window, cx, "workflow-step-add-question");
    });
    let [Edit::AddStep { at, step: added }, changed] = edits.as_slice() else {
        panic!("a question and the change that was refused: {edits:?}");
    };
    assert_eq!(*at, Slot::new(SequenceRef::Top, 0));
    let Step::AskMeFirst(asked) = added else {
        panic!("a question: {added:?}");
    };
    assert_eq!(
        asked.question,
        Template::plain("Go ahead with the next step?")
    );
    assert_eq!(asked.answer, AskKind::Approval);
    assert_eq!(asked.on_expiry, OnExpiry::Refuse);
    assert_eq!(
        std::slice::from_ref(changed),
        given("mv", "replace", Input::Value(Value::YesNo(true)))
    );
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "Step 2");
        assert_eq!(
            window.find("workflow-step-switch-replace").checked(),
            Some(true)
        );
        assert!(!there(window, "workflow-step-how-replace-refused"));
        assert!(!there(window, "workflow-step-add-question"));
        assert_eq!(
            label(window, "workflow-step-notice"),
            "An Ask me first was added before this step. It asks “Go ahead with the next step?” \
             Open it to write your own words."
        );
    });

    // Typed text that is refused goes back to what the workflow holds.
    stage.show(cx, of("say"));
    let refusal = stage.refused(cx, |window, cx| {
        fill(
            window,
            cx,
            "workflow-step-input-text",
            "ghp_abcdefghijklmnop1234567890",
        );
    });
    assert_eq!(refusal.kind, RefusalKind::SecretLooking);
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-text"), "Done for today");
        assert!(label(window, "workflow-step-input-text-refused").starts_with("Not changed. "));
        assert!(!there(window, "workflow-step-input-text-unsaved"));
        // No question mends that.
        assert!(!there(window, "workflow-step-add-question"));
    });
    // The next change that is accepted clears the reason.
    stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-input-text", "Done");
    });
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-input-text-refused"));
    });
}

#[gpui_kit::test]
fn unsaved_text_survives_opening_another_step(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("read"));

    // One box holds text that cannot be used, another text nobody has saved.
    let spec = BuiltinAction::FilesReadText.spec();
    let why = spec.inputs["file"].refuses(&Value::text("a/b")).unwrap();
    stage.rejects(
        cx,
        "workflow-step-input-file",
        "a/b",
        &format!("This cannot be used, because {why}."),
    );
    stage.show(cx, of("say"));
    stage.nothing(cx, |window, cx| {
        type_into(window, cx, "workflow-step-input-text", "Half a thought");
    });
    // Opening another step saves nothing and loses nothing.
    stage.show(cx, of("read"));
    stage.nothing(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-file"), "a/b");
        // Enter would only refuse the same words again, so nothing says that it
        // saves them.
        assert_eq!(
            label(window, "workflow-step-input-file-unsaved"),
            "Not saved. Change it, then press Enter or leave this box to save it."
        );
        assert!(there(window, "workflow-step-input-file-problem"));
    });
    stage.show(cx, of("say"));
    stage.nothing(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-text"), "Half a thought");
        assert!(there(window, "workflow-step-input-text-unsaved"));
    });
    assert!(
        stage
            .editor
            .read_with(cx, |editor, _| editor.has_unsaved_text())
    );
    // It is still one Enter away from saved.
    let edits = stage.change(cx, |window, cx| {
        window.click("workflow-step-input-text", cx);
        window.press("enter", cx);
    });
    assert_eq!(edits, given("say", "text", text("Half a thought")));

    // Close asks once about what cannot be saved, and names the box. Leave
    // it closes the editor, and what was not saved is let go.
    stage.with(cx, |window, cx| press(window, cx, "workflow-step-close"));
    assert_eq!(stage.reported(), vec![StepEditorEvent::Asks]);
    stage.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-leave"),
            "You have not saved what you typed in \u{201c}File\u{201d} (step 2)."
        );
        press(window, cx, "workflow-step-leave-yes");
    });
    assert_eq!(stage.reported(), vec![StepEditorEvent::Close]);
    assert!(
        !stage
            .editor
            .read_with(cx, |editor, _| editor.has_unsaved_text())
    );
    stage.show(cx, of("read"));
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-input-file"), "notes.txt");
        assert!(!there(window, "workflow-step-input-file-unsaved"));
    });
}

/// Presses `button` and makes what it reports, if it reports anything.
fn chooses(stage: &Stage, cx: &mut TestAppContext, button: impl Into<ElementId>) {
    let button = button.into();
    changes(stage);
    stage.with(cx, |window, cx| {
        window.click(button, cx);
        frames(window, cx);
    });
    for edits in changes(stage) {
        made(stage, cx, &edits);
    }
}

/// Types `typed`, which cannot be used, into the box called `id`, and makes
/// `choice`, which takes that box away. Nothing is left of what was typed:
/// not to be asked about, and not in the box when `back` brings it back.
fn goes_with_its_box(
    stage: &Stage,
    cx: &mut TestAppContext,
    (id, typed): (&str, &str),
    choice: &str,
    back: &[&str],
) {
    let unsaved = |stage: &Stage, cx: &mut TestAppContext| {
        stage
            .editor
            .read_with(cx, |editor, _| editor.has_unsaved_text())
    };
    stage.nothing(cx, |window, cx| fill(window, cx, id, typed));
    assert!(unsaved(stage, cx), "{id} holds {typed:?}");
    chooses(stage, cx, ElementId::Name(choice.to_owned().into()));
    assert!(!stage.with(cx, |window, _| there(window, id)), "{choice}");
    assert!(!unsaved(stage, cx), "{choice} leaves {typed:?} of {id}");
    for button in back {
        chooses(stage, cx, ElementId::Name((*button).to_owned().into()));
    }
    stage.with(cx, |window, _| {
        assert_ne!(value(window, id), typed, "{choice}");
        for said in ["problem", "unsaved"] {
            assert!(!there(window, &format!("{id}-{said}")), "{choice}: {said}");
        }
    });
    assert!(!unsaved(stage, cx), "{choice} and back: {id}");
}

/// Close goes through, with nothing asked.
fn closes(stage: &Stage, cx: &mut TestAppContext) {
    changes(stage);
    stage.with(cx, |window, cx| press(window, cx, "workflow-step-close"));
    assert_eq!(stage.reported(), vec![StepEditorEvent::Close]);
}

#[gpui_kit::test]
fn a_wrong_time_goes_when_the_workflow_starts_another_way(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::When);
    let daily = "workflow-step-start-form-daily";
    chooses(&stage, cx, "workflow-step-start-at-a-time");
    let clock = ("workflow-step-clock", "25:00");
    let minutes = "workflow-step-start-form-minutes";
    goes_with_its_box(&stage, cx, clock, minutes, &[daily]);
    let by_hand = "workflow-step-start-by-hand";
    let at_a_time = "workflow-step-start-at-a-time";
    goes_with_its_box(&stage, cx, clock, by_hand, &[at_a_time]);
    // A box that stays keeps what is typed in it: "At" is there every week too.
    stage.nothing(cx, |window, cx| fill(window, cx, clock.0, clock.1));
    chooses(&stage, cx, "workflow-step-start-form-weekly");
    stage.with(cx, |window, _| {
        assert_eq!(value(window, clock.0), clock.1);
        assert!(there(window, "workflow-step-clock-unsaved"));
    });

    let hours = "workflow-step-start-form-hours";
    chooses(&stage, cx, hours);
    let every = ("workflow-step-every", "a few");
    goes_with_its_box(&stage, cx, every, daily, &[hours]);
    // What was typed for hours is not a number of minutes.
    stage.nothing(cx, |window, cx| fill(window, cx, every.0, every.1));
    chooses(&stage, cx, minutes);
    stage.with(cx, |window, _| {
        assert_eq!(value(window, every.0), "30");
        assert!(!there(window, "workflow-step-every-unsaved"));
        assert!(!there(window, "workflow-step-every-problem"));
    });
    let once = "workflow-step-start-form-once";
    chooses(&stage, cx, once);
    let once_at = ("workflow-step-once-at", "soon");
    goes_with_its_box(&stage, cx, once_at, daily, &[once]);
    closes(&stage, cx);

    // How many may wait their turn is asked only where any may.
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::Limits);
    let queue = "workflow-step-overlap-queue";
    chooses(&stage, cx, queue);
    let limit = ("workflow-step-limit-queue", "a few");
    goes_with_its_box(&stage, cx, limit, "workflow-step-overlap-skip", &[queue]);
    closes(&stage, cx);
}

#[gpui_kit::test]
fn a_wrong_length_of_time_goes_when_the_wait_is_until_a_date(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    // Nothing before it that cannot be put back: a wait until a date may not
    // follow such a step.
    let waits = sample::built(vec![
        sample::say("before", "Starting"),
        Step::Wait(WaitStep {
            id: step("pause"),
            wait: WaitFor::Duration { ms: 600_000 },
        }),
    ]);
    let stage = Stage::tall(cx, &waits, of("pause"));
    let (length, until) = (
        "workflow-step-wait-kind-for",
        "workflow-step-wait-kind-until",
    );
    let wait_for = ("workflow-step-wait-for", "a while");
    goes_with_its_box(&stage, cx, wait_for, until, &[length]);
    chooses(&stage, cx, until);
    let wait_until = ("workflow-step-wait-until", "soon");
    goes_with_its_box(&stage, cx, wait_until, length, &[until]);
    // The box for the time of day goes with the one for the date.
    let time = ("workflow-step-at-time", "25:00");
    goes_with_its_box(&stage, cx, time, length, &[until]);
    closes(&stage, cx);
}

#[gpui_kit::test]
fn a_wrong_value_goes_when_the_input_is_given_another_way(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("read"));
    let typed = "workflow-step-how-file-type";
    let file = ("workflow-step-input-file", "a/b");
    for way in ["earlier", "text", "later"] {
        let choice = format!("workflow-step-how-file-{way}");
        goes_with_its_box(&stage, cx, file, &choice, &[typed]);
    }
    // And when the step does something else, which has no such input.
    chooses(&stage, cx, "workflow-step-change-action");
    let change = "workflow-step-change-action";
    let notify = "workflow-step-action-notify.show";
    let read = "workflow-step-action-files.read_text";
    goes_with_its_box(&stage, cx, file, notify, &[change, read]);
    closes(&stage, cx);
}

#[gpui_kit::test]
fn a_wrong_value_goes_when_the_if_checks_something_else(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::pipeline(), of("check"));
    // It looks at a number, and only a number can be compared with that.
    let (more, one_of) = ("workflow-step-compare-more", "workflow-step-compare-one-of");
    let compared = ("workflow-step-compare-value", "a few");
    goes_with_its_box(&stage, cx, compared, one_of, &[more]);

    let add = "workflow-step-one-of-add";
    chooses(&stage, cx, one_of);
    chooses(&stage, cx, add);
    let first = ("workflow-step-one-of-0", "a few");
    goes_with_its_box(&stage, cx, first, more, &[one_of, add]);
    // The value that is taken out takes its wrong words along, and the one
    // that moves into its place is not said to be wrong.
    chooses(&stage, cx, add);
    stage.nothing(cx, |window, cx| fill(window, cx, first.0, first.1));
    chooses(&stage, cx, ("workflow-step-one-of-remove", 0usize));
    stage.with(cx, |window, _| {
        assert_eq!(value(window, first.0), "0");
        assert!(!there(window, "workflow-step-one-of-0-problem"));
        assert!(!there(window, "workflow-step-one-of-1"));
    });
    closes(&stage, cx);
}

#[gpui_kit::test]
fn what_is_typed_for_one_kind_of_answer_goes_with_it(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    let someone = "workflow-step-expiry-someone-else";
    chooses(&stage, cx, someone);
    let expires = ("workflow-step-else-expires", "a while");
    goes_with_its_box(&stage, cx, expires, "workflow-step-expiry-stop", &[someone]);

    // Words nobody pressed Enter for, in a choice, in a detail, and in the
    // one of either that is taken out.
    let [one_of, details, yes_no] = [
        "workflow-step-answer-one-of",
        "workflow-step-answer-details",
        "workflow-step-answer-yes-no",
    ];
    let half = |stage: &Stage, cx: &mut TestAppContext, id: &str| {
        stage.with(cx, |window, cx| type_into(window, cx, id, "Half a thou"));
    };
    let nothing_left = |stage: &Stage, cx: &mut TestAppContext, after: &str| {
        let unsaved = stage
            .editor
            .read_with(cx, |editor, _| editor.has_unsaved_text());
        assert!(!unsaved, "{after}");
    };
    chooses(&stage, cx, one_of);
    half(&stage, cx, "workflow-step-choice-1");
    chooses(&stage, cx, ("workflow-step-choice-remove", 1usize));
    nothing_left(&stage, cx, "a choice taken out");
    half(&stage, cx, "workflow-step-choice-0");
    chooses(&stage, cx, details);
    nothing_left(&stage, cx, "choices to details");
    chooses(&stage, cx, "workflow-step-detail-add");
    half(&stage, cx, "workflow-step-detail-label-1");
    chooses(&stage, cx, ("workflow-step-detail-remove", 1usize));
    nothing_left(&stage, cx, "a detail taken out");
    half(&stage, cx, "workflow-step-detail-label-0");
    chooses(&stage, cx, yes_no);
    nothing_left(&stage, cx, "details to yes or no");
    closes(&stage, cx);
}

#[gpui_kit::test]
fn close_right_after_a_choice_waits_for_it_and_asks_nothing(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::When);
    chooses(&stage, cx, "workflow-step-start-at-a-time");
    stage.nothing(cx, |window, cx| {
        fill(window, cx, "workflow-step-clock", "25:00");
    });
    // The page has not answered the choice yet when Close is pressed.
    let edits = stage.asked(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-minutes");
    });
    stage.with(cx, |window, cx| press(window, cx, "workflow-step-close"));
    assert_eq!(stage.reported(), Vec::new());
    assert!(stage.with(cx, |window, _| there(window, "workflow-step-closing")));
    made(&stage, cx, &edits);
    assert_eq!(stage.reported(), vec![StepEditorEvent::Close]);

    // A choice that was not made leaves the box, and what was typed in it.
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::When);
    chooses(&stage, cx, "workflow-step-start-at-a-time");
    stage.nothing(cx, |window, cx| {
        fill(window, cx, "workflow-step-clock", "25:00");
    });
    stage.asked(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-minutes");
    });
    no(&stage, cx, "Not now.");
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-clock"), "25:00");
        assert!(there(window, "workflow-step-clock-unsaved"));
    });
}

#[gpui_kit::test]
fn changing_what_a_step_does_keeps_what_still_fits(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("mv"));
    stage.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-actions"));
        press(window, cx, "workflow-step-change-action");
        // Every action a person may pick, by its title and what it does, and
        // none that only puts another back.
        for action in sovra_core::workflows::pickable_actions() {
            let row = label(
                window,
                &format!("workflow-step-action-{}", action.action.name()),
            );
            assert_eq!(row, format!("{}. {}", action.title, action.description));
        }
        assert!(!there(window, "workflow-step-action-files.move_back"));
        // The other kinds of step are for a new step only.
        assert!(!there(window, "workflow-step-new-wait"));

        // The list is long enough to search.
        type_into(window, cx, "workflow-step-action-search", "note");
        frames(window, cx);
        assert!(there(window, "workflow-step-action-note.save"));
        assert!(!there(window, "workflow-step-action-files.copy"));
        type_into(window, cx, "workflow-step-action-search", "copy");
        frames(window, cx);
        assert!(!there(window, "workflow-step-action-note.save"));
    });
    assert_eq!(stage.reported(), Vec::new());
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-action-files.copy");
    });
    let kept = sample::act(
        "mv",
        BuiltinAction::FilesCopy,
        &[
            ("file", text("invoice.pdf")),
            ("from", text(INBOX)),
            ("into", text(PAID)),
            ("name", blank("Name of the copy?")),
        ],
    );
    assert_eq!(edits, replaced(kept));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-notice"),
            "Kept what still fits: File, Folder to copy from, Folder to copy into. Every other \
             part is blank for you to fill in."
        );
        assert!(!there(window, "workflow-step-actions"));
        assert_eq!(
            label(window, "workflow-step-blanks"),
            "Still to fill in: Name of the copy."
        );
        assert_eq!(
            label(window, "workflow-step-sentence"),
            stage.sentence("mv")
        );
    });

    // An action that shares nothing keeps nothing, and says so.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-change-action");
        press(window, cx, "workflow-step-action-notify.show");
    });
    assert_eq!(
        edits,
        replaced(sample::act(
            "mv",
            BuiltinAction::NotifyShow,
            &[("title", blank("Title?")), ("text", blank("Message?"))],
        ))
    );
    stage.with(cx, |window, _| {
        assert!(label(window, "workflow-step-notice").starts_with("Nothing this step was given"));
    });
}

#[gpui_kit::test]
fn a_new_step_is_chosen_from_one_list_and_then_filled_in(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let pipeline = sample::pipeline();
    let slot = Slot::new(SequenceRef::Top, 2);
    let stage = Stage::tall(cx, &pipeline, EditorSubject::NewStep(slot.clone()));
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-title"), "New step");
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "What should this step do?"
        );
        for kind in ["ask", "if", "wait", "stop"] {
            assert!(there(window, &format!("workflow-step-new-{kind}")));
        }
    });
    // What is called by the words that were typed comes before what only
    // mentions them: moving a file "asks" first too.
    stage.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-action-search", "ask");
        frames(window, cx);
        let top = |id: &str| window.find(id.to_owned()).bounds().top();
        assert!(top("workflow-step-new-ask") < top("workflow-step-action-files.move"));
        type_into(window, cx, "workflow-step-action-search", "");
        frames(window, cx);
    });

    // An action: its inputs start as blanks for the person to fill in.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-action-chat.say");
    });
    let added = sample::act(
        "say-something-in-the-chat",
        BuiltinAction::ChatSay,
        &[("text", blank("What to say?"))],
    );
    assert_eq!(
        edits,
        vec![Edit::AddStep {
            at: slot.clone(),
            step: added.clone()
        }]
    );
    assert_eq!(stage.definition().steps[2], added);
    // The editor goes on to the step it added.
    stage.with(cx, |window, cx| {
        assert_eq!(
            stage.editor.read(cx).subject(),
            Some(&of("say-something-in-the-chat"))
        );
        assert_eq!(label(window, "workflow-step-title"), "Step 3");
        assert!(there(window, "workflow-step-part-text"));
    });

    // The other kinds.
    for (kind, is) in [
        ("ask", "ask"),
        ("if", "if"),
        ("wait", "wait"),
        ("stop", "stop"),
    ] {
        let stage = Stage::tall(cx, &pipeline, EditorSubject::NewStep(slot.clone()));
        let edits = stage.change(cx, |window, cx| {
            press(window, cx, &format!("workflow-step-new-{kind}"));
        });
        let [Edit::AddStep { at, step: added }] = edits.as_slice() else {
            panic!("{edits:?}");
        };
        assert_eq!(at, &slot);
        assert_eq!(added.id(), &step(is));
        match (kind, added) {
            ("ask", Step::AskMeFirst(asked)) => {
                assert_eq!(asked.answer, AskKind::Approval);
                assert_eq!(asked.who, vec![Who::Me]);
                assert_eq!(asked.on_expiry, OnExpiry::Refuse);
            }
            // It looks at the nearest thing an earlier step gives back.
            ("if", Step::If(inner)) => {
                assert_eq!(inner.left.step, step("read"));
                assert_eq!(inner.test, Comparison::IsEmpty);
            }
            ("wait", Step::Wait(wait)) => {
                assert_eq!(wait.wait, WaitFor::Duration { ms: 60_000 });
            }
            ("stop", Step::Stop(_)) => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(
            stage
                .editor
                .read_with(cx, |editor, _| editor.subject().cloned()),
            Some(of(is))
        );
    }

    // An If with nothing before it to look at is not added, and says why.
    let first = Slot::new(SequenceRef::Top, 0);
    let stage = Stage::tall(cx, &pipeline, EditorSubject::NewStep(first));
    stage.nothing(cx, |window, cx| press(window, cx, "workflow-step-new-if"));
    stage.with(cx, |window, _| {
        assert!(
            label(window, "workflow-step-action-problem")
                .starts_with("An If looks at what an earlier step found")
        );
    });
}

// ---------------------------------------------------------------------------
// Ask me first
// ---------------------------------------------------------------------------

fn question(change: impl FnOnce(&mut AskStep)) -> AskStep {
    let mut asked = AskStep {
        id: step("quest"),
        question: Template::plain("Carry on?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    };
    change(&mut asked);
    asked
}

#[gpui_kit::test]
fn a_question_reports_its_words_and_its_kind_of_answer(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    let mut now = question(|_| {});
    let mut expect = |stage: &Stage, edits: Vec<Edit>, change: &dyn Fn(&mut AskStep)| {
        change(&mut now);
        assert_eq!(edits, replaced(Step::AskMeFirst(now.clone())));
        assert_eq!(stage.found("quest"), Step::AskMeFirst(now.clone()));
    };

    let edits = stage.change(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-question-words-0"), "Carry on?");
        fill(
            window,
            cx,
            "workflow-step-question-words-0",
            "Shall I go on?",
        );
    });
    expect(&stage, edits, &|asked| {
        asked.question = Template::plain("Shall I go on?");
    });
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            stage.sentence("quest")
        );
    });

    // An earlier result can go into the question.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-question-add");
        // Nothing before it gives anything back.
        assert!(there(window, "workflow-step-sources-none"));
        press(window, cx, "workflow-step-question-add");
        fill(window, cx, "workflow-step-question-words-0", "Go on?");
    });
    expect(&stage, edits, &|asked| {
        asked.question = Template::plain("Go on?");
    });

    // One of these.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-one-of");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Choice {
            options: vec!["First choice".to_owned(), "Second choice".to_owned()],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-choice-0", "Yes please");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Choice {
            options: vec!["Yes please".to_owned(), "Second choice".to_owned()],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-choice-add");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Choice {
            options: vec![
                "Yes please".to_owned(),
                "Second choice".to_owned(),
                "Choice 3".to_owned(),
            ],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        window.click(("workflow-step-choice-remove", 1usize), cx);
        frames(window, cx);
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Choice {
            options: vec!["Yes please".to_owned(), "Choice 3".to_owned()],
        };
    });
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-choice-1"), "Choice 3");
        assert!(!there(window, "workflow-step-choice-2"));
    });

    // A few details.
    let detail = |name: &str, label: &str, kind| FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    };
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-details");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![detail("detail_1", "Detail 1", FieldKind::Text)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        fill(
            window,
            cx,
            "workflow-step-detail-label-0",
            "How much was it?",
        );
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![detail(
                "how_much_was_it",
                "How much was it?",
                FieldKind::Text,
            )],
        };
    });
    // Nobody is asked for the name an answer is saved under, and it stays
    // when the words change.
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-detail-name-0"));
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-detail-label-0", "The amount");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![detail("how_much_was_it", "The amount", FieldKind::Text)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-detail-kind-0-number");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![detail("how_much_was_it", "The amount", FieldKind::Number)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-detail-add");
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![
                detail("how_much_was_it", "The amount", FieldKind::Number),
                detail("detail_2", "Detail 2", FieldKind::Text),
            ],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        window.click(("workflow-step-detail-remove", 0usize), cx);
        frames(window, cx);
    });
    expect(&stage, edits, &|asked| {
        asked.answer = AskKind::Form {
            fields: vec![detail("detail_2", "Detail 2", FieldKind::Text)],
        };
    });
    // Back to yes or no, and pressing what it already is changes nothing.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-yes-no");
    });
    expect(&stage, edits, &|asked| asked.answer = AskKind::Approval);
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-answer-yes-no");
    });
}

#[gpui_kit::test]
fn a_detail_is_asked_for_in_the_persons_words_and_later_steps_say_them(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    chooses(&stage, cx, "workflow-step-answer-details");
    chooses(&stage, cx, "workflow-step-detail-add");
    let names = |stage: &Stage| {
        let Step::AskMeFirst(asked) = stage.found("quest") else {
            panic!("a question");
        };
        let AskKind::Form { fields } = asked.answer else {
            panic!("it asks for details");
        };
        fields
            .into_iter()
            .map(|field| field.name)
            .collect::<Vec<_>>()
    };
    // Two that are asked for in the same words, in an alphabet with no a to z,
    // and the first of them again in one that has them.
    for (at, words) in [(0, "谁拿着它们"), (1, "谁拿着它们"), (0, "Who has them")] {
        let id = format!("workflow-step-detail-label-{at}");
        stage.change(cx, |window, cx| fill(window, cx, &id, words));
    }
    assert_eq!(names(&stage), ["detail_1", "detail_2"]);
    // Nothing on the page is a name, a rule for one, or a word for programs.
    stage.with(cx, |window, _| {
        for at in 0..2 {
            assert!(!there(window, &format!("workflow-step-detail-name-{at}")));
            let id = format!("workflow-step-detail-label-{at}");
            assert!(!there(window, &format!("{id}-help")));
            assert!(!there(window, &format!("{id}-problem")));
        }
    });
    // A later step is offered the person's words.
    stage.show(cx, of("after"));
    stage.with(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-earlier");
        assert_eq!(
            label(window, &source_id(&from("quest", "detail_1"))),
            "the answer to \"Who has them\" from step 2"
        );
    });
    chooses(
        &stage,
        cx,
        ElementId::Name(source_id(&from("quest", "detail_1")).into()),
    );
    // New words for it reach the step that uses it.
    stage.show(cx, of("quest"));
    stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-detail-label-0", "Who took them");
    });
    assert!(
        stage.sentence("after").contains("Who took them"),
        "{}",
        stage.sentence("after")
    );
}

#[gpui_kit::test]
fn a_question_reports_who_answers_how_long_it_waits_and_what_then(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    let mut now = question(|_| {});
    let mut expect = |stage: &Stage, edits: Vec<Edit>, change: &dyn Fn(&mut AskStep)| {
        change(&mut now);
        assert_eq!(edits, replaced(Step::AskMeFirst(now.clone())));
        assert_eq!(stage.found("quest"), Step::AskMeFirst(now.clone()));
    };
    let person = |name: &str| Who::Person {
        name: name.to_owned(),
    };

    // Someone named, with what a name does and does not prove said plainly.
    let edits = stage.change(cx, |window, cx| {
        assert!(!there(window, "workflow-step-who-name"));
        press(window, cx, "workflow-step-who-someone");
    });
    expect(&stage, edits, &|asked| asked.who = vec![person("")]);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-who-name-help"),
            "Sovra goes by the name written here. It does not yet check that the person \
             answering is really them."
        );
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-who-name", "Sam");
    });
    expect(&stage, edits, &|asked| asked.who = vec![person("Sam")]);
    let edits = stage.change(cx, |window, cx| press(window, cx, "workflow-step-who-me"));
    expect(&stage, edits, &|asked| asked.who = vec![Who::Me]);

    // How long: a number and its unit.
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-expires"), "10");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-expires", "20");
    });
    expect(&stage, edits, &|asked| asked.expires_after_ms = 20 * 60_000);
    stage.rejects(
        cx,
        "workflow-step-expires",
        "a while",
        "Type a whole number, such as 10.",
    );
    stage.settles(cx, "workflow-step-expires", "20");
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-expires-unit-hours");
    });
    expect(&stage, edits, &|asked| {
        asked.expires_after_ms = 20 * 3_600_000;
    });

    // What happens when nobody answers. Stopping is where it starts.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-expiry-carry-on");
    });
    expect(&stage, edits, &|asked| asked.on_expiry = OnExpiry::Skip);
    let edits = stage.change(cx, |window, cx| {
        assert!(!there(window, "workflow-step-else-name"));
        press(window, cx, "workflow-step-expiry-someone-else");
    });
    expect(&stage, edits, &|asked| {
        asked.on_expiry = OnExpiry::AskSomeoneElse {
            who: vec![person("")],
            expires_after_ms: 20 * 3_600_000,
        };
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-else-name", "Alex");
    });
    expect(&stage, edits, &|asked| {
        asked.on_expiry = OnExpiry::AskSomeoneElse {
            who: vec![person("Alex")],
            expires_after_ms: 20 * 3_600_000,
        };
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-else-expires", "1");
    });
    expect(&stage, edits, &|asked| {
        asked.on_expiry = OnExpiry::AskSomeoneElse {
            who: vec![person("Alex")],
            expires_after_ms: 3_600_000,
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-expiry-stop");
    });
    expect(&stage, edits, &|asked| asked.on_expiry = OnExpiry::Refuse);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            stage.sentence("quest")
        );
    });
}

#[gpui_kit::test]
fn a_question_before_a_step_that_cannot_be_undone_stays_yes_or_no(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    // In the family, `sure` stands directly before a move that replaces.
    let stage = Stage::tall(cx, &sample::family(), of("sure"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-answer-locked"),
            "The answer is yes or no. The next step cannot be undone, so it needs a question \
             that can only be answered yes or no."
        );
        for kind in ["yes-no", "one-of", "details"] {
            assert!(!there(window, &format!("workflow-step-answer-{kind}")));
        }
        // Silence can stop the workflow or go to someone else, never carry on.
        assert!(there(window, "workflow-step-expiry-stop"));
        assert!(there(window, "workflow-step-expiry-someone-else"));
        assert!(!there(window, "workflow-step-expiry-carry-on"));
        assert!(
            label(window, "workflow-step-expiry-locked")
                .starts_with("The next step cannot be undone")
        );
    });
    // A question anywhere else has every kind of answer.
    let stage = Stage::tall(cx, &sample::with_a_question(), of("quest"));
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-answer-locked"));
        assert!(there(window, "workflow-step-answer-one-of"));
        assert!(there(window, "workflow-step-expiry-carry-on"));
    });
}

// ---------------------------------------------------------------------------
// If, Wait and Stop
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn an_if_reports_what_it_looks_at_and_what_it_checks(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::pipeline(), of("check"));
    let mut now = match stage.found("check") {
        Step::If(inner) => inner,
        other => panic!("{other:?}"),
    };
    let mut expect = |stage: &Stage, edits: Vec<Edit>, change: &dyn Fn(&mut IfStep)| {
        change(&mut now);
        assert_eq!(edits, replaced(Step::If(now.clone())));
        assert_eq!(stage.found("check"), Step::If(now.clone()));
    };
    let number = |count| Input::Value(Value::number(count));
    let offers = |window: &Window| -> Vec<&'static str> {
        ["is", "contains", "more", "empty", "one-of"]
            .into_iter()
            .filter(|key| there(window, &format!("workflow-step-compare-{key}")))
            .collect()
    };

    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-look-at"),
            "It looks at the number of files from step 1."
        );
        // A number is, is more than, or is one of.
        assert_eq!(offers(window), ["is", "more", "one-of"]);
        assert_eq!(value(window, "workflow-step-compare-value"), "3");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-compare-value", "5");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::IsMoreThan { value: number(5) }
    });
    stage.rejects(
        cx,
        "workflow-step-compare-value",
        "lots",
        "Type a number, such as 300 or 12.5.",
    );
    stage.settles(cx, "workflow-step-compare-value", "5");
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-is");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::Equals { value: number(5) }
    });

    // One of several values, added, changed and taken away.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-one-of");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::IsOneOf {
            values: vec![Value::number(5)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-one-of-add");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::IsOneOf {
            values: vec![Value::number(5), Value::number(0)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-one-of-1", "7");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::IsOneOf {
            values: vec![Value::number(5), Value::number(7)],
        };
    });
    let edits = stage.change(cx, |window, cx| {
        window.click(("workflow-step-one-of-remove", 0usize), cx);
        frames(window, cx);
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::IsOneOf {
            values: vec![Value::number(7)],
        };
    });

    // Looking at text instead: a check that no longer fits becomes "is
    // empty", and the checks offered are the ones text can have.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-look-choose");
        press(window, cx, &source_id(&from("read", "text")));
    });
    expect(&stage, edits, &|step| {
        step.left = from("read", "text");
        step.test = Comparison::IsEmpty;
    });
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-look-at"),
            "It looks at the text from step 2."
        );
        assert_eq!(offers(window), ["is", "contains", "empty", "one-of"]);
        assert!(!there(window, "workflow-step-compare-value"));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-contains");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::Contains {
            value: blank("Compare it with what?"),
        };
    });
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-compare-other"),
            "Still blank. Compare it with what?"
        );
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-compare-value", "urgent");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::Contains {
            value: text("urgent"),
        };
    });
    assert_eq!(
        stage.sentence("check"),
        "If [the text from step 2] contains \"urgent\":"
    );

    // A yes or no is compared with yes or no, by pressing one.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-look-choose");
        press(window, cx, &source_id(&from("read", "shortened")));
    });
    expect(&stage, edits, &|step| {
        step.left = from("read", "shortened");
        step.test = Comparison::IsEmpty;
    });
    stage.with(cx, |window, _| assert_eq!(offers(window), ["is"]));
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-is");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::Equals {
            value: blank("Compare it with what?"),
        };
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-compare-yes-no-no");
    });
    expect(&stage, edits, &|step| {
        step.test = Comparison::Equals {
            value: Input::Value(Value::YesNo(false)),
        };
    });
    // The steps under it were never touched.
    assert_eq!(now.then.len(), 1);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            stage.sentence("check")
        );
    });
}

/// Opens the calendar beside the box called `id` and presses `day`.
fn choose_a_day(window: &mut Window, cx: &mut App, id: &str, day: &str) {
    press(window, cx, &format!("{id}-day"));
    // The calendar opens on the month of the date there is, and a day carries
    // the row it stands in.
    for _ in 0..2 {
        let cell = (0..6)
            .map(|row| format!("calendar-{day}-0-{row}"))
            .find(|cell| there(window, cell));
        if let Some(cell) = cell {
            press(window, cx, &cell);
            return;
        }
        press(window, cx, "calendar-next");
    }
    panic!("{day} is on the calendar");
}

#[gpui_kit::test]
fn a_date_no_run_can_wait_for_is_put_right_with_one_press(cx: &mut TestAppContext) {
    const DAY: u64 = 86_400_000;
    let _runtime = start(cx, 100, ThemeMode::Light);
    let mut waits = sample::built(vec![sample::say("before", "Starting")]);
    let until = |at_most_ms| WaitStep {
        id: step("pause"),
        wait: WaitFor::Until {
            at: at("2026-12-29T18:00"),
            at_most_ms,
        },
    };
    // A minute of its own, as a step kept it before.
    waits.steps.push(Step::Wait(until(60_000)));
    let stage = Stage::tall(cx, &waits, of("pause"));
    let look = |stage: &Stage, cx: &mut TestAppContext| {
        let definition = stage.definition();
        let mut report = check(&definition, &sample::catalogue());
        let zone = LocalZone::utc();
        report.findings.extend(sovra_core::workflows::date_findings(
            &definition,
            now(),
            &zone,
        ));
        stage.give(cx, |editor, cx| {
            editor.set_workflow(&definition, &report, cx);
        });
    };
    look(&stage, cx);
    stage.with(cx, |window, _| {
        // A limit of its own is shown, so that it can be changed.
        assert_eq!(value(window, "workflow-step-wait-limit"), "1");
        assert!(
            label(window, "workflow-step-finding-0")
                .contains("Step 2 waits until 29 December 2026 at 18:00, which is 4 days"),
            "{}",
            label(window, "workflow-step-finding-0")
        );
        let more = window.find("workflow-step-finding-0-go-0");
        assert_eq!(more.label(), Some("Give a run 5 days"));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-finding-0-go-0");
    });
    let mut limits = Limits::starter();
    limits.run_time_ms = 5 * DAY;
    assert_eq!(
        edits,
        [
            Edit::SetLimits { limits },
            Edit::ReplaceStep {
                step: step("pause"),
                with: Step::Wait(until(5 * DAY)),
            }
        ]
    );
    look(&stage, cx);
    stage.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-finding-0"));
        assert!(!there(window, "workflow-step-wait-limit"));
    });
    // Another limit on a run takes the wait along.
    stage.show(cx, EditorSubject::Limits);
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-limit-run-time", "6");
    });
    limits.run_time_ms = 6 * DAY;
    assert_eq!(edits[0], Edit::SetLimits { limits });
    assert_eq!(stage.found("pause"), Step::Wait(until(6 * DAY)));
}

#[gpui_kit::test]
fn a_wait_and_a_stop_report_every_change(cx: &mut TestAppContext) {
    const HOUR: u64 = 3_600_000;
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let waits = sample::built(vec![
        sample::say("before", "Starting"),
        Step::Wait(WaitStep {
            id: step("pause"),
            wait: WaitFor::Duration { ms: 600_000 },
        }),
        Step::Stop(StopStep {
            id: step("end"),
            message: Template::plain("All done"),
        }),
        sample::say("after", "Never said"),
    ]);
    let stage = Stage::tall(cx, &waits, of("pause"));
    let waited = |wait| {
        replaced(Step::Wait(WaitStep {
            id: step("pause"),
            wait,
        }))
    };

    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-wait-for"), "10");
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-wait-for", "3");
    });
    assert_eq!(edits, waited(WaitFor::Duration { ms: 180_000 }));
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-wait-for-unit-hours");
    });
    assert_eq!(edits, waited(WaitFor::Duration { ms: 3 * HOUR }));

    // Until a date and time, on the person's own clock: it starts a day from
    // now, and waits as long as a run may take. The length it had would end
    // before the day comes, so it asks for no other.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-wait-kind-until");
    });
    assert_eq!(
        edits,
        waited(WaitFor::Until {
            at: at("2026-12-26T10:00"),
            at_most_ms: 24 * HOUR
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            value(window, "workflow-step-wait-until"),
            "26 December 2026 at 10:00"
        );
        assert_eq!(value(window, "workflow-step-at-time"), "10:00");
        assert!(!there(window, "workflow-step-wait-limit"));
        assert!(label(window, "workflow-step-wait-until-help").contains("Times are in"));
    });
    // Typed the way it is said: 5 January is the next one there is.
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-wait-until", "5 Jan 2:30pm");
    });
    assert_eq!(
        edits,
        waited(WaitFor::Until {
            at: at("2027-01-05T14:30"),
            at_most_ms: 24 * HOUR
        })
    );
    for (typed, why) in [
        (
            "after the holidays",
            "Write the date and the time, like \"8 Dec 9:00\", \"tomorrow 9am\" or \
             \"2026-12-08 09:00\".",
        ),
        ("8 Jan", "Add the time of day too, like \"8 Dec 9:00\"."),
        ("2027-02-30 09:00", "That is not a date Sovra can use."),
    ] {
        stage.rejects(cx, "workflow-step-wait-until", typed, why);
    }
    // A day that is chosen after it takes the place of what was typed, and
    // keeps the time. A time keeps the day.
    let edits = stage.change(cx, |window, cx| {
        choose_a_day(window, cx, "workflow-step-wait-until", "2027-01-08");
    });
    assert_eq!(
        edits,
        waited(WaitFor::Until {
            at: at("2027-01-08T14:30"),
            at_most_ms: 24 * HOUR
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            value(window, "workflow-step-wait-until"),
            "8 January 2027 at 14:30"
        );
        assert!(!there(window, "workflow-step-wait-until-problem"));
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-at-time", "9am");
    });
    assert_eq!(
        edits,
        waited(WaitFor::Until {
            at: at("2027-01-08T09:00"),
            at_most_ms: 24 * HOUR
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-at-time"), "9:00");
        assert_eq!(
            value(window, "workflow-step-wait-until"),
            "8 January 2027 at 9:00"
        );
    });
    // Back to a length of time, it is one a new wait has.
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-wait-kind-for");
    });
    assert_eq!(edits, waited(WaitFor::Duration { ms: 60_000 }));
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-sentence"), "Wait 1 minute.");
    });

    // A Stop says something, in words that can hold earlier results.
    stage.show(cx, of("end"));
    let edits = stage.change(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-message-words-0"), "All done");
        fill(
            window,
            cx,
            "workflow-step-message-words-0",
            "Finished for today",
        );
    });
    assert_eq!(
        edits,
        replaced(Step::Stop(StopStep {
            id: step("end"),
            message: Template::plain("Finished for today"),
        }))
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "Stop and say: \"Finished for today\"."
        );
    });
}

// ---------------------------------------------------------------------------
// When, limits, and a step's own name
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_start_reports_every_form_and_says_its_next_time(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::When);
    let starts = |cadence| {
        vec![Edit::SetWhen {
            when: When::AtATime { cadence },
        }]
    };
    let next = |written: &str| {
        let clock = written.split_once('T').unwrap().1;
        // "9:00", as every other sentence says it.
        let clock = clock.strip_prefix('0').unwrap_or(clock);
        format!(
            "The next time is {} at {clock}.",
            LocalZone::utc().day_words(at(written))
        )
    };
    let when_line = |stage: &Stage| {
        sentences(&stage.definition(), &sample::catalogue(), &LocalZone::utc())[0]
            .text
            .clone()
    };

    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-title"),
            "What starts this workflow"
        );
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "When: I press Run."
        );
        assert!(!there(window, "workflow-step-start-form-daily"));
        assert!(!there(window, "workflow-step-next-start"));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-at-a-time");
    });
    assert_eq!(edits, starts(StartTime::Daily { hour: 9, minute: 0 }));
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-sentence"), when_line(&stage));
        assert_eq!(value(window, "workflow-step-clock"), "9:00");
        // It is ten in the morning, so nine is tomorrow.
        assert_eq!(
            label(window, "workflow-step-next-start"),
            next("2026-12-26T09:00")
        );
        assert!(label(window, "workflow-step-clock-help").contains("Times are in"));
    });
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-clock", "14:30");
    });
    assert_eq!(
        edits,
        starts(StartTime::Daily {
            hour: 14,
            minute: 30
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-next-start"),
            next("2026-12-25T14:30")
        );
    });
    stage.rejects(
        cx,
        "workflow-step-clock",
        "25:00",
        "Type a time on the clock, such as 9:00 or 14:30.",
    );
    stage.settles(cx, "workflow-step-clock", "14:30");

    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-weekdays");
    });
    assert_eq!(
        edits,
        starts(StartTime::Weekdays {
            hour: 14,
            minute: 30
        })
    );
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-weekly");
    });
    assert_eq!(
        edits,
        starts(StartTime::Weekly {
            weekday: StartDay::Monday,
            hour: 14,
            minute: 30
        })
    );
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-day-friday");
    });
    assert_eq!(
        edits,
        starts(StartTime::Weekly {
            weekday: StartDay::Friday,
            hour: 14,
            minute: 30
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-step-sentence"), when_line(&stage));
        // 25 December 2026 is a Friday.
        assert_eq!(
            label(window, "workflow-step-next-start"),
            next("2026-12-25T14:30")
        );
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-hours");
    });
    assert_eq!(edits, starts(StartTime::EveryHours { hours: 1 }));
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-every", "4");
    });
    assert_eq!(edits, starts(StartTime::EveryHours { hours: 4 }));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-next-start"),
            next("2026-12-25T14:00")
        );
    });
    stage.rejects(
        cx,
        "workflow-step-every",
        "0",
        "That start time cannot be used: it must repeat at least an hour apart.",
    );
    stage.settles(cx, "workflow-step-every", "4");
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-minutes");
    });
    assert_eq!(edits, starts(StartTime::EveryMinutes { minutes: 30 }));
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-form-once");
    });
    assert_eq!(
        edits,
        starts(StartTime::OnceAt {
            at: ClockTime::parse("2026-12-26T09:00").unwrap()
        })
    );
    let edits = stage.change(cx, |window, cx| {
        assert_eq!(
            value(window, "workflow-step-once-at"),
            "26 December 2026 at 9:00"
        );
        fill(window, cx, "workflow-step-once-at", "2027-01-05 08:15");
    });
    assert_eq!(
        edits,
        starts(StartTime::OnceAt {
            at: ClockTime::parse("2027-01-05T08:15").unwrap()
        })
    );
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-next-start"),
            next("2027-01-05T08:15")
        );
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-start-by-hand");
    });
    assert_eq!(edits, vec![Edit::SetWhen { when: When::ByHand }]);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "When: I press Run."
        );
        assert!(!there(window, "workflow-step-clock"));
    });
}

#[gpui_kit::test]
fn the_limits_are_under_more_with_what_each_protects(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::When);
    let mut limits = Limits::starter();
    let mut expect = |stage: &Stage, edits: Vec<Edit>, change: &dyn Fn(&mut Limits)| {
        change(&mut limits);
        assert_eq!(edits, vec![Edit::SetLimits { limits }]);
        assert_eq!(stage.definition().limits, limits);
    };

    stage.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-limits"));
        press(window, cx, "workflow-step-more");
        assert!(there(window, "workflow-step-limits"));
        // Each has its label, what it protects against, and where it starts.
        assert_eq!(value(window, "workflow-step-limit-steps"), "20");
        assert!(
            label(window, "workflow-step-limit-steps-help")
                .ends_with("A new workflow starts with 20.")
        );
        assert_eq!(value(window, "workflow-step-limit-step-time"), "1");
        assert!(
            label(window, "workflow-step-limit-step-time-help")
                .ends_with("A new workflow starts with 1 minute.")
        );
        assert_eq!(value(window, "workflow-step-limit-run-time"), "1");
        assert!(
            label(window, "workflow-step-limit-run-time-help")
                .ends_with("A new workflow starts with 1 day.")
        );
        assert!(label(window, "workflow-step-limits-help").contains("Raising a limit"));
        // How many may wait is only asked where runs wait their turn.
        assert!(!there(window, "workflow-step-limit-queue"));
    });
    assert_eq!(stage.reported(), Vec::new());

    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-limit-steps", "40");
    });
    expect(&stage, edits, &|limits| limits.max_steps = 40);
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-limit-step-time", "5");
    });
    expect(&stage, edits, &|limits| limits.step_time_ms = 300_000);
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-limit-run-time", "2");
    });
    expect(&stage, edits, &|limits| limits.run_time_ms = 2 * 86_400_000);
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-limit-run-time-unit-hours");
    });
    expect(&stage, edits, &|limits| limits.run_time_ms = 7_200_000);
    for (key, typed, change) in [
        (
            "tries",
            "5",
            (|limits| limits.tries_per_step = 5) as fn(&mut Limits),
        ),
        ("runs-per-day", "100", |limits| limits.runs_per_day = 100),
        ("calls-per-action", "20", |limits| {
            limits.budgets.calls_per_action = 20;
        }),
        ("sends", "1", |limits| limits.budgets.sends_per_run = 1),
    ] {
        let edits = stage.change(cx, |window, cx| {
            fill(window, cx, &format!("workflow-step-limit-{key}"), typed);
        });
        expect(&stage, edits, &change);
    }
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-overlap-queue");
    });
    expect(&stage, edits, &|limits| limits.overlap = Overlap::Queue);
    let edits = stage.change(cx, |window, cx| {
        assert_eq!(value(window, "workflow-step-limit-queue"), "5");
        fill(window, cx, "workflow-step-limit-queue", "8");
    });
    expect(&stage, edits, &|limits| limits.queue_at_most = 8);
    stage.rejects(
        cx,
        "workflow-step-limit-steps",
        "plenty",
        "Type a whole number, such as 10.",
    );
    stage.settles(cx, "workflow-step-limit-steps", "40");

    // Asked for the limits, the editor opens with them showing.
    let stage = Stage::tall(cx, &sample::with_a_question(), EditorSubject::Limits);
    stage.with(cx, |window, _| {
        assert!(there(window, "workflow-step-limits"));
    });
}

#[gpui_kit::test]
fn a_step_takes_a_name_and_a_note_and_is_removed(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let stage = Stage::tall(cx, &sample::with_a_question(), of("before"));
    let before = || step("before");
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-label", "Say hello");
    });
    assert_eq!(
        edits,
        vec![Edit::SetLabel {
            step: before(),
            label: "Say hello".to_owned()
        }]
    );
    let edits = stage.change(cx, |window, cx| {
        fill(window, cx, "workflow-step-note", "Only on weekdays");
    });
    assert_eq!(
        edits,
        vec![Edit::SetNote {
            step: before(),
            note: "Only on weekdays".to_owned()
        }]
    );
    assert_eq!(stage.definition().editor.labels[&before()], "Say hello");
    assert_eq!(
        stage.definition().editor.notes[&before()],
        "Only on weekdays"
    );
    let edits = stage.change(cx, |window, cx| fill(window, cx, "workflow-step-label", ""));
    assert_eq!(edits, vec![Edit::ClearLabel { step: before() }]);
    let edits = stage.change(cx, |window, cx| fill(window, cx, "workflow-step-note", ""));
    assert_eq!(edits, vec![Edit::ClearNote { step: before() }]);
    assert!(stage.definition().editor.is_empty());

    let edits = stage.change(cx, |window, cx| press(window, cx, "workflow-step-remove"));
    assert_eq!(edits, vec![Edit::RemoveStep { step: before() }]);
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-sentence"),
            "This step is no longer in the workflow."
        );
        assert!(!there(window, "workflow-step-remove"));
    });

    // An If with steps under it asks once, and says how many go with it.
    let stage = Stage::tall(cx, &sample::family(), of("check"));
    stage.nothing(cx, |window, cx| {
        press(window, cx, "workflow-step-remove");
        assert_eq!(
            label(window, "workflow-step-remove-question"),
            "Remove this step and the 3 steps inside it?"
        );
        press(window, cx, "workflow-step-remove-no");
        assert!(!there(window, "workflow-step-remove-question"));
    });
    let edits = stage.change(cx, |window, cx| {
        press(window, cx, "workflow-step-remove");
        press(window, cx, "workflow-step-remove-yes");
    });
    assert_eq!(
        edits,
        vec![Edit::RemoveStep {
            step: step("check")
        }]
    );
    assert_eq!(stage.definition().outline().len(), 4);
}

// ---------------------------------------------------------------------------
// Every size, both themes, the keyboard alone
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_editor_fits_every_size_in_both_themes_and_every_control_is_reached(cx: &mut TestAppContext) {
    let family = sample::family();
    let pages: [(EditorSubject, &[&str]); 4] = [
        (
            of("read"),
            &[
                "workflow-step-close",
                "workflow-step-change-action",
                "workflow-step-how-file-type",
                "workflow-step-how-file-earlier",
                "workflow-step-how-file-text",
                "workflow-step-how-file-later",
                "workflow-step-input-file",
                "workflow-step-choose-folder",
                "workflow-step-later-folder",
                "workflow-step-label",
                "workflow-step-note",
                "workflow-step-remove",
            ],
        ),
        (
            of("sure"),
            &[
                "workflow-step-question-words-0",
                "workflow-step-question-add",
                "workflow-step-who-me",
                "workflow-step-who-someone",
                "workflow-step-expires",
                "workflow-step-expires-unit-seconds",
                "workflow-step-expires-unit-days",
                "workflow-step-expiry-stop",
                "workflow-step-expiry-someone-else",
            ],
        ),
        (
            of("check"),
            &[
                "workflow-step-look-choose",
                "workflow-step-compare-is",
                "workflow-step-compare-more",
                "workflow-step-compare-one-of",
                "workflow-step-compare-value",
            ],
        ),
        (
            EditorSubject::Limits,
            &[
                "workflow-step-start-by-hand",
                "workflow-step-start-at-a-time",
                "workflow-step-more",
                "workflow-step-limit-steps",
                "workflow-step-limit-run-time",
                "workflow-step-limit-run-time-unit-hours",
                "workflow-step-overlap-skip",
                "workflow-step-overlap-queue",
                "workflow-step-limit-sends",
            ],
        ),
    ];
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (subject, controls) in &pages {
                let context = format!("{subject:?} at {width}x{height}, {scale}% in {mode:?}");
                let _runtime = start(cx, scale, mode);
                let stage = Stage::open(cx, &family, subject.clone(), width, height);
                stage.with(cx, |window, cx| {
                    let everything =
                        Bounds::new(point(px(0.), px(0.)), size(px(width), px(height)));
                    let editor = window.find("workflow-step-editor").bounds();
                    assert!(inside(everything, editor), "{context}");
                    // The form is one column, no wider than is good to read.
                    let cap = design::tokens(cx)
                        .layout
                        .reading_width
                        .to_pixels(window.rem_size());
                    let sentence = window.find("workflow-step-sentence").bounds();
                    assert!(across(editor, sentence), "{context}");
                    assert!(sentence.size.width <= cap, "{context}");

                    let drawn: Vec<_> = controls
                        .iter()
                        .map(|id| (*id, window.find(*id).bounds()))
                        .collect();
                    for (index, (id, bounds)) in drawn.iter().enumerate() {
                        assert!(
                            across(editor, *bounds),
                            "{id} runs out of the pane: {bounds:?} in {editor:?} ({context})"
                        );
                        assert!(bounds.size.width > px(16.), "{id}: {bounds:?} ({context})");
                        assert!(bounds.size.height > px(8.), "{id}: {bounds:?} ({context})");
                        assert!(
                            bounds.right() - bounds.left() <= cap + px(1.),
                            "{id} is wider than the column ({context})"
                        );
                        for (other, other_bounds) in &drawn[index + 1..] {
                            let slack = px(0.5);
                            let apart = bounds.right() <= other_bounds.left() + slack
                                || other_bounds.right() <= bounds.left() + slack
                                || bounds.bottom() <= other_bounds.top() + slack
                                || other_bounds.bottom() <= bounds.top() + slack;
                            assert!(apart, "{id} and {other} overlap ({context})");
                        }
                    }

                    // The Tab key alone reaches every one of them.
                    let mut reached = vec![false; controls.len()];
                    let root = stage.editor.read(cx).focus_handle(cx);
                    window.focus(&root, cx);
                    for _ in 0..160 {
                        for (at, id) in controls.iter().enumerate() {
                            if window.find(*id).focused() == Some(true) {
                                reached[at] = true;
                            }
                        }
                        if reached.iter().all(|seen| *seen) {
                            break;
                        }
                        window.press("tab", cx);
                    }
                    for (id, seen) in controls.iter().zip(&reached) {
                        assert!(seen, "the Tab key never reached {id} ({context})");
                    }
                });
            }
        }
    }
}

#[gpui_kit::test]
fn a_list_starts_with_what_a_step_is_there_for_and_leaves_marks_out(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let mark = || from("mv", "fingerprint");
    let stage = Stage::tall(cx, &sample::pipeline(), of("say"));
    stage.with(cx, |window, cx| {
        press(window, cx, "workflow-step-how-text-text");
        press(window, cx, "workflow-step-text-text-add");
        let top = |reference: &Reference| window.find(source_id(reference)).bounds().top();
        assert!(top(&from("read", "text")) < top(&from("read", "shortened")));
        assert!(top(&from("sure", "approved")) < top(&from("sure", "answered")));
        assert!(!there(window, &source_id(&mark())));
        assert!(there(window, &source_id(&from("mv", "file"))));
    });

    // A workflow that uses one already goes on as it is, and says what it uses.
    let used = given("say", "text", Input::From(mark()));
    let looks = replaced(Step::If(IfStep {
        id: step("last"),
        left: mark(),
        test: Comparison::Equals { value: text("abc") },
        then: Vec::new(),
        otherwise: Vec::new(),
    }));
    let Some(Edit::ReplaceStep { with, .. }) = looks.into_iter().next() else {
        panic!("one step");
    };
    let mut workflow = sample::after(&sample::pipeline(), &used);
    let at = Slot::new(SequenceRef::Top, workflow.steps.len());
    workflow = sample::after(&workflow, &[Edit::AddStep { at, step: with }]);
    let stage = Stage::tall(cx, &workflow, of("say"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-from-text"),
            "Uses the mark of the file from step 5."
        );
    });
    stage.show(cx, of("last"));
    stage.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-step-look-at"),
            "It looks at the mark of the file from step 5."
        );
        // It is still known to be text, so it is compared as text.
        assert_eq!(value(window, "workflow-step-compare-value"), "abc");
        assert!(there(window, "workflow-step-compare-contains"));
        assert!(!there(window, "workflow-step-compare-more"));
    });
}
