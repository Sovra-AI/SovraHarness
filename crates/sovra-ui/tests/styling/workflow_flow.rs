//! The workflow picture: readable at every size, usable with the keyboard
//! alone, and everything a person does to it reported and never applied.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or a view is gone"
)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::{ActiveTheme as _, Root, Theme, ThemeMode};
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Modifiers, MouseButton, Pixels,
    Point, ScrollDelta, TestAppContext, Window, point, px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::workflows::{FlowRect, FlowScene, Place, SequenceRef, Slot, StepId};
use sovra_runtime::Client;
use sovra_ui::design;
use sovra_ui::workflow_panel::{FlowCanvas, FlowCanvasEvent, StepState};

use super::workflow_building::press_at;

/// Every workflow these tests draw is written here and nowhere else: started
/// by hand, with plain text for every input. A change to how a workflow is
/// stored touches this one module.
mod sample {
    use std::collections::BTreeMap;

    use sovra_core::LocalZone;
    use sovra_core::workflows::{
        ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, Comparison, Definition, DoStep,
        EditorOnly, EffectClass, FlowScene, IfStep, Input, InputSpec, Limits, OnExpiry, Phrase,
        Reference, SCHEMA_VERSION, Shape, Step, StepId, StopStep, Template, UndoDeclaration,
        UndoSource, Value, WaitFor, WaitStep, When, Who, WorkflowId, layout,
    };

    /// The one way these tests write an input: plain text.
    fn literal(text: &str) -> Input {
        Input::Value(Value::text(text))
    }

    /// The one way these tests start a workflow: by hand.
    pub(super) fn workflow(steps: Vec<Step>) -> Definition {
        Definition {
            schema_version: SCHEMA_VERSION,
            id: WorkflowId::from("sample"),
            title: "Sample".to_owned(),
            description: String::new(),
            when: When::ByHand,
            steps,
            limits: Limits::starter(),
            editor: EditorOnly::default(),
        }
    }

    fn words(text: &str) -> Phrase {
        Phrase::Words(text.to_owned())
    }

    fn input(name: &str) -> Phrase {
        Phrase::Input(name.to_owned())
    }

    /// Made-up actions: one that is safe to repeat, one that can be put back,
    /// and one that leaves this computer and cannot be undone.
    fn actions() -> ActionCatalogue {
        let plain = |name: &str, sentence: Vec<Phrase>, inputs: &[&str]| ActionSpec {
            name: ActionName::from(name),
            sentence,
            touches: "notes on this computer".to_owned(),
            sends_to: None,
            connection: None,
            inputs: inputs
                .iter()
                .map(|name| ((*name).to_owned(), InputSpec::required(Shape::Text)))
                .collect(),
            output: BTreeMap::new(),
            declared_class: Some(EffectClass::RepeatSafe),
            stricter: Vec::new(),
            undo: None,
        };
        ActionCatalogue::new([
            plain(
                "notes.write",
                vec![words("write the note"), input("text")],
                &["text"],
            ),
            ActionSpec {
                declared_class: Some(EffectClass::CanBeUndone),
                undo: Some(UndoDeclaration {
                    action: ActionName::from("files.move_back"),
                    inputs: ["name", "folder"]
                        .into_iter()
                        .map(|name| (name.to_owned(), UndoSource::Input(name.to_owned())))
                        .collect(),
                }),
                ..plain(
                    "files.move",
                    vec![
                        words("move the file"),
                        input("name"),
                        words("into"),
                        input("folder"),
                    ],
                    &["name", "folder"],
                )
            },
            plain(
                "files.move_back",
                vec![
                    words("move the file"),
                    input("name"),
                    words("back out of"),
                    input("folder"),
                ],
                &["name", "folder"],
            ),
            ActionSpec {
                sends_to: Some("people you message".to_owned()),
                declared_class: Some(EffectClass::Final),
                ..plain(
                    "message.send",
                    vec![words("send"), input("text"), words("to"), input("to")],
                    &["text", "to"],
                )
            },
        ])
    }

    pub(super) fn act(id: &str, action: &str, inputs: &[(&str, &str)]) -> Step {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: ActionName::from(action),
            connection: None,
            inputs: inputs
                .iter()
                .map(|(name, text)| ((*name).to_owned(), literal(text)))
                .collect(),
        })
    }

    pub(super) fn note(id: &str, text: &str) -> Step {
        act(id, "notes.write", &[("text", text)])
    }

    pub(super) fn ask(id: &str, question: &str) -> Step {
        Step::AskMeFirst(AskStep {
            id: StepId::from(id),
            question: Template::plain(question),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 3_600_000,
            on_expiry: OnExpiry::Refuse,
        })
    }

    pub(super) fn branch(id: &str, on: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
        Step::If(IfStep {
            id: StepId::from(id),
            left: Reference::new(on, ["moved"]),
            test: Comparison::IsEmpty,
            then,
            otherwise,
        })
    }

    /// A workflow with one of everything: a step that can be put back, an
    /// **If** with a question and a send on one side and a note on the other,
    /// a wait and a stop.
    ///
    /// Its boxes, in order: When, `move` (1), `check` (2), `sure` (2.1),
    /// `send` (2.2), `jot` (2.3), `pause` (3), `end` (4).
    pub(super) fn family() -> Definition {
        workflow(vec![
            act(
                "move",
                "files.move",
                &[("name", "invoice.pdf"), ("folder", "Paid")],
            ),
            branch(
                "check",
                "move",
                vec![
                    ask("sure", "Tell Sam the invoice is paid?"),
                    act(
                        "send",
                        "message.send",
                        &[("text", "The invoice is paid"), ("to", "Sam")],
                    ),
                ],
                vec![note("jot", "Nothing to send today")],
            ),
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 600_000 },
            }),
            Step::Stop(StopStep {
                id: StepId::from("end"),
                message: Template::plain("All done"),
            }),
        ])
    }

    /// `count` notes one under another, called `n1`, `n2` and so on.
    pub(super) fn notes(count: usize) -> Definition {
        workflow(
            (1..=count)
                .map(|at| note(&format!("n{at}"), &format!("Note number {at}")))
                .collect(),
        )
    }

    /// The largest workflow Sovra accepts: 200 steps, a fifth of them an **If**.
    pub(super) fn largest() -> Definition {
        workflow(
            (0..40)
                .flat_map(|group| {
                    [
                        note(&format!("a{group}"), "Write down what was found"),
                        branch(
                            &format!("if{group}"),
                            &format!("a{group}"),
                            vec![
                                note(&format!("b{group}"), "Keep the first copy"),
                                note(&format!("c{group}"), "Keep the second copy"),
                            ],
                            vec![note(&format!("d{group}"), "Say there was nothing")],
                        ),
                    ]
                })
                .collect(),
        )
    }

    pub(super) fn picture(definition: &Definition) -> FlowScene {
        layout(definition, &actions(), &LocalZone::utc())
    }
}

