//! The step list: a workflow as numbered sentences a person can read,
//! reorder, add to and remove from, by keyboard as well as by pointer.
//!
//! It is the way to do everything the picture can do without the picture. It
//! is given a workflow and shows it. It keeps only what a person is looking
//! at: the row the keyboard is on, a move in progress and a question about
//! removing a step. It never changes a workflow. What the person did is
//! reported as a [`StepsListEvent`], and the page that owns the list makes
//! the edit and hands back the new workflow.
//!
//! Every sentence is the one `sovra_core::workflows::sentences` wrote, and
//! every place a step can go is named as the picture names it
//! ([`sovra_core::workflows::DropTarget::name`]). Only the rows in sight are
//! built, so the largest workflow scrolls freely.

mod rows;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    list,
};
use sovra_core::LocalZone;
use sovra_core::workflows::{
    BoxKind, Definition, Edit, FlowScene, Moves, Report, Sentence, SequenceRef, Severity, Slot,
    StepId, StepView, WouldKind,
};

use super::run_step::{self, Around};
use super::step_words::{app_icon, finding_look, kind_icon, mark_icon, wrapping_button};
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use rows::{Found, RowKind, Rows, StepRow};

/// What the person did in the list. The list has changed nothing: the page
/// that owns it makes the edit, then gives the list the new workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepsListEvent {
    /// The keyboard or the pointer is now on this step.
    SelectStep { step: StepId },
    /// Open this step to read or change it.
    OpenStep { step: StepId },
    /// Open the **When**, which is the first row and is not a step.
    OpenWhen,
    /// Add a new step in this gap. The page asks what the step should do.
    AddStepAt { slot: Slot },
    /// Make these edits: a step moved to another place, or a step removed.
    Edits(Vec<Edit>),
}

/// The row the keyboard is on.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cursor {
    When,
    Step(StepId),
}

/// What the keyboard is in the middle of. `target` is a position in
/// [`FlowScene::drop_targets`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Idle,
    /// Choosing where a step goes.
    Moving {
        step: StepId,
        target: usize,
    },
    /// Choosing where a new step goes.
    Adding {
        target: usize,
    },
}

/// The pointer, between the button going down on a handle and coming up.
#[derive(Debug, Clone, PartialEq)]
enum Drag {
    None,
    /// The button went down on a step's handle and has not moved far yet.
    Press {
        step: StepId,
        from: Point<Pixels>,
    },
    /// The step is being dragged. `target` is the place it would go to if it
    /// were let go now, worked out each time the pointer moves.
    Carry {
        step: StepId,
        target: Option<usize>,
    },
}

/// How many frames after a row is asked for the list looks at it again.
const REVEAL_FRAMES: u8 = 2;

/// What every step did in a run, or would do in a try, for the list to say
/// under each.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSteps {
    steps: HashMap<StepId, StepView>,
    zone: LocalZone,
    /// The connected app each step is in, for those that are in one.
    apps: Rc<HashMap<StepId, String>>,
    trial: bool,
}

impl RunSteps {
    /// `zone` is the person's own clock, for when each step started.
    #[must_use]
    pub fn new(
        steps: &[StepView],
        zone: LocalZone,
        apps: Rc<HashMap<StepId, String>>,
        trial: bool,
    ) -> Self {
        Self {
            steps: steps
                .iter()
                .map(|step| (step.step.clone(), step.clone()))
                .collect(),
            zone,
            apps,
            trial,
        }
    }

    /// `step` as the run has it, with what is said around it.
    fn step(&self, step: &StepId) -> Option<(&StepView, Around<'_>)> {
        let around = Around {
            zone: &self.zone,
            app: self.apps.get(step).map(String::as_str),
            trial: self.trial,
        };
        Some((self.steps.get(step)?, around))
    }
}

/// A workflow as a list of sentences. See the module documentation.
pub struct StepsList {
    definition: Rc<Definition>,
    sentences: Rc<[Sentence]>,
    report: Rc<Report>,
    scene: Option<Rc<FlowScene>>,
    rows: Rc<Rows>,
    selected: Option<StepId>,
    editable: bool,
    run: Option<Rc<RunSteps>>,
    focus: FocusHandle,
    list: ListState,
    width_class: WidthClass,
    cursor: Option<Cursor>,
    mode: Mode,
    drag: Drag,
    /// The **If** a person asked to remove, while the list asks whether the
    /// steps under it should go too.
    removing: Option<StepId>,
    /// The row to bring into sight, and for how many more frames to look:
    /// a row grows once the keyboard is on it, so it is looked at again once
    /// it has been drawn.
    reveal: Option<(usize, u8)>,
}

impl std::fmt::Debug for StepsList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepsList")
            .field("rows", &self.rows.all.len())
            .field("editable", &self.editable)
            .field("cursor", &self.cursor)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<StepsListEvent> for StepsList {}

impl Focusable for StepsList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn named(prefix: &str, step: &StepId) -> SharedString {
    SharedString::from(format!("{prefix}-{step}"))
}

/// A button inside a row that takes a press itself. A press on the button is the
/// button's alone, also while the button can do nothing.
fn apart(button: Button) -> Div {
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(design::in_sight(button))
}

