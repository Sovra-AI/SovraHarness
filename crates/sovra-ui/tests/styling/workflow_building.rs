//! Building a workflow: the list on the Workflows page, and the pane beside
//! the chat with its picture, its header, its sheets and its bands.
//!
//! The runtime is a loopback. Each test reads the commands the screens send
//! and scripts the events that answer them. The events are made with the
//! desk's own pure functions (`sovra_core::workflow_desk`), so what a test
//! shows the screens is what the real desk would have sent.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, Role, ScrollDelta,
    TestAppContext, Window, point, px, size,
};
use sovra_core::artifacts::ArtifactVersion;
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::workflow_desk::{
    Asked, ChangeKind, DeskCommand, DeskEvent, DeskRecord, DeskRefusal, KeptWhy, PersonAt,
    Proposal, Proposer, Settled, Tried, ViewParts, WorkflowRow, WorkflowView, evaluate_proposal,
    saved_text, view, widened_words,
};
use sovra_core::workflows::{
    ActionName, Definition, DoStep, Edit, FlowRect, FlowScene, IfStep, Input, Place, Reference,
    SequenceRef, Slot, Step, StepId, StopStep, Template, WaitFor, WaitStep, WorkflowId,
    apply_edits, builtin_actions, layout, widenings,
};
use sovra_core::{Command, Event, LocalZone, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

use crate::nav;

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const MODES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

// ---------------------------------------------------------------------------
// A desk that answers as the real one does
// ---------------------------------------------------------------------------

fn zone() -> LocalZone {
    LocalZone::utc()
}

fn step(name: &str) -> StepId {
    StepId::from(name)
}

fn wait(name: &str) -> Step {
    wait_for(name, 1)
}

fn wait_for(name: &str, minutes: u64) -> Step {
    Step::Wait(WaitStep {
        id: step(name),
        wait: WaitFor::Duration {
            ms: minutes * 60_000,
        },
    })
}

/// A finished step that shows a notification.
fn notify(name: &str) -> Step {
    Step::Do(DoStep {
        id: step(name),
        action: ActionName::from("notify.show"),
        connection: None,
        inputs: [("title", "Good morning"), ("text", "Here is your summary.")]
            .into_iter()
            .map(|(input, text)| {
                (
                    input.to_owned(),
                    Input::Value(sovra_core::workflows::Value::text(text)),
                )
            })
            .collect(),
    })
}

/// What each box of a picture is called, in the order of the boxes.
fn box_names(scene: &FlowScene) -> Vec<String> {
    scene
        .boxes
        .iter()
        .map(|one| {
            let kind = one.kind.words();
            match &one.number {
                Some(number) => format!("Step {number}, {kind}. {}", one.sentence),
                None => format!("{kind}. {}", one.sentence),
            }
        })
        .collect()
}

/// The same, as the window draws them.
fn drawn_names(window: &Window, count: usize) -> Vec<String> {
    (0..count)
        .map(|at| label(window, ("workflow-flow-box", at)))
        .collect()
}

fn stop(name: &str) -> Step {
    Step::Stop(StopStep {
        id: step(name),
        message: Template::plain("All done"),
    })
}

/// A step that shows a notification with nothing filled in yet.
fn unfinished(name: &str) -> Step {
    Step::Do(DoStep {
        id: step(name),
        action: ActionName::from("notify.show"),
        connection: None,
        inputs: [("title", "Title?"), ("text", "Message?")]
            .into_iter()
            .map(|(input, ask)| {
                (
                    input.to_owned(),
                    Input::Blank {
                        ask: ask.to_owned(),
                    },
                )
            })
            .collect(),
    })
}

fn add(at: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, at),
        step,
    }
}

/// One workflow as the desk keeps it: the working copy, its record and its
/// kept versions. Every event it gives carries the view the real desk builds.
struct Model {
    definition: Definition,
    record: DeskRecord,
    versions: Vec<ArtifactVersion>,
    undo: bool,
    redo: bool,
    clock: i64,
}

impl Model {
    fn new(id: &str, title: &str, edits: &[Edit]) -> Self {
        let draft = Definition::draft(WorkflowId::from(id), title);
        let definition = if edits.is_empty() {
            draft
        } else {
            apply_edits(&draft, edits, &builtin_actions())
                .unwrap()
                .definition
        };
        Self {
            definition,
            record: DeskRecord::default(),
            versions: Vec::new(),
            undo: false,
            redo: false,
            clock: 1_800_000_000_000,
        }
    }

    fn id(&self) -> WorkflowId {
        self.definition.id.clone()
    }

    fn now(&mut self) -> Timestamp {
        self.clock += 60_000;
        Timestamp(self.clock)
    }

    fn proposals(&self) -> Vec<Proposal> {
        self.record
            .proposals
            .iter()
            .filter_map(|stored| {
                evaluate_proposal(stored, &self.definition, &builtin_actions(), &zone()).ok()
            })
            .collect()
    }

    fn view(&self) -> Box<WorkflowView> {
        // The person in these tests has tried the workflow as it is now, and
        // the try worked. Turning on waits for that, and these tests are
        // about everything else that decides it.
        let mut record = self.record.clone();
        record.note_try(Tried::new(
            self.definition.hash(),
            Timestamp(self.clock),
            true,
            None,
        ));
        Box::new(view(
            &ViewParts {
                definition: &self.definition,
                record: &record,
                versions: &self.versions,
                proposals: &self.proposals(),
                can_undo: self.undo,
                can_redo: self.redo,
                created_at: Timestamp(1_800_000_000_000),
                updated_at: Timestamp(self.clock),
            },
            &builtin_actions(),
            &zone(),
        ))
    }

    fn scene(&self) -> FlowScene {
        layout(&self.definition, &builtin_actions(), &zone())
    }

    fn opened(&self) -> DeskEvent {
        DeskEvent::Opened { view: self.view() }
    }

    /// The person's change, made as the desk makes it.
    fn edit(&mut self, edits: &[Edit]) -> DeskEvent {
        let applied = apply_edits(&self.definition, edits, &builtin_actions()).unwrap();
        self.definition = applied.definition;
        self.record.note_change(Proposer::Person);
        self.undo = true;
        self.redo = false;
        self.now();
        DeskEvent::Changed {
            view: self.view(),
            change: ChangeKind::Edited,
            by: Proposer::Person,
            widened: applied.widens,
        }
    }

    fn keep(&mut self, why: KeptWhy) -> u32 {
        let at = self.now();
        let version = u32::try_from(self.versions.len()).unwrap();
        let before = self.versions.last().map_or_else(
            || Definition::draft(self.id(), ""),
            |kept| Definition::from_json(&kept.content).unwrap(),
        );
        let widened = widened_words(&before, &self.definition, &builtin_actions());
        self.versions.push(ArtifactVersion {
            content: saved_text(&self.definition).unwrap(),
            saved_at: at,
        });
        self.record
            .note_version(version, at, self.definition.hash(), widened, why);
        version
    }

    fn kept(&mut self) -> DeskEvent {
        let version = self.keep(KeptWhy::Asked);
        DeskEvent::Changed {
            view: self.view(),
            change: ChangeKind::VersionKept { version },
            by: Proposer::Person,
            widened: Vec::new(),
        }
    }

    fn turned_on(&mut self) -> DeskEvent {
        let version = self.keep(KeptWhy::TurnedOn);
        let at = self.now();
        self.record
            .turn_on(self.definition.hash(), version, PersonAt::ThisComputer, at);
        DeskEvent::TurnedOn { view: self.view() }
    }

    fn turned_off(&mut self) -> DeskEvent {
        self.record.turn_off();
        DeskEvent::TurnedOff { view: self.view() }
    }

    /// Sovra's helper proposes something that lets the workflow do more.
    fn proposed(&mut self, edits: Vec<Edit>) -> DeskEvent {
        let at = self.now();
        let proposal = self.record.add_proposal(edits, at);
        DeskEvent::ProposalWaiting {
            view: self.view(),
            proposal,
        }
    }

    fn row(&self) -> WorkflowRow {
        WorkflowRow::of(&self.view())
    }
}

// ---------------------------------------------------------------------------
// A window with the whole workspace in it
// ---------------------------------------------------------------------------

struct Desk {
    window: gpui_kit::WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn desk(cx: &mut TestAppContext, (width, height, scale): (f32, f32, u16), mode: ThemeMode) -> Desk {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let desk = Desk {
        window,
        shell: shell.unwrap(),
        commands,
        events,
    };
    desk.events
        .send_blocking(Event::Skills(SkillEvent::Loaded {
            skills: builtin_skills(),
            issues: Vec::new(),
        }))
        .unwrap();
    settle(cx);
    desk
}

impl Desk {
    /// Does something in the window, after a frame is drawn and with what
    /// follows from it finished.
    fn with<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = cx
            .update_window(self.window.into(), |_, window, cx| {
                frames(window, cx);
                let result = act(window, cx);
                frames(window, cx);
                result
            })
            .unwrap();
        settle(cx);
        result
    }

    /// What the desk says, folded and drawn.
    fn tell(&self, cx: &mut TestAppContext, event: DeskEvent) {
        self.events
            .send_blocking(Event::WorkflowDesk(event))
            .unwrap();
        settle(cx);
        self.with(cx, |_, _| ());
    }

    /// Every command sent to the workflow desk since this was last asked.
    fn sent(&self) -> Vec<DeskCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::WorkflowDesk(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn tab(&self, cx: &mut TestAppContext) -> NavTab {
        let shell = self.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().active_tab)
    }

    /// Opens Workflows and lists `rows`.
    fn list(&self, cx: &mut TestAppContext, rows: Vec<WorkflowRow>) {
        self.with(cx, |window, cx| {
            nav::click_in_sidebar(window, "nav-workflows", cx);
        });
        assert_eq!(self.sent(), [DeskCommand::List]);
        self.tell(cx, DeskEvent::Listed { workflows: rows });
    }

    /// Opens `model` from its row in the list, as a person does.
    fn open(&self, cx: &mut TestAppContext, model: &Model) {
        self.list(cx, vec![model.row()]);
        self.with(cx, |window, cx| {
            reveal(
                window,
                "sovra-workflows-view",
                ("workflows-row", 0usize),
                cx,
            );
            window.click(("workflows-row", 0usize), cx);
        });
        assert_eq!(self.sent(), [DeskCommand::Open { id: model.id() }]);
        assert_eq!(self.tab(cx), NavTab::Chat);
        self.tell(cx, model.opened());
    }
}

/// The picture measures its pane while it draws, then builds its boxes for
/// that pane on the next frame.
fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

fn there(window: &Window, id: impl Into<ElementId>) -> bool {
    window.try_find(id).is_some()
}

/// Turns the wheel over the left edge of a scrolling page, where nothing else
/// takes it: the picture keeps the wheel for itself.
fn wheel(window: &mut Window, scroller: &'static str, delta: Pixels, cx: &mut App) {
    use gpui_kit::InputEvent as _;
    let bounds = window.find(scroller).bounds();
    let position = point(bounds.left() + px(2.), bounds.center().y);
    window.pointer_move(position, None, cx);
    window.dispatch_event(
        gpui_kit::ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), delta)),
            modifiers: window.modifiers(),
            ..Default::default()
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
}