// ---------------------------------------------------------------------------
// A window with one picture in it
// ---------------------------------------------------------------------------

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
    canvas: Entity<FlowCanvas>,
    seen: Rc<RefCell<Vec<FlowCanvasEvent>>>,
}

impl Stage {
    fn open(cx: &mut TestAppContext, scene: &FlowScene, width: f32, height: f32) -> Self {
        let mut made = None;
        let scene = scene.clone();
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let canvas = cx.new(|cx| FlowCanvas::new(scene, cx));
            made = Some(canvas.clone());
            Root::new(canvas, window, cx)
        });
        let canvas = made.unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = seen.clone();
            cx.subscribe(&canvas, move |_, event: &FlowCanvasEvent, _| {
                seen.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let stage = Self {
            window: window.into(),
            canvas,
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

    /// Changes what the picture was given, as the page that owns it would.
    fn give(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut FlowCanvas, &mut Context<FlowCanvas>),
    ) {
        cx.update(|cx| self.canvas.update(cx, change));
        self.with(cx, frames);
    }

    /// What the picture has reported since this was last asked.
    fn reported(&self) -> Vec<FlowCanvasEvent> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }

    fn zoom(&self, cx: &App) -> f32 {
        self.canvas.read(cx).zoom().unwrap()
    }
}

/// The picture measures its pane while it draws, then builds its boxes for
/// that pane on the next frame.
fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// Puts the keyboard on the picture with the Tab key, from the control before
/// it. A window with nothing focused has nowhere to Tab from, so the first
/// focus is a click on a corner of the picture where nothing is drawn.
fn focus_picture(window: &mut Window, cx: &mut App) {
    let focused = |window: &Window| window.find("workflow-flow-canvas").focused();
    if focused(window) != Some(true) {
        window.click_at("workflow-flow-canvas", point(px(2.), px(2.)), cx);
    }
    assert_eq!(focused(window), Some(true));
    window.press("shift-tab", cx);
    assert_eq!(
        focused(window),
        Some(false),
        "Shift and Tab leave the picture"
    );
    window.press("tab", cx);
    assert_eq!(
        focused(window),
        Some(true),
        "the Tab key reaches the picture"
    );
}

fn units(value: i32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "grid units in these pictures are small whole numbers"
    )]
    let value = value as f32;
    value
}

/// Where the picture's grid is on screen, read from a box that is drawn.
struct Grid {
    left: Pixels,
    top: Pixels,
    unit: Pixels,
}

impl Grid {
    fn read(window: &Window, scene: &FlowScene) -> Self {
        let (rect, drawn) = scene
            .boxes
            .iter()
            .enumerate()
            .find_map(|(at, one)| Some((one.rect, shown(window, at)?.bounds())))
            .expect("a box is on screen");
        let unit = drawn.size.width / units(rect.width);
        Self {
            unit,
            left: drawn.left() - unit * units(rect.x),
            top: drawn.top() - unit * units(rect.y),
        }
    }

    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.left + self.unit * x, self.top + self.unit * y)
    }

    fn middle(&self, rect: FlowRect) -> Point<Pixels> {
        self.at(
            units(rect.x) + units(rect.width) / 2.,
            units(rect.y) + units(rect.height) / 2.,
        )
    }
}

fn shown(window: &Window, at: usize) -> Option<ElementSnapshot> {
    window.try_find(("workflow-flow-box", at))
}

fn inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    inner.left() >= outer.left() - slack
        && inner.top() >= outer.top() - slack
        && inner.right() <= outer.right() + slack
        && inner.bottom() <= outer.bottom() + slack
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    a.left() < b.right() - slack
        && b.left() < a.right() - slack
        && a.top() < b.bottom() - slack
        && b.top() < a.bottom() - slack
}

fn name_of(scene: &FlowScene, at: usize) -> String {
    let one = &scene.boxes[at];
    let kind = one.kind.words();
    match &one.number {
        Some(number) => format!("Step {number}, {kind}. {}", one.sentence),
        None => format!("{kind}. {}", one.sentence),
    }
}

/// The words of one drawn box are all inside it, one row under another.
fn check_words(window: &Window, scene: &FlowScene, at: usize, context: &str) {
    let one = window.find(("workflow-flow-box", at));
    assert_eq!(one.label(), Some(name_of(scene, at).as_str()), "{context}");
    let edge = one.bounds();
    let mut rows = vec![("head", window.find(("workflow-flow-head", at)).bounds())];
    if let Some(sentence) = window.try_find(("workflow-flow-sentence", at)) {
        rows.push(("sentence", sentence.bounds()));
    }
    if let Some(marks) = window.try_find(("workflow-flow-marks", at)) {
        rows.push(("marks", marks.bounds()));
    }
    for (what, row) in &rows {
        assert!(
            inside(edge, *row),
            "the {what} of box {at} runs outside it: {row:?} in {edge:?} ({context})"
        );
    }
    for pair in rows.windows(2) {
        assert!(
            pair[1].1.top() >= pair[0].1.bottom() - px(0.5),
            "the {} of box {at} is drawn over its {} ({context})",
            pair[1].0,
            pair[0].0
        );
    }
    if let Some(state) = window.try_find(("workflow-flow-state", at)) {
        assert!(inside(rows[0].1, state.bounds()), "{context}");
    }
}

/// Nothing that is drawn covers anything else: no box, heading or undo.
fn check_nothing_overlaps(window: &Window, scene: &FlowScene, context: &str) {
    let mut drawn: Vec<(String, Bounds<Pixels>)> = Vec::new();
    for at in 0..scene.boxes.len() {
        if let Some(one) = shown(window, at) {
            drawn.push((format!("box {at}"), one.bounds()));
        }
    }
    for at in 0..scene.columns.len() {
        if let Some(heading) = window.try_find(("workflow-flow-heading", at)) {
            drawn.push((format!("heading {at}"), heading.bounds()));
        }
    }
    let undos = scene.undo_lane.as_ref().map_or(0, |lane| lane.items.len());
    for at in 0..undos {
        if let Some(undo) = window.try_find(("workflow-flow-undo", at)) {
            drawn.push((format!("undo {at}"), undo.bounds()));
        }
    }
    assert!(!drawn.is_empty(), "{context}");
    for (index, (name, bounds)) in drawn.iter().enumerate() {
        for (other, other_bounds) in &drawn[index + 1..] {
            assert!(
                !overlap(*bounds, *other_bounds),
                "{name} and {other} overlap: {bounds:?} and {other_bounds:?} ({context})"
            );
        }
    }
}

