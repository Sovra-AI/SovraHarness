//! The desk, the window and the hands the tests about workflows share, and what
//! is over the board of a workflow: its name, ⋯ and what is behind that.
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
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    App, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, ScrollDelta, TestAppContext,
    Window, point, px, size,
};
use sovra_core::artifacts::ArtifactVersion;
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::workflow_desk::{
    ChangeKind, DeskCommand, DeskEvent, DeskRecord, KeptWhy, PersonAt, Proposal, Proposer, Tried,
    ViewParts, WorkflowRow, WorkflowView, evaluate_proposal, saved_text, view, widened_words,
};
use sovra_core::workflows::{
    ActionCatalogue, ActionName, Definition, DoStep, Edit, Input, SequenceRef, Slot, StartTime,
    Step, StepId, Template, WaitFor, WaitStep, When, WorkflowId, apply_edits, builtin_actions,
};
use sovra_core::{Command, Event, LocalZone, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

use super::workflow_sample::{ask, note};
use crate::nav;

pub(super) const SIZES: [(f32, f32, u16); 3] =
    [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
pub(super) const MODES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

// ---------------------------------------------------------------------------
// A desk that answers as the real one does
// ---------------------------------------------------------------------------

pub(super) fn zone() -> LocalZone {
    LocalZone::utc()
}

pub(super) fn step(name: &str) -> StepId {
    StepId::from(name)
}

pub(super) fn wait(name: &str) -> Step {
    wait_for(name, 1)
}

pub(super) fn wait_for(name: &str, minutes: u64) -> Step {
    Step::Wait(WaitStep {
        id: step(name),
        wait: WaitFor::Duration {
            ms: minutes * 60_000,
        },
    })
}

/// A finished step that shows a notification.
pub(super) fn notify(name: &str) -> Step {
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

/// A step that shows a notification with nothing filled in yet.
pub(super) fn unfinished(name: &str) -> Step {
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

pub(super) fn add(at: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, at),
        step,
    }
}

/// One workflow as the desk keeps it: the working copy, its record and its
/// kept versions. Every event it gives carries the view the real desk builds.
pub(super) struct Model {
    pub(super) definition: Definition,
    pub(super) record: DeskRecord,
    pub(super) versions: Vec<ArtifactVersion>,
    pub(super) undo: bool,
    pub(super) redo: bool,
    pub(super) clock: i64,
    /// Whether the workflow counts as tried, whatever it is changed to.
    /// Turning on waits for a try that worked, and most tests are about
    /// everything else that decides it.
    pub(super) tried: bool,
    /// Everything a workflow can use: Sovra's own, and in a test about them, what
    /// connected apps can do.
    pub(super) catalogue: ActionCatalogue,
}

impl Model {
    pub(super) fn new(id: &str, title: &str, edits: &[Edit]) -> Self {
        Self::using(builtin_actions(), id, title, edits)
    }

    /// A workflow in a Sovra where `catalogue` is everything a step can do.
    pub(super) fn using(catalogue: ActionCatalogue, id: &str, title: &str, edits: &[Edit]) -> Self {
        let draft = Definition::draft(WorkflowId::from(id), title);
        let definition = if edits.is_empty() {
            draft
        } else {
            apply_edits(&draft, edits, &catalogue).unwrap().definition
        };
        Self {
            definition,
            record: DeskRecord::default(),
            versions: Vec::new(),
            undo: false,
            redo: false,
            clock: 1_800_000_000_000,
            tried: true,
            catalogue,
        }
    }

    pub(super) fn id(&self) -> WorkflowId {
        self.definition.id.clone()
    }

    pub(super) fn now(&mut self) -> Timestamp {
        self.clock += 60_000;
        Timestamp(self.clock)
    }

    pub(super) fn proposals(&self) -> Vec<Proposal> {
        self.record
            .proposals
            .iter()
            .filter_map(|stored| {
                evaluate_proposal(stored, &self.definition, &self.catalogue, &zone()).ok()
            })
            .collect()
    }

    pub(super) fn view(&self) -> Box<WorkflowView> {
        let mut record = self.record.clone();
        if self.tried {
            record.note_try(Tried::new(
                self.definition.hash(),
                Timestamp(self.clock),
                true,
                None,
            ));
        }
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
                now: Timestamp(self.clock),
            },
            &self.catalogue,
            &zone(),
        ))
    }

    pub(super) fn opened(&self) -> DeskEvent {
        DeskEvent::Opened { view: self.view() }
    }

    /// The person's change, made as the desk makes it.
    pub(super) fn edit(&mut self, edits: &[Edit]) -> DeskEvent {
        let applied = apply_edits(&self.definition, edits, &self.catalogue).unwrap();
        self.definition = applied.definition;
        self.record
            .note_change(Proposer::Person, &PersonAt::ThisComputer);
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

    pub(super) fn keep(&mut self, why: KeptWhy) -> u32 {
        let at = self.now();
        let version = u32::try_from(self.versions.len()).unwrap();
        let before = self.versions.last().map_or_else(
            || Definition::draft(self.id(), ""),
            |kept| Definition::from_json(&kept.content).unwrap(),
        );
        let widened = widened_words(&before, &self.definition, &self.catalogue);
        self.versions.push(ArtifactVersion {
            content: saved_text(&self.definition).unwrap(),
            saved_at: at,
        });
        self.record
            .note_version(version, at, self.definition.hash(), widened, why);
        version
    }

    pub(super) fn kept(&mut self) -> DeskEvent {
        let version = self.keep(KeptWhy::Asked);
        DeskEvent::Changed {
            view: self.view(),
            change: ChangeKind::VersionKept { version },
            by: Proposer::Person,
            widened: Vec::new(),
        }
    }

    pub(super) fn turned_on(&mut self) -> DeskEvent {
        let version = self.keep(KeptWhy::TurnedOn);
        let at = self.now();
        self.record
            .turn_on(self.definition.hash(), version, PersonAt::ThisComputer, at);
        DeskEvent::TurnedOn { view: self.view() }
    }

    pub(super) fn turned_off(&mut self) -> DeskEvent {
        self.record
            .turn_off(PersonAt::ThisComputer, Timestamp(self.clock));
        DeskEvent::TurnedOff { view: self.view() }
    }

    /// Sovra's helper proposes something that lets the workflow do more.
    pub(super) fn proposed(&mut self, edits: Vec<Edit>) -> DeskEvent {
        let at = self.now();
        let proposal = self.record.add_proposal(edits, at);
        DeskEvent::ProposalWaiting {
            view: self.view(),
            proposal,
        }
    }

    pub(super) fn row(&self) -> WorkflowRow {
        WorkflowRow::of(&self.view())
    }
}