/// Scrolls `scroller` until the part is inside it.
fn reveal(window: &mut Window, scroller: &'static str, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..80 {
        window.render_frame(cx);
        let part = window.find(id.clone()).bounds();
        let page = window.find(scroller).bounds();
        let inside = part.top() >= page.top() - px(1.) && part.bottom() <= page.bottom() + px(1.);
        let tall = part.size.height > page.size.height && part.top() >= page.top() - px(1.);
        if inside || tall {
            return;
        }
        let delta = if part.top() < page.top() {
            page.top() - part.top()
        } else {
            (page.bottom() - part.bottom()).max(page.top() - part.top())
        };
        wheel(window, scroller, delta, cx);
    }
    panic!("{id:?} must be reachable by scrolling {scroller}");
}

/// Presses a part of the pane, scrolling the pane to it first.
fn press(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    reveal(window, "workflow-pane", id.clone(), cx);
    window.click(id, cx);
    frames(window, cx);
}

fn inside_across(part: Bounds<Pixels>, frame: Bounds<Pixels>) -> bool {
    part.left() >= frame.left() - px(1.) && part.right() <= frame.right() + px(1.)
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    a.left() < b.right() - slack
        && b.left() < a.right() - slack
        && a.top() < b.bottom() - slack
        && b.top() < a.bottom() - slack
}

/// Nothing the pane shows runs past its sides, and no two of `controls`
/// cover each other.
fn check_fits(window: &Window, controls: &[&'static str], context: &str) {
    let pane = window.find("workflow-pane").bounds();
    let inside = ElementId::Name("workflow-pane".into());
    for element in window.elements() {
        if !element.path().contains(&inside) || !element.visible() {
            continue;
        }
        // The picture cuts off what is outside it on purpose: it pans.
        if element
            .path()
            .contains(&ElementId::Name("workflow-flow-canvas".into()))
        {
            continue;
        }
        let bounds = element.bounds();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            continue;
        }
        assert!(
            inside_across(bounds, pane),
            "{:?} runs past the side of the pane at {context}: {bounds:?} in {pane:?}",
            element.path()
        );
    }
    let drawn: Vec<(&str, Bounds<Pixels>)> = controls
        .iter()
        .filter_map(|id| Some((*id, window.try_find(*id)?.bounds())))
        .collect();
    for (index, (name, bounds)) in drawn.iter().enumerate() {
        assert!(
            bounds.size.width > px(0.) && bounds.size.height > px(0.),
            "{name} has no size at {context}"
        );
        for (other, other_bounds) in &drawn[index + 1..] {
            assert!(
                !overlap(*bounds, *other_bounds),
                "{name} and {other} overlap at {context}: {bounds:?} {other_bounds:?}"
            );
        }
    }
}

/// Walks the pane with the Tab key and says which of `wanted` it reached.
fn tab_reaches(window: &mut Window, wanted: &[&'static str], cx: &mut App) -> Vec<&'static str> {
    let mut reached = Vec::new();
    for _ in 0..80 {
        window.press("tab", cx);
        window.render_frame(cx);
        for id in wanted {
            if !reached.contains(id)
                && window
                    .try_find(*id)
                    .is_some_and(|one| one.focused() == Some(true))
            {
                reached.push(*id);
            }
        }
        if reached.len() == wanted.len() {
            break;
        }
    }
    reached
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
            .find_map(|(at, one)| {
                Some((
                    one.rect,
                    window.try_find(("workflow-flow-box", at))?.bounds(),
                ))
            })
            .expect("a box is on screen");
        let unit = drawn.size.width / units(rect.width);
        Self {
            unit,
            left: drawn.left() - unit * units(rect.x),
            top: drawn.top() - unit * units(rect.y),
        }
    }

    fn middle(&self, rect: FlowRect) -> Point<Pixels> {
        point(
            self.left + self.unit * (units(rect.x) + units(rect.width) / 2.),
            self.top + self.unit * (units(rect.y) + units(rect.height) / 2.),
        )
    }
}

/// The box a step is drawn in.
fn box_of(scene: &FlowScene, name: &str) -> usize {
    scene
        .boxes
        .iter()
        .position(|one| one.step.as_ref() == Some(&step(name)))
        .unwrap()
}

/// Presses a box of the picture. The picture draws only what is inside it, so
/// a box that is out of sight is brought in first, as a person would with Fit.
fn press_box(window: &mut Window, at: usize, cx: &mut App) {
    reveal(window, "workflow-pane", "workflow-flow-canvas", cx);
    let drawn = |window: &Window| {
        let canvas = window.find("workflow-flow-canvas").bounds();
        window
            .try_find(("workflow-flow-box", at))
            .is_some_and(|one| canvas.contains(&one.bounds().center()))
    };
    if !drawn(window) {
        window.click("workflow-flow-fit", cx);
        frames(window, cx);
    }
    assert!(drawn(window), "box {at} is in the picture after Fit");
    // The pane may be scrolled so that this part of the picture is under its edge.
    reveal(window, "workflow-pane", ("workflow-flow-box", at), cx);
    window.click(("workflow-flow-box", at), cx);
}

// ---------------------------------------------------------------------------
// The Workflows page
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_list_is_looked_for_then_empty_then_shows_every_workflow_and_its_state(
    cx: &mut TestAppContext,
) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            desk.with(cx, |window, cx| {
                nav::click_in_sidebar(window, "nav-workflows", cx);
            });
            // Showing the page asks for the list, and says it is looking.
            assert_eq!(desk.sent(), [DeskCommand::List], "{where_}");
            desk.with(cx, |window, _| {
                let looking = window.find("workflows-loading");
                assert_eq!(looking.role(), Some(Role::Status), "{where_}");
                assert_eq!(
                    looking.label(),
                    Some("Looking for your workflows…"),
                    "{where_}"
                );
                assert!(!there(window, "workflows-empty"), "{where_}");
                // What this version cannot do yet is said honestly.
                let status = label(window, "workflows-status");
                assert!(
                    status.contains("You can build and change a workflow by hand here")
                        && status.contains("can build a draft when you ask it in an ordinary chat")
                        && status.contains("workflows cannot run yet"),
                    "{where_}: {status}"
                );
                assert_eq!(
                    label(window, "workflows-describe"),
                    "Describe a task in chat",
                    "{where_}"
                );
                assert_eq!(
                    label(window, "workflows-new"),
                    "Start an empty workflow",
                    "{where_}"
                );
            });

            desk.tell(
                cx,
                DeskEvent::Listed {
                    workflows: Vec::new(),
                },
            );
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflows-loading"), "{where_}");
                assert!(
                    label(window, "workflows-empty").starts_with("You have no workflows yet."),
                    "{where_}"
                );
            });

            // One of each: ready, on with changes, a suggestion waiting, not
            // ready, and one whose file cannot be read.
            let ready = Model::new("a", "Morning summary", &[add(0, wait("pause"))]);
            let mut changed = Model::new("b", "File my invoices", &[add(0, wait("pause"))]);
            changed.turned_on();
            changed.edit(&[add(1, wait("again"))]);
            let mut waiting = Model::new(
                "c",
                "Tell me about the washing",
                &[add(0, wait("pause")), add(1, stop("end"))],
            );
            waiting.proposed(vec![Edit::RemoveStep { step: step("end") }]);
            let draft = Model::new("d", "Water the plants", &[add(0, unfinished("tell"))]);
            let broken = WorkflowRow {
                on: true,
                ready: false,
                problem: Some("Sovra cannot read this workflow's file.".to_owned()),
                ..Model::new("e", "An old one", &[]).row()
            };
            desk.tell(
                cx,
                DeskEvent::Listed {
                    workflows: vec![
                        ready.row(),
                        changed.row(),
                        waiting.row(),
                        draft.row(),
                        broken,
                    ],
                },
            );
            desk.with(cx, |window, cx| {
                assert!(!there(window, "workflows-empty"), "{where_}");
                // The list is in the order of the names.
                for (at, name) in [
                    "An old one. On. Sovra cannot read this workflow's file.",
                    "File my invoices. On. Changes not in use yet. Open this workflow",
                    "Morning summary. Off. Ready. Open this workflow",
                    "Tell me about the washing. Off. A change is waiting for you. Not ready yet. \
                     Open this workflow",
                    "Water the plants. Off. Not ready yet. Open this workflow",
                ]
                .into_iter()
                .enumerate()
                {
                    reveal(window, "sovra-workflows-view", ("workflows-row", at), cx);
                    assert_eq!(label(window, ("workflows-row", at)), name, "{where_}");
                    let column = window.find("workflows-column").bounds();
                    let row = window.find(("workflows-row", at)).bounds();
                    assert!(
                        inside_across(row, column) && row.size.height > px(0.),
                        "row {at} leaves its column at {where_}: {row:?} in {column:?}"
                    );
                    // On or Off is a word of its own, not a colour.
                    let state = window.find(("workflows-row-state", at));
                    assert_eq!(
                        state.label(),
                        Some(if at < 2 { "On" } else { "Off" }),
                        "{where_}"
                    );
                    assert!(inside_across(state.bounds(), row), "{where_}");
                }
                // The one that cannot be read says so in a line, and is not a
                // button that opens nothing.
                let broken = window.find(("workflows-row", 0usize));
                assert_eq!(broken.role(), Some(Role::Group), "{where_}");
                assert_eq!(
                    label(window, ("workflows-row-problem", 0usize)),
                    "This workflow cannot be opened. Sovra cannot read this workflow's file.",
                    "{where_}"
                );
            });

            // It can still be turned off, and deleted by asking twice.
            desk.with(cx, |window, cx| {
                reveal(
                    window,
                    "sovra-workflows-view",
                    ("workflows-row-off", 0usize),
                    cx,
                );
                window.click(("workflows-row-off", 0usize), cx);
            });
            assert_eq!(
                desk.sent(),
                [DeskCommand::TurnOff {
                    id: WorkflowId::from("e")
                }],
                "{where_}"
            );
            desk.with(cx, |window, cx| {
                reveal(
                    window,
                    "sovra-workflows-view",
                    ("workflows-row-delete", 0usize),
                    cx,
                );
                window.click(("workflows-row-delete", 0usize), cx);
            });
            assert_eq!(desk.sent(), [], "the first press only asks at {where_}");
            desk.with(cx, |window, cx| {
                assert_eq!(
                    label(window, ("workflows-row-delete", 0usize)),
                    "Click again to delete An old one",
                    "{where_}"
                );
                window.click(("workflows-row-delete", 0usize), cx);
            });
            assert_eq!(
                desk.sent(),
                [DeskCommand::Delete {
                    id: WorkflowId::from("e")
                }],
                "{where_}"
            );

            // A list that cannot be read says why and offers another try.
            desk.tell(
                cx,
                DeskEvent::Failed {
                    id: None,
                    request_id: None,
                    message: "Sovra could not open your workflows.".to_owned(),
                },
            );
            desk.with(cx, |window, cx| {
                reveal(window, "sovra-workflows-view", "workflows-list-failed", cx);
                let failed = window.find("workflows-list-failed");
                assert_eq!(failed.role(), Some(Role::Alert), "{where_}");
                assert_eq!(
                    failed.label(),
                    Some("Sovra could not open your workflows."),
                    "{where_}"
                );
                reveal(window, "sovra-workflows-view", "workflows-list-retry", cx);
                window.click("workflows-list-retry", cx);
            });
            assert_eq!(desk.sent(), [DeskCommand::List], "{where_}");
            desk.with(cx, |window, _| window.remove_window());
        }
    }
}