fn step(name: &str) -> StepId {
    StepId::from(name)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_picture_is_readable_at_every_size_in_both_themes(cx: &mut TestAppContext) {
    let scene = sample::picture(&sample::family());
    let states = HashMap::from([
        (step("move"), StepState::Done),
        (step("check"), StepState::Done),
        (step("sure"), StepState::NeedsYou),
        (step("send"), StepState::NotReached),
        (step("jot"), StepState::Skipped),
        (step("pause"), StepState::Waiting),
        (step("end"), StepState::NotReached),
    ]);
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let context = format!("{width}x{height} at {scale}% in {mode:?}");
            let _runtime = start(cx, scale, mode);
            let stage = Stage::open(cx, &scene, width, height);
            stage.give(cx, |canvas, cx| canvas.set_states(states.clone(), cx));
            stage.with(cx, |window, cx| {
                let everything = Bounds::new(point(px(0.), px(0.)), size(px(width), px(height)));
                assert_eq!(
                    window.find("workflow-flow-canvas").label(),
                    Some("Workflow picture")
                );
                let controls = [
                    "workflow-flow-zoom-out",
                    "workflow-flow-zoom-in",
                    "workflow-flow-fit",
                ];
                for id in controls
                    .into_iter()
                    .chain(["workflow-flow-canvas", "workflow-flow-status"])
                {
                    let part = window.find(id);
                    assert!(part.visible(), "{id} ({context})");
                    assert!(
                        inside(everything, part.bounds()),
                        "{id} is cut off: {:?} ({context})",
                        part.bounds()
                    );
                }
                for (index, id) in controls.iter().enumerate() {
                    for other in &controls[index + 1..] {
                        assert!(
                            !overlap(window.find(*id).bounds(), window.find(*other).bounds()),
                            "{id} and {other} overlap ({context})"
                        );
                    }
                }
                assert!(
                    !overlap(
                        window.find("workflow-flow-canvas").bounds(),
                        window.find("workflow-flow-status").bounds()
                    ),
                    "{context}"
                );

                // First sight is the start of the workflow, at a size its
                // words can be read at. Only at 200% text in the smallest
                // window is the pane too short for that: there the first
                // box and what comes under it are shown smaller.
                let readable = design::tokens(cx).workflow.min_readable_zoom;
                let opened = stage.zoom(cx);
                assert!(opened >= readable - 0.001 || scale == 200, "{context}");
                let pane = window.find("workflow-flow-canvas").bounds();
                assert!(
                    inside(pane, shown(window, 1).unwrap().bounds()),
                    "the first step is in sight ({context})"
                );
                assert!(
                    inside(pane, shown(window, 0).unwrap().bounds()),
                    "{context}"
                );
                check_nothing_overlaps(window, &scene, &context);

                // Every box can be reached, and is whole when it is.
                focus_picture(window, cx);
                window.press("home", cx);
                for at in 0..scene.boxes.len() {
                    if at > 0 {
                        window.press("down", cx);
                    }
                    frames(window, cx);
                    assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(at), "{context}");
                    let one = window.find(("workflow-flow-box", at));
                    assert!(one.visible(), "box {at} ({context})");
                    assert!(
                        inside(pane, one.bounds()),
                        "box {at} is not whole in the pane: {:?} in {pane:?} ({context})",
                        one.bounds()
                    );
                    check_words(window, &scene, at, &context);
                    assert!(
                        window.try_find(("workflow-flow-sentence", at)).is_some(),
                        "box {at} shows its sentence ({context})"
                    );
                    check_nothing_overlaps(window, &scene, &context);
                }

                // The same holds for whatever Fit shows.
                window.click("workflow-flow-fit", cx);
                frames(window, cx);
                check_nothing_overlaps(window, &scene, &context);
                for at in 0..scene.boxes.len() {
                    if shown(window, at).is_some() {
                        check_words(window, &scene, at, &context);
                    }
                }
            });
        }
    }
}

#[gpui_kit::test]
fn every_state_is_shown_with_its_word(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::notes(StepState::ALL.len()));
    let stage = Stage::open(cx, &scene, 1280., 820.);

    // Nothing has run: no box says anything about a state.
    stage.with(cx, |window, _| {
        assert!(window.try_find(("workflow-flow-state", 1usize)).is_none());
    });

    let states: HashMap<StepId, StepState> = StepState::ALL
        .iter()
        .enumerate()
        .map(|(at, state)| (step(&format!("n{}", at + 1)), *state))
        .collect();
    stage.give(cx, |canvas, cx| canvas.set_states(states, cx));
    stage.with(cx, |window, cx| {
        focus_picture(window, cx);
        window.press("home", cx);
        for (at, state) in StepState::ALL.iter().enumerate() {
            window.press("down", cx);
            frames(window, cx);
            let badge = window.find(("workflow-flow-state", at + 1));
            assert_eq!(badge.label(), Some(state.words()));
            assert!(badge.visible());
            // An icon and the word beside it, not an icon alone.
            let drawn = badge.bounds().size;
            assert!(
                drawn.width > drawn.height * 1.5,
                "{} is drawn as words: {drawn:?}",
                state.words()
            );
            let one = window.find(("workflow-flow-box", at + 1));
            assert!(
                one.description().unwrap().contains(state.words()),
                "{:?}",
                one.description()
            );
        }
    });
}