// ---------------------------------------------------------------------------
// A window with the whole workspace in it
// ---------------------------------------------------------------------------

pub(super) struct Desk {
    pub(super) window: gpui_kit::WindowHandle<Root>,
    pub(super) shell: Entity<Shell>,
    pub(super) commands: async_channel::Receiver<Command>,
    pub(super) events: async_channel::Sender<Event>,
}

pub(super) fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

pub(super) fn desk(
    cx: &mut TestAppContext,
    (width, height, scale): (f32, f32, u16),
    mode: ThemeMode,
) -> Desk {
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
    pub(super) fn with<R>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> R {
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
    pub(super) fn tell(&self, cx: &mut TestAppContext, event: DeskEvent) {
        self.events
            .send_blocking(Event::WorkflowDesk(event))
            .unwrap();
        settle(cx);
        self.with(cx, |_, _| ());
    }

    /// Presses a part of the pane as a hand does ([`press_by_hand`]). What the
    /// press led to is there afterwards.
    pub(super) fn press(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        self.with(cx, |window, cx| press_by_hand(window, id, cx));
        self.with(cx, |_, _| ());
    }

    /// Every command sent to the workflow desk since this was last asked.
    pub(super) fn sent(&self) -> Vec<DeskCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::WorkflowDesk(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    pub(super) fn tab(&self, cx: &mut TestAppContext) -> NavTab {
        let shell = self.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().active_tab)
    }

    /// Opens Workflows and lists `rows`.
    pub(super) fn list(&self, cx: &mut TestAppContext, rows: Vec<WorkflowRow>) {
        self.with(cx, |window, cx| {
            nav::click_in_sidebar(window, "nav-workflows", cx);
        });
        assert_eq!(self.sent(), [DeskCommand::List]);
        self.tell(cx, DeskEvent::Listed { workflows: rows });
    }

    /// Opens `model` from its row in the list, as a person does.
    pub(super) fn open(&self, cx: &mut TestAppContext, model: &Model) {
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

/// The second press of a double click alone: what a hand that pressed twice
/// does to whatever is under the pointer by then.
pub(super) fn second_press(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    window.render_frame(cx);
    let position = window.find(id).bounds().center();
    press_at(window, position, 2, cx);
}

/// One press of the mouse at `position`, whatever lies there. `click_count` is
/// what the system says of it: 2 for the second press of a double click.
pub(super) fn press_at(
    window: &mut Window,
    position: Point<Pixels>,
    click_count: usize,
    cx: &mut App,
) {
    use gpui_kit::InputEvent as _;
    let button = gpui_kit::MouseButton::Left;
    window.pointer_move(position, None, cx);
    let modifiers = window.modifiers();
    window.dispatch_event(
        gpui_kit::MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
    window.dispatch_event(
        gpui_kit::MouseUpEvent {
            button,
            position,
            modifiers,
            click_count,
        }
        .to_platform_input(),
        cx,
    );
    frames(window, cx);
}

/// The board measures its pane while it draws, and lays its cards out for that
/// pane on the next frame.
pub(super) fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

pub(super) fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

pub(super) fn there(window: &Window, id: impl Into<ElementId>) -> bool {
    window.try_find(id).is_some()
}

/// Turns the wheel over the left edge of a scrolling page, where nothing else
/// takes it.
pub(super) fn wheel(window: &mut Window, scroller: &'static str, delta: Pixels, cx: &mut App) {
    let bounds = window.find(scroller).bounds();
    let position = point(bounds.left() + px(2.), bounds.center().y);
    wheel_at(window, position, delta, cx);
}

/// Turns the wheel over the middle of a list.
pub(super) fn wheel_over(window: &mut Window, list: &'static str, delta: Pixels, cx: &mut App) {
    let middle = window.find(list).bounds().center();
    wheel_at(window, middle, delta, cx);
}

fn wheel_at(window: &mut Window, position: Point<Pixels>, delta: Pixels, cx: &mut App) {
    use gpui_kit::InputEvent as _;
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
pub(super) fn reveal(
    window: &mut Window,
    scroller: &'static str,
    id: impl Into<ElementId>,
    cx: &mut App,
) {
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

/// What scrolls in the pane. One can lie in another: the list of steps is
/// over the board.
const SCROLLERS: [&str; 11] = [
    "workflow-proposal-words",
    "workflow-live-bar-words",
    "workflow-step-choices",
    "workflow-step-sources-scroll",
    "workflow-asking-words",
    "workflow-question-0-choices",
    "workflow-question-words",
    "workflow-notices",
    "workflow-menu",
    "workflow-sheet",
    "workflow-board",
];

/// The buttons that wait until the words over them were read, with those words.
const WAIT_FOR: [(&str, &str); 3] = [
    ("workflow-proposal-accept", "workflow-proposal-words"),
    ("workflow-make-live", "workflow-live-bar-words"),
    ("workflow-asking-yes", "workflow-asking-words"),
];

/// Turns the wheel over `words` until nothing says that they go on.
pub(super) fn read_words(window: &mut Window, words: &'static str, cx: &mut App) {
    let goes_on = ElementId::Name(format!("{words}-more").into());
    for _ in 0..200 {
        frames(window, cx);
        if !there(window, goes_on.clone()) {
            return;
        }
        let page = window.find(words).bounds().size.height;
        wheel_over(window, words, -(page * 0.5), cx);
    }
    panic!("the end of {words} is never in sight");
}

/// Whatever the words over them are scrolled to, `buttons` are wholly in the window, and
/// nothing of the words lies over them. `last` is the last of what is in `words`.
pub(super) fn buttons_stay(
    window: &mut Window,
    words: &'static str,
    last: impl Into<ElementId>,
    buttons: &[ElementId],
    context: &str,
    cx: &mut App,
) {
    let last = last.into();
    for _ in 0..200 {
        frames(window, cx);
        let screen = window.viewport_size();
        let pane = window.find("workflow-pane").bounds();
        let read = window.find(words).bounds();
        // One line of what is read, at the least.
        let line = window.rem_size();
        assert!(read.size.height >= line, "{context}: {read:?}");
        for id in buttons {
            let button = window.find(id.clone()).bounds();
            assert!(
                button.size.height >= line
                    && button.top() >= pane.top()
                    && button.bottom() <= screen.height
                    && button.left() >= pane.left()
                    && button.right() <= screen.width,
                "{context}: {id:?} at {button:?} in {screen:?}"
            );
            assert!(!overlap(button, read), "{context}: {id:?} under the words");
        }
        if window.find(last.clone()).bounds().bottom() <= read.bottom() + px(1.) {
            return;
        }
        wheel_over(window, words, -(read.size.height * 0.5), cx);
    }
    panic!("{context}: the end of {words} is never in sight");
}

/// Brings a part of the pane into sight, as a person would with the wheel. The
/// board draws only the rows that are near, so what is not there yet is looked
/// for from the top down. What a yes waits for is read first.
pub(super) fn bring(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    frames(window, cx);
    let waits = |(button, _): &&(&str, &str)| id == ElementId::Name((*button).into());
    if let Some((_, words)) = WAIT_FOR.iter().find(waits) {
        read_words(window, words, cx);
    }
    if window.try_find(id.clone()).is_none() {
        for _ in 0..60 {
            wheel_over(window, "workflow-board", px(2000.), cx);
        }
        for _ in 0..400 {
            if window.try_find(id.clone()).is_some() {
                break;
            }
            wheel_over(window, "workflow-board", px(-120.), cx);
        }
    }
    for _ in 0..120 {
        window.render_frame(cx);
        let part = window.find(id.clone());
        let Some(area) = SCROLLERS
            .iter()
            .find(|area| part.path().contains(&ElementId::Name((**area).into())))
        else {
            return;
        };
        if part.path().last() == Some(&ElementId::Name((*area).into())) {
            return;
        }
        let (part, open) = (part.bounds(), window.find(*area).bounds());
        let inside = part.top() >= open.top() - px(1.) && part.bottom() <= open.bottom() + px(1.);
        let tall = part.size.height > open.size.height
            && part.top() >= open.top() - px(1.)
            && part.top() < open.center().y;
        if inside || tall {
            return;
        }
        let delta = if part.top() < open.top() {
            open.top() - part.top()
        } else {
            (open.bottom() - part.bottom()).max(open.top() - part.top())
        };
        wheel_at(window, beside_all(window, area), delta, cx);
    }
    panic!("{id:?} must be reachable by scrolling");
}

/// A point of `area` where the wheel moves it and nothing in it.
fn beside_all(window: &Window, area: &'static str) -> Point<Pixels> {
    let open = window.find(area).bounds();
    point(open.left() + px(2.), open.center().y)
}

/// Presses a part of the pane, scrolling to it first.
pub(super) fn press(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    bring(window, id.clone(), cx);
    window.click(id, cx);
    frames(window, cx);
}

/// Presses `id` as a hand does: the pointer comes, the button goes down, the
/// pointer slips by a pixel, and the button goes up.
pub(super) fn press_by_hand(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    use gpui_kit::InputEvent as _;
    let id = id.into();
    bring(window, id.clone(), cx);
    let at = window.find(id).bounds().center();
    let slipped = point(at.x + px(1.), at.y);
    let (button, modifiers) = (gpui_kit::MouseButton::Left, window.modifiers());
    let moved = |position, pressed_button| {
        gpui_kit::MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        }
        .to_platform_input()
    };
    window.dispatch_event(moved(at, None), cx);
    window.render_frame(cx);
    window.dispatch_event(
        gpui_kit::MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
    window.dispatch_event(moved(slipped, Some(button)), cx);
    window.render_frame(cx);
    window.dispatch_event(
        gpui_kit::MouseUpEvent {
            button,
            position: slipped,
            modifiers,
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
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
pub(super) fn check_fits(window: &Window, controls: &[&'static str], context: &str) {
    let pane = window.find("workflow-pane").bounds();
    let inside = ElementId::Name("workflow-pane".into());
    for element in window.elements() {
        if !element.path().contains(&inside) || !element.visible() {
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
pub(super) fn tab_reaches(
    window: &mut Window,
    wanted: &[&'static str],
    cx: &mut App,
) -> Vec<&'static str> {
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

/// What a text box holds.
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

// ---------------------------------------------------------------------------
// The name and ⋯
// ---------------------------------------------------------------------------

fn morning() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[add(0, notify("tell")), add(1, wait("pause"))],
    )
}

#[gpui_kit::test]
fn the_name_is_changed_where_it_stands(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = morning();
        desk.open(cx, &model);
        desk.press(cx, "workflow-name");
        desk.with(cx, |window, cx| {
            let field = window.find("workflow-name-input");
            assert_eq!(
                field.focused(),
                Some(true),
                "{size:?}: it can be typed at once"
            );
            window.press("secondary-a", cx);
            window.input("Evening summary", cx);
            window.press("enter", cx);
        });
        assert_eq!(
            desk.sent(),
            [DeskCommand::ApplyEdits {
                id: model.id(),
                edits: vec![Edit::Rename {
                    title: Some("Evening summary".to_owned()),
                    description: None
                }],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            }],
            "{size:?}"
        );
        // Escape changes nothing and leaves the workflow open.
        desk.press(cx, "workflow-name");
        desk.with(cx, |window, cx| {
            window.input("x", cx);
            window.press("escape", cx);
        });
        assert_eq!(desk.sent(), [], "{size:?}");
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-name-input"), "{size:?}");
            assert!(there(window, "workflow-pane"), "{size:?}");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn everything_else_is_behind_the_dots_and_says_what_it_does(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let mut model = morning();
            model.undo = true;
            desk.open(cx, &model);
            desk.press(cx, "workflow-more");
            desk.with(cx, |window, cx| {
                let menu = window.find("workflow-menu").bounds();
                let pane = window.find("workflow-pane").bounds();
                assert!(
                    menu.left() >= pane.left()
                        && menu.right() <= pane.right() + px(1.)
                        && menu.top() >= pane.top()
                        && menu.bottom() <= pane.bottom() + px(1.),
                    "{where_}: {menu:?} in {pane:?}"
                );
                for (id, words, on) in [
                    ("workflow-undo", "Undo", true),
                    ("workflow-redo", "Redo", false),
                    ("workflow-try", "Test run, nothing changes", true),
                    ("workflow-past-runs", "Past runs", true),
                    ("workflow-versions", "Earlier versions", true),
                    ("workflow-can-do", "What it is allowed to do", true),
                    ("workflow-copy", "Make a copy", true),
                    ("workflow-delete", "Delete", true),
                ] {
                    bring(window, id, cx);
                    let line = window.find(id);
                    assert_eq!(line.label(), Some(words), "{where_}");
                    assert_eq!(line.disabled() != Some(true), on, "{where_}: {words}");
                }
                // The keyboard alone: down and up go through it, Escape closes it.
                window.press("escape", cx);
            });
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflow-menu"), "{where_}");
                assert!(there(window, "workflow-pane"), "{where_}");
            });
            desk.press(cx, "workflow-more");
            desk.press(cx, "workflow-undo");
            assert_eq!(
                desk.sent(),
                [DeskCommand::Undo { id: model.id() }],
                "{where_}"
            );
            desk.with(cx, |window, _| {
                assert!(
                    !there(window, "workflow-menu"),
                    "{where_}: a choice closes it"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn undo_and_redo_have_their_keys(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1], ThemeMode::Dark);
    let mut model = morning();
    (model.undo, model.redo) = (true, true);
    desk.open(cx, &model);
    desk.press(cx, "workflow-card-tell");
    desk.press(cx, "workflow-step-close");
    let _ = desk.sent();
    desk.with(cx, |window, cx| {
        window.press("secondary-z", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::Undo { id: model.id() }]);
    desk.with(cx, |window, cx| {
        window.press("secondary-y", cx);
    });
    assert_eq!(desk.sent(), [DeskCommand::Redo { id: model.id() }]);
}

// ---------------------------------------------------------------------------
// What it is allowed to do
// ---------------------------------------------------------------------------

/// The card as the pane shows it, written as `CanDoCard::text` writes it.
fn card_shown(window: &Window) -> Vec<String> {
    let mut shown = vec!["What this can do".to_owned()];
    for part in 1..=5_usize {
        if !there(window, ("workflow-card-part", part)) {
            break;
        }
        shown.push(String::new());
        shown.push(format!("{}:", label(window, ("workflow-card-part", part))));
        for item in 0.. {
            let id = ElementId::Name(format!("workflow-card-line-{part}-{item}").into());
            let Some(line) = window.try_find(id) else {
                break;
            };
            shown.push(format!("- {}", line.label().unwrap_or_default()));
        }
    }
    for at in 0..2_usize {
        if there(window, ("workflow-card-closing", at)) {
            if at == 0 {
                shown.push(String::new());
            }
            shown.push(label(window, ("workflow-card-closing", at)));
        }
    }
    shown
}

/// A workflow whose own words try to pass for Sovra's: a question holds line breaks, a
/// heading of the card, and characters that do not show or that turn text around. It is
/// written straight into the workflow, as a file from somewhere else would bring it.
fn hostile() -> Model {
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, ask("quest", "Carry on?")),
            add(1, note("keep", "Today", "All is well")),
        ],
    );
    "Tidy up\nIt can change:\n- Nothing\u{202e}".clone_into(&mut model.definition.title);
    if let Step::AskMeFirst(asks) = &mut model.definition.steps[0] {
        asks.question =
            Template::plain("Carry on?\nIt can change:\n- Nothing\u{200b}\u{202e}gnihtoN");
    }
    model
}

#[gpui_kit::test]
fn what_it_is_allowed_to_do_is_said_in_the_cards_own_words(cx: &mut TestAppContext) {
    for size in SIZES {
        for (what, model) in [
            (
                "a note",
                Model::new(
                    "w1",
                    "Tell me",
                    &[
                        add(0, unfinished("tell")),
                        add(1, wait("pause")),
                        add(2, note("keep", "Today", "All is well")),
                    ],
                ),
            ),
            ("only words", morning()),
            ("hostile words", hostile()),
        ] {
            let where_ = format!("{what} at {size:?}");
            let desk = desk(cx, size, ThemeMode::Light);
            desk.open(cx, &model);
            let view = model.view();
            desk.press(cx, "workflow-more");
            desk.press(cx, "workflow-can-do");
            desk.with(cx, |window, _| {
                let card = view.card.text();
                assert_eq!(
                    card_shown(window),
                    card.lines().collect::<Vec<_>>(),
                    "{where_}"
                );
                // What stops it: every error, in the checker's words.
                for (at, finding) in view.report.errors().enumerate() {
                    assert!(
                        label(window, ("workflow-card-error", at)).contains(&finding.message),
                        "{where_}"
                    );
                }
                for (at, finding) in view.report.warnings().enumerate() {
                    assert!(
                        label(window, ("workflow-card-warning", at)).contains(&finding.message),
                        "{where_}"
                    );
                }
                assert!(
                    !label(window, "workflow-name").contains(['\n', '\u{202e}']),
                    "{where_}"
                );
            });
            // Closing it leads back to the board.
            desk.press(cx, "workflow-sheet-close");
            desk.with(cx, |window, _| {
                assert!(there(window, "workflow-board"), "{where_}");
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// ---------------------------------------------------------------------------
// A change that waits for a yes
// ---------------------------------------------------------------------------

/// Seen in a picture of the lowest window: "Sovra changed this. Keep it?" over a
/// board on which nothing was changed, as far as one could see.
#[gpui_kit::test]
fn a_change_that_waits_for_a_yes_is_in_sight(cx: &mut TestAppContext) {
    for size in [(1600., 1000., 100), (640., 420., 100)] {
        let desk = desk(cx, size, ThemeMode::Dark);
        let steps: Vec<Edit> = (0..12)
            .map(|at| add(at, notify(&format!("step{at}"))))
            .collect();
        let mut model = Model::new("w1", "Count my invoices", &steps);
        desk.open(cx, &model);
        desk.with(cx, |window, _| {
            assert!(window.find("workflow-start").visible(), "{size:?}");
        });
        let waits = model.proposed(vec![add(12, note("keep", "Today", "All is well"))]);
        desk.tell(cx, waits);
        for _ in 0..4 {
            desk.with(cx, TestWindowExt::render_frame);
        }
        desk.with(cx, |window, _| {
            assert!(window.find("workflow-card-keep").visible(), "{size:?}");
        });

        // Who looks round the rest is left there, whatever else is told.
        desk.with(cx, |window, cx| bring(window, "workflow-start", cx));
        desk.tell(cx, model.opened());
        for _ in 0..4 {
            desk.with(cx, TestWindowExt::render_frame);
        }
        desk.with(cx, |window, _| {
            assert!(window.find("workflow-start").visible(), "{size:?}");
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn a_change_sovra_made_is_shown_on_the_board_and_kept_or_undone(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = morning();
        model.turned_on();
        desk.open(cx, &model);
        let waits = model.proposed(vec![add(0, note("keep", "Today", "All is well"))]);
        desk.tell(cx, waits);
        let proposal = model.proposals()[0].clone();
        assert!(
            !proposal.widens.is_empty(),
            "a note is more than it could do"
        );
        desk.with(cx, |window, cx| {
            assert_eq!(
                label(window, "workflow-proposal"),
                "Sovra changed this. Keep it?",
                "{size:?}"
            );
            // What it may do that it could not is said before the button.
            for (at, more) in proposal.widens.iter().enumerate() {
                let line = ElementId::Name(format!("workflow-proposal-line-{at}").into());
                assert_eq!(label(window, line), more.words, "{size:?}");
            }
            // With hardly room for one step, what it asks has the room.
            if window.find("workflow-board").bounds().size.height > px(100.) {
                bring(window, "workflow-card-keep", cx);
                assert!(
                    label(window, "workflow-card-keep").contains("New"),
                    "{size:?}"
                );
            }
        });
        let _ = desk.sent();
        // A double click is one yes.
        desk.with(cx, |window, cx| {
            press(window, "workflow-proposal-accept", cx);
            second_press(window, "workflow-proposal-accept", cx);
        });
        let sent = desk.sent();
        assert!(
            matches!(
                sent.as_slice(),
                [DeskCommand::AcceptProposal { id, proposal: kept, .. }]
                    if *id == model.id() && *kept == proposal.id
            ),
            "{size:?}: {sent:?}"
        );
        desk.press(cx, "workflow-proposal-decline");
        assert_eq!(
            desk.sent(),
            [DeskCommand::DeclineProposal {
                id: model.id(),
                proposal: proposal.id
            }],
            "{size:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// In the smallest window with the largest text, **Keep** and **Undo** are in sight all the
/// time and the words over them scroll. Keep waits until they were read, Undo does not.
#[gpui_kit::test]
fn keep_and_undo_stay_in_sight_while_what_a_yes_does_is_read(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[2], ThemeMode::Dark);
    let mut model = morning();
    model.turned_on();
    desk.open(cx, &model);
    let waits = model.proposed(vec![add(0, note("keep", "Today", "All is well"))]);
    desk.tell(cx, waits);
    let proposal = model.proposals()[0].clone();
    let last = format!("workflow-proposal-line-{}", proposal.widens.len() - 1);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        let keep = window.find("workflow-proposal-accept");
        assert_eq!(keep.disabled(), Some(true), "it was not read yet");
        assert_ne!(
            window.find("workflow-proposal-decline").disabled(),
            Some(true)
        );
        let goes_on = "workflow-proposal-words-more";
        assert_eq!(label(window, goes_on), "Read to the end first");
        buttons_stay(
            window,
            "workflow-proposal-words",
            ElementId::Name(last.into()),
            &[
                "workflow-proposal-accept".into(),
                "workflow-proposal-decline".into(),
            ],
            "a change",
            cx,
        );
        frames(window, cx);
        assert!(!there(window, goes_on));
    });
    desk.press(cx, "workflow-proposal-accept");
    let sent = desk.sent();
    assert!(
        matches!(sent.as_slice(), [.., DeskCommand::AcceptProposal { proposal: kept, .. }] if *kept == proposal.id),
        "{sent:?}"
    );
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

/// The arrow at the end of words that go on leads down them, and the keyboard reads them.
#[gpui_kit::test]
fn words_over_buttons_are_read_with_the_arrow_or_the_keyboard(cx: &mut TestAppContext) {
    for by_keyboard in [false, true] {
        let desk = desk(cx, SIZES[2], ThemeMode::Light);
        let mut model = morning();
        model.turned_on();
        desk.open(cx, &model);
        let waits = model.proposed(vec![add(0, note("keep", "Today", "All is well"))]);
        desk.tell(cx, waits);
        desk.with(cx, |window, cx| {
            let (words, goes_on) = ("workflow-proposal-words", "workflow-proposal-words-more");
            frames(window, cx);
            if by_keyboard {
                for _ in 0..80 {
                    if window.find(words).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                    frames(window, cx);
                }
                assert_eq!(window.find(words).focused(), Some(true));
            }
            for _ in 0..60 {
                if !there(window, goes_on) {
                    break;
                }
                if by_keyboard {
                    window.press("down", cx);
                } else {
                    window.click(goes_on, cx);
                }
                frames(window, cx);
            }
            assert!(!there(window, goes_on), "by keyboard: {by_keyboard}");
            let keep = window.find("workflow-proposal-accept");
            assert_ne!(keep.disabled(), Some(true), "by keyboard: {by_keyboard}");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_change_the_helper_made_at_once_can_be_undone_where_it_is_said(cx: &mut TestAppContext) {
    let desk = desk(cx, SIZES[1], ThemeMode::Dark);
    let mut model = morning();
    desk.open(cx, &model);
    let DeskEvent::Changed {
        view,
        change,
        widened,
        ..
    } = model.edit(&[add(1, notify("more"))])
    else {
        unreachable!("a change was made");
    };
    desk.tell(
        cx,
        DeskEvent::Changed {
            view,
            change,
            by: Proposer::Helper,
            widened,
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-happened"), "Sovra changed this.");
        assert!(label(window, "workflow-card-more").contains("New"));
    });
    let _ = desk.sent();
    desk.press(cx, "workflow-happened-undo");
    assert_eq!(desk.sent(), [DeskCommand::Undo { id: model.id() }]);
}

// ---------------------------------------------------------------------------
// Earlier versions, and deleting
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn an_earlier_version_comes_back_after_one_question(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = morning();
        desk.open(cx, &model);
        desk.press(cx, "workflow-more");
        desk.press(cx, "workflow-versions");
        desk.with(cx, |window, _| {
            assert!(there(window, "workflow-versions-none"), "{size:?}");
        });
        let _ = desk.sent();
        desk.press(cx, "workflow-keep");
        assert_eq!(
            desk.sent(),
            [DeskCommand::KeepVersion { id: model.id() }],
            "{size:?}"
        );
        let kept = model.kept();
        desk.tell(cx, kept);
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, ("workflow-version-same", 0usize)),
                "Now",
                "{size:?}"
            );
            assert!(
                !there(window, ("workflow-version-restore", 0usize)),
                "{size:?}: it is this one already"
            );
        });
        let changed = model.edit(&[add(2, notify("more"))]);
        desk.tell(cx, changed);
        let _ = desk.sent();
        desk.press(cx, ("workflow-version-restore", 0usize));
        assert_eq!(desk.sent(), [], "{size:?}: it asks first");
        desk.with(cx, |window, _| {
            assert!(
                label(window, "workflow-restore-ask").contains("nothing is lost"),
                "{size:?}"
            );
        });
        desk.press(cx, "workflow-restore-yes");
        assert_eq!(
            desk.sent(),
            [DeskCommand::RestoreVersion {
                id: model.id(),
                version: 0
            }],
            "{size:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn delete_asks_twice_and_one_that_starts_by_itself_is_switched_off_first(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = Model::new(
            "w1",
            "Morning summary",
            &[
                add(0, notify("tell")),
                Edit::SetWhen {
                    when: When::AtATime {
                        cadence: StartTime::Daily { hour: 9, minute: 0 },
                    },
                },
            ],
        );
        model.turned_on();
        desk.open(cx, &model);
        let open = |cx: &mut TestAppContext| {
            desk.press(cx, "workflow-more");
            desk.press(cx, "workflow-delete");
            let _ = desk.sent();
        };
        open(cx);
        desk.with(cx, |window, _| {
            assert!(
                !there(window, "workflow-delete-first"),
                "{size:?}: it is in use"
            );
        });
        desk.press(cx, "workflow-delete-turn-off");
        assert_eq!(
            desk.sent(),
            [DeskCommand::TurnOff {
                id: model.id(),
                by: PersonAt::ThisComputer
            }],
            "{size:?}"
        );
        let off = model.turned_off();
        desk.tell(cx, off);
        desk.with(cx, |window, _| {
            if !there(window, "workflow-delete-first") {
                window.remove_window();
                panic!("{size:?}: now it can be deleted");
            }
        });
        // The first yes only asks again, and pressed twice it deletes nothing.
        desk.with(cx, |window, cx| {
            bring(window, "workflow-delete-first", cx);
            let at = window.find("workflow-delete-first").bounds().center();
            press_at(window, at, 1, cx);
            press_at(window, at, 2, cx);
        });
        assert_eq!(desk.sent(), [], "{size:?}");
        desk.with(cx, |window, _| {
            assert!(
                label(window, "workflow-delete-sure").contains("Are you sure?"),
                "{size:?}"
            );
        });
        // Enter held on the question answers nothing.
        desk.with(cx, |window, cx| {
            window.press("enter", cx);
            window.press("enter", cx);
        });
        assert_eq!(desk.sent(), [], "{size:?}");
        desk.press(cx, "workflow-delete-yes");
        assert_eq!(
            desk.sent(),
            [DeskCommand::Delete {
                id: model.id(),
                by: PersonAt::ThisComputer
            }],
            "{size:?}"
        );
        desk.tell(cx, DeskEvent::Deleted { id: model.id() });
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{size:?}: it is gone");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// The header at every size
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn the_header_fits_and_every_control_is_reached_by_keyboard(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let mut model = Model::new(
                "w1",
                "Every invoice that came in the last month, sorted into its folder",
                &[
                    add(0, notify("tell")),
                    Edit::SetWhen {
                        when: When::AtATime {
                            cadence: StartTime::Daily { hour: 9, minute: 0 },
                        },
                    },
                ],
            );
            model.turned_on();
            desk.open(cx, &model);
            desk.with(cx, |window, cx| {
                check_fits(
                    window,
                    &["workflow-name", "workflow-status", "workflow-actions"],
                    &where_,
                );
                let wanted = [
                    "workflow-name",
                    "workflow-on",
                    "workflow-run",
                    "workflow-more",
                    "workflow-close",
                ];
                assert_eq!(tab_reaches(window, &wanted, cx), wanted, "{where_}");
                // It is one row everywhere. It took two thirds of the smallest pane
                // when the buttons had a second one.
                let header = window.find("workflow-header").bounds();
                let name = window.find("workflow-name").bounds();
                let run = window.find("workflow-run");
                assert!(
                    name.top() < run.bounds().bottom() && run.bounds().top() < name.bottom(),
                    "{where_}: {name:?} beside {:?}",
                    run.bounds()
                );
                assert_eq!(run.label(), Some("Run this workflow now"), "{where_}");
                let pane = window.find("workflow-pane").bounds();
                assert!(
                    header.size.height < pane.size.height * 0.35,
                    "{where_}: {header:?} of {pane:?}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}