#[gpui_kit::test]
fn an_empty_workflow_is_named_in_place_made_and_opened(cx: &mut TestAppContext) {
    for size in SIZES {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        desk.list(cx, Vec::new());
        // The name is asked for on the page itself, with the keyboard in the box.
        desk.with(cx, |window, cx| {
            reveal(window, "sovra-workflows-view", "workflows-new", cx);
            window.click("workflows-new", cx);
        });
        desk.with(cx, |window, cx| {
            assert!(!there(window, "workflows-new"), "{where_}");
            let name = window.find("workflows-new-name");
            assert_eq!(name.label(), Some("Name for the new workflow"), "{where_}");
            assert_eq!(name.focused(), Some(true), "{where_}");
            window.input("Morning summary", cx);
            window.press("enter", cx);
        });
        let sent = desk.sent();
        let [
            DeskCommand::CreateDraft {
                request_id,
                title,
                description,
                by: Proposer::Person,
            },
        ] = sent.as_slice()
        else {
            panic!("Enter makes one empty workflow at {where_}: {sent:?}");
        };
        assert_eq!(
            (title.as_str(), description.as_str()),
            ("Morning summary", "")
        );
        desk.with(cx, |window, cx| {
            // While it is being made the button says so and cannot be pressed twice.
            reveal(window, "sovra-workflows-view", "workflows-new-create", cx);
            let create = window.find("workflows-new-create");
            assert_eq!(create.disabled(), Some(true), "{where_}");
        });

        // A refusal stays beside the name, which is kept to be changed.
        desk.tell(
            cx,
            DeskEvent::Refused {
                id: None,
                request_id: Some(*request_id),
                refusal: DeskRefusal::plain(
                    Asked::Create,
                    Proposer::Person,
                    "You already keep 500 workflows, which is the most Sovra keeps.",
                )
                .with_fix("Delete one you no longer use, then make the new one."),
            },
        );
        desk.with(cx, |window, cx| {
            reveal(window, "sovra-workflows-view", "workflows-new-problem", cx);
            assert_eq!(
                label(window, "workflows-new-problem"),
                "You already keep 500 workflows, which is the most Sovra keeps. Delete one you \
                 no longer use, then make the new one.",
                "{where_}"
            );
            assert_eq!(
                window.find("workflows-new-name").value(),
                Some("Morning summary"),
                "{where_}"
            );
            reveal(window, "sovra-workflows-view", "workflows-new-create", cx);
            window.click("workflows-new-create", cx);
        });
        let sent = desk.sent();
        let [DeskCommand::CreateDraft { request_id, .. }] = sent.as_slice() else {
            panic!("Create asks again at {where_}: {sent:?}");
        };

        // Made: it opens beside the chat, and the pane asks for nothing else
        // than the workflow itself.
        let model = Model::new("w1", "Morning summary", &[]);
        desk.tell(
            cx,
            DeskEvent::Created {
                request_id: *request_id,
                by: Proposer::Person,
                view: model.view(),
            },
        );
        assert_eq!(desk.tab(cx), NavTab::Chat, "{where_}");
        assert_eq!(
            desk.sent(),
            [DeskCommand::Open { id: model.id() }],
            "{where_}"
        );
        desk.with(cx, |window, _| {
            assert!(window.find("workflow-pane").visible(), "{where_}");
            assert_eq!(
                label(window, "workflow-name"),
                "Morning summary. Press to rename this workflow",
                "{where_}"
            );
            // An empty workflow says what is missing and how to begin.
            assert_eq!(
                label(window, "workflow-status"),
                "Draft: 1 thing to fill in",
                "{where_}"
            );
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn cancel_and_escape_leave_the_page_as_it_was(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.list(cx, Vec::new());
    for leave in ["cancel", "escape"] {
        desk.with(cx, |window, cx| {
            window.click("workflows-new", cx);
        });
        desk.with(cx, |window, cx| {
            window.input("Half a name", cx);
            if leave == "cancel" {
                window.click("workflows-new-cancel", cx);
            } else {
                window.press("escape", cx);
            }
        });
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflows-new-form"), "{leave}");
            assert!(there(window, "workflows-new"), "{leave}");
        });
        assert_eq!(desk.sent(), [], "{leave} makes nothing");
    }
}

// ---------------------------------------------------------------------------
// The pane: where it sits, and that it fits
// ---------------------------------------------------------------------------

const HEADER: [&str; 8] = [
    "workflow-name",
    "workflow-close",
    "workflow-on",
    "workflow-undo",
    "workflow-redo",
    "workflow-can-do",
    "workflow-versions",
    "workflow-more",
];

#[gpui_kit::test]
fn the_pane_fits_and_every_control_is_reached_by_keyboard_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let (width, height, _) = size;
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let mut model = Model::new(
                "w1",
                "File my invoices when they arrive in the folder",
                &[add(0, wait("pause"))],
            );
            // Something has been done and undone, so every control is live.
            (model.undo, model.redo) = (true, true);
            desk.open(cx, &model);
            desk.with(cx, |window, cx| {
                let pane = window.find("workflow-pane");
                assert_eq!(pane.role(), Some(Role::ScrollView), "{where_}");
                assert_eq!(pane.label(), Some("Workflow"), "{where_}");
                let pane = pane.bounds();
                let body = window.find("sovra-main-workspace").bounds();
                assert!(
                    pane.left() >= px(0.)
                        && pane.right() <= px(width) + px(1.)
                        && pane.top() >= px(0.)
                        && pane.bottom() <= px(height) + px(1.),
                    "the pane leaves the window at {where_}: {pane:?}"
                );
                let slot = window.find("side-pane").bounds();
                if width >= 2560. {
                    // Large or wider: half the room, with the chat beside it.
                    let sidebar = window.find("sovra-sidebar").bounds();
                    let half = (body.size.width - sidebar.size.width) / 2.;
                    assert!(
                        (slot.size.width - half).abs() <= px(1.),
                        "the workflow does not share the room at {where_}: {slot:?}"
                    );
                    assert!(
                        window.find("sovra-chat-main").bounds().right() <= slot.left() + px(1.),
                        "{where_}"
                    );
                    assert_eq!(
                        label(window, "workflow-close"),
                        "Close this workflow",
                        "{where_}"
                    );
                    // Full size covers the chat, and Show the chat puts it back.
                    window.click("workflow-full", cx);
                    frames(window, cx);
                    assert_eq!(window.find("side-pane").bounds(), body, "{where_}");
                    window.click("workflow-full", cx);
                    frames(window, cx);
                    assert_eq!(window.find("side-pane").bounds(), slot, "{where_}");
                } else {
                    // Below Large it covers the chat and says the way back.
                    assert_eq!(slot, body, "the workflow leaves chat showing at {where_}");
                    assert!(!there(window, "workflow-full"), "{where_}");
                    assert_eq!(label(window, "workflow-close"), "Back to chat", "{where_}");
                }
                check_fits(window, &HEADER, &where_);

                // The pane took the keyboard when it opened, and Tab reaches
                // every control in its header, the picture and the list.
                let mut wanted = HEADER.to_vec();
                wanted.extend(["workflow-flow-canvas", "workflow-read-steps"]);
                let reached = tab_reaches(window, &wanted, cx);
                assert_eq!(reached.len(), wanted.len(), "{where_}: reached {reached:?}");
            });

            // A step with blanks: the reasons it cannot be turned on take
            // room in the header, and everything still fits.
            desk.tell(cx, model.edit(&[add(1, unfinished("tell"))]));
            desk.with(cx, |window, _| {
                assert!(there(window, "workflow-blockers"), "{where_}");
                check_fits(window, &HEADER, &format!("blocked {where_}"));
            });

            // Each thing that opens inside it fits too.
            for (open, sheet) in [
                ("workflow-can-do", "workflow-card"),
                ("workflow-versions", "workflow-versions-sheet"),
            ] {
                desk.with(cx, |window, cx| press(window, open, cx));
                desk.with(cx, |window, cx| {
                    assert!(there(window, sheet), "{open} at {where_}");
                    check_fits(window, &HEADER, &format!("{sheet} {where_}"));
                    let reached = tab_reaches(window, &["workflow-sheet-close"], cx);
                    assert_eq!(reached, ["workflow-sheet-close"], "{sheet} at {where_}");
                    window.press("escape", cx);
                });
                desk.with(cx, |window, _| {
                    assert!(!there(window, sheet), "Escape closes {sheet} at {where_}");
                });
            }

            // With both bands showing, the header still fits and the answers
            // to a suggestion are the same size.
            desk.tell(cx, model.edit(&[Edit::RemoveStep { step: step("tell") }]));
            desk.tell(cx, model.edit(&[add(1, stop("end"))]));
            desk.tell(cx, model.turned_on());
            desk.tell(cx, model.edit(&[add(1, wait("again"))]));
            desk.tell(
                cx,
                model.proposed(vec![Edit::RemoveStep { step: step("end") }]),
            );
            desk.with(cx, |window, cx| {
                check_fits(
                    window,
                    &["workflow-proposal-accept", "workflow-proposal-decline"],
                    &where_,
                );
                reveal(window, "workflow-pane", "workflow-proposal-accept", cx);
                let (yes, no) = (
                    window.find("workflow-proposal-accept").bounds(),
                    window.find("workflow-proposal-decline").bounds(),
                );
                assert!(
                    (yes.size.width - no.size.width).abs() <= px(1.)
                        && (yes.size.height - no.size.height).abs() <= px(1.),
                    "Accept and Decline differ in size at {where_}: {yes:?} {no:?}"
                );
                reveal(window, "workflow-pane", "workflow-use-version", cx);
                check_fits(window, &["workflow-use-version"], &where_);
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// ---------------------------------------------------------------------------
// The header
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn each_header_control_sends_exactly_its_command(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, wait("pause")), add(1, stop("end"))],
    );
    desk.open(cx, &model);
    let id = model.id();

    // Nothing has been changed yet, so there is nothing to undo or redo.
    desk.with(cx, |window, cx| {
        assert_eq!(window.find("workflow-undo").disabled(), Some(true));
        assert_eq!(window.find("workflow-redo").disabled(), Some(true));
        assert_eq!(label(window, "workflow-status"), "Ready to turn on");
        window.click("workflow-undo", cx);
        window.press("ctrl-z", cx);
    });
    assert_eq!(desk.sent(), []);

    // After a change Undo is on, by its button and by the usual keys.
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-happened"), "Saved.");
        assert_ne!(window.find("workflow-undo").disabled(), Some(true));
        assert_eq!(window.find("workflow-redo").disabled(), Some(true));
        window.click("workflow-undo", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::Undo { id: id.clone() }]);
    desk.with(cx, |window, cx| {
        window.press("ctrl-z", cx);
        // Redo has nothing to do yet, by either of its keys.
        window.press("ctrl-shift-z", cx);
        window.press("ctrl-y", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::Undo { id: id.clone() }]);

    model.undo = false;
    model.redo = true;
    let undone = DeskEvent::Changed {
        view: model.view(),
        change: ChangeKind::Undone,
        by: Proposer::Person,
        widened: Vec::new(),
    };
    desk.tell(cx, undone);
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-happened"), "Undone. Saved.");
        assert_eq!(window.find("workflow-undo").disabled(), Some(true));
        window.click("workflow-redo", cx);
        window.press("ctrl-shift-z", cx);
        window.press("ctrl-y", cx);
        window.press("ctrl-z", cx);
    });
    assert_eq!(
        desk.sent(),
        [
            DeskCommand::Redo { id: id.clone() },
            DeskCommand::Redo { id: id.clone() },
            DeskCommand::Redo { id: id.clone() },
        ]
    );

    // The name is the way to rename: a box in its place, Enter to keep it.
    desk.with(cx, |window, cx| window.click("workflow-name", cx));
    desk.with(cx, |window, cx| {
        let name = window.find("workflow-name-input");
        assert_eq!(name.label(), Some("Name of this workflow"));
        assert_eq!(name.value(), Some("Morning summary"));
        assert_eq!(name.focused(), Some(true));
        window.press("ctrl-a", cx);
        window.input("Evening summary", cx);
        window.press("enter", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::ApplyEdits {
            id: id.clone(),
            edits: vec![Edit::Rename {
                title: Some("Evening summary".to_owned()),
                description: None,
            }],
            by: Proposer::Person,
        }]
    );
    desk.tell(
        cx,
        model.edit(&[Edit::Rename {
            title: Some("Evening summary".to_owned()),
            description: None,
        }]),
    );
    // The same name again, or no name at all, changes nothing.
    for typed in ["Evening summary", "   "] {
        desk.with(cx, |window, cx| {
            assert_eq!(
                label(window, "workflow-name"),
                "Evening summary. Press to rename this workflow"
            );
            window.click("workflow-name", cx);
        });
        desk.with(cx, |window, cx| {
            window.press("ctrl-a", cx);
            window.input(typed, cx);
            window.click("workflow-name-save", cx);
        });
        assert_eq!(desk.sent(), [], "{typed:?}");
    }
    // Escape leaves the name as it was.
    desk.with(cx, |window, cx| window.click("workflow-name", cx));
    desk.with(cx, |window, cx| {
        window.input("Something else", cx);
        window.press("escape", cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-name-input"));
        assert!(there(window, "workflow-name"));
    });
    assert_eq!(desk.sent(), []);

    // More holds Keep this version and Delete, and Escape puts it away.
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-keep-version"));
        window.click("workflow-more", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-delete"));
        window.press("escape", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-keep-version"));
        window.click("workflow-more", cx);
    });
    desk.with(cx, |window, cx| window.click("workflow-keep-version", cx));
    assert_eq!(desk.sent(), [DeskCommand::KeepVersion { id: id.clone() }]);
    desk.tell(cx, model.kept());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-happened"), "Kept as version 1.");
        assert!(!there(window, "workflow-keep-version"));
    });

    // The switch turns on the workflow that is on screen, from this computer.
    let seen = model.view().hash;
    desk.with(cx, |window, cx| {
        let switch = window.find("workflow-on");
        assert_eq!(switch.checked(), Some(false));
        assert_eq!(switch.label(), Some("This workflow is off. Turn it on"));
        window.click("workflow-on", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::TurnOn {
            id: id.clone(),
            seen,
            by: PersonAt::ThisComputer,
        }]
    );
    desk.tell(cx, model.turned_on());
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-status"), "On");
        let switch = window.find("workflow-on");
        assert_eq!(switch.checked(), Some(true));
        assert_eq!(switch.label(), Some("This workflow is on. Turn it off"));
        window.click("workflow-on", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::TurnOff { id }]);
    desk.tell(cx, model.turned_off());
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-status"), "Off");
        assert_eq!(label(window, "workflow-happened"), "Off.");
        // Close puts the pane away and sends nothing: all of it was saved.
        window.click("workflow-close", cx);
    });
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
    assert_eq!(desk.sent(), []);
}