/// A run has the chosen step in full under the picture or beside it, so the
/// picture does not say it once more, over its own boxes.
#[gpui_kit::test]
fn the_chosen_step_of_a_run_is_not_read_out_over_the_picture_too(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let scene = sample::picture(&sample::notes(3));
    let stage = Stage::open(cx, &scene, 1280., 820.);
    let states: HashMap<StepId, StepState> = (1..=3)
        .map(|at| (step(&format!("n{at}")), StepState::Done))
        .collect();
    stage.give(cx, |canvas, cx| {
        canvas.set_editable(false, cx);
        canvas.set_states(states, cx);
        canvas.set_selected(Some(step("n2")), cx);
    });
    let reads = |window: &mut Window, cx: &mut App| {
        frames(window, cx);
        window.try_find("workflow-flow-reading").is_some()
    };
    stage.with(cx, |window, cx| {
        focus_picture(window, cx);
        window.press("down", cx);
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(2));
        assert!(!reads(window, cx), "it is under the picture");
        window.press("down", cx);
        assert!(reads(window, cx), "another step is said nowhere else");
    });
    // While it is worked on nothing else has the whole sentence.
    stage.give(cx, |canvas, cx| {
        canvas.set_states(HashMap::new(), cx);
        canvas.set_editable(true, cx);
    });
    stage.with(cx, |window, cx| {
        window.press("up", cx);
        assert!(reads(window, cx));
    });
}

#[gpui_kit::test]
fn a_box_says_everything_about_its_step_to_a_screen_reader(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let scene = sample::picture(&sample::family());
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.give(cx, |canvas, cx| {
        canvas.set_states(HashMap::from([(step("send"), StepState::Running)]), cx);
        canvas.set_selected(Some(step("send")), cx);
    });
    stage.with(cx, |window, _| {
        // The send is step 2.2: a Do that cannot be undone, leaves this
        // computer, and has a question directly before it.
        let send = window.find(("workflow-flow-box", 4usize));
        let name = send.label().unwrap();
        assert!(name.starts_with("Step 2.2, Do. Send"), "{name}");
        assert!(
            name.contains("Sam"),
            "the whole sentence, not a cut one: {name}"
        );
        let said = send.description().unwrap();
        for words in [
            "Cannot be undone",
            "Leaves this computer",
            "Asks you first",
            "Running",
        ] {
            assert!(said.contains(words), "{words} is missing from: {said}");
        }
        assert_eq!(send.selected(), Some(true));
        assert_eq!(
            window.find(("workflow-flow-box", 1usize)).selected(),
            Some(false)
        );
        // The marks are on screen in words, each inside the box.
        let marks = window.find(("workflow-flow-marks", 4usize));
        assert!(inside(send.bounds(), marks.bounds()));

        // The headings and the undo read as what they are.
        assert_eq!(
            window.find(("workflow-flow-heading", 0usize)).label(),
            Some("Then")
        );
        assert_eq!(
            window.find(("workflow-flow-heading", 1usize)).label(),
            Some("Otherwise")
        );
        let undo = window.find(("workflow-flow-undo", 0usize));
        assert!(
            undo.label()
                .unwrap()
                .starts_with("The way back: move the file")
        );
    });
}

#[gpui_kit::test]
fn the_keyboard_alone_walks_opens_moves_and_adds(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::family());
    let stage = Stage::open(cx, &scene, 1280., 820.);
    let check = step("check");
    stage.with(cx, |window, cx| {
        focus_picture(window, cx);
        // The first key lands on the first box, the When.
        window.press("down", cx);
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(0));
        // Down follows the step list through every box.
        for at in 1..scene.boxes.len() {
            window.press("down", cx);
            assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(at));
            // The whole sentence of the box the keyboard is on is on screen.
            assert_eq!(
                window.find("workflow-flow-reading").label(),
                Some(name_of(&scene, at).as_str())
            );
        }
        window.press("down", cx);
        assert_eq!(
            stage.canvas.read(cx).keyboard_box(),
            Some(scene.boxes.len() - 1),
            "the last box is the end"
        );
        // Up goes back, and Home returns to the start.
        window.press("up", cx);
        assert_eq!(
            stage.canvas.read(cx).keyboard_box(),
            Some(scene.boxes.len() - 2)
        );
        window.press("home", cx);
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(0));
    });
    assert_eq!(stage.reported(), [], "moving about reports nothing");

    stage.with(cx, |window, cx| {
        // Enter on the When opens it.
        window.press("enter", cx);
    });
    assert_eq!(stage.reported(), [FlowCanvasEvent::OpenWhen]);

    stage.with(cx, |window, cx| {
        // Right and left cross between the two columns of the If: from the
        // question (2.1) to the note (2.3) and back.
        for _ in 0..3 {
            window.press("down", cx);
        }
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(3));
        window.press("right", cx);
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(5));
        window.press("left", cx);
        assert_eq!(stage.canvas.read(cx).keyboard_box(), Some(3));
        window.press("enter", cx);
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::OpenStep { step: step("sure") }]
    );

    // M picks up step 1. The gap it would go into is named, on screen and
    // in the line that is read out, and the arrow keys choose another.
    stage.with(cx, |window, cx| {
        window.press("home", cx);
        window.press("down", cx);
        window.press("m", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-flow-target-name").label(),
            Some("Before step 2.1"),
            "before step 2 is where it is"
        );
        let status = window.find("workflow-flow-status");
        let said = status.label().unwrap();
        assert!(
            said.starts_with("Moving step 1: Before step 2.1."),
            "{said}"
        );
        window.press("down", cx);
        window.press("up", cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-flow-target-name").label(),
            Some("Before step 2.1")
        );
        assert!(
            window
                .find("workflow-flow-status")
                .label()
                .unwrap()
                .starts_with("Moving step 1: Before step 2.1."),
        );
        window.press("enter", cx);
        frames(window, cx);
        assert!(
            window.try_find("workflow-flow-target-name").is_none(),
            "the gaps go away once the step is put down"
        );
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::MoveStep {
            step: step("move"),
            to: Slot::new(SequenceRef::Then { of: check }, 0),
        }]
    );

    // Escape leaves the step where it was and reports nothing.
    stage.with(cx, |window, cx| {
        window.press("m", cx);
        window.press("down", cx);
        window.press("escape", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-target-name").is_none());
        assert!(
            window
                .find("workflow-flow-status")
                .label()
                .unwrap()
                .starts_with("Click a step to open it"),
        );
    });
    assert_eq!(stage.reported(), []);

    // A adds a step: in the empty gaps too. The walk reaches every gap.
    stage.with(cx, |window, cx| {
        window.press("a", cx);
        frames(window, cx);
        assert!(
            window
                .find("workflow-flow-status")
                .label()
                .unwrap()
                .starts_with("New step: Before step 2."),
        );
        window.press("home", cx);
        let mut names = Vec::new();
        for _ in 0..scene.drop_targets.len() {
            frames(window, cx);
            names.push(
                window
                    .find("workflow-flow-target-name")
                    .label()
                    .unwrap()
                    .to_owned(),
            );
            window.press("down", cx);
        }
        names.sort();
        names.dedup();
        assert_eq!(
            names.len(),
            scene.drop_targets.len(),
            "every gap has its own name and the arrow keys reach each: {names:?}"
        );
        window.press("home", cx);
        window.press("enter", cx);
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::AddStepAt {
            slot: Slot::new(SequenceRef::Top, 0),
        }]
    );
}

