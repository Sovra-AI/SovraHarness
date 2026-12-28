//! The desk, the window and the hands the tests about workflows share.
//!
//! The runtime is a loopback. Each test reads the commands the screens send
//! and scripts the events that answer them. The events are made with the
//! desk's own pure functions (`sovra_core::workflow_desk`), so what a test
//! shows the screens is what the real desk would have sent.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::collections::HashSet;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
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
    ActionCatalogue, ActionName, Definition, DoStep, Edit, Input, SequenceRef, Slot, Step, StepId,
    StopStep, Template, WaitFor, WaitStep, WorkflowId, apply_edits, builtin_actions,
};
use sovra_core::{Command, Event, LocalZone, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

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

pub(super) fn stop(name: &str) -> Step {
    Step::Stop(StopStep {
        id: step(name),
        message: Template::plain("All done"),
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

/// The same with the pointer on the part of `list` that `page` has in sight.
pub(super) fn wheel_in_sight(
    window: &mut Window,
    page: &'static str,
    list: &'static str,
    delta: Pixels,
    cx: &mut App,
) {
    let seen = window
        .find(list)
        .bounds()
        .intersect(&window.find(page).bounds());
    wheel_at(window, seen.center(), delta, cx);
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
const SCROLLERS: [&str; 7] = [
    "workflow-step-choices",
    "workflow-step-sources-scroll",
    "workflow-asking",
    "workflow-notices",
    "workflow-menu",
    "workflow-sheet",
    "workflow-board",
];

/// Brings a part of the pane into sight, as a person would with the wheel. The
/// board draws only the rows that are near, so what is not there yet is looked
/// for from the top down.
pub(super) fn bring(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    frames(window, cx);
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

/// Goes through `area` with `key` and says what had the keyboard while it was
/// not wholly in sight there. What is taller than the area starts in sight.
pub(super) fn out_of_sight(
    window: &mut Window,
    area: &'static str,
    key: &str,
    presses: usize,
    cx: &mut App,
) -> (usize, Vec<String>) {
    let (mut seen, mut hidden) = (HashSet::new(), Vec::new());
    for _ in 0..presses {
        window.press(key, cx);
        frames(window, cx);
        let open = window.find(area).bounds();
        let inside = window.within(area);
        // What holds the keyboard is in what holds it: the innermost is meant.
        let Some(one) = inside
            .elements()
            .into_iter()
            .filter(|one| one.focused() == Some(true))
            .max_by_key(|one| one.path().len())
        else {
            continue;
        };
        let (name, place) = (format!("{:?}", one.path().last()), one.bounds());
        let fits = place.size.height <= open.size.height;
        if place.top() < open.top() - px(1.)
            || place.top() >= open.bottom()
            || (fits && place.bottom() > open.bottom() + px(1.))
        {
            hidden.push(format!("{key}: {name} at {place:?} in {open:?}"));
        }
        seen.insert(name);
    }
    (seen.len(), hidden)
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