#[gpui_kit::test]
fn turning_on_is_blocked_with_its_reasons_then_allowed(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let mut model = Model::new("w1", "Tell me", &[add(0, unfinished("tell"))]);
    desk.open(cx, &model);
    let blockers = model.view().turn_on_blockers.clone();
    assert_eq!(blockers.len(), 2, "one for each blank: {blockers:?}");
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-status"),
            "Draft: 2 things to fill in"
        );
        let switch = window.find("workflow-on");
        assert_eq!(switch.disabled(), Some(true));
        assert_eq!(
            switch.label(),
            Some("This workflow is off. It cannot be turned on yet")
        );
        // Every reason is a sentence beside the switch, not a tooltip.
        let reasons = window.find("workflow-blockers");
        assert_eq!(reasons.role(), Some(Role::Group));
        assert_eq!(reasons.label(), Some("Before it can be turned on"));
        for (at, reason) in blockers.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-blocker", at)),
                format!("To fix: {reason}")
            );
        }
        window.click("workflow-on", cx);
    });
    assert_eq!(desk.sent(), [], "a blocked switch sends nothing");

    // With the step that had blanks gone and a finished one in its place, the
    // reasons go and the switch works.
    desk.tell(
        cx,
        model.edit(&[
            Edit::RemoveStep { step: step("tell") },
            add(0, wait("pause")),
        ]),
    );
    let seen = model.view().hash;
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-blockers"));
        assert_eq!(label(window, "workflow-status"), "Ready to turn on");
        assert_ne!(window.find("workflow-on").disabled(), Some(true));
        window.click("workflow-on", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::TurnOn {
            id: model.id(),
            seen,
            by: PersonAt::ThisComputer,
        }]
    );

    // The desk can still refuse, and its reasons are shown as it gave them.
    desk.tell(
        cx,
        DeskEvent::Refused {
            id: Some(model.id()),
            request_id: None,
            refusal: DeskRefusal::plain(
                Asked::TurnOn,
                Proposer::Person,
                "This workflow has changed since you last looked at it. Look at it again, then \
                 turn it on.",
            ),
        },
    );
    desk.with(cx, |window, _| {
        let refused = window.find("workflow-refused");
        assert_eq!(refused.role(), Some(Role::Alert));
        assert_eq!(
            refused.label(),
            Some(
                "This workflow has changed since you last looked at it. Look at it again, then \
                 turn it on."
            )
        );
        // It is not about a step, so it is not under the picture.
        assert!(!there(window, "workflow-refusal"));
    });
}

#[gpui_kit::test]
fn changes_not_in_use_are_shown_and_a_version_that_can_do_more_is_asked_about_once(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, wait("pause")), add(1, stop("end"))],
    );
    model.turned_on();
    desk.open(cx, &model);
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-status"), "On");
        assert!(!there(window, "workflow-changes"));
    });

    // A change that lets it do nothing new: the band says so, and Use this
    // version puts it into use with no question.
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    let seen = model.view().hash;
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-status"),
            "On. Changes not in use yet"
        );
        let band = window.find("workflow-changes");
        assert_eq!(band.role(), Some(Role::Group));
        assert_eq!(band.label(), Some("Changes not in use yet"));
        assert_eq!(
            label(window, "workflow-changes-what"),
            "The workflow still runs as it was when you turned it on. Nothing it can do has \
             changed."
        );
        assert!(!there(window, ("workflow-changes-widens", 0usize)));
        press(window, "workflow-use-version", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::TurnOn {
            id: model.id(),
            seen,
            by: PersonAt::ThisComputer,
        }]
    );
    desk.tell(cx, model.turned_on());
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-changes"));
        assert_eq!(
            label(window, "workflow-happened"),
            "On. This version is the one in use."
        );
    });

    // A change that lets it do more: what it widens is listed in the band,
    // then shown by itself and asked about before it is put into use.
    desk.tell(cx, model.edit(&[Edit::RemoveStep { step: step("end") }]));
    let view = model.view();
    let widened: Vec<String> = view
        .widened_since_on
        .iter()
        .map(|more| more.words.clone())
        .collect();
    assert!(!widened.is_empty(), "taking a Stop out widens");
    desk.with(cx, |window, cx| {
        for (at, words) in widened.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-changes-widens", at)),
                format!("Lets it do more: {words}")
            );
        }
        press(window, "workflow-use-version", cx);
    });
    assert_eq!(desk.sent(), [], "it asks before it is put into use");
    desk.with(cx, |window, cx| {
        let sheet = window.find("workflow-use-sheet");
        assert_eq!(
            sheet.label(),
            Some("This version can do more than the one in use")
        );
        for (at, words) in widened.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-use-widens", at)),
                format!("Lets it do more: {words}")
            );
        }
        assert_eq!(label(window, "workflow-use-yes"), "Use this version");
        assert_eq!(label(window, "workflow-use-no"), "Not now");
        window.click("workflow-use-no", cx);
    });
    assert_eq!(desk.sent(), [], "Not now changes nothing");
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-use-sheet"));
        press(window, "workflow-use-version", cx);
    });
    desk.with(cx, |window, cx| window.click("workflow-use-yes", cx));
    assert_eq!(
        desk.sent(),
        [DeskCommand::TurnOn {
            id: model.id(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
        }]
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-use-sheet"));
    });

    // Turned off with those changes, the switch asks the same question.
    desk.tell(cx, model.turned_off());
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-changes"));
        window.click("workflow-on", cx);
    });
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-use-sheet"));
        window.click("workflow-use-yes", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::TurnOn {
            id: model.id(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
        }]
    );
}