#[gpui_kit::test]
fn dragging_a_box_reports_where_it_was_dropped_and_moves_nothing(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::notes(4));
    let stage = Stage::open(cx, &scene, 1280., 820.);

    // Onto a gap: the step goes into that gap.
    let after_last = scene
        .drop_targets
        .iter()
        .find(|target| target.slot == Slot::new(SequenceRef::Top, 4))
        .unwrap()
        .clone();
    stage.with(cx, |window, cx| {
        let grid = Grid::read(window, &scene);
        let from = grid.middle(scene.boxes[2].rect);
        let to = grid.middle(after_last.rect);
        let before = window.find(("workflow-flow-box", 2usize)).bounds();
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(
            // Sideways, clear of every gap.
            point(from.x - grid.unit * 20., from.y),
            Some(MouseButton::Left),
            cx,
        );
        frames(window, cx);
        // The copy under the pointer, and the box still where it was.
        assert!(window.find("workflow-flow-dragging").visible());
        assert_eq!(window.find(("workflow-flow-box", 2usize)).bounds(), before);
        assert!(
            window
                .find("workflow-flow-status")
                .label()
                .unwrap()
                .contains("Let go to leave its box here"),
        );
        window.pointer_move(to, Some(MouseButton::Left), cx);
        frames(window, cx);
        assert_eq!(
            window.find("workflow-flow-target-name").label(),
            Some("After step 4")
        );
        assert_eq!(
            window.find("workflow-flow-status").label(),
            Some("Moving step 2. Let go to put it here: After step 4.")
        );
        window.pointer_up(to, MouseButton::Left, cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-dragging").is_none());
        assert_eq!(
            window.find(("workflow-flow-box", 2usize)).bounds(),
            before,
            "the picture waits for a new scene and moves nothing itself"
        );
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::MoveStep {
            step: step("n2"),
            to: Slot::new(SequenceRef::Top, 4),
        }]
    );

    // Onto empty space: the box is kept there, on even grid units, by the
    // corner it would be drawn from.
    let third = scene.boxes[3].rect;
    stage.with(cx, |window, cx| {
        let grid = Grid::read(window, &scene);
        let from = grid.middle(third);
        let to = grid.at(
            units(third.x) + units(third.width) / 2. - 20.,
            units(third.y) + units(third.height) / 2.,
        );
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-target-name").is_none());
        window.pointer_up(to, MouseButton::Left, cx);
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::PlaceBox {
            step: step("n3"),
            x: third.x - 20,
            y: third.y,
        }]
    );

    // Escape in the middle of a drag puts the box back.
    stage.with(cx, |window, cx| {
        let grid = Grid::read(window, &scene);
        let from = grid.middle(scene.boxes[1].rect);
        let to = grid.middle(after_last.rect);
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        frames(window, cx);
        assert!(window.find("workflow-flow-dragging").visible());
        window.press("escape", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-dragging").is_none());
        window.pointer_up(to, MouseButton::Left, cx);
        frames(window, cx);
    });
    assert_eq!(stage.reported(), [], "a cancelled drag reports nothing");

    // A press that does not move is a click: it opens the step.
    stage.with(cx, |window, cx| {
        window.click(("workflow-flow-box", 1usize), cx);
        window.click(("workflow-flow-box", 0usize), cx);
    });
    assert_eq!(
        stage.reported(),
        [
            FlowCanvasEvent::OpenStep { step: step("n1") },
            FlowCanvasEvent::OpenWhen,
        ]
    );

    // The second press of a double click lands on whatever came to be there,
    // such as a box where the open step had its Close. It opens nothing.
    stage.with(cx, |window, cx| {
        let on = window.find(("workflow-flow-box", 1usize)).bounds().center();
        press_at(window, on, 2, cx);
    });
    assert_eq!(stage.reported(), []);

    // The When is not a step, so it cannot be carried: dragging it moves the
    // picture instead.
    stage.with(cx, |window, cx| {
        let grid = Grid::read(window, &scene);
        let from = grid.middle(scene.boxes[0].rect);
        let before = shown(window, 0).unwrap().bounds();
        window.drag(from, point(from.x + px(60.), from.y + px(30.)), cx);
        frames(window, cx);
        let after = shown(window, 0).unwrap().bounds();
        assert!(after.left() > before.left() + px(50.));
        assert!(after.top() > before.top() + px(20.));
    });
    assert_eq!(stage.reported(), []);
}

#[gpui_kit::test]
fn every_gap_has_a_plus_that_adds_a_step_there(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Light);
    let scene = sample::picture(&sample::notes(3));
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.with(cx, |window, cx| {
        for (at, target) in scene.drop_targets.iter().enumerate() {
            let plus = window.find(("workflow-flow-add", at));
            assert!(plus.visible(), "the plus in gap {at} can be seen");
            let name = plus.label().unwrap();
            assert!(name.starts_with("Add a step: "), "{name}");
            // In the gap, on the line, clear of the boxes either side.
            let grid = Grid::read(window, &scene);
            let middle = grid.middle(target.rect);
            assert!((plus.bounds().center().x - middle.x).abs() < px(1.));
            assert!((plus.bounds().center().y - middle.y).abs() < px(1.));
            for box_at in 0..scene.boxes.len() {
                assert!(!overlap(
                    plus.bounds(),
                    shown(window, box_at).unwrap().bounds()
                ));
            }
            // Large enough to press.
            assert!(plus.bounds().size.width >= px(24.));
        }
        assert_eq!(
            window.find(("workflow-flow-add", 1usize)).label(),
            Some("Add a step: Before step 2")
        );
        window.click(("workflow-flow-add", 1usize), cx);
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::AddStepAt {
            slot: Slot::new(SequenceRef::Top, 1),
        }]
    );
}