/// "in Otherwise of step 2" from "In Otherwise of step 2": a place's name set
/// inside a sentence.
fn inside_a_sentence(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

impl StepsList {
    /// An empty list, with editing allowed. Give it a workflow with
    /// [`Self::set_workflow`].
    pub fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        Self {
            definition: Rc::new(Definition::draft(
                sovra_core::workflows::WorkflowId::from("none"),
                "",
            )),
            sentences: Rc::from(Vec::new()),
            report: Rc::new(Report::default()),
            scene: None,
            rows: Rc::new(Rows::default()),
            selected: None,
            editable: true,
            run: None,
            // The list is one stop for the Tab key; the buttons of the row
            // the keyboard is on are the stops after it.
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            list: design::list_state(0, window, cx),
            width_class: WidthClass::Expanded,
            cursor: None,
            mode: Mode::Idle,
            drag: Drag::None,
            removing: None,
            reveal: None,
        }
    }

    /// Shows a workflow: its working copy, the sentences and the checker's
    /// report the desk wrote for it (`WorkflowView::definition`, `sentences`
    /// and `report`), and the picture's scene, which names every place a step
    /// can go and carries each step's marks.
    ///
    /// Where the person was reading is kept. A move in progress ends, because
    /// the places it was choosing between may be gone.
    pub fn set_workflow(
        &mut self,
        definition: &Definition,
        sentences: &[Sentence],
        report: &Report,
        scene: &FlowScene,
        cx: &mut Context<Self>,
    ) {
        self.definition = Rc::new(definition.clone());
        self.sentences = Rc::from(sentences.to_vec());
        self.report = Rc::new(report.clone());
        self.scene = Some(Rc::new(scene.clone()));
        self.mode = Mode::Idle;
        self.drag = Drag::None;
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.scene.clone() else {
            return;
        };
        self.rows = Rc::new(Rows::build(
            &self.definition,
            &self.sentences,
            &self.report,
            &scene,
            self.editable,
        ));
        let gone = |step: &StepId| !self.rows.by_step.contains_key(step);
        if matches!(&self.cursor, Some(Cursor::Step(step)) if gone(step)) {
            self.cursor = None;
        }
        if self.removing.as_ref().is_some_and(gone) {
            self.removing = None;
        }
        let top = self.list.logical_scroll_top();
        self.list.reset(self.rows.all.len());
        self.list.scroll_to(top);
        cx.notify();
    }

    /// The step that is open beside the list. Its row is marked and brought
    /// into view, and the keyboard starts from it.
    pub fn set_selected(&mut self, step: Option<StepId>, cx: &mut Context<Self>) {
        if self.selected == step {
            return;
        }
        self.selected = step;
        if let Some(row) = self
            .selected
            .as_ref()
            .and_then(|step| self.rows.by_step.get(step))
            .copied()
        {
            self.cursor = self.selected.clone().map(Cursor::Step);
            self.reveal = Some((row, REVEAL_FRAMES));
        }
        cx.notify();
    }

    /// Whether the person may change the workflow from here. A list of a
    /// workflow that is on, or of a run, is read only: it shows everything and
    /// offers no way to add, move or remove a step.
    pub fn set_editable(&mut self, editable: bool, cx: &mut Context<Self>) {
        if self.editable == editable {
            return;
        }
        self.editable = editable;
        self.mode = Mode::Idle;
        self.drag = Drag::None;
        self.removing = None;
        self.rebuild(cx);
    }

    /// Shows a run of this workflow, or a try: each step says how it stands
    /// and what it did, or would do. `None` shows the workflow alone.
    pub fn set_run(&mut self, run: Option<RunSteps>, cx: &mut Context<Self>) {
        if self.run.as_deref() == run.as_ref() {
            return;
        }
        self.run = run.map(Rc::new);
        // A row is as tall as what is said under it.
        let top = self.list.logical_scroll_top();
        self.list.reset(self.rows.all.len());
        self.list.scroll_to(top);
        cx.notify();
    }

    /// The step the keyboard is on. `None` on the **When** and before the
    /// person has used the keyboard or pressed a row.
    #[must_use]
    pub fn keyboard_step(&self) -> Option<&StepId> {
        match &self.cursor {
            Some(Cursor::Step(step)) => Some(step),
            Some(Cursor::When) | None => None,
        }
    }

    // -----------------------------------------------------------------------
    // Places
    // -----------------------------------------------------------------------

    /// Moves the list so that the row at `row` is in sight: whole when it
    /// fits, and from its first line when it does not. A row that has never
    /// been drawn has no height yet, so it is put at the top.
    fn bring_into_sight(&self, row: usize) {
        let top = ListOffset {
            item_ix: row,
            offset_in_item: Pixels::ZERO,
        };
        let view = self.list.viewport_bounds();
        match self.list.bounds_for_item(row) {
            Some(drawn) if view.size.height > Pixels::ZERO => {
                if drawn.top() < view.top() || drawn.size.height > view.size.height {
                    self.list.scroll_to(top);
                } else if drawn.bottom() > view.bottom() {
                    self.list.scroll_by(drawn.bottom() - view.bottom());
                }
            }
            Some(_) | None => self.list.scroll_to(top),
        }
    }

    /// The list shows the row the keyboard is on. It is to be in sight in what
    /// scrolls around the list as well.
    fn row_in_sight(&self, focused: bool) -> impl IntoElement + use<> {
        let (list, row) = (self.list.clone(), self.cursor_row());
        design::mark_in_sight(
            "workflow-steps-sight",
            focused.then(|| row.map_or(0, |row| row + 1)),
            move |drawn, _| {
                let Some(row) = row else { return Some(drawn) };
                Some(list.bounds_for_item(row)?.intersect(&drawn))
            },
        )
    }

    fn cursor_row(&self) -> Option<usize> {
        match self.cursor.as_ref()? {
            Cursor::When => self.rows.stops.first().copied(),
            Cursor::Step(step) => self.rows.by_step.get(step).copied(),
        }
    }

    fn slot_of(&self, target: usize) -> Option<Slot> {
        self.scene
            .as_ref()?
            .drop_targets
            .get(target)
            .map(|target| target.slot.clone())
    }

    fn target_name(&self, target: usize) -> SharedString {
        self.rows
            .target_names
            .get(target)
            .cloned()
            .unwrap_or_default()
    }

    /// A press on a row opens its step. The second press of a double click means
    /// what was there at the first, such as **Close** on the step editor.
    fn pressed(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count() > 1 {
            return;
        }
        window.focus(&self.focus, cx);
        self.put_cursor(row, cx);
        self.open(row, cx);
    }

    /// Where the step at `row` can be put. The picture asks the same rule, so
    /// the same keys lead to the same place in both.
    fn moves(&self, row: usize) -> Moves {
        self.scene
            .as_deref()
            .zip(self.rows.step(row))
            .map(|(scene, step)| scene.moves(&step.step))
            .unwrap_or_default()
    }

    /// Every gap the step at `row` could move to, in reading order: its row,
    /// then its drop target.
    fn places_for(&self, row: usize) -> Vec<(usize, usize)> {
        self.moves(row)
            .places()
            .iter()
            .filter_map(|target| Some((*self.rows.gap_row.get(target)?, *target)))
            .collect()
    }

    /// The places the keyboard walks through in the current mode.
    fn places_in_mode(&self) -> Vec<(usize, usize)> {
        match &self.mode {
            Mode::Idle => Vec::new(),
            Mode::Adding { .. } => self.rows.gaps.clone(),
            Mode::Moving { step, .. } => self
                .rows
                .by_step
                .get(step)
                .map(|row| self.places_for(*row))
                .unwrap_or_default(),
        }
    }

    /// The place a step dragged to `at` would go to: the nearest one it may
    /// go to among those in sight. This asks the list where its rows are, so
    /// it is for when the pointer moves and never for drawing a row.
    fn target_under(&self, step: &StepId, at: Point<Pixels>) -> Option<usize> {
        let row = self.rows.by_step.get(step).copied()?;
        let view = self.list.viewport_bounds();
        if !view.contains(&at) {
            return None;
        }
        self.places_for(row)
            .into_iter()
            .filter_map(|(gap_row, target)| {
                let bounds = self.list.bounds_for_item(gap_row)?;
                Some(((bounds.center().y - at.y).abs(), target))
            })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, target)| target)
    }

    /// The place a dragged step would go to if it were let go now.
    fn carried_target(&self) -> Option<usize> {
        match &self.drag {
            Drag::Carry { target, .. } => *target,
            Drag::None | Drag::Press { .. } => None,
        }
    }

    /// The gap that is lit: the one a drag is over, or the one the keyboard chose.
    fn active_target(&self) -> Option<usize> {
        match &self.mode {
            Mode::Moving { target, .. } | Mode::Adding { target } => Some(*target),
            Mode::Idle => self.carried_target(),
        }
    }

    fn choosing(&self) -> bool {
        self.mode != Mode::Idle || matches!(self.drag, Drag::Carry { .. })
    }

    // -----------------------------------------------------------------------
    // What a person does
    // -----------------------------------------------------------------------

    fn put_cursor(&mut self, row: usize, cx: &mut Context<Self>) {
        let cursor = match self.rows.all.get(row).map(|row| &row.kind) {
            Some(RowKind::Step(step)) => Cursor::Step(step.step.clone()),
            Some(RowKind::When { .. }) => Cursor::When,
            Some(RowKind::Heading { .. } | RowKind::Gap { .. }) | None => return,
        };
        if self.cursor.as_ref() != Some(&cursor) {
            if let Cursor::Step(step) = &cursor {
                cx.emit(StepsListEvent::SelectStep { step: step.clone() });
            }
            self.cursor = Some(cursor);
            self.removing = None;
        }
        self.reveal = Some((row, REVEAL_FRAMES));
        cx.notify();
    }

    fn open(&mut self, row: usize, cx: &mut Context<Self>) {
        match self.rows.all.get(row).map(|row| &row.kind) {
            Some(RowKind::Step(step)) => {
                cx.emit(StepsListEvent::OpenStep {
                    step: step.step.clone(),
                });
            }
            Some(RowKind::When { .. }) => cx.emit(StepsListEvent::OpenWhen),
            Some(RowKind::Heading { .. } | RowKind::Gap { .. }) | None => {}
        }
    }

    fn move_to(&mut self, step: &StepId, target: usize, cx: &mut Context<Self>) {
        if let Some(to) = self.slot_of(target) {
            cx.emit(StepsListEvent::Edits(vec![Edit::MoveStep {
                step: step.clone(),
                to,
            }]));
        }
    }

    /// Starts choosing where the step at `row` goes, from the place after it
    /// when there is one.
    fn start_moving(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(step) = self.rows.step(row).map(|step| step.step.clone()) else {
            return;
        };
        if let Some(target) = self.moves(row).first() {
            self.removing = None;
            self.choose(Mode::Moving { step, target }, cx);
        }
    }

    fn choose(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if let Mode::Moving { target, .. } | Mode::Adding { target } = &mode
            && let Some(row) = self.rows.gap_row.get(target)
        {
            self.reveal = Some((*row, REVEAL_FRAMES));
        }
        self.mode = mode;
        cx.notify();
    }

    /// Removes a step. An **If** with steps under it is asked about once.
    fn remove(&mut self, row: usize, sure: bool, cx: &mut Context<Self>) {
        let Some(step) = self.rows.step(row) else {
            return;
        };
        if step.inside > 0 && !sure {
            self.removing = Some(step.step.clone());
        } else {
            self.removing = None;
            cx.emit(StepsListEvent::Edits(vec![Edit::RemoveStep {
                step: step.step.clone(),
            }]));
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // The keyboard
    // -----------------------------------------------------------------------

    /// Handles one key. Returns whether the list used it.
    fn key(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) -> bool {
        // A key pressed on one of a row's buttons is that button's.
        if !self.focus.is_focused(window) {
            return false;
        }
        let held = event.keystroke.modifiers;
        if held.control || held.platform || held.alt || held.function {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if self.drag != Drag::None {
            if key == "escape" {
                self.drag = Drag::None;
                cx.notify();
                return true;
            }
            return false;
        }
        match self.mode {
            Mode::Idle => self.key_on_rows(key, cx),
            Mode::Moving { .. } | Mode::Adding { .. } => self.key_on_places(key, cx),
        }
    }

    fn key_on_rows(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let stops = &self.rows.stops;
        let (Some(first), Some(last)) = (stops.first().copied(), stops.last().copied()) else {
            return false;
        };
        let Some(row) = self.cursor_row() else {
            // Before the keyboard is on any row, a key only puts it on one.
            let land = match key {
                "home" => first,
                "end" => last,
                "up" | "down" | "enter" | "space" | "m" | "a" => self
                    .selected
                    .as_ref()
                    .and_then(|step| self.rows.by_step.get(step))
                    .copied()
                    .unwrap_or(first),
                _ => return false,
            };
            self.put_cursor(land, cx);
            return true;
        };
        let place = stops.iter().position(|stop| *stop == row).unwrap_or(0);
        match key {
            "up" => {
                if let Some(to) = place.checked_sub(1).and_then(|at| stops.get(at)).copied() {
                    self.put_cursor(to, cx);
                }
            }
            "down" => {
                if let Some(to) = stops.get(place + 1).copied() {
                    self.put_cursor(to, cx);
                }
            }
            "home" => self.put_cursor(first, cx),
            "end" => self.put_cursor(last, cx),
            "enter" | "space" => self.open(row, cx),
            "m" if self.editable && self.rows.step(row).is_some() => self.start_moving(row, cx),
            "a" if self.editable => {
                let after = self.rows.step(row).map(|step| &step.step);
                let target = self
                    .scene
                    .as_deref()
                    .and_then(|scene| scene.place_after(after));
                if let Some(target) = target {
                    self.choose(Mode::Adding { target }, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn key_on_places(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let (target, moving) = match &self.mode {
            Mode::Moving { step, target } => (*target, Some(step.clone())),
            Mode::Adding { target } => (*target, None),
            Mode::Idle => return false,
        };
        let places = self.places_in_mode();
        let place = places
            .iter()
            .position(|(_, one)| *one == target)
            .unwrap_or(0);
        let chosen = match key {
            "up" | "left" => place.checked_sub(1).and_then(|at| places.get(at)),
            "down" | "right" => places.get(place + 1),
            "home" => places.first(),
            "end" => places.last(),
            "escape" => {
                self.mode = Mode::Idle;
                cx.notify();
                return true;
            }
            "enter" | "space" => {
                self.mode = Mode::Idle;
                match moving {
                    Some(step) => self.move_to(&step, target, cx),
                    None => {
                        if let Some(slot) = self.slot_of(target) {
                            cx.emit(StepsListEvent::AddStepAt { slot });
                        }
                    }
                }
                cx.notify();
                return true;
            }
            _ => return false,
        };
        // At either end the key is still the list's: it does nothing.
        if let Some((_, target)) = chosen.copied() {
            self.choose(
                match moving {
                    Some(step) => Mode::Moving { step, target },
                    None => Mode::Adding { target },
                },
                cx,
            );
        }
        true
    }

    // -----------------------------------------------------------------------
    // The pointer
    // -----------------------------------------------------------------------

    fn pointer_moved(
        &mut self,
        at: Point<Pixels>,
        pressed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            // The button came up somewhere this list did not see.
            self.pointer_left(cx);
            return;
        }
        match &self.drag {
            Drag::None => {}
            Drag::Press { step, from } => {
                let slop = design::tokens(cx)
                    .workflow
                    .drag_slop
                    .to_pixels(window.rem_size());
                if (at.x - from.x).abs().max((at.y - from.y).abs()) > slop {
                    self.drag = Drag::Carry {
                        target: self.target_under(step, at),
                        step: step.clone(),
                    };
                    self.mode = Mode::Idle;
                    self.removing = None;
                    cx.notify();
                }
            }
            Drag::Carry { step, .. } => {
                self.drag = Drag::Carry {
                    target: self.target_under(step, at),
                    step: step.clone(),
                };
                // Near the top or the bottom edge the list moves on, so a
                // step can be carried further than what is in sight.
                let view = self.list.viewport_bounds();
                let edge = design::tokens(cx)
                    .layout
                    .control_height
                    .to_pixels(window.rem_size());
                if at.y < view.top() + edge {
                    self.list.scroll_by(-edge / 2.);
                } else if at.y > view.bottom() - edge {
                    self.list.scroll_by(edge / 2.);
                }
                cx.notify();
            }
        }
    }

    fn pointer_released(&mut self, cx: &mut Context<Self>) {
        let target = self.carried_target();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None | Drag::Press { .. } => {}
            Drag::Carry { step, .. } => {
                if let Some(target) = target {
                    self.move_to(&step, target, cx);
                }
            }
        }
        cx.notify();
    }

    /// The button came up outside the list: nothing is moved.
    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        if self.drag != Drag::None {
            self.drag = Drag::None;
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Words
    // -----------------------------------------------------------------------

    fn short(&self, step: &StepId) -> SharedString {
        self.rows
            .by_step
            .get(step)
            .and_then(|row| self.rows.step(*row))
            .map_or_else(SharedString::default, |row| row.short.clone())
    }

    /// One or two sentences saying what is going on and what to do next. It
    /// is on screen under the list and read out when it changes.
    fn status(&self) -> String {
        if let Drag::Carry { step, .. } = &self.drag {
            return match self.carried_target() {
                Some(target) => format!(
                    "Moving {}. Let go to put it here: {}.",
                    self.short(step),
                    self.target_name(target)
                ),
                None => format!(
                    "Moving {}. Carry it to a place in the list, or press Escape to put it back.",
                    self.short(step)
                ),
            };
        }
        match &self.mode {
            Mode::Moving { step, target } => format!(
                "Moving {}: {}. Press Enter to put it here, or Escape to leave it where it was.",
                self.short(step),
                self.target_name(*target)
            ),
            Mode::Adding { target } => format!(
                "New step: {}. Press Enter to add it here, or Escape to stop.",
                self.target_name(*target)
            ),
            Mode::Idle if self.editable => "Click a step to open it and to see its Move and \
                 Remove buttons. Keyboard: arrows, Enter opens, M moves, A adds a step."
                .to_owned(),
            Mode::Idle => {
                "This workflow cannot be changed here. Click a step to read it, or use the \
                 arrow keys and Enter."
                    .to_owned()
            }
        }
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn status_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let words = SharedString::from(self.status());
        design::announced(
            div()
                .id("workflow-steps-status")
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone()),
        )
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(words)
    }

    fn found_lines(prefix: &str, found: &[Found], cx: &App) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        found
            .iter()
            .enumerate()
            .map(|(at, one)| {
                let (icon, word) = finding_look(one.severity);
                let ink = match one.severity {
                    Severity::Error => cx.theme().danger,
                    Severity::Warning => cx.theme().warning,
                };
                let said = SharedString::from(format!("{word}: {}", one.message));
                h_flex()
                    .id(SharedString::from(format!("{prefix}-{at}")))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(said.clone())
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .sovra_text(TextRole::Caption, cx)
                    .child(
                        Icon::new(icon)
                            .size(t.layout.icon_small)
                            .flex_shrink_0()
                            .text_color(ink),
                    )
                    .child(div().flex_1().min_w_0().whitespace_normal().child(said))
                    .into_any_element()
            })
            .collect()
    }

    fn inset(&self, depth: usize, cx: &App) -> gpui_kit::Rems {
        design::tokens(cx)
            .workflow
            .list_inset(depth, self.width_class == WidthClass::Compact)
    }

    fn when_row(
        &self,
        at: usize,
        sentence: &SharedString,
        findings: &[Found],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let on = self.cursor == Some(Cursor::When) && self.focus.is_focused(window);
        v_flex()
            .id("workflow-steps-when")
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(sentence.clone())
            .aria_selected(false)
            .w_full()
            .min_w_0()
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.pressed(at, event, window, cx);
            }))
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.small)
            .border_1()
            .border_color(if on {
                cx.theme().ring
            } else {
                cx.theme().transparent
            })
            .child(
                h_flex()
                    .id("workflow-steps-when-sentence")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(sentence.clone())
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .sovra_text(TextRole::Body, cx)
                    .child(
                        Icon::new(kind_icon(BoxKind::When))
                            .size(t.layout.icon_small)
                            .flex_shrink_0()
                            .text_color(t.text_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(sentence.clone()),
                    ),
            )
            .children(Self::found_lines(
                "workflow-steps-when-finding",
                findings,
                cx,
            ))
            .into_any_element()
    }

    fn heading_row(
        &self,
        label: &SharedString,
        column: usize,
        depth: usize,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        div()
            .id(("workflow-steps-heading", column))
            .test_support()
            .role(Role::Label)
            .aria_label(label.clone())
            .w_full()
            .min_w_0()
            .pl(self.inset(depth, cx))
            .py(t.space.hair)
            .sovra_text(TextRole::Caption, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .child(label.clone())
            .into_any_element()
    }

    /// A gap between steps: a way to add a step there, or, while a step is
    /// being moved, a place it can go.
    fn gap_row(&self, target: usize, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let w = t.workflow;
        let name = self.target_name(target);
        let row = h_flex()
            .id(("workflow-steps-gap", target))
            .test_support()
            .w_full()
            .min_w_0()
            .min_h(w.plus)
            .pl(self.inset(depth, cx))
            .items_center();
        if self.choosing() {
            let moving = match (&self.mode, &self.drag) {
                (Mode::Moving { step, .. }, _) | (Mode::Idle, Drag::Carry { step, .. }) => {
                    self.rows.by_step.get(step).copied()
                }
                (Mode::Adding { .. } | Mode::Idle, _) => None,
            };
            let offered = moving.is_none_or(|row| {
                self.places_for(row)
                    .iter()
                    .any(|(_, place)| *place == target)
            });
            if !offered {
                // Kept at its height, so nothing jumps while a step is moved.
                return row.into_any_element();
            }
            let lit = self.active_target() == Some(target);
            return row
                .role(Role::ListBoxOption)
                .aria_label(name.clone())
                .aria_selected(lit)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .min_h(w.plus)
                        .items_center()
                        .justify_center()
                        .px(t.space.small)
                        .rounded(t.radius.small)
                        .border_dashed()
                        .map(|strip| {
                            if lit {
                                strip
                                    .border_2()
                                    .border_color(cx.theme().ring)
                                    .bg(w.drop_active)
                            } else {
                                strip
                                    .border_1()
                                    .border_color(cx.theme().drag_border)
                                    .bg(w.drop)
                            }
                        })
                        .when(lit, |strip| {
                            strip.child(
                                div()
                                    .id("workflow-steps-target-name")
                                    .test_support()
                                    .role(Role::Label)
                                    .aria_label(name.clone())
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Caption, cx)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name.clone()),
                            )
                        }),
                )
                .into_any_element();
        }
        let Some(scene) = self.scene.as_ref() else {
            return row.into_any_element();
        };
        let Some(place) = scene.drop_targets.get(target) else {
            return row.into_any_element();
        };
        let slot = place.slot.clone();
        let top = matches!(slot.sequence, SequenceRef::Top);
        let last_of_all = top && slot.index == self.definition.steps.len();
        let add = cx.listener(move |_, _, _, cx| {
            cx.emit(StepsListEvent::AddStepAt { slot: slot.clone() });
        });
        // The end of the workflow and an empty branch say what they are for
        // in words. A gap between two steps is a quiet plus.
        let words = if place.empty_list && top {
            Some("Add the first step".to_owned())
        } else if place.empty_list {
            Some(format!("Add the first step {}", inside_a_sentence(&name)))
        } else if last_of_all {
            Some("Add a step".to_owned())
        } else {
            None
        };
        if let Some(words) = words {
            return row
                .child(
                    wrapping_button(
                        ("workflow-steps-add", target),
                        IconName::Plus,
                        words.clone(),
                        cx,
                    )
                    // The keyboard adds a step with A, so that Tab goes from
                    // the list straight to the buttons of its row.
                    .tab_stop(false)
                    .accessibility_label(if last_of_all && !place.empty_list {
                        SharedString::from(format!("Add a step: {name}"))
                    } else {
                        SharedString::from(words)
                    })
                    .on_click(add),
                )
                .into_any_element();
        }
        let label = SharedString::from(format!("Add a step: {name}"));
        row.child(
            div()
                .opacity(w.plus_idle_opacity)
                .hover(|spot| spot.opacity(1.))
                .child(
                    design::round_icon_button(("workflow-steps-add", target), w.plus)
                        .icon(IconName::Plus)
                        .ghost()
                        .tab_stop(false)
                        .accessibility_label(label.clone())
                        .tooltip(label)
                        .on_click(add),
                ),
        )
        .into_any_element()
    }

    /// The buttons of the row the keyboard is on: everything that can be done
    /// to its step, in words, for a person who knows no shortcut.
    fn step_actions(&self, at: usize, row: &StepRow, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = &row.step;
        let moves = self.moves(at);
        let (up, down) = (moves.up(), moves.down());
        let lands = |target: Option<usize>, way: &str| match target {
            Some(target) => SharedString::from(format!(
                "Move {way}. It will go here: {}",
                self.target_name(target)
            )),
            None => SharedString::from(format!("Move {way}. There is nowhere to move it {way}")),
        };
        let step = id.clone();
        let mover = |target: Option<usize>| {
            let step = step.clone();
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(target) = target {
                    this.move_to(&step, target, cx);
                }
            }
        };
        h_flex()
            .id(named("workflow-steps-actions", id))
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                design::button(named("workflow-steps-edit", id), "Open", cx)
                    .icon(IconName::PenLine)
                    .accessibility_label(SharedString::from(format!("Open {}", row.short)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(at, cx)))
                    .map(apart),
            )
            .when(self.editable, |actions| {
                actions
                    .child(
                        design::button(named("workflow-steps-up", id), "Move up", cx)
                            .ghost()
                            .icon(IconName::ArrowUp)
                            .disabled(up.is_none())
                            .accessibility_label(lands(up, "up"))
                            .tooltip(lands(up, "up"))
                            .on_click(cx.listener(mover(up)))
                            .map(apart),
                    )
                    .child(
                        design::button(named("workflow-steps-down", id), "Move down", cx)
                            .ghost()
                            .icon(IconName::ArrowDown)
                            .disabled(down.is_none())
                            .accessibility_label(lands(down, "down"))
                            .tooltip(lands(down, "down"))
                            .on_click(cx.listener(mover(down)))
                            .map(apart),
                    )
                    .child(
                        design::button(named("workflow-steps-move", id), "Move to…", cx)
                            .ghost()
                            .icon(IconName::Move)
                            .disabled(up.is_none() && down.is_none())
                            .accessibility_label(SharedString::from(format!(
                                "Move {} to another place. Choose it with the arrow keys, then \
                                 press Enter",
                                row.short
                            )))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // The arrow keys belong to the list itself.
                                window.focus(&this.focus, cx);
                                this.start_moving(at, cx);
                            }))
                            .map(apart),
                    )
                    .child(
                        design::button(named("workflow-steps-remove", id), "Remove", cx)
                            .ghost()
                            .icon(IconName::Trash)
                            .accessibility_label(SharedString::from(format!(
                                "Remove {}",
                                row.short
                            )))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove(at, false, cx);
                            }))
                            .map(apart),
                    )
            })
            .into_any_element()
    }

    /// The one question the list asks: whether an **If** should go with the
    /// steps under it.
    fn remove_question(at: usize, row: &StepRow, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = &row.step;
        let inside = match row.inside {
            1 => "the 1 step inside it".to_owned(),
            count => format!("the {count} steps inside it"),
        };
        let asked = SharedString::from(format!("Remove {} and {inside}?", row.short));
        v_flex()
            .id(named("workflow-steps-remove-question", id))
            .test_support()
            .role(Role::Alert)
            .aria_label(asked.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .rounded(t.radius.small)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(asked),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button(
                            named("workflow-steps-remove-yes", id),
                            if row.inside == 1 {
                                "Remove both"
                            } else {
                                "Remove them all"
                            },
                            cx,
                        )
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove(at, true, cx);
                        }))
                        .map(design::in_sight),
                    )
                    .child(
                        design::button(named("workflow-steps-remove-no", id), "Keep them", cx)
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.removing = None;
                                cx.notify();
                            }))
                            .map(design::in_sight),
                    ),
            )
            .into_any_element()
    }

    fn step_row(
        &self,
        at: usize,
        depth: usize,
        row: &StepRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let w = t.workflow;
        let id = &row.step;
        let on = self.cursor.as_ref() == Some(&Cursor::Step(id.clone()));
        let selected = self.selected.as_ref() == Some(id);
        let ringed = on && self.focus.is_focused(window);
        let lifted = match (&self.mode, &self.drag) {
            (Mode::Moving { step, .. }, _) | (_, Drag::Carry { step, .. }) => step == id,
            (Mode::Idle | Mode::Adding { .. }, Drag::None | Drag::Press { .. }) => false,
        };

        let run = self.run.clone();
        let ran = run.as_deref().and_then(|run| run.step(id));
        // A try judges the call as it would be made, which can be stricter
        // or milder than the step in general.
        let marks_of = ran
            .and_then(|(step, _)| step.would.as_ref())
            .filter(|would| would.kind == WouldKind::Do)
            .map_or(&row.marks, |would| &would.marks);

        // What a screen reader says after the row's name.
        let mut said: Vec<String> = ran
            .map(|(step, around)| run_step::said(step, around))
            .unwrap_or_default();
        said.extend(
            row.label
                .iter()
                .map(|label| format!("Your name for it: {label}.")),
        );
        said.extend(row.app.iter().map(|app| format!("{}.", app.words())));
        said.extend(marks_of.iter().map(|mark| format!("{}.", mark.words())));
        said.extend(
            row.blanks
                .iter()
                .map(|blank| format!("Still to fill in: {blank}")),
        );
        said.extend(row.findings.iter().map(|found| {
            let (_, word) = finding_look(found.severity);
            format!("{word}: {}", found.message)
        }));

        let handle = self.editable.then(|| {
            let step = id.clone();
            div()
                .id(named("workflow-steps-handle", id))
                .test_support()
                .role(Role::Button)
                .aria_label(SharedString::from(format!("Drag to move {}", row.short)))
                .flex_shrink_0()
                .cursor_grab()
                .text_color(t.text_secondary)
                .child(Icon::new(IconName::GripVertical).size(t.layout.icon_small))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.drag = Drag::Press {
                            step: step.clone(),
                            from: event.position,
                        };
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });

        let sentence = h_flex()
            .id(named("workflow-steps-sentence", id))
            .test_support()
            .role(Role::Label)
            .aria_label(row.sentence.clone())
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .sovra_text(TextRole::Body, cx)
            .child(
                div()
                    .id(named("workflow-steps-number", id))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(row.number.clone())
                    .flex_shrink_0()
                    .min_w(w.list_number)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_secondary)
                    .child(row.number.clone()),
            )
            .child(
                Icon::new(kind_icon(row.kind))
                    .size(t.layout.icon_small)
                    .flex_shrink_0()
                    .text_color(t.text_secondary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .child(row.sentence.clone()),
            );

        // Which app the step is in stands first among its marks, with a plug: a step of
        // Sovra's own has neither.
        let app = row.app.as_ref().map(|app| {
            let words = SharedString::from(app.words());
            h_flex()
                .id(named("workflow-steps-app", id))
                .test_support()
                .role(Role::Label)
                .aria_label(words.clone())
                .max_w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.hair)
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    Icon::new(app_icon(app))
                        .size(t.layout.icon_small)
                        .flex_shrink_0(),
                )
                .child(div().min_w_0().whitespace_normal().child(words))
        });
        let marks = (app.is_some() || !marks_of.is_empty()).then(|| {
            h_flex()
                .id(named("workflow-steps-marks", id))
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_x(t.space.small)
                .gap_y(t.space.hair)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .children(app)
                .children(marks_of.iter().map(|mark| {
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(t.space.hair)
                        .child(
                            Icon::new(mark_icon(*mark))
                                .size(t.layout.icon_small)
                                .flex_shrink_0(),
                        )
                        .child(mark.words())
                }))
        });

        let blanks = (!row.blanks.is_empty()).then(|| {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .children(row.blanks.iter().enumerate().map(|(n, blank)| {
                    h_flex()
                        .id(SharedString::from(format!("workflow-steps-blank-{id}-{n}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(SharedString::from(format!("Still to fill in: {blank}")))
                        .max_w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.hair)
                        .px(t.space.small)
                        .py(t.space.hair)
                        .rounded(t.radius.pill)
                        .border_1()
                        .border_color(w.blank_border)
                        .bg(w.blank)
                        .cursor_pointer()
                        .sovra_text(TextRole::Caption, cx)
                        .child(
                            Icon::new(IconName::PenLine)
                                .size(t.layout.icon_small)
                                .flex_shrink_0(),
                        )
                        .child(div().min_w_0().whitespace_normal().child(blank.clone()))
                        // One press, one step opened: the row it is in takes one too.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.pressed(at, event, window, cx);
                        }))
                }))
        });

        v_flex()
            .id(named("workflow-steps-step", id))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(row.name.clone())
            .aria_description(said.join(" "))
            .aria_selected(selected)
            .w_full()
            .min_w_0()
            .cursor_pointer()
            // It is drawn as one thing, so a press anywhere in it opens it. What
            // has a press of its own keeps that.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.pressed(at, event, window, cx);
            }))
            .pl(self.inset(depth, cx))
            .when(lifted, |row| row.opacity(w.drag_origin_opacity))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.small)
                    .rounded(t.radius.small)
                    .when(selected, |card| card.bg(t.nav_active_background))
                    .map(|card| {
                        // The row the keyboard is on has a thicker edge as
                        // well as the ring colour.
                        if ringed {
                            card.border_2().border_color(cx.theme().ring)
                        } else if selected {
                            card.border_1().border_color(cx.theme().border)
                        } else {
                            card.border_1().border_color(cx.theme().transparent)
                        }
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.compact)
                            .children(handle)
                            .child(sentence),
                    )
                    .children(row.label.as_ref().map(|label| {
                        // The person's own name for the step, under what it does.
                        div()
                            .id(named("workflow-steps-label", id))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(SharedString::from(format!("Your name for it: {label}")))
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(label.clone())
                    }))
                    .children(ran.map(|(step, around)| {
                        run_step::state_tag(named("workflow-steps-state", id), step, around, cx)
                    }))
                    .children(ran.and_then(|(step, around)| {
                        run_step::details(&format!("workflow-steps-run-{id}"), step, around, cx)
                    }))
                    .children(marks)
                    .children(blanks)
                    .children(Self::found_lines(
                        &format!("workflow-steps-finding-{id}"),
                        &row.findings,
                        cx,
                    ))
                    // A run is looked at, not worked on.
                    .when(on && run.is_none() && !self.choosing(), |card| {
                        card.child(self.step_actions(at, row, cx))
                    })
                    .when(self.removing.as_ref() == Some(id), |card| {
                        card.child(Self::remove_question(at, row, cx))
                    }),
            )
            .into_any_element()
    }

    fn row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.rows.clone();
        let Some(row) = rows.all.get(at) else {
            return div().into_any_element();
        };
        match &row.kind {
            RowKind::When { sentence, findings } => {
                self.when_row(at, sentence, findings, window, cx)
            }
            RowKind::Heading { label, column } => self.heading_row(label, *column, row.depth, cx),
            RowKind::Gap { target } => self.gap_row(*target, row.depth, cx),
            RowKind::Step(step) => self.step_row(at, row.depth, step, window, cx),
        }
    }

    fn rows_area(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let focused = self.focus.is_focused(window);
        div()
            .id("workflow-steps-list")
            .test_support()
            .role(Role::ListBox)
            .aria_label("Workflow steps")
            .aria_description(if self.editable {
                "Arrow keys move between steps. Enter opens a step. M moves it and A adds a step: \
                 choose where with the arrow keys, then press Enter. Tab reaches the buttons of \
                 the step you are on."
            } else {
                "Arrow keys move between steps."
            })
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .rounded(t.radius.card)
            .border_1()
            .border_color(if focused {
                cx.theme().ring
            } else {
                cx.theme().border
            })
            .p(t.space.compact)
            .when(matches!(self.drag, Drag::Carry { .. }), |area| {
                area.cursor_grabbing()
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.drag != Drag::None {
                    this.pointer_moved(
                        event.position,
                        event.pressed_button == Some(MouseButton::Left),
                        window,
                        cx,
                    );
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.pointer_released(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.pointer_left(cx)),
            )
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, at: usize, window, cx| this.row(at, window, cx)),
                )
                .size_full()
                .map(design::list_beside_others),
            )
            .child(self.row_in_sight(focused))
    }
}

impl Render for StepsList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        // Before the rows are laid out, while the list can still be asked
        // where they were.
        if let Some((row, left)) = self.reveal.take() {
            self.bring_into_sight(row);
            if left > 0 {
                self.reveal = Some((row, left - 1));
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        }
        v_flex()
            .id("workflow-steps")
            .test_support()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }))
            .child(self.rows_area(window, cx))
            .child(self.status_line(cx))
    }
}