#[gpui_kit::test]
fn what_sovras_helper_built_is_read_before_it_is_turned_on_for_the_first_time(
    cx: &mut TestAppContext,
) {
    const SAYS: &str =
        "Sovra's helper built parts of this. Read what it can do before you turn it on.";
    for size in [(1600., 1000., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Light);
        // Never turned on, and the helper changed it: nobody was asked about
        // those changes one by one.
        let mut model = Model::new("w1", "Morning summary", &[add(0, notify("tell"))]);
        model.record.note_change(Proposer::Helper);
        assert!(model.view().helper_built);
        desk.open(cx, &model);
        let seen = model.view().hash;
        desk.with(cx, |window, cx| {
            // It is said beside the switch, in a sentence, before anything is pressed.
            reveal(window, "workflow-pane", "workflow-helper-built", cx);
            assert_eq!(
                label(window, "workflow-helper-built"),
                format!("Worth knowing: {SAYS}"),
                "{where_}"
            );
            press(window, "workflow-on", cx);
        });
        assert_eq!(desk.sent(), [], "the switch asks first at {where_}");
        desk.with(cx, |window, cx| {
            let sheet = window.find("workflow-first-sheet");
            assert_eq!(
                sheet.label(),
                Some("Read what this can do before you turn it on"),
                "{where_}"
            );
            assert_eq!(label(window, "workflow-first-why"), SAYS, "{where_}");
            // Everything it can do is on the sheet, in the card's own words.
            let card = model.view().card.text();
            let mut parts = card
                .lines()
                .skip(1)
                .filter(|line| line.ends_with(':'))
                .map(|line| line.trim_end_matches(':').to_owned());
            for part in 1..=4_usize {
                assert_eq!(
                    Some(label(window, ("workflow-card-part", part))),
                    parts.next(),
                    "{where_}"
                );
            }
            check_fits(
                window,
                &["workflow-first-yes", "workflow-first-no"],
                &where_,
            );
            press(window, "workflow-first-no", cx);
        });
        assert_eq!(desk.sent(), [], "Not now turns nothing on at {where_}");
        desk.with(cx, |window, cx| {
            assert!(!there(window, "workflow-first-sheet"), "{where_}");
            press(window, "workflow-on", cx);
        });
        desk.with(cx, |window, cx| press(window, "workflow-first-yes", cx));
        assert_eq!(
            desk.sent(),
            [DeskCommand::TurnOn {
                id: model.id(),
                seen,
                by: PersonAt::ThisComputer,
            }],
            "{where_}"
        );

        // Once it has been turned on the person has read it: nothing more is
        // said, and turning it off and on again asks nothing.
        desk.tell(cx, model.turned_on());
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-first-sheet"), "{where_}");
            assert!(!there(window, "workflow-helper-built"), "{where_}");
        });
        desk.tell(cx, model.turned_off());
        desk.with(cx, |window, cx| press(window, "workflow-on", cx));
        assert_eq!(
            desk.sent(),
            [DeskCommand::TurnOn {
                id: model.id(),
                seen,
                by: PersonAt::ThisComputer,
            }],
            "{where_}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// The picture
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_drag_in_the_picture_is_the_edit_and_a_refusal_puts_the_box_back(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, wait_for("pause", 1)),
            add(1, wait_for("nap", 5)),
            add(2, stop("end")),
        ],
    );
    desk.open(cx, &model);
    let scene = model.scene();
    let nap = box_of(&scene, "nap");
    let before = scene
        .drop_targets
        .iter()
        .find(|target| target.slot == Slot::new(SequenceRef::Top, 0))
        .unwrap()
        .rect;
    let moved = Edit::MoveStep {
        step: step("nap"),
        to: Slot::new(SequenceRef::Top, 0),
    };
    let was = box_names(&scene);
    let after = box_names(&layout(
        &apply_edits(
            &model.definition,
            std::slice::from_ref(&moved),
            &builtin_actions(),
        )
        .unwrap()
        .definition,
        &builtin_actions(),
        &zone(),
    ));
    assert_ne!(was, after, "the move changes what the picture says");

    // Dropping the second step on the first gap asks for that move, by the person.
    desk.with(cx, |window, cx| {
        assert_eq!(drawn_names(window, was.len()), was);
        let grid = Grid::read(window, &scene);
        window.drag(grid.middle(scene.boxes[nap].rect), grid.middle(before), cx);
    });
    // The picture shows the move at once, before the desk has answered:
    // nothing snaps back while the change is being saved.
    desk.with(cx, |window, _| {
        assert_eq!(drawn_names(window, after.len()), after);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::ApplyEdits {
            id: model.id(),
            edits: vec![moved.clone()],
            by: Proposer::Person,
        }]
    );

    // The desk refuses: the box is back where it was, and the reason and the
    // fix are in a line under the picture.
    let refusal = DeskRefusal::plain(
        Asked::Edit,
        Proposer::Person,
        "Step 2 ends the workflow, so nothing can come after it.",
    )
    .with_fix("Put it after the last step.");
    desk.tell(
        cx,
        DeskEvent::Refused {
            id: Some(model.id()),
            request_id: None,
            refusal,
        },
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            drawn_names(window, was.len()),
            was,
            "the picture is as the workflow is"
        );
        reveal(window, "workflow-pane", "workflow-refusal", cx);
        let line = window.find("workflow-refusal");
        assert_eq!(line.role(), Some(Role::Alert));
        assert_eq!(
            line.label(),
            Some(
                "Step 2 ends the workflow, so nothing can come after it. Put it after the last \
                 step."
            )
        );
        assert!(!there(window, "workflow-refused"));
    });

    // The line stays until the next change that is made, then goes.
    desk.with(cx, |window, cx| window.click("workflow-can-do", cx));
    desk.with(cx, |window, cx| window.press("escape", cx));
    desk.with(cx, |window, _| assert!(there(window, "workflow-refusal")));
    desk.tell(cx, model.edit(&[moved]));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-refusal"));
        assert_eq!(drawn_names(window, after.len()), after);
    });

    // Dropping a box on empty room keeps it there, and Tidy puts all back.
    let scene = model.scene();
    let at = box_of(&scene, "pause");
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-flow-tidy"));
        let grid = Grid::read(window, &scene);
        let from = grid.middle(scene.boxes[at].rect);
        window.drag(
            from,
            point(from.x + grid.unit * 20., from.y + grid.unit * 2.),
            cx,
        );
    });
    let sent = desk.sent();
    let [
        DeskCommand::ApplyEdits {
            edits,
            by: Proposer::Person,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("one change by the person: {sent:?}");
    };
    let [
        Edit::PlaceBox {
            step: placed,
            place,
        },
    ] = edits.as_slice()
    else {
        panic!("a box was placed: {edits:?}");
    };
    assert_eq!(*placed, step("pause"));
    let tidy = scene.boxes[at].tidy;
    assert_eq!(
        *place,
        Place {
            x: tidy.x + 20,
            y: tidy.y + 2
        }
    );
    desk.tell(cx, model.edit(edits));
    desk.with(cx, |window, cx| window.click("workflow-flow-tidy", cx));
    assert_eq!(
        desk.sent(),
        [DeskCommand::ApplyEdits {
            id: model.id(),
            edits: vec![Edit::Tidy],
            by: Proposer::Person,
        }]
    );
}

#[gpui_kit::test]
fn a_step_is_added_from_a_plus_and_from_the_keyboard(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[]);
    desk.open(cx, &model);

    // The first step: the chooser names where it goes and each kind in plain
    // words. An If has nothing to look at yet, and says so in a sentence.
    desk.with(cx, |window, cx| {
        window.click(("workflow-flow-add", 0usize), cx);
    });
    desk.with(cx, |window, cx| {
        let sheet = window.find("workflow-add-sheet");
        assert_eq!(sheet.label(), Some("Add a step"));
        assert_eq!(
            label(window, "workflow-add-place"),
            "Where it goes: The first step."
        );
        for (kind, name) in [
            (
                "workflow-add-do",
                "Do. Do one thing, such as move a file or show a message.",
            ),
            (
                "workflow-add-ask",
                "Ask me first. Stop and ask you a yes-or-no question before going on.",
            ),
            (
                "workflow-add-wait",
                "Wait. Wait a while before the next step.",
            ),
            (
                "workflow-add-stop",
                "Stop. End the workflow here and say why.",
            ),
        ] {
            assert_eq!(label(window, kind), name);
            assert_ne!(window.find(kind).disabled(), Some(true), "{kind}");
        }
        assert_eq!(window.find("workflow-add-if").disabled(), Some(true));
        assert!(
            label(window, "workflow-add-if-why")
                .starts_with("An If looks at what an earlier step found"),
        );
        // The chooser has the keyboard, and Tab reaches a kind.
        let reached = tab_reaches(window, &["workflow-add-wait"], cx);
        assert_eq!(reached, ["workflow-add-wait"]);
        window.press("enter", cx);
    });
    let sent = desk.sent();
    let [
        DeskCommand::ApplyEdits {
            edits,
            by: Proposer::Person,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("one change by the person: {sent:?}");
    };
    let [
        Edit::AddStep {
            at,
            step: Step::Wait(waits),
        },
    ] = edits.as_slice()
    else {
        panic!("a Wait was added: {edits:?}");
    };
    assert_eq!(*at, Slot::new(SequenceRef::Top, 0));
    let first = waits.id.clone();
    desk.tell(cx, model.edit(edits));
    desk.with(cx, |window, cx| {
        // The chooser is gone and the new step is the one picked.
        assert!(!there(window, "workflow-add-sheet"));
        reveal(window, "workflow-pane", "workflow-picked-line", cx);
        assert_eq!(
            label(window, "workflow-picked-line"),
            format!("Picked: 1. {}", model.view().sentences[1].text)
        );
        assert_eq!(
            window.find(("workflow-flow-box", 1usize)).selected(),
            Some(true)
        );
    });

    // A Do asks which action, each with its own words, then adds it with a
    // blank for everything it must be given. The pane says what is blank.
    let scene = model.scene();
    let after = scene
        .drop_targets
        .iter()
        .position(|target| target.slot == Slot::new(SequenceRef::Top, 1))
        .unwrap();
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-flow-canvas", cx);
        window.click(("workflow-flow-add", after), cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-add-place"),
            "Where it goes: After step 1."
        );
        // Now there is a step to look at... but a Wait finds nothing.
        assert_eq!(window.find("workflow-add-if").disabled(), Some(true));
        window.click("workflow-add-do", cx);
    });
    assert_eq!(desk.sent(), [], "choosing Do only asks what it does");
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-add-actions-title"),
            "What should it do?"
        );
        assert_eq!(
            label(window, ("workflow-add-action", 0usize)),
            "Show a notification. Shows a short message in Sovra's notifications on this computer."
        );
        // Escape goes back to the kinds, and again closes the chooser.
        window.press("escape", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-add-wait"));
        window.click("workflow-add-do", cx);
    });
    desk.with(cx, |window, cx| {
        press(window, ("workflow-add-action", 0usize), cx);
    });
    let sent = desk.sent();
    let [DeskCommand::ApplyEdits { edits, .. }] = sent.as_slice() else {
        panic!("one change: {sent:?}");
    };
    let [
        Edit::AddStep {
            at,
            step: Step::Do(does),
        },
    ] = edits.as_slice()
    else {
        panic!("a Do was added: {edits:?}");
    };
    assert_eq!(*at, Slot::new(SequenceRef::Top, 1));
    assert_eq!(does.action, ActionName::from("notify.show"));
    assert!(
        does.inputs
            .values()
            .all(|input| matches!(input, Input::Blank { .. })),
        "{:?}",
        does.inputs
    );
    assert_ne!(does.id, first);
    desk.tell(cx, model.edit(edits));
    let view = model.view();
    let blanks: Vec<String> = view
        .report
        .errors()
        .filter(|finding| finding.step.as_ref() == Some(&does.id))
        .map(|finding| finding.message.clone())
        .collect();
    assert_eq!(blanks.len(), 2, "{blanks:?}");
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-picked-line", cx);
        assert!(label(window, "workflow-picked-line").ends_with("It is not finished yet."));
        for (at, blank) in blanks.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-picked-finding", at)),
                format!("To fill in: {blank}")
            );
        }
    });

    // With the keyboard alone: A on a box, arrows choose the gap, Enter opens
    // the same chooser, and Escape gives the keyboard back to the picture.
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-flow-canvas", cx);
        press_box(window, 0usize, cx);
    });
    desk.with(cx, |window, cx| {
        // The sheet that opened has the keyboard, and Escape hands it back.
        assert!(there(window, "workflow-when-sheet"));
        window.press("escape", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-when-sheet"));
        assert_eq!(window.find("workflow-flow-canvas").focused(), Some(true));
        window.press("home", cx);
        window.press("a", cx);
        window.press("enter", cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-add-place"),
            "Where it goes: Before step 1."
        );
        window.press("escape", cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-add-sheet"));
        assert_eq!(window.find("workflow-flow-canvas").focused(), Some(true));
    });
    assert_eq!(desk.sent(), []);
}

#[gpui_kit::test]
fn a_step_opens_to_be_read_and_removed(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let branch = Step::If(IfStep {
        id: step("check"),
        left: Reference::new("tell", []),
        test: sovra_core::workflows::Comparison::IsEmpty,
        then: vec![wait("pause")],
        otherwise: vec![stop("end")],
    });
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, unfinished("tell")), add(1, branch)],
    );
    desk.open(cx, &model);
    let scene = model.scene();
    let view = model.view();
    let line = |name: &str| {
        view.sentences
            .iter()
            .find(|line| line.step.as_ref() == Some(&step(name)))
            .unwrap()
            .text
            .clone()
    };

    // The When is read, and says plainly that it cannot be changed here yet.
    desk.with(cx, |window, cx| {
        press_box(window, 0usize, cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(window.find("workflow-when-sheet").label(), Some("When"));
        assert_eq!(
            label(window, "workflow-when-sentence"),
            view.sentences[0].text
        );
        assert_eq!(
            label(window, "workflow-when-later"),
            "Changing when a workflow starts is not here yet."
        );
        window.click("workflow-sheet-close", cx);
    });
    assert_eq!(desk.sent(), []);

    // A step: its sentence, what it works with, what would put it back, and
    // what it still needs.
    let tell = box_of(&scene, "tell");
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-flow-canvas", cx);
        press_box(window, tell, cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(window.find("workflow-step-sheet").label(), Some("Step 1"));
        assert_eq!(label(window, "workflow-step-sentence"), line("tell"));
        assert!(label(window, "workflow-step-touches").starts_with("It works with: "));
        assert_eq!(
            label(window, "workflow-step-undo"),
            "There is nothing to put back for this step."
        );
        assert!(label(window, ("workflow-step-finding", 0usize)).starts_with("To fill in: "));
        assert_eq!(
            window.find(("workflow-flow-box", tell)).selected(),
            Some(true)
        );
        // The sheet has the keyboard: Tab reaches Remove, and Enter presses it.
        let reached = tab_reaches(window, &["workflow-step-remove"], cx);
        assert_eq!(reached, ["workflow-step-remove"]);
        window.press("enter", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::ApplyEdits {
            id: model.id(),
            edits: vec![Edit::RemoveStep { step: step("tell") }],
            by: Proposer::Person,
        }]
    );
    // The desk says no (the If looks at that step): the step is still there.
    desk.tell(
        cx,
        DeskEvent::Refused {
            id: Some(model.id()),
            request_id: None,
            refusal: DeskRefusal::plain(Asked::Edit, Proposer::Person, "Step 2 looks at step 1."),
        },
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-sheet"));
        assert!(
            label(window, ("workflow-flow-box", tell)).starts_with("Step 1, Do."),
            "the step is still in the picture"
        );
    });

    // An If with steps inside asks before it takes them with it.
    let check = box_of(&scene, "check");
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-flow-canvas", cx);
        press_box(window, check, cx);
    });
    desk.with(cx, |window, cx| {
        assert_eq!(window.find("workflow-step-sheet").label(), Some("Step 2"));
        press(window, "workflow-step-remove", cx);
    });
    assert_eq!(desk.sent(), [], "it asks first");
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-remove-ask"),
            "This If has 2 steps inside it. Removing it removes them too."
        );
        press(window, "workflow-step-remove-no", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-remove-ask"));
        press(window, "workflow-step-remove", cx);
    });
    desk.with(cx, |window, cx| {
        press(window, "workflow-step-remove-yes", cx);
    });
    let removed = vec![Edit::RemoveStep {
        step: step("check"),
    }];
    assert_eq!(
        desk.sent(),
        [DeskCommand::ApplyEdits {
            id: model.id(),
            edits: removed.clone(),
            by: Proposer::Person,
        }]
    );
    desk.tell(cx, model.edit(&removed));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-sheet"));
        assert!(!there(window, ("workflow-flow-box", check)));
    });
}