#[gpui_kit::test]
fn a_plus_never_covers_a_heading_or_a_box_at_any_zoom(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::family());
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.with(cx, |window, cx| {
        focus_picture(window, cx);
        // With the whole picture in the pane, every gap has its plus: the
        // first gap of a column, under its heading, as much as any other.
        window.press("0", cx);
        frames(window, cx);
        for at in 0..scene.drop_targets.len() {
            assert!(
                window.try_find(("workflow-flow-add", at)).is_some(),
                "gap {at} ({}) has no plus",
                scene.drop_targets[at].name
            );
        }
        for _ in 0..5 {
            window.press("+", cx);
        }
        // From zoomed in down to the smallest zoom, one step at a time.
        let mut with_a_plus_under_a_heading = 0;
        for _ in 0..12 {
            let zoom = stage.zoom(cx);
            window.press("home", cx);
            // Walk the boxes so that every part of the picture is drawn in turn.
            for _ in 0..scene.boxes.len() {
                frames(window, cx);
                for at in 0..scene.drop_targets.len() {
                    let Some(plus) = window.try_find(("workflow-flow-add", at)) else {
                        continue;
                    };
                    for column in 0..scene.columns.len() {
                        if let Some(heading) = window.try_find(("workflow-flow-heading", column)) {
                            assert!(
                                !overlap(plus.bounds(), heading.bounds()),
                                "the plus in gap {at} covers heading {column} at zoom {zoom}"
                            );
                            let gap = &scene.drop_targets[at];
                            let above = &scene.columns[column];
                            if gap.slot.sequence == above.sequence
                                && gap.rect.y == above.heading.bottom()
                            {
                                with_a_plus_under_a_heading += 1;
                            }
                        }
                    }
                    for box_at in 0..scene.boxes.len() {
                        if let Some(one) = shown(window, box_at) {
                            assert!(
                                !overlap(plus.bounds(), one.bounds()),
                                "the plus in gap {at} covers box {box_at} at zoom {zoom}"
                            );
                        }
                    }
                }
                window.press("down", cx);
            }
            window.press("-", cx);
        }
        assert!(
            with_a_plus_under_a_heading > 0,
            "at a readable zoom the first gap of a column keeps its plus"
        );
        let smallest = design::tokens(cx).workflow.zoom_min;
        assert!((stage.zoom(cx) - smallest).abs() < 0.001);
    });
}

#[gpui_kit::test]
fn a_picture_that_is_only_looked_at_reports_no_changes(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let mut definition = sample::notes(4);
    definition
        .editor
        .places
        .insert(step("n4"), Place { x: 40, y: 30 });
    let scene = sample::picture(&definition);
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.with(cx, |window, _| {
        assert!(window.try_find(("workflow-flow-add", 0usize)).is_some());
        assert!(window.try_find("workflow-flow-tidy").is_some());
    });
    stage.give(cx, |canvas, cx| canvas.set_editable(false, cx));
    let after_last = scene
        .drop_targets
        .iter()
        .find(|target| target.slot == Slot::new(SequenceRef::Top, 2))
        .unwrap()
        .clone();
    stage.with(cx, |window, cx| {
        for at in 0..scene.drop_targets.len() {
            assert!(
                window.try_find(("workflow-flow-add", at)).is_none(),
                "no plus in gap {at}"
            );
        }
        assert!(window.try_find("workflow-flow-tidy").is_none());

        // Dragging a box onto a gap moves the picture, not the step.
        let grid = Grid::read(window, &scene);
        let from = grid.middle(scene.boxes[1].rect);
        window.drag(from, grid.middle(after_last.rect), cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-dragging").is_none());
        assert!(window.try_find("workflow-flow-target-name").is_none());

        // M and A do nothing.
        focus_picture(window, cx);
        window.press("home", cx);
        window.press("down", cx);
        window.press("m", cx);
        window.press("a", cx);
        frames(window, cx);
        assert!(window.try_find("workflow-flow-target-name").is_none());
        assert_eq!(
            window.find("workflow-flow-status").label(),
            Some("Click a step to open it. With the keyboard: arrow keys, then Enter.")
        );
    });
    assert_eq!(stage.reported(), []);

    // Looking is still allowed: a step can be opened.
    stage.with(cx, |window, cx| {
        window.press("enter", cx);
    });
    assert_eq!(
        stage.reported(),
        [FlowCanvasEvent::OpenStep { step: step("n1") }]
    );
}

#[gpui_kit::test]
fn fit_shows_the_whole_picture_and_zoom_keeps_words_readable(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::family());
    let stage = Stage::open(cx, &scene, 1280., 820.);
    let (smallest, largest, readable, min_text) = cx.update(|cx| {
        let w = design::tokens(cx).workflow;
        (w.zoom_min, w.zoom_max, w.min_readable_zoom, w.min_text)
    });
    let everything_is_in_the_pane = |window: &Window| {
        let pane = window.find("workflow-flow-canvas").bounds();
        for at in 0..scene.boxes.len() {
            let one = shown(window, at).unwrap_or_else(|| panic!("box {at} is drawn"));
            assert!(inside(pane, one.bounds()), "box {at}: {:?}", one.bounds());
        }
        for at in 0..scene.columns.len() {
            let heading = window.find(("workflow-flow-heading", at));
            assert!(inside(pane, heading.bounds()));
        }
        let undo = window.find(("workflow-flow-undo", 0usize));
        assert!(inside(pane, undo.bounds()));
    };
    stage.with(cx, |window, cx| {
        // The buttons zoom in, and out again.
        let start = stage.zoom(cx);
        for _ in 0..4 {
            window.click("workflow-flow-zoom-in", cx);
        }
        frames(window, cx);
        assert!(stage.zoom(cx) > start * 2.);
        assert!(
            shown(window, scene.boxes.len() - 1).is_none(),
            "zoomed in, the end is out of the pane"
        );
        window.click("workflow-flow-zoom-out", cx);
        assert!(stage.zoom(cx) < start * 2.5);

        // Fit brings everything back.
        window.click("workflow-flow-fit", cx);
        frames(window, cx);
        everything_is_in_the_pane(window);
        let fitted = stage.zoom(cx);
        assert!(fitted <= 1., "a picture is never blown up to fill the pane");

        // So do the keys: plus, minus, and 0 to fit.
        focus_picture(window, cx);
        window.press("+", cx);
        assert!(stage.zoom(cx) > fitted);
        window.press("-", cx);
        assert!((stage.zoom(cx) - fitted).abs() < 0.001);
        for _ in 0..5 {
            window.press("+", cx);
        }
        window.press("0", cx);
        frames(window, cx);
        assert!((stage.zoom(cx) - fitted).abs() < 0.001);
        everything_is_in_the_pane(window);

        // Fitted, all of the picture is in sight: the wheel has nothing more
        // of it to show, so the picture stays and the wheel is left for
        // whatever holds the picture.
        let before = shown(window, 0).unwrap().bounds();
        window.scroll(
            "workflow-flow-canvas",
            ScrollDelta::Pixels(point(px(0.), px(-30.))),
            cx,
        );
        frames(window, cx);
        assert_eq!(shown(window, 0).unwrap().bounds(), before);

        // Larger than the pane, the wheel moves the picture. With Ctrl held
        // it zooms instead.
        for _ in 0..3 {
            window.press("+", cx);
        }
        frames(window, cx);
        // Any box that is in the picture now: zooming in may have moved the
        // first one out of it.
        let at = (0..scene.boxes.len())
            .find(|at| shown(window, *at).is_some())
            .unwrap();
        let before = shown(window, at).unwrap().bounds();
        window.scroll(
            "workflow-flow-canvas",
            ScrollDelta::Pixels(point(px(0.), px(-30.))),
            cx,
        );
        frames(window, cx);
        let after = shown(window, at).unwrap().bounds();
        assert!((after.top() - (before.top() - px(30.))).abs() < px(1.));
        assert!((after.left() - before.left()).abs() < px(1.));
        window.press("0", cx);
        frames(window, cx);
        window.change_modifiers(Modifiers::control(), cx);
        window.scroll(
            "workflow-flow-canvas",
            ScrollDelta::Lines(point(0., 1.)),
            cx,
        );
        window.change_modifiers(Modifiers::default(), cx);
        assert!(stage.zoom(cx) > fitted);

        // Zoom stops at both ends.
        for _ in 0..30 {
            window.press("+", cx);
        }
        assert!((stage.zoom(cx) - largest).abs() < 0.001);
        for _ in 0..60 {
            window.press("-", cx);
        }
        assert!((stage.zoom(cx) - smallest).abs() < 0.001);
        window.press("0", cx);
        frames(window, cx);

        // Smaller than readable, a box keeps its number and its kind at a
        // readable size and leaves the sentence out.
        for _ in 0..60 {
            window.press("-", cx);
        }
        frames(window, cx);
        assert!(stage.zoom(cx) < readable);
        let line = min_text.to_pixels(window.rem_size());
        let mut seen = 0;
        for at in 0..scene.boxes.len() {
            let Some(one) = shown(window, at) else {
                continue;
            };
            seen += 1;
            assert!(window.try_find(("workflow-flow-sentence", at)).is_none());
            assert!(window.try_find(("workflow-flow-marks", at)).is_none());
            let head = window.find(("workflow-flow-head", at)).bounds();
            assert!(inside(one.bounds(), head));
            assert!(
                head.size.height >= line,
                "the words of box {at} keep a readable size: {head:?}"
            );
        }
        assert!(seen > 0);
        check_nothing_overlaps(window, &scene, "smallest zoom");
    });
    assert_eq!(stage.reported(), [], "looking around reports nothing");
}