// ---------------------------------------------------------------------------
// The card, a suggestion, versions, deleting, and reading as steps
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn what_this_can_do_is_the_cards_own_words_and_the_checkers(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let model = Model::new(
        "w1",
        "Tell me",
        &[add(0, unfinished("tell")), add(1, wait("pause"))],
    );
    desk.open(cx, &model);
    let view = model.view();
    desk.with(cx, |window, cx| window.click("workflow-can-do", cx));
    desk.with(cx, |window, cx| {
        let sheet = window.find("workflow-card");
        assert_eq!(sheet.label(), Some("What this can do"));
        // Every line the card writes is on the sheet, in its order.
        let mut shown = vec!["What this can do".to_owned(), String::new()];
        for part in 1..=4_usize {
            if part > 1 {
                shown.push(String::new());
            }
            shown.push(format!("{}:", label(window, ("workflow-card-part", part))));
            for item in 0.. {
                let id = ElementId::Name(format!("workflow-card-line-{part}-{item}").into());
                let Some(line) = window.try_find(id) else {
                    break;
                };
                shown.push(format!("- {}", line.label().unwrap_or_default()));
            }
        }
        let card: Vec<String> = view.card.text().lines().map(str::to_owned).collect();
        assert_eq!(shown, card);

        // What stops it being turned on: every error, in the checker's words.
        assert_eq!(
            label(window, "workflow-card-errors-title"),
            "Before it can be turned on"
        );
        let errors: Vec<&str> = view
            .report
            .errors()
            .map(|finding| finding.message.as_str())
            .collect();
        assert_eq!(errors.len(), 2);
        for (at, error) in errors.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-card-error", at)),
                format!("To fill in: {error}")
            );
        }
        // Pressing the button again closes it, as Escape does.
        window.click("workflow-can-do", cx);
    });
    desk.with(cx, |window, _| assert!(!there(window, "workflow-card")));
    assert_eq!(desk.sent(), [], "reading the card changes nothing");

    // A workflow with nothing wrong says so, and lists what is worth knowing.
    let branch = Step::If(IfStep {
        id: step("check"),
        left: Reference::new("ask", ["approved"]),
        test: sovra_core::workflows::Comparison::IsEmpty,
        then: Vec::new(),
        otherwise: Vec::new(),
    });
    let ask = Step::AskMeFirst(sovra_core::workflows::AskStep {
        id: step("ask"),
        question: Template::plain("Go on?"),
        answer: sovra_core::workflows::AskKind::Approval,
        who: vec![sovra_core::workflows::Who::Me],
        expires_after_ms: 600_000,
        on_expiry: sovra_core::workflows::OnExpiry::Refuse,
    });
    let fine = Model::new("w2", "Ask and check", &[add(0, ask), add(1, branch)]);
    let view = fine.view();
    let warnings: Vec<String> = view
        .report
        .warnings()
        .map(|finding| finding.message.clone())
        .collect();
    assert!(view.report.is_ready(), "{:?}", view.report.findings);
    assert!(!warnings.is_empty(), "an empty If is worth knowing about");
    desk.tell(cx, fine.opened());
    // The desk opened another workflow while this one was on screen. The pane
    // never shows the other one in its place: it asks for its own again, and
    // says it is opening until that comes.
    assert_eq!(desk.sent(), [DeskCommand::Open { id: model.id() }]);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-name"));
        assert_eq!(label(window, "workflow-opening"), "Opening this workflow…");
    });
    desk.tell(cx, model.opened());
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-name"),
            "Tell me. Press to rename this workflow"
        );
        window.click("workflow-close", cx);
    });
    assert_eq!(desk.sent(), []);
    desk.open(cx, &fine);
    desk.with(cx, |window, cx| window.click("workflow-can-do", cx));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-card-no-errors"),
            "Nothing in the workflow stops it being turned on."
        );
        assert_eq!(
            label(window, "workflow-card-warnings-title"),
            "Worth knowing"
        );
        for (at, warning) in warnings.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-card-warning", at)),
                format!("Worth knowing: {warning}")
            );
        }
    });
}

#[gpui_kit::test]
fn a_suggestion_is_shown_with_what_it_widens_and_accepted_declined_or_dropped(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, wait("pause")), add(1, stop("end"))],
    );
    desk.open(cx, &model);
    desk.with(cx, |window, _| assert!(!there(window, "workflow-proposal")));

    // Two suggestions wait. The oldest is shown, with how many there are.
    let waiting = model.proposed(vec![Edit::RemoveStep { step: step("end") }]);
    desk.tell(cx, waiting);
    let second = model.proposed(vec![
        Edit::RemoveStep { step: step("end") },
        add(1, wait("again")),
    ]);
    desk.tell(cx, second);
    let view = model.view();
    let first = &view.proposals[0];
    assert_ne!(first.widens, Vec::new(), "the suggestion lets it do more");
    desk.with(cx, |window, cx| {
        let band = window.find("workflow-proposal");
        assert_eq!(band.role(), Some(Role::Group));
        assert_eq!(
            label(window, "workflow-proposal-title"),
            "Sovra's helper suggests a change that lets this workflow do more"
        );
        assert_eq!(
            label(window, "workflow-proposal-count"),
            "1 of 2. The others wait behind this one."
        );
        for (at, more) in first.widens.iter().enumerate() {
            assert_eq!(
                label(window, ("workflow-proposal-widens", at)),
                format!("Lets it do more: {}", more.words)
            );
        }
        // Before and after, with the changed line marked by a word.
        let line = |list: &str, at: usize| {
            label(
                window,
                ElementId::Name(format!("workflow-proposal-{list}-line-{at}").into()),
            )
        };
        assert_eq!(line("before", 0), first.before[0].text);
        assert_eq!(line("before", 1), format!("1. {}", first.before[1].text));
        assert_eq!(
            line("before", 2),
            format!("Taken out: 2. {}", first.before[2].text)
        );
        assert_eq!(first.after.len(), 2);
        assert_eq!(line("after", 1), format!("1. {}", first.after[1].text));
        assert_eq!(
            label(
                window,
                ElementId::Name("workflow-proposal-before-mark-2".into())
            ),
            "Taken out"
        );
        // It cannot be turned on while a suggestion waits, and says why.
        assert_eq!(window.find("workflow-on").disabled(), Some(true));
        assert_eq!(
            label(window, "workflow-status"),
            "A change is waiting for your answer"
        );
        // Both answers are reached by keyboard, Decline in one press.
        let reached = tab_reaches(
            window,
            &["workflow-proposal-accept", "workflow-proposal-decline"],
            cx,
        );
        assert_eq!(
            reached,
            ["workflow-proposal-accept", "workflow-proposal-decline"]
        );
        window.press("enter", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::DeclineProposal {
            id: model.id(),
            proposal: first.id,
        }]
    );
    model.record.take_proposal(first.id);
    desk.tell(
        cx,
        DeskEvent::ProposalSettled {
            view: model.view(),
            proposal: first.id,
            outcome: Settled::Declined,
        },
    );
    let view = model.view();
    let next = &view.proposals[0];
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-happened"),
            "Change declined. Nothing was changed."
        );
        // The next one is shown, alone now.
        assert!(!there(window, "workflow-proposal-count"));
        assert_eq!(
            label(
                window,
                ElementId::Name("workflow-proposal-after-line-2".into())
            ),
            format!("New: 2. {}", next.after[2].text)
        );
        press(window, "workflow-proposal-accept", cx);
    });
    assert_eq!(
        desk.sent(),
        [DeskCommand::AcceptProposal {
            id: model.id(),
            proposal: next.id,
            seen: view.hash,
        }]
    );
    let stored = model.record.take_proposal(next.id).unwrap();
    model.definition = apply_edits(&model.definition, &stored.edits, &builtin_actions())
        .unwrap()
        .definition;
    desk.tell(
        cx,
        DeskEvent::ProposalSettled {
            view: model.view(),
            proposal: next.id,
            outcome: Settled::Accepted,
        },
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-proposal"));
        assert_eq!(
            label(window, "workflow-happened"),
            "Change accepted. Saved."
        );
        assert!(
            label(window, ("workflow-flow-box", 2usize)).starts_with("Step 2, Wait."),
            "the picture shows the accepted change"
        );
    });

    // A suggestion the workflow moved away from is taken off, and the pane
    // says so in a plain line with the reason.
    let stale = model.proposed(vec![Edit::RemoveStep {
        step: step("again"),
    }]);
    let DeskEvent::ProposalWaiting { proposal, .. } = &stale else {
        unreachable!("a suggestion waits");
    };
    let proposal = *proposal;
    desk.tell(cx, stale);
    model.record.take_proposal(proposal);
    desk.tell(
        cx,
        DeskEvent::ProposalSettled {
            view: model.view(),
            proposal,
            outcome: Settled::NoLongerFits {
                reason: "The step it was about is no longer there.".to_owned(),
            },
        },
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-proposal"));
        assert_eq!(
            label(window, "workflow-happened"),
            "A change Sovra's helper suggested no longer fits this workflow, so it was taken \
             away. The step it was about is no longer there."
        );
    });
    assert_eq!(desk.sent(), []);
}

#[gpui_kit::test]
fn versions_are_listed_newest_first_and_one_is_restored_after_asking(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, notify("tell"))]);
    desk.open(cx, &model);
    desk.with(cx, |window, cx| window.click("workflow-versions", cx));
    desk.with(cx, |window, _| {
        assert_eq!(
            window.find("workflow-versions-sheet").label(),
            Some("Versions")
        );
        assert!(label(window, "workflow-versions-none").starts_with("No version is kept yet."));
    });

    // Two versions: one kept by asking, which can do what an empty workflow
    // could not, and one kept by turning on. The working copy changed since.
    model.record.note_change(Proposer::Person);
    desk.tell(cx, model.kept());
    desk.tell(cx, model.edit(&[add(1, wait("pause"))]));
    desk.tell(cx, model.turned_on());
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    let view = model.view();
    assert_eq!(view.versions.len(), 2);
    desk.with(cx, |window, cx| {
        // Newest first, each with when, who and why.
        let newest = window.find(("workflow-version", 0usize));
        assert!(
            newest
                .label()
                .is_some_and(|name| name.starts_with("Version 2, kept ")),
            "{:?}",
            newest.label()
        );
        assert_eq!(label(window, ("workflow-version-in-use", 0usize)), "In use");
        assert!(!there(window, ("workflow-version-in-use", 1usize)));
        let about = label(window, ("workflow-version-about", 0usize));
        assert!(
            about.ends_with("Changed by you. Kept when the workflow was turned on."),
            "{about}"
        );
        let about = label(window, ("workflow-version-about", 1usize));
        assert!(
            about.ends_with("Changed by you. You asked Sovra to keep it."),
            "{about}"
        );
        assert!(about.starts_with("Kept "), "{about}");
        // The first version says what it could do that an empty one could not.
        for (at, words) in view.versions[1].widened.iter().enumerate() {
            assert_eq!(
                label(
                    window,
                    ElementId::Name(format!("workflow-version-widened-1-{at}").into())
                ),
                format!("Lets it do more: {words}")
            );
        }
        assert_ne!(view.versions[1].widened, Vec::<String>::new());
        press(window, ("workflow-version-restore", 1usize), cx);
    });
    assert_eq!(desk.sent(), [], "it asks first");
    desk.with(cx, |window, cx| {
        let ask = label(window, "workflow-restore-ask");
        assert!(
            ask.starts_with("Bring Version 1 back as the workflow you are working on?")
                && ask.contains("The version in use does not change"),
            "{ask}"
        );
        press(window, "workflow-restore-no", cx);
    });
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-restore-ask"));
        press(window, ("workflow-version-restore", 1usize), cx);
    });
    desk.with(cx, |window, cx| press(window, "workflow-restore-yes", cx));
    assert_eq!(
        desk.sent(),
        [DeskCommand::RestoreVersion {
            id: model.id(),
            version: 0,
        }]
    );

    // Restored: the working copy is version 1 again, what is in use stays.
    model.keep(KeptWhy::BeforeRestore);
    model.definition = Definition::from_json(&model.versions[0].content).unwrap();
    desk.tell(
        cx,
        DeskEvent::Changed {
            view: model.view(),
            change: ChangeKind::Restored { version: 0 },
            by: Proposer::Person,
            widened: Vec::new(),
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-happened"),
            "Version 1 is the working copy again. What is in use has not changed."
        );
        assert_eq!(
            label(window, "workflow-status"),
            "On. Changes not in use yet"
        );
        // The version that is the working copy offers nothing to restore.
        assert_eq!(
            label(window, ("workflow-version-same", 2usize)),
            "This is the workflow as it is now."
        );
        assert!(!there(window, ("workflow-version-restore", 2usize)));
        let about = label(window, ("workflow-version-about", 0usize));
        assert!(
            about.ends_with("Kept before an earlier version was brought back."),
            "{about}"
        );
    });

    // More versions than a screen is given: the rest are counted.
    let mut many = model.view();
    many.older_versions = 12;
    desk.tell(cx, DeskEvent::Opened { view: many });
    desk.with(cx, |window, cx| {
        reveal(window, "workflow-pane", "workflow-versions-older", cx);
        assert_eq!(
            label(window, "workflow-versions-older"),
            "and 12 older versions"
        );
    });
}