#[gpui_kit::test]
fn tidy_is_offered_only_when_a_box_was_moved(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let tidy = sample::notes(3);
    let scene = sample::picture(&tidy);
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.with(cx, |window, _| {
        assert!(window.try_find("workflow-flow-tidy").is_none());
    });

    let mut moved = tidy;
    moved
        .editor
        .places
        .insert(step("n2"), Place { x: 40, y: 20 });
    let moved = sample::picture(&moved);
    assert!(moved.boxes[2].is_moved());
    stage.give(cx, |canvas, cx| canvas.set_scene(moved.clone(), cx));
    stage.with(cx, |window, cx| {
        // The box is drawn where the person put it.
        let grid = Grid::read(window, &moved);
        let drawn = shown(window, 2).unwrap().bounds();
        let expected = grid.at(40., 20.);
        assert!((drawn.left() - expected.x).abs() < px(1.));
        assert!((drawn.top() - expected.y).abs() < px(1.));
        let button = window.find("workflow-flow-tidy");
        assert_eq!(button.label(), Some("Tidy"));
        window.click("workflow-flow-tidy", cx);
    });
    assert_eq!(stage.reported(), [FlowCanvasEvent::Tidy]);
}

#[gpui_kit::test]
fn a_workflow_with_only_its_when_offers_the_first_step(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let _runtime = start(cx, scale, ThemeMode::Light);
        let scene = sample::picture(&sample::workflow(Vec::new()));
        assert_eq!(scene.boxes.len(), 1);
        let stage = Stage::open(cx, &scene, width, height);
        stage.with(cx, |window, cx| {
            let pane = window.find("workflow-flow-canvas").bounds();
            let when = shown(window, 0).unwrap();
            assert_eq!(when.label(), Some("When. I press Run."));
            assert!(inside(pane, when.bounds()));
            let first = window.find(("workflow-flow-add", 0usize));
            assert_eq!(first.label(), Some("Add the first step"));
            assert!(first.visible());
            assert!(inside(pane, first.bounds()), "{width}x{height} {scale}%");
            assert!(!overlap(first.bounds(), when.bounds()));
            window.click(("workflow-flow-add", 0usize), cx);
        });
        assert_eq!(
            stage.reported(),
            [FlowCanvasEvent::AddStepAt {
                slot: Slot::new(SequenceRef::Top, 0),
            }]
        );
        // The keyboard gets there too.
        stage.with(cx, |window, cx| {
            focus_picture(window, cx);
            window.press("home", cx);
            window.press("a", cx);
            frames(window, cx);
            assert_eq!(
                window.find("workflow-flow-target-name").label(),
                Some("The first step")
            );
            window.press("enter", cx);
        });
        assert_eq!(
            stage.reported(),
            [FlowCanvasEvent::AddStepAt {
                slot: Slot::new(SequenceRef::Top, 0),
            }]
        );
    }
}

/// How many times the picture asked to be drawn again while `time` passed.
fn redraws_while(cx: &mut TestAppContext, stage: &Stage, time: Duration) -> usize {
    let count = Rc::new(Cell::new(0));
    let watch = cx.update(|cx| {
        let count = count.clone();
        cx.observe(&stage.canvas, move |_, _| count.set(count.get() + 1))
    });
    let tick = Duration::from_millis(50);
    let mut passed = Duration::ZERO;
    while passed < time {
        cx.executor().advance_clock(tick);
        cx.run_until_parked();
        passed += tick;
    }
    drop(watch);
    count.get()
}