#[gpui_kit::test]
fn delete_asks_twice_and_a_workflow_that_is_on_is_turned_off_first(cx: &mut TestAppContext) {
    for size in [(1600., 1000., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
        model.turned_on();
        desk.open(cx, &model);
        desk.with(cx, |window, cx| press(window, "workflow-more", cx));
        desk.with(cx, |window, cx| press(window, "workflow-delete", cx));
        // It is on: the sheet explains, and offers to turn it off, not to delete.
        desk.with(cx, |window, cx| {
            assert_eq!(
                window.find("workflow-delete-sheet").label(),
                Some("Delete this workflow?"),
                "{where_}"
            );
            let on = label(window, "workflow-delete-on");
            assert!(
                on.starts_with("“Morning summary” is on. A workflow that is on has to be turned off before it can be deleted"),
                "{where_}: {on}"
            );
            assert!(!there(window, "workflow-delete-yes"), "{where_}");
            press(window, "workflow-delete-turn-off", cx);
        });
        assert_eq!(
            desk.sent(),
            [DeskCommand::TurnOff { id: model.id() }],
            "{where_}"
        );
        desk.tell(cx, model.turned_off());

        // Off: the first yes only asks again, in plain words.
        desk.with(cx, |window, cx| {
            let ask = label(window, "workflow-delete-ask");
            assert!(
                ask.starts_with("“Morning summary” will be taken off your Workflows page"),
                "{where_}: {ask}"
            );
            assert_eq!(label(window, "workflow-delete-yes"), "Delete", "{where_}");
            press(window, "workflow-delete-yes", cx);
        });
        assert_eq!(desk.sent(), [], "the first yes deletes nothing at {where_}");
        desk.with(cx, |window, cx| {
            let sure = label(window, "workflow-delete-sure");
            assert!(sure.starts_with("Are you sure?"), "{where_}: {sure}");
            assert_eq!(
                label(window, "workflow-delete-yes"),
                "Yes, delete it",
                "{where_}"
            );
            // Keep it backs out with nothing deleted.
            press(window, "workflow-delete-no", cx);
        });
        assert_eq!(desk.sent(), [], "{where_}");
        desk.with(cx, |window, cx| {
            assert!(!there(window, "workflow-delete-sheet"), "{where_}");
            press(window, "workflow-more", cx);
        });
        desk.with(cx, |window, cx| press(window, "workflow-delete", cx));
        desk.with(cx, |window, cx| press(window, "workflow-delete-yes", cx));
        desk.with(cx, |window, cx| press(window, "workflow-delete-yes", cx));
        assert_eq!(
            desk.sent(),
            [DeskCommand::Delete { id: model.id() }],
            "{where_}"
        );

        // Deleted: the pane closes, and the list says what happened.
        desk.tell(cx, DeskEvent::Deleted { id: model.id() });
        assert_eq!(desk.tab(cx), NavTab::Workflows, "{where_}");
        assert_eq!(desk.sent(), [DeskCommand::List], "{where_}");
        desk.with(cx, |window, cx| {
            assert!(!there(window, "workflow-pane"), "{where_}");
            reveal(window, "sovra-workflows-view", "workflows-notice", cx);
            let notice = window.find("workflows-notice");
            assert_eq!(notice.role(), Some(Role::Status), "{where_}");
            assert_eq!(
                notice.label(),
                Some("“Morning summary” was deleted."),
                "{where_}"
            );
            assert!(!there(window, ("workflows-row", 0usize)), "{where_}");
            // Chat has no pane left beside it.
            nav::click_in_sidebar(window, "nav-chat", cx);
            frames(window, cx);
            assert!(!there(window, "side-pane"), "{where_}");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_pane_closes_when_its_workflow_is_deleted_somewhere_else(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    // The person is on another page when it goes: they are not moved, and the
    // line waits on the Workflows page.
    desk.with(cx, |window, cx| {
        nav::click_in_sidebar(window, "nav-schedules", cx);
    });
    desk.tell(cx, DeskEvent::Deleted { id: model.id() });
    assert_eq!(desk.tab(cx), NavTab::Schedules);
    desk.with(cx, |window, cx| {
        nav::click_in_sidebar(window, "nav-chat", cx);
        frames(window, cx);
        assert!(!there(window, "workflow-pane"));
        nav::click_in_sidebar(window, "nav-workflows", cx);
        frames(window, cx);
        assert_eq!(
            label(window, "workflows-notice"),
            "“Morning summary” was deleted."
        );
    });

    // A workflow that could not be opened says why, with another try.
    let desk = self::desk(cx, (1600., 1000., 100), ThemeMode::Light);
    desk.list(cx, vec![model.row()]);
    desk.with(cx, |window, cx| window.click(("workflows-row", 0usize), cx));
    assert_eq!(desk.sent(), [DeskCommand::Open { id: model.id() }]);
    desk.with(cx, |window, _| {
        let opening = window.find("workflow-opening");
        assert_eq!(opening.role(), Some(Role::Status));
        assert_eq!(opening.label(), Some("Opening this workflow…"));
        assert!(!there(window, "workflow-on"));
    });
    desk.tell(
        cx,
        DeskEvent::Failed {
            id: Some(model.id()),
            request_id: None,
            message: "Sovra cannot read this workflow's file.".to_owned(),
        },
    );
    desk.with(cx, |window, cx| {
        let failed = window.find("workflow-opening");
        assert_eq!(failed.role(), Some(Role::Alert));
        assert_eq!(
            failed.label(),
            Some("Sovra cannot read this workflow's file.")
        );
        window.click("workflow-open-again", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::Open { id: model.id() }]);
    desk.tell(cx, model.opened());
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-opening"));
        assert_eq!(label(window, "workflow-status"), "Ready to turn on");
    });
}

#[gpui_kit::test]
fn the_workflow_reads_as_steps_with_each_blank_and_finding_beside_its_step(
    cx: &mut TestAppContext,
) {
    for size in SIZES {
        let where_ = format!("{size:?}");
        let (width, _, _) = size;
        let desk = desk(cx, size, ThemeMode::Dark);
        let branch = Step::If(IfStep {
            id: step("check"),
            left: Reference::new("tell", []),
            test: sovra_core::workflows::Comparison::IsEmpty,
            then: vec![wait("pause")],
            otherwise: Vec::new(),
        });
        let model = Model::new(
            "w1",
            "Morning summary",
            &[add(0, unfinished("tell")), add(1, branch)],
        );
        desk.open(cx, &model);
        let view = model.view();
        desk.with(cx, |window, cx| {
            reveal(window, "workflow-pane", "workflow-read-steps", cx);
            // A narrow pane starts with the list open, since the picture is
            // hard to read there. A wide one keeps it one press away.
            let open = there(window, "workflow-steps-list");
            assert_eq!(open, width < 2560., "{where_}");
            if !open {
                assert_eq!(
                    label(window, "workflow-read-steps"),
                    "Read it as steps. Hidden. Press to show",
                    "{where_}"
                );
                window.click("workflow-read-steps", cx);
                frames(window, cx);
            }
            assert_eq!(
                label(window, "workflow-read-steps"),
                "Read it as steps. Showing. Press to hide",
                "{where_}"
            );
            let list = window.find("workflow-steps-list");
            assert_eq!(list.role(), Some(Role::List), "{where_}");
            // Every sentence, in order, as the core wrote it.
            for (at, line) in view.sentences.iter().enumerate() {
                reveal(window, "workflow-pane", ("workflow-steps-line", at), cx);
                let shown = window.find(("workflow-steps-line", at));
                assert_eq!(shown.role(), Some(Role::ListItem), "{where_}");
                let expected = match &line.number {
                    Some(number) => format!("{number}. {}", line.text),
                    None => line.text.clone(),
                };
                assert_eq!(shown.label(), Some(expected.as_str()), "{where_}");
                // What the checker found about the step is directly under it.
                let found: Vec<&str> = view
                    .report
                    .findings
                    .iter()
                    .filter(|finding| finding.step.is_some() && finding.step == line.step)
                    .map(|finding| finding.message.as_str())
                    .collect();
                for (number, message) in found.iter().enumerate() {
                    let id =
                        ElementId::Name(format!("workflow-steps-finding-{at}-{number}").into());
                    let beside = window.find(id);
                    assert!(
                        beside.label().is_some_and(|name| name.ends_with(message)),
                        "{where_}: {:?}",
                        beside.label()
                    );
                    assert!(
                        beside.bounds().top() >= shown.bounds().bottom() - px(1.),
                        "a finding is drawn over its step at {where_}"
                    );
                }
            }
            // The two blanks are said to be blanks, by a word.
            let tell = view
                .sentences
                .iter()
                .position(|line| line.step.as_ref() == Some(&step("tell")))
                .unwrap();
            for number in 0..2 {
                let id = ElementId::Name(format!("workflow-steps-finding-{tell}-{number}").into());
                assert!(
                    label(window, id).starts_with("To fill in: Step 1 still has a blank"),
                    "{where_}"
                );
            }
            check_fits(window, &[], &where_);
            // Pressing it again folds the list away.
            reveal(window, "workflow-pane", "workflow-read-steps", cx);
            window.click("workflow-read-steps", cx);
            frames(window, cx);
            assert!(!there(window, "workflow-steps-list"), "{where_}");
            window.remove_window();
        });
        assert_eq!(desk.sent(), [], "reading changes nothing at {where_}");
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_workflow_opens_in_its_own_chat_and_no_other_chat_shows_it(cx: &mut TestAppContext) {
    use sovra_core::workflow_chat::{is_workflow_chat, workflow_chat_id};
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    let shell = desk.shell.clone();
    let chat = |cx: &mut TestAppContext| {
        let shell = shell.clone();
        cx.update(|cx| shell.read(cx).workspace().session_id.clone())
    };
    let before = chat(cx);
    assert!(!is_workflow_chat(&before));

    // Opening the workflow opens the chat that is its own: the one the action
    // that writes a line into a workflow's chat finds too.
    desk.open(cx, &model);
    let own = workflow_chat_id(&model.id());
    assert_eq!(chat(cx), own);
    let named = cx.update(|cx| {
        let state = shell.read(cx).workspace();
        state
            .threads
            .iter()
            .filter(|thread| thread.id == own)
            .map(|thread| thread.title.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        named,
        ["Morning summary"],
        "one chat, called what it is called"
    );
    desk.with(cx, |window, _| {
        assert!(window.find("workflow-pane").visible());
        // The message box is there to talk about the workflow.
        assert!(window.find("chat-composer-input").visible());
    });

    // Another chat does not show the workflow. Its own chat shows it again.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread(&before, cx)));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-pane"));
        assert!(!there(window, "side-pane"));
    });
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread(&own, cx)));
    desk.with(cx, |window, _| {
        assert!(window.find("workflow-pane").visible());
        assert_eq!(
            label(window, "workflow-name"),
            "Morning summary. Press to rename this workflow"
        );
    });

    // Opening it again from the list is the same chat, not a second one.
    let _ = desk.sent();
    desk.open(cx, &model);
    assert_eq!(chat(cx), own);
    let chats = cx.update(|cx| {
        let state = shell.read(cx).workspace();
        state
            .threads
            .iter()
            .filter(|thread| thread.id == own)
            .count()
    });
    assert_eq!(chats, 1);
}

#[gpui_kit::test]
fn what_just_appeared_is_brought_into_view_in_a_short_pane(cx: &mut TestAppContext) {
    // The smallest window, at both text sizes: the pane is shorter than its
    // header and its picture together, so it scrolls.
    for size in [(640., 420., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = Model::new(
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

        // Why a move was refused is under the picture. It is scrolled to.
        desk.tell(
            cx,
            DeskEvent::Refused {
                id: Some(model.id()),
                request_id: None,
                refusal: DeskRefusal::plain(
                    Asked::Edit,
                    Proposer::Person,
                    "Step 2 cannot be moved into its own branch.",
                ),
            },
        );
        desk.with(cx, |window, _| {
            assert!(
                in_view(window, "workflow-refusal"),
                "the refusal is out of sight at {where_}: {:?} in {:?}",
                window.find("workflow-refusal").bounds(),
                window.find("workflow-pane").bounds()
            );
        });

        // A sheet opened from the picture sits above it, which is above the
        // fold once the pane is scrolled down. It is scrolled to as well.
        desk.with(cx, |window, cx| {
            wheel(window, "workflow-pane", px(-2000.), cx);
            press_box(window, 0, cx);
        });
        desk.with(cx, |window, _| {
            assert!(
                in_view(window, "workflow-when-sheet"),
                "the sheet is out of sight at {where_}: {:?} in {:?}",
                window.find("workflow-when-sheet").bounds(),
                window.find("workflow-pane").bounds()
            );
        });

        // A step that was just added is picked, and what is said about it
        // under the picture is in view.
        desk.with(cx, |window, cx| window.press("escape", cx));
        desk.tell(cx, model.edit(&[add(2, wait("again"))]));
        desk.with(cx, |window, cx| {
            wheel(window, "workflow-pane", px(2000.), cx);
            frames(window, cx);
            press_box(window, 0, cx);
        });
        desk.with(cx, |window, cx| {
            window.press("escape", cx);
            window.press("a", cx);
            window.press("enter", cx);
        });
        desk.with(cx, |window, cx| press(window, "workflow-add-wait", cx));
        let sent = desk.sent();
        let [DeskCommand::ApplyEdits { edits, .. }] = sent.as_slice() else {
            panic!("one step is added at {where_}: {sent:?}");
        };
        desk.tell(cx, model.edit(edits));
        desk.with(cx, |window, _| {
            assert!(
                in_view(window, "workflow-picked-line"),
                "the new step's line is out of sight at {where_}: {:?} in {:?}",
                window.find("workflow-picked-line").bounds(),
                window.find("workflow-pane").bounds()
            );
            // The keyboard went back to the picture the step was added from.
            assert_eq!(
                window.find("workflow-flow-canvas").focused(),
                Some(true),
                "{where_}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// The workflows the tests above are written with are what those tests take
/// them to be. If the core's rules move, this says so before a screen does.
#[test]
fn the_fixture_workflows_are_what_the_tests_say_they_are() {
    let ready = Model::new("a", "A", &[add(0, wait("pause")), add(1, stop("end"))]);
    assert_eq!(ready.view().turn_on_blockers, Vec::<String>::new());
    let said = Model::new("n", "N", &[add(0, notify("tell"))]);
    assert_eq!(said.view().turn_on_blockers, Vec::<String>::new());
    let draft = Model::new("b", "B", &[add(0, unfinished("tell"))]);
    assert_eq!(draft.view().report.errors().count(), 2);
    let empty = Model::new("c", "C", &[]);
    assert_eq!(empty.view().report.errors().count(), 1);
    // Taking a Stop out lets the workflow do more, which is what the tests
    // about suggestions rely on.
    let after = apply_edits(
        &ready.definition,
        &[Edit::RemoveStep { step: step("end") }],
        &builtin_actions(),
    )
    .unwrap()
    .definition;
    assert_ne!(
        widenings(&ready.definition, &after, &builtin_actions()),
        Vec::new()
    );
    // A workflow that shows a notification can do something an empty one
    // cannot, which is what the test about versions relies on.
    assert_ne!(
        widened_words(
            &Definition::draft(WorkflowId::from("n"), ""),
            &said.definition,
            &builtin_actions()
        ),
        Vec::<String>::new()
    );
}