#[gpui_kit::test]
fn a_running_step_has_an_edge_that_moves(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let scene = sample::picture(&sample::notes(2));
    let stage = Stage::open(cx, &scene, 1280., 820.);
    assert_eq!(
        redraws_while(cx, &stage, Duration::from_millis(400)),
        0,
        "a picture nothing is running in stays still"
    );
    stage.give(cx, |canvas, cx| {
        canvas.set_states(HashMap::from([(step("n1"), StepState::Running)]), cx);
    });
    assert!(redraws_while(cx, &stage, Duration::from_millis(400)) > 0);
}

#[gpui_kit::test]
fn reduced_motion_stops_the_running_edge(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    cx.update(|cx| cx.set_reduce_motion(true));
    let scene = sample::picture(&sample::notes(2));
    let stage = Stage::open(cx, &scene, 1280., 820.);
    stage.give(cx, |canvas, cx| {
        canvas.set_states(HashMap::from([(step("n1"), StepState::Running)]), cx);
    });
    // Let anything left over from the first frames finish, then watch.
    redraws_while(cx, &stage, Duration::from_millis(100));
    assert_eq!(redraws_while(cx, &stage, Duration::from_millis(400)), 0);
    // The step still says it is running, in words.
    stage.with(cx, |window, _| {
        assert_eq!(
            window.find(("workflow-flow-state", 1usize)).label(),
            Some("Running")
        );
    });
}

/// The time allowed for one frame of the largest workflow while it is moved
/// about. It is for an unoptimised test build on a machine busy with other
/// builds, where a frame took about 5 ms when this was written; an optimised
/// build has far more room. The counts of boxes built are the sharper check
/// that only what is in the pane is drawn.
const FRAME_BUDGET: Duration = Duration::from_millis(100);

#[gpui_kit::test]
fn the_largest_workflow_is_drawn_within_its_budget(cx: &mut TestAppContext) {
    let _runtime = start(cx, 100, ThemeMode::Dark);
    let definition = sample::largest();
    assert_eq!(definition.outline().len(), 200);
    let scene = sample::picture(&definition);
    assert_eq!(scene.boxes.len(), 201);
    let stage = Stage::open(cx, &scene, 1280., 820.);
    let drawn = |window: &Window| {
        (0..scene.boxes.len())
            .filter(|at| shown(window, *at).is_some())
            .count()
    };
    stage.with(cx, |window, cx| {
        // At a readable size only the boxes in the pane are built.
        let at_first = drawn(window);
        assert!(at_first > 0 && at_first < 30, "{at_first} boxes built");

        let moves = 24_u32;
        let started = Instant::now();
        for _ in 0..moves {
            window.scroll(
                "workflow-flow-canvas",
                ScrollDelta::Pixels(point(px(0.), px(-90.))),
                cx,
            );
        }
        // `scroll` draws two frames for each move.
        let each = started.elapsed() / (moves * 2);
        assert!(
            each < FRAME_BUDGET,
            "moving the largest workflow took {each:?} a frame"
        );
        let after_moving = drawn(window);
        assert!(
            after_moving > 0 && after_moving < 30,
            "{after_moving} boxes built"
        );
        assert!(shown(window, 0).is_none(), "the start has been left behind");

        // Zoomed right out there are more of them, and still not all.
        window.click("workflow-flow-fit", cx);
        frames(window, cx);
        let zoomed_out = drawn(window);
        assert!(
            zoomed_out > at_first && zoomed_out < scene.boxes.len(),
            "{zoomed_out} boxes built"
        );
        assert!(shown(window, 0).is_some(), "Fit starts from the first box");
        let started = Instant::now();
        for _ in 0..moves {
            window.scroll(
                "workflow-flow-canvas",
                ScrollDelta::Pixels(point(px(0.), px(-60.))),
                cx,
            );
        }
        let each = started.elapsed() / (moves * 2);
        assert!(
            each < FRAME_BUDGET,
            "moving the largest workflow zoomed out took {each:?} a frame"
        );
        check_nothing_overlaps(window, &scene, "the largest workflow, zoomed out");

        // The last step is one key away, and whole when the keyboard is on it.
        focus_picture(window, cx);
        window.press("end", cx);
        frames(window, cx);
        let pane = window.find("workflow-flow-canvas").bounds();
        let last = shown(window, scene.boxes.len() - 1).unwrap();
        assert!(inside(pane, last.bounds()));
    });
}

#[gpui_kit::test]
fn the_picture_keeps_its_contrast_in_both_themes(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let _runtime = start(cx, 100, mode);
        cx.update(|cx| {
            let t = design::tokens(cx);
            let w = t.workflow;
            let theme = cx.theme();
            // The backdrop and the box are opaque; the lane tints the backdrop.
            let lane = w.backdrop.blend(w.lane);
            for (what, ink, ground, least) in [
                ("words in a box", theme.foreground, w.box_fill, 4.5),
                ("quiet words in a box", t.text_secondary, w.box_fill, 4.5),
                ("a heading", t.text_secondary, w.backdrop, 4.5),
                ("the edge of a box", w.box_border, w.backdrop, 3.),
                ("the edge of a box in the lane", w.box_border, lane, 3.),
                (
                    "the edge of a line of the plan",
                    w.plan_border,
                    t.canvas,
                    3.,
                ),
                ("a line", theme.muted_foreground, w.backdrop, 3.),
                (
                    "a dotted line in the lane",
                    theme.muted_foreground,
                    lane,
                    3.,
                ),
                ("the ring on a box", theme.ring, w.backdrop, 3.),
                ("the kind icon", theme.link, w.box_fill, 3.),
                ("the done icon", theme.success, w.box_fill, 3.),
                ("the failed icon", theme.danger, w.box_fill, 3.),
                ("the needs-you icon", theme.warning, w.box_fill, 3.),
                ("the running edge", w.running, w.box_fill, 3.),
                ("the edge of a gap", theme.drag_border, w.backdrop, 3.),
            ] {
                let ratio = super::contrast(ink, ground);
                assert!(
                    ratio >= least,
                    "{what} has {ratio:.2}:1 in {mode:?}, and needs {least}:1"
                );
            }
            assert!(w.min_readable_zoom > w.zoom_min && w.min_readable_zoom < 1.);
            assert!(
                (w.text.0 * w.min_readable_zoom - w.min_text.0).abs() < 0.001,
                "below the readable zoom the words would be smaller than the smallest"
            );
        });
    }
}
