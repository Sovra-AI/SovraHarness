//! The workflow picture: boxes joined by lines, which a person moves around,
//! zooms and drags.
//!
//! The picture is given a [`FlowScene`] and shows it. It keeps only what a
//! person is looking at: where the picture is, how large, which box the
//! keyboard is on and a drag in progress. It never changes a workflow. What
//! the person did is reported as a [`FlowCanvasEvent`], and the page that owns
//! the picture makes the edit and hands back a new scene.
//!
//! Lines, joins and the dots behind are painted; boxes, headings and controls
//! are elements laid over them, so they are real targets for the pointer, the
//! keyboard and a screen reader. Only what reaches the pane is built or
//! painted, and nothing is laid out again while the picture is moved: the
//! scene is the layout.
//!
//! A workflow Sovra's helper is making, or has just made, is looked at and not
//! yet worked on ([`PictureFor`]). It is drawn at its natural size at every
//! width, with the lists of an **If** under each other where they do not fit
//! beside each other, and while it is being made the picture follows the newest
//! step (`watching.rs`).

mod boxes;
mod paint;
mod scene_index;
mod state;
mod viewport;
mod watching;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, button::ButtonVariants as _, h_flex, tooltip::Tooltip, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PinchEvent, Pixels, Point, Render, Role,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement, Styled as _,
    TestSupportExt as _, Window, canvas, div, point, relative, size,
};
use sovra_core::workflows::{
    BoxKind, FLOW_BOX_HEIGHT, FlowRect, FlowScene, FlowShape, Mark, Moves, Newest, SequenceRef,
    Slot, StepApp, StepId, slot_at,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use boxes::{LEADING, Look, Sizes};
use paint::PaintJob;
use scene_index::SceneIndex;
use viewport::{FlowView, Pane, even, units, whole};

pub use state::StepState;
pub(super) use watching::{Drawing, PictureFor};

/// The icon of each kind of box. There is one table of them, the picture's,
/// and the step list and the step editor read it through here.
pub(super) const fn kind_icon(kind: BoxKind) -> IconName {
    state::kind_icon(kind)
}

/// The icon of a step in a connected app, from the same one table.
pub(super) const fn app_icon(app: &StepApp) -> IconName {
    state::app_icon(app)
}

/// The icon of each mark, from the same one table.
pub(super) const fn mark_icon(mark: Mark) -> IconName {
    state::mark_icon(mark)
}

/// The colour of a state's icon. The word beside it says the same.
pub(super) fn state_ink(state: StepState, cx: &App) -> Hsla {
    boxes::tone_ink(state.tone(), cx)
}

/// What the person did in the picture. The picture has changed nothing: the
/// page that owns it makes the edit, then gives the picture the new scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowCanvasEvent {
    /// Move this step into this gap. The gap is named as the scene names it,
    /// so it can be the step's own place.
    MoveStep { step: StepId, to: Slot },
    /// Keep this step's box here: its top-left corner in grid units, both even.
    PlaceBox { step: StepId, x: i32, y: i32 },
    /// Add a new step in this gap.
    AddStepAt { slot: Slot },
    /// Open this step to read or change it.
    OpenStep { step: StepId },
    /// Open the **When**, which is the first box and is not a step.
    OpenWhen,
    /// Put every box back in its tidy place.
    Tidy,
}

/// The pointer, between the button going down and coming up.
#[derive(Debug, Clone, Copy)]
enum Gesture {
    None,
    /// Empty space is being dragged, which moves the picture.
    Pan {
        last: Point<Pixels>,
    },
    /// The button went down on a box and has not moved far yet. `grab` is
    /// where on the box, in grid units from its top-left corner.
    Press {
        on: usize,
        from: Point<Pixels>,
        grab: (f32, f32),
    },
    /// A box is being dragged.
    Carry {
        on: usize,
        at: Point<Pixels>,
        grab: (f32, f32),
    },
}

/// What the keyboard is in the middle of. `target` is a position in
/// [`FlowScene::drop_targets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    /// Choosing where the step in box `step` goes.
    Moving {
        step: usize,
        target: usize,
    },
    /// Choosing where a new step goes.
    Adding {
        target: usize,
    },
}

/// One frame's geometry: the measured pane, where it looks, and the sizes of
/// things at that zoom.
#[derive(Clone, Copy)]
struct Frame {
    pane: Pane,
    view: FlowView,
    s: Sizes,
}

impl Frame {
    fn sees(self, rect: FlowRect) -> bool {
        self.pane.sees(self.view, rect)
    }

    /// Where a rectangle of the picture goes, measured from the pane's corner.
    fn local(self, rect: FlowRect) -> Bounds<Pixels> {
        let on_screen = self.pane.rect(self.view, rect);
        let origin = self.pane.bounds.origin;
        Bounds::new(
            point(on_screen.origin.x - origin.x, on_screen.origin.y - origin.y),
            on_screen.size,
        )
    }
}

/// How far under the top of its room the words of a column heading are
/// centred. `room` is the height the layout kept for the heading.
///
/// The words keep a readable size, so at a small zoom they are taller than
/// their room. While the gap under them holds a plus they end where that gap
/// begins and grow upwards, so the plus stays clear. Smaller than that, with
/// no plus to keep clear of, they are centred on their room.
fn heading_middle(s: Sizes, room: Pixels, plus_under: bool) -> Pixels {
    if s.line > room && plus_under {
        room - s.line / 2.
    } else {
        room / 2.
    }
}

/// Where the picture looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Looks {
    /// At the start of the workflow. It is placed again when its pane becomes
    /// wider.
    #[default]
    AtTheStart,
    /// Wherever the newest step is.
    AtTheNewest,
    /// Where a person dragged, scrolled or zoomed it, or walked with the
    /// keyboard. They are left there.
    WhereThePersonDid,
}

/// A workflow drawn as a picture. See the module documentation.
pub struct FlowCanvas {
    scene: Rc<FlowScene>,
    index: Rc<SceneIndex>,
    states: HashMap<StepId, StepState>,
    selected: Option<StepId>,
    editable: bool,
    focus: FocusHandle,
    width_class: WidthClass,
    /// The pane as it was last measured. `None` before the first frame.
    pane: Option<Pane>,
    /// Where the picture is looking. `None` until the pane is measured.
    view: Option<FlowView>,
    /// Who decides where the picture looks.
    looks: Looks,
    /// Draws the workflow in the shape its pane has room for. `None` for a
    /// picture that was handed over as it is.
    drawing: Option<Drawing>,
    shape: FlowShape,
    looked_at_for: PictureFor,
    /// The step the last change was about, while the workflow is being made.
    newest: Option<Newest>,
    /// The box the keyboard is on: a position in [`FlowScene::boxes`].
    cursor: Option<usize>,
    /// The keyboard moved last, so the words of the box it is on are shown in full.
    by_keyboard: bool,
    gesture: Gesture,
    mode: Mode,
}

impl std::fmt::Debug for FlowCanvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowCanvas")
            .field("boxes", &self.scene.boxes.len())
            .field("editable", &self.editable)
            .field("view", &self.view)
            .field("keyboard_box", &self.cursor)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<FlowCanvasEvent> for FlowCanvas {}

impl Focusable for FlowCanvas {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FlowCanvas {
    /// A picture of `scene`, with no step states, nothing selected and
    /// editing allowed.
    pub fn new(scene: FlowScene, cx: &mut Context<Self>) -> Self {
        let index = Rc::new(SceneIndex::of(&scene));
        Self {
            scene: Rc::new(scene),
            index,
            states: HashMap::new(),
            selected: None,
            editable: true,
            // The picture is one stop for the Tab key. A handle an element
            // tracks takes its place in the Tab order from the handle itself.
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            width_class: WidthClass::Expanded,
            pane: None,
            view: None,
            looks: Looks::default(),
            drawing: None,
            shape: FlowShape::SideBySide,
            looked_at_for: PictureFor::Work,
            newest: None,
            cursor: None,
            by_keyboard: false,
            gesture: Gesture::None,
            mode: Mode::Idle,
        }
    }

    /// Shows a new picture of the workflow. Where the person was looking and
    /// the zoom are kept. A drag or a keyboard move in progress ends, because
    /// the gaps it was choosing between may be gone.
    pub fn set_scene(&mut self, scene: FlowScene, cx: &mut Context<Self>) {
        self.drawing = None;
        self.looked_at_for = PictureFor::Work;
        self.newest = None;
        self.shape = FlowShape::SideBySide;
        self.take_scene(scene, cx);
    }

    fn take_scene(&mut self, scene: FlowScene, cx: &mut Context<Self>) {
        self.index = Rc::new(SceneIndex::of(&scene));
        self.scene = Rc::new(scene);
        self.gesture = Gesture::None;
        self.mode = Mode::Idle;
        if self.cursor.is_some_and(|at| at >= self.scene.boxes.len()) {
            self.cursor = self.scene.boxes.len().checked_sub(1);
        }
        // A picture that shrank may have left the view looking at nothing.
        if let (Some(pane), Some(view)) = (self.pane, self.view) {
            match self.looked_at_for {
                PictureFor::Work => self.look(pane, view, cx),
                PictureFor::FirstLook | PictureFor::Building => {
                    self.turn_to(pane, view, cx);
                }
            }
        }
        cx.notify();
    }

    /// What each step is doing. A step that is not in the map shows no state,
    /// which is right while a workflow is being written and nothing has run.
    pub fn set_states(&mut self, states: HashMap<StepId, StepState>, cx: &mut Context<Self>) {
        if self.states != states {
            self.states = states;
            cx.notify();
        }
    }

    /// The step that is open beside the picture. Its box is ringed and
    /// brought into view.
    pub fn set_selected(&mut self, step: Option<StepId>, cx: &mut Context<Self>) {
        if self.selected == step {
            return;
        }
        self.selected = step;
        if let Some(at) = self.selected_box() {
            self.reveal(self.scene.boxes[at].rect, cx);
        }
        cx.notify();
    }

    /// Whether the person may change the workflow from here. A picture of a
    /// run, or of a workflow that is on, is looked at and moved around only.
    pub fn set_editable(&mut self, editable: bool, cx: &mut Context<Self>) {
        if self.editable == editable {
            return;
        }
        self.editable = editable;
        if !editable {
            self.mode = Mode::Idle;
            if matches!(self.gesture, Gesture::Carry { .. }) {
                self.gesture = Gesture::None;
            }
        }
        cx.notify();
    }

    /// The box the keyboard is on, as a position in [`FlowScene::boxes`].
    /// `None` until the person has used the keyboard or pressed a box.
    #[must_use]
    pub fn keyboard_box(&self) -> Option<usize> {
        self.cursor
    }

    /// How many times larger than life the picture is drawn. `None` until
    /// its pane has been measured.
    #[must_use]
    pub fn zoom(&self) -> Option<f32> {
        self.view.map(|view| view.zoom)
    }

    /// Shows the whole picture, as large as fits. A picture too large to fit
    /// at the smallest zoom is shown from its first box.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        let smallest = design::tokens(cx).workflow.zoom_min;
        if let Some(pane) = self.pane {
            self.view = Some(self.fitted(pane, smallest, cx));
            self.looks = Looks::WhereThePersonDid;
            cx.notify();
        }
    }

    fn fitted(&self, pane: Pane, smallest: f32, cx: &App) -> FlowView {
        let w = design::tokens(cx).workflow;
        let first = self
            .scene
            .boxes
            .first()
            .map_or(self.scene.bounds, |one| one.rect);
        // Never larger than life: a two-step workflow is not blown up to fill
        // a wide pane.
        pane.fitted(
            self.scene.bounds,
            self.scene.steps_bounds,
            first,
            w.fit_margin,
            (smallest, 1.),
        )
    }

    /// First sight: the start of the workflow, at a size its words can be
    /// read at. Only a pane too short to hold the first box and what comes
    /// under it at that size goes smaller, so that the way to add the first
    /// step, or the first step itself, is never out of sight.
    fn opening(&self, pane: Pane, cx: &App) -> FlowView {
        let w = design::tokens(cx).workflow;
        if self.looked_at_for != PictureFor::Work {
            // Read from the top at its natural size, whatever does not fit.
            return self.fitted(pane, 1., cx);
        }
        let top = self.scene.bounds.y;
        // Under the first box: the room kept for a first step, or the gap
        // above the first step and that step.
        let lead = self
            .scene
            .drop_targets
            .first()
            .map_or(self.scene.bounds.bottom(), |target| {
                if target.empty_list {
                    target.rect.bottom()
                } else {
                    target.rect.bottom() + FLOW_BOX_HEIGHT
                }
            });
        let holds_the_lead = pane.zoom_for_height(units(lead - top) + w.fit_margin * 2.);
        let smallest = w.min_readable_zoom.min(holds_the_lead).max(w.zoom_min);
        self.fitted(pane, smallest, cx)
    }

    /// The view after something beside the picture came or went. It stays as
    /// it is, so that no box moves under the pointer, unless that would cut
    /// off steps that were in sight. A picture nobody has moved also takes
    /// the middle of a wider pane.
    fn resized(&self, before: Pane, pane: Pane, view: FlowView, cx: &App) -> FlowView {
        let steps = self.scene.steps_bounds;
        let cut = before.holds_across(view, steps) && !pane.holds_across(view, steps);
        let wider = pane.bounds.size.width > before.bounds.size.width;
        if self.looks == Looks::WhereThePersonDid {
            if cut {
                pane.centred_across(view, steps)
            } else {
                view
            }
        } else if cut || wider {
            self.opening(pane, cx)
        } else {
            view
        }
    }

    fn selected_box(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|step| self.index.by_step.get(step))
            .copied()
    }

    fn limits(cx: &App) -> (f32, f32) {
        let w = design::tokens(cx).workflow;
        (w.zoom_min, w.zoom_max)
    }

    /// Looks somewhere else because the person did something, never so far that
    /// the picture is out of reach.
    fn look(&mut self, pane: Pane, view: FlowView, cx: &mut Context<Self>) {
        if self.turn_to(pane, view, cx) {
            self.looks = Looks::WhereThePersonDid;
        }
    }

    /// The same without the person. Returns whether the picture moved.
    fn turn_to(&mut self, pane: Pane, view: FlowView, cx: &mut Context<Self>) -> bool {
        let next = pane.within_reach(view, self.scene.bounds, units(FLOW_BOX_HEIGHT));
        let moves = self.view != Some(next);
        if moves {
            self.view = Some(next);
            cx.notify();
        }
        moves
    }

    fn reveal(&mut self, rect: FlowRect, cx: &mut Context<Self>) {
        let margin = design::tokens(cx).workflow.fit_margin;
        if let (Some(pane), Some(view)) = (self.pane, self.view) {
            self.look(pane, pane.revealing(view, rect, margin), cx);
        }
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let (Some(pane), Some(view)) = (self.pane, self.view) {
            let next = pane.zoomed_about(view, pane.bounds.center(), factor, Self::limits(cx));
            self.look(pane, next, cx);
        }
    }

    fn grid_at(&self, at: Point<Pixels>) -> Option<(f32, f32)> {
        Some(self.pane?.to_grid(self.view?, at))
    }

    // -----------------------------------------------------------------------
    // The pointer
    // -----------------------------------------------------------------------

    fn press_box(
        &mut self,
        on: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.mode = Mode::Idle;
        self.cursor = Some(on);
        self.by_keyboard = false;
        let grab = self
            .grid_at(at)
            .zip(self.scene.boxes.get(on))
            .map_or((0., 0.), |((x, y), one)| {
                (x - units(one.rect.x), y - units(one.rect.y))
            });
        self.gesture = Gesture::Press { on, from: at, grab };
        cx.notify();
    }

    fn pointer_moved(
        &mut self,
        at: Point<Pixels>,
        pressed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            // The button came up somewhere this picture did not see.
            self.pointer_left(cx);
            return;
        }
        match self.gesture {
            Gesture::None => {}
            Gesture::Pan { last } => {
                let delta = point(at.x - last.x, at.y - last.y);
                self.gesture = Gesture::Pan { last: at };
                if let (Some(pane), Some(view)) = (self.pane, self.view) {
                    self.look(pane, pane.panned(view, delta), cx);
                }
            }
            Gesture::Press { on, from, grab } => {
                let slop = design::tokens(cx)
                    .workflow
                    .drag_slop
                    .to_pixels(window.rem_size());
                if (at.x - from.x).abs().max((at.y - from.y).abs()) <= slop {
                    return;
                }
                let movable = self.editable
                    && self
                        .scene
                        .boxes
                        .get(on)
                        .is_some_and(|one| one.step.is_some());
                if movable {
                    self.gesture = Gesture::Carry { on, at, grab };
                    cx.notify();
                } else {
                    // A box that cannot be moved is a handle on the picture.
                    self.gesture = Gesture::Pan { last: from };
                    self.pointer_moved(at, pressed, window, cx);
                }
            }
            Gesture::Carry { on, grab, .. } => {
                self.gesture = Gesture::Carry { on, at, grab };
                cx.notify();
            }
        }
    }

    fn pointer_released(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.gesture, Gesture::None) {
            Gesture::None | Gesture::Pan { .. } => {}
            Gesture::Press { on, .. } => self.open(on, cx),
            Gesture::Carry { on, grab, .. } => self.drop_box(on, at, grab, cx),
        }
        cx.notify();
    }

    /// The button came up outside the picture: nothing is moved.
    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.gesture, Gesture::None) {
            self.gesture = Gesture::None;
            cx.notify();
        }
    }

    fn drop_box(&mut self, on: usize, at: Point<Pixels>, grab: (f32, f32), cx: &mut Context<Self>) {
        let Some((x, y)) = self.grid_at(at) else {
            return;
        };
        let Some(step) = self.scene.boxes.get(on).and_then(|one| one.step.clone()) else {
            return;
        };
        match slot_at(&self.scene, whole(x), whole(y)) {
            Some(to) => cx.emit(FlowCanvasEvent::MoveStep { step, to }),
            // In one column a box has one place, and goes back to it.
            None if self.scene.one_column => {}
            None => cx.emit(FlowCanvasEvent::PlaceBox {
                step,
                x: even(x - grab.0),
                y: even(y - grab.1),
            }),
        }
    }

    fn open(&mut self, on: usize, cx: &mut Context<Self>) {
        let Some(one) = self.scene.boxes.get(on) else {
            return;
        };
        cx.emit(match &one.step {
            Some(step) => FlowCanvasEvent::OpenStep { step: step.clone() },
            None => FlowCanvasEvent::OpenWhen,
        });
    }

    /// The gap a dragged box would go into if it were let go now.
    fn carried_target(&self) -> Option<usize> {
        let Gesture::Carry { at, .. } = self.gesture else {
            return None;
        };
        let (x, y) = self.grid_at(at)?;
        let slot = slot_at(&self.scene, whole(x), whole(y))?;
        self.scene
            .drop_targets
            .iter()
            .position(|target| target.slot == slot)
    }

    /// The gap that is lit: the one a drag is over, or the one the keyboard chose.
    fn active_target(&self) -> Option<usize> {
        match self.mode {
            Mode::Moving { target, .. } | Mode::Adding { target } => Some(target),
            Mode::Idle => self.carried_target(),
        }
    }

    // -----------------------------------------------------------------------
    // The keyboard
    // -----------------------------------------------------------------------

    /// Handles one key. Returns whether the picture used it.
    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let held = event.keystroke.modifiers;
        // Leave shortcuts that belong to the app, such as the text size.
        if held.control || held.platform || held.alt || held.function {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if matches!(self.gesture, Gesture::Carry { .. } | Gesture::Press { .. }) {
            // In the middle of a drag only Escape means anything: put it back.
            if key == "escape" {
                self.gesture = Gesture::None;
                cx.notify();
                return true;
            }
            return false;
        }
        let step = design::tokens(cx).workflow.zoom_step;
        match key {
            "+" | "=" => self.zoom_by(step, cx),
            "-" => self.zoom_by(1. / step, cx),
            "0" => self.fit(cx),
            _ => {
                return match self.mode {
                    Mode::Idle => self.key_on_boxes(key, cx),
                    Mode::Moving { .. } | Mode::Adding { .. } => self.key_on_targets(key, cx),
                };
            }
        }
        true
    }

    fn key_on_boxes(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let count = self.scene.boxes.len();
        if count == 0 {
            return false;
        }
        // Before the keyboard is on any box, a key only puts it on one: the
        // selected box, or the first. Home and End say which one themselves.
        let Some(at) = self.cursor.filter(|at| *at < count) else {
            let land = match key {
                "home" => 0,
                "end" => count - 1,
                "up" | "down" | "left" | "right" | "enter" | "space" | "m" | "a" => {
                    self.selected_box().unwrap_or(0)
                }
                _ => return false,
            };
            self.put_cursor(land, cx);
            return true;
        };
        let near = self.scene.boxes[at].neighbours;
        match key {
            "up" => self.step_cursor(near.previous, cx),
            "down" => self.step_cursor(near.next, cx),
            "left" => self.step_cursor(near.left, cx),
            "right" => self.step_cursor(near.right, cx),
            "home" => self.put_cursor(0, cx),
            "end" => self.put_cursor(count - 1, cx),
            "enter" | "space" => self.open(at, cx),
            "m" if self.editable && self.scene.boxes[at].step.is_some() => {
                if let Some(target) = self.moves(at).first() {
                    self.choose(Mode::Moving { step: at, target }, cx);
                }
            }
            "a" if self.editable => {
                let after = self.scene.boxes[at].step.as_ref();
                if let Some(target) = self.scene.place_after(after) {
                    self.choose(Mode::Adding { target }, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn key_on_targets(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let (target, moving) = match self.mode {
            Mode::Moving { step, target } => (target, Some(step)),
            Mode::Adding { target } => (target, None),
            Mode::Idle => return false,
        };
        // The same places in the same order as in the list of steps.
        let order = match moving {
            Some(step) => self.moves(step).places().to_vec(),
            None => self.scene.places(),
        };
        let place = order.iter().position(|at| *at == target).unwrap_or(0);
        let chosen = match key {
            "up" | "left" => place.checked_sub(1).and_then(|at| order.get(at)).copied(),
            "down" | "right" => order.get(place + 1).copied(),
            "home" => order.first().copied(),
            "end" => order.last().copied(),
            "escape" => {
                self.mode = Mode::Idle;
                cx.notify();
                return true;
            }
            "enter" | "space" => {
                self.mode = Mode::Idle;
                let slot = self
                    .scene
                    .drop_targets
                    .get(target)
                    .map(|one| one.slot.clone());
                let step = moving
                    .and_then(|at| self.scene.boxes.get(at))
                    .and_then(|one| one.step.clone());
                match (slot, moving, step) {
                    (Some(to), Some(_), Some(step)) => {
                        cx.emit(FlowCanvasEvent::MoveStep { step, to });
                    }
                    (Some(slot), None, _) => cx.emit(FlowCanvasEvent::AddStepAt { slot }),
                    (None, ..) | (Some(_), Some(_), None) => {}
                }
                cx.notify();
                return true;
            }
            _ => return false,
        };
        // At either end the key is still the picture's: it does nothing.
        if let Some(target) = chosen {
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

    fn choose(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.by_keyboard = true;
        if let Mode::Moving { target, .. } | Mode::Adding { target } = mode
            && let Some(rect) = self.scene.drop_targets.get(target).map(|one| one.rect)
        {
            self.reveal(rect, cx);
        }
        cx.notify();
    }

    fn step_cursor(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        if let Some(to) = to {
            self.put_cursor(to, cx);
        }
    }

    fn put_cursor(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(rect) = self.scene.boxes.get(at).map(|one| one.rect) else {
            return;
        };
        self.cursor = Some(at);
        self.by_keyboard = true;
        self.reveal(rect, cx);
        cx.notify();
    }

    /// Where the step in a box can be put with the keyboard.
    fn moves(&self, at: usize) -> Moves {
        self.scene
            .boxes
            .get(at)
            .and_then(|one| one.step.as_ref())
            .map(|step| self.scene.moves(step))
            .unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // Words
    // -----------------------------------------------------------------------

    fn target_name(&self, at: usize) -> SharedString {
        self.index.target_names.get(at).cloned().unwrap_or_default()
    }

    /// One or two sentences saying what is going on and what to do next. It
    /// is on screen under the picture and read out when it changes.
    fn status(&self) -> String {
        let short = |at: usize| {
            self.index
                .words
                .get(at)
                .map_or_else(SharedString::default, |words| words.short.clone())
        };
        let words = if let Gesture::Carry { on, .. } = self.gesture {
            match self.carried_target() {
                Some(target) => format!(
                    "Moving {}. Let go to put it here: {}.",
                    short(on),
                    self.target_name(target)
                ),
                None if self.scene.one_column => {
                    format!("Moving {}. Let go over a gap to put it there.", short(on))
                }
                None => format!(
                    "Moving {}. Let go to leave its box here, or press Escape to put it back.",
                    short(on)
                ),
            }
        } else {
            match self.mode {
                Mode::Moving { step, target } => format!(
                    "Moving {}: {}. Press Enter to put it here, or Escape to leave it where it was.",
                    short(step),
                    self.target_name(target)
                ),
                Mode::Adding { target } => format!(
                    "New step: {}. Press Enter to add it here, or Escape to stop.",
                    self.target_name(target)
                ),
                // Short enough for two lines in the smallest window at 200% text.
                Mode::Idle if self.editable => "Click a step to open it, or drag it to move it. \
                     Keyboard: arrows, Enter opens, M moves, A adds a step."
                    .to_owned(),
                Mode::Idle => {
                    "Click a step to open it. With the keyboard: arrow keys, then Enter.".to_owned()
                }
            }
        };
        match self.scene.not_shown {
            0 => words,
            1 => format!("{words} 1 step is nested too deep to draw."),
            count => format!("{words} {count} steps are nested too deep to draw."),
        }
    }

    /// What a screen reader says after a box's name: its marks, then what it
    /// is doing.
    fn described(&self, at: usize) -> String {
        let mut parts = Vec::new();
        if let Some(words) = self.index.words.get(at)
            && !words.marks.is_empty()
        {
            parts.push(words.marks.clone());
        }
        if let Some(came) = self.came(at) {
            parts.push(format!("{}.", came.words()));
        }
        if let Some(state) = self.state_of(at) {
            parts.push(format!("{}.", state.words()));
        }
        parts.join(" ")
    }

    fn state_of(&self, at: usize) -> Option<StepState> {
        let step = self.scene.boxes.get(at)?.step.as_ref()?;
        self.states.get(step).copied()
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let step = t.workflow.zoom_step;
        // A narrow pane keeps the bar on one row by showing icons only.
        let short = self.width_class == WidthClass::Compact;
        h_flex()
            .id("workflow-flow-controls")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .justify_end()
            .gap(t.space.compact)
            .child(
                design::bar_button(
                    "workflow-flow-zoom-out",
                    "Zoom out",
                    IconName::ZoomOut,
                    true,
                    cx,
                )
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| this.zoom_by(1. / step, cx)))
                .map(design::in_sight),
            )
            .child(
                design::bar_button(
                    "workflow-flow-zoom-in",
                    "Zoom in",
                    IconName::ZoomIn,
                    true,
                    cx,
                )
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| this.zoom_by(step, cx)))
                .map(design::in_sight),
            )
            .child(
                design::bar_button("workflow-flow-fit", "Fit", IconName::Maximize, short, cx)
                    .ghost()
                    .tooltip("Show the whole workflow")
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx)))
                    .map(design::in_sight),
            )
            .when(self.editable && self.index.any_moved, |bar| {
                bar.child(
                    design::bar_button(
                        "workflow-flow-tidy",
                        "Tidy",
                        IconName::WandSparkles,
                        short,
                        cx,
                    )
                    .ghost()
                    .tooltip("Put every step back in its tidy place")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FlowCanvasEvent::Tidy)))
                    .map(design::in_sight),
                )
            })
    }

    fn status_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let words = SharedString::from(self.status());
        design::announced(
            div()
                .id("workflow-flow-status")
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone()),
        )
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .whitespace_normal()
        .line_clamp(2)
        .text_ellipsis()
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(words)
    }

    /// The pane the picture is in: what is painted, and what the pointer, the
    /// wheel and the keys do. Everything else is laid over it.
    #[expect(
        clippy::too_many_lines,
        reason = "one pane: its look, then one short listener for each thing a person can do to it"
    )]
    fn picture(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let w = t.workflow;
        let rem = window.rem_size();
        let unit = w.unit.to_pixels(rem);
        let focused = self.focus.is_focused(window);
        let carrying = matches!(self.gesture, Gesture::Carry { .. });

        let job = PaintJob {
            scene: self.scene.clone(),
            index: self.index.clone(),
            view: self.view,
            unit,
            line: w.line,
            dash: w.dash.to_pixels(rem),
            arrow: w.arrow.to_pixels(rem),
            join: w.join.to_pixels(rem),
            grid_step: w.grid_step.to_pixels(rem),
            grid_min_step: w.grid_min_step.to_pixels(rem),
            lane_radius: t.radius.card,
            ink: cx.theme().muted_foreground,
            grid: w.grid,
            lane: w.lane,
        };
        let entity = cx.weak_entity();
        let drawing = canvas(
            move |bounds, window, cx| {
                let pane = Pane { bounds, unit };
                entity
                    .update(cx, |this, cx| {
                        if this.pane == Some(pane) {
                            return;
                        }
                        let before = this.pane.replace(pane);
                        this.fit_shape(window, cx);
                        this.view = Some(match (before, this.view) {
                            (Some(before), Some(view)) => this.resized(before, pane, view, cx),
                            (None, _) | (_, None) => this.opening(pane, cx),
                        });
                        this.keep_newest_in_sight(cx);
                        // A notify during prepaint is dropped. The boxes are
                        // elements laid out before the pane is measured, so
                        // build them against the new bounds after this frame.
                        cx.on_next_frame(window, |_, _, cx| cx.notify());
                    })
                    .ok();
            },
            move |bounds, (), window, _| paint::picture(bounds, &job, window),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let area = div()
            .id("workflow-flow-canvas")
            .test_support()
            .role(Role::ListBox)
            .aria_label("Workflow picture")
            .aria_description(if self.looked_at_for == PictureFor::Building {
                "Arrow keys move between steps. Plus and minus zoom, 0 shows the whole workflow."
            } else if self.editable {
                "Arrow keys move between steps. Enter opens a step. M moves it and A adds a step: \
                 choose where with the arrow keys, then press Enter. Plus and minus zoom, 0 shows \
                 the whole workflow."
            } else {
                "Arrow keys move between steps. Enter opens a step. Plus and minus zoom, 0 shows \
                 the whole workflow."
            })
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_grow_1()
            .flex_shrink_1()
            .flex_basis(w.height)
            .overflow_hidden()
            .rounded(t.radius.card)
            .border_1()
            .border_color(if focused {
                cx.theme().ring
            } else {
                cx.theme().border
            })
            .bg(w.backdrop)
            .map(|area| {
                if carrying {
                    area.cursor_grabbing()
                } else {
                    area.cursor_grab()
                }
            })
            .child(drawing)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.by_keyboard = false;
                    this.mode = Mode::Idle;
                    this.gesture = Gesture::Pan {
                        last: event.position,
                    };
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.pointer_moved(
                    event.position,
                    event.pressed_button == Some(MouseButton::Left),
                    window,
                    cx,
                );
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.pointer_released(event.position, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.pointer_left(cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.key(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let (Some(pane), Some(view)) = (this.pane, this.view) else {
                    return;
                };
                let line = window.line_height();
                let delta = match event.delta {
                    ScrollDelta::Pixels(delta) => delta,
                    ScrollDelta::Lines(delta) => point(line * delta.x, line * delta.y),
                };
                let held = event.modifiers;
                if held.control || held.platform || held.alt {
                    let step = design::tokens(cx).workflow.zoom_step;
                    let next = pane.zoomed_about(
                        view,
                        event.position,
                        step.powf(delta.y / line),
                        Self::limits(cx),
                    );
                    this.look(pane, next, cx);
                } else {
                    // Shift turns an up-and-down wheel into a sideways one.
                    let delta = if held.shift && delta.x == Pixels::ZERO {
                        point(delta.y, Pixels::ZERO)
                    } else {
                        delta
                    };
                    let margin = design::tokens(cx).workflow.fit_margin;
                    let delta = pane.wheel_shows_more(view, this.scene.bounds, margin, delta);
                    if delta == point(Pixels::ZERO, Pixels::ZERO) {
                        // Nothing more of the picture that way: the wheel is
                        // for the pane the picture is in.
                        return;
                    }
                    this.look(pane, pane.panned(view, delta), cx);
                }
                cx.stop_propagation();
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                if let (Some(pane), Some(view)) = (this.pane, this.view) {
                    let next =
                        pane.zoomed_about(view, event.position, 1. + event.delta, Self::limits(cx));
                    this.look(pane, next, cx);
                }
                cx.stop_propagation();
            }));

        let (Some(pane), Some(view)) = (self.pane, self.view) else {
            return area;
        };
        let frame = Frame {
            pane,
            view,
            s: Sizes::at(view.zoom, window, cx),
        };
        let choosing = self.editable && (carrying || self.mode != Mode::Idle);
        area.children(self.undo_items(frame, cx))
            .children(self.headings(frame, cx))
            .when(choosing, |area| area.children(self.targets(frame, cx)))
            .children(self.boxes(frame, focused, cx))
            .children(self.coming_box(frame, cx))
            .when(self.editable && !choosing, |area| {
                area.children(self.add_controls(frame, cx))
            })
            .children(self.carried_box(frame, focused, cx))
            .when(choosing, |area| {
                area.children(self.target_name_chip(frame, cx))
            })
            .children(self.reading(frame, focused, cx))
            .children(self.back_to_the_newest(cx))
            .child(self.box_in_sight(focused, cx))
    }

    /// The box the keyboard is on is in sight in the picture. It is to be in
    /// sight in what scrolls around the picture as well.
    fn box_in_sight(&self, focused: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let picture = cx.weak_entity();
        design::mark_in_sight(
            "workflow-flow-sight",
            focused.then(|| self.cursor.map_or(0, |at| at + 1)),
            move |drawn, cx| {
                let picture = picture.upgrade()?;
                let this = picture.read(cx);
                let Some(at) = this.cursor else {
                    return Some(drawn);
                };
                let one = this.scene.boxes.get(at)?;
                Some(this.pane?.rect(this.view?, one.rect).intersect(&drawn))
            },
        )
    }

    /// What putting each step back would do, in the lane on the right.
    fn undo_items(&self, frame: Frame, cx: &App) -> Vec<AnyElement> {
        let Some(lane) = &self.scene.undo_lane else {
            return Vec::new();
        };
        let w = design::tokens(cx).workflow;
        let secondary = design::tokens(cx).text_secondary;
        let s = frame.s;
        let mut items = Vec::new();
        for (at, item) in lane.items.iter().enumerate() {
            if !frame.sees(item.rect) {
                continue;
            }
            let place = frame.local(item.rect);
            let lines = s.lines_in(place.size.height - s.gap * 2.).min(2);
            let text = super::parts::shown(item.text.clone());
            let tip = text.clone();
            items.push(
                div()
                    .id(("workflow-flow-undo", at))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .absolute()
                    .left(place.origin.x)
                    .top(place.origin.y)
                    .w(place.size.width)
                    .h(place.size.height)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(s.gap.max(s.hair))
                    .px(s.pad)
                    .rounded(s.radius.min(place.size.height / 2.))
                    .border_1()
                    .border_dashed()
                    .border_color(w.box_border)
                    .bg(w.box_fill)
                    .font_family(cx.theme().font_family.clone())
                    .text_size(s.text)
                    .line_height(relative(LEADING))
                    .text_color(secondary)
                    .child(
                        Icon::new(IconName::Undo2)
                            .size(s.icon.min(place.size.height))
                            .flex_shrink_0()
                            .text_color(secondary),
                    )
                    .when(lines > 0, |item| {
                        item.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .line_clamp(lines)
                                .text_ellipsis()
                                .child(text),
                        )
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .into_any_element(),
            );
        }
        items
    }

    /// "Then" and "Otherwise", on the line into each column.
    fn headings(&self, frame: Frame, cx: &App) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let s = frame.s;
        let mut headings = Vec::new();
        for (at, column) in self.scene.columns.iter().enumerate() {
            if !frame.sees(column.heading) {
                continue;
            }
            let place = frame.local(column.heading);
            let label = SharedString::from(column.label.clone());
            // Whether the gap under the heading is large enough for its plus.
            let plus_under = self.index.gap_under_heading[at]
                .and_then(|target| self.scene.drop_targets.get(target))
                .is_some_and(|target| frame.local(target.rect).size.height >= s.plus);
            let middle = heading_middle(s, place.size.height, plus_under);
            headings.push(
                div()
                    .id(("workflow-flow-heading", at))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .absolute()
                    .left(place.origin.x)
                    .top(place.top() + middle - s.line / 2.)
                    .w(place.size.width)
                    .h(s.line)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(s.gap.max(s.hair))
                            .rounded(t.radius.small)
                            .bg(t.workflow.backdrop)
                            .font_family(cx.theme().font_family.clone())
                            .text_size(s.text)
                            .line_height(relative(LEADING))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_secondary)
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .into_any_element(),
            );
        }
        headings
    }

    /// Every gap a step can go into, with the one it would go into lit.
    /// Shown while a step is being moved or a place for a new one is chosen.
    fn targets(&self, frame: Frame, cx: &App) -> Vec<AnyElement> {
        let w = design::tokens(cx).workflow;
        let active = self.active_target();
        let by_keys = self.mode != Mode::Idle;
        let mut targets = Vec::new();
        for (at, target) in self.scene.drop_targets.iter().enumerate() {
            if !frame.sees(target.rect) {
                continue;
            }
            let place = frame.local(target.rect);
            let lit = active == Some(at);
            targets.push(
                div()
                    .id(("workflow-flow-target", at))
                    .test_support()
                    .role(Role::ListBoxOption)
                    .aria_label(self.target_name(at))
                    .aria_selected(lit)
                    .when(
                        lit && by_keys,
                        StatefulInteractiveElement::aria_active_descendant,
                    )
                    .absolute()
                    .left(place.origin.x)
                    .top(place.origin.y)
                    .w(place.size.width)
                    .h(place.size.height)
                    .rounded(frame.s.radius.min(place.size.height / 2.))
                    .border_dashed()
                    .map(|target| {
                        if lit {
                            target
                                .border_2()
                                .border_color(cx.theme().ring)
                                .bg(w.drop_active)
                        } else {
                            target
                                .border_1()
                                .border_color(cx.theme().drag_border)
                                .bg(w.drop)
                        }
                    })
                    .into_any_element(),
            );
        }
        targets
    }

    /// The name of the gap a step would go into, over the gap itself.
    fn target_name_chip(&self, frame: Frame, cx: &App) -> Option<AnyElement> {
        let target = self.active_target()?;
        let place = frame.local(self.scene.drop_targets.get(target)?.rect);
        let t = design::tokens(cx);
        let room = t.workflow.reading_width.to_pixels(frame.s.rem);
        let name = self.target_name(target);
        Some(
            div()
                .absolute()
                .left(place.center().x - room / 2.)
                .top(place.center().y - frame.s.line / 2. - frame.s.hair)
                .w(room)
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("workflow-flow-target-name")
                        .test_support()
                        .role(Role::Label)
                        .aria_label(name.clone())
                        .flex_shrink_0()
                        .px(t.space.small)
                        .py(t.space.hair)
                        .rounded(t.radius.small)
                        .bg(t.elevated)
                        .border_1()
                        .border_color(cx.theme().ring)
                        .shadow(vec![t.button_shadow])
                        .sovra_text(TextRole::Caption, cx)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .whitespace_nowrap()
                        .child(name),
                )
                .into_any_element(),
        )
    }

    /// The boxes, in step order. One being dragged is drawn faint where it was.
    fn boxes(&self, frame: Frame, focused: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let carried = match self.gesture {
            Gesture::Carry { on, .. } => Some(on),
            Gesture::None | Gesture::Pan { .. } | Gesture::Press { .. } => None,
        };
        let scene = self.scene.clone();
        let mut boxes = Vec::new();
        for (at, one) in scene.boxes.iter().enumerate() {
            if !frame.sees(one.rect) {
                continue;
            }
            let look = if carried == Some(at) {
                Look::LeftBehind
            } else {
                Look::Resting
            };
            boxes.push(self.step_box(at, frame.local(one.rect), look, frame.s, focused, cx));
        }
        boxes
    }

    /// The copy of a dragged box that follows the pointer.
    fn carried_box(
        &self,
        frame: Frame,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Gesture::Carry { on, at, grab } = self.gesture else {
            return None;
        };
        let rect = self.scene.boxes.get(on)?.rect;
        let scale = frame.pane.scale(frame.view);
        let origin = frame.pane.bounds.origin;
        let place = Bounds::new(
            point(
                at.x - origin.x - scale * grab.0,
                at.y - origin.y - scale * grab.1,
            ),
            size(scale * units(rect.width), scale * units(rect.height)),
        );
        Some(self.step_box(on, place, Look::Carried, frame.s, focused, cx))
    }

    /// A way to add a step in every gap. The picture is one stop for the Tab
    /// key, so the keyboard reaches these with A instead.
    fn add_controls(&self, frame: Frame, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let w = t.workflow;
        let s = frame.s;
        let scene = self.scene.clone();
        let mut controls = Vec::new();
        for (at, target) in scene.drop_targets.iter().enumerate() {
            if !frame.sees(target.rect) {
                continue;
            }
            let place = frame.local(target.rect);
            let name = self.target_name(at);
            let slot = target.slot.clone();
            let add = cx.listener(move |_, _, _, cx| {
                cx.emit(FlowCanvasEvent::AddStepAt { slot: slot.clone() });
            });
            if target.empty_list {
                // An empty list keeps the room of one box, and all of it adds.
                let first = matches!(target.slot.sequence, SequenceRef::Top);
                let label = if first {
                    "Add the first step"
                } else {
                    "Drop a step here"
                };
                let roomy = s.lines_in(place.size.height - s.pad * 2.) > 0
                    && place.size.width > s.plus * 3.;
                controls.push(
                    design::button(("workflow-flow-add", at), "", cx)
                        .ghost()
                        .tab_stop(false)
                        .accessibility_label(if first {
                            SharedString::from(label)
                        } else {
                            SharedString::from(format!("Add a step: {name}"))
                        })
                        .tooltip(label)
                        .absolute()
                        .left(place.origin.x)
                        .top(place.origin.y)
                        .w(place.size.width)
                        .h(place.size.height)
                        .min_h_0()
                        .p_0()
                        .rounded(s.radius.min(place.size.height / 2.))
                        .border_1()
                        .border_dashed()
                        .border_color(cx.theme().drag_border)
                        .bg(w.drop)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(add)
                        .child(
                            Icon::new(IconName::Plus)
                                .size(s.icon.min(place.size.height))
                                .flex_shrink_0(),
                        )
                        .when(roomy, |button| {
                            button.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.text)
                                    .line_height(relative(LEADING))
                                    .child(label),
                            )
                        })
                        .into_any_element(),
                );
            } else if place.size.height >= s.plus {
                let centre = place.center();
                let label = SharedString::from(format!("Add a step: {name}"));
                // The button owns its own hover look, so the wrapper is what
                // comes forward under the pointer.
                controls.push(
                    div()
                        .id(("workflow-flow-add-spot", at))
                        .absolute()
                        .left(centre.x - s.plus / 2.)
                        .top(centre.y - s.plus / 2.)
                        .size(s.plus)
                        .opacity(w.plus_idle_opacity)
                        .hover(|spot| spot.opacity(1.))
                        .child(
                            design::round_icon_button(("workflow-flow-add", at), w.plus)
                                .icon(IconName::Plus)
                                .tab_stop(false)
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .border_1()
                                .border_color(w.box_border)
                                .bg(w.box_fill)
                                .text_color(cx.theme().foreground)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(add),
                        )
                        .into_any_element(),
                );
            }
        }
        controls
    }

    /// The whole of the box the keyboard is on, since a box cuts its sentence
    /// short. It sits in the half of the pane the box is not in.
    fn reading(&self, frame: Frame, focused: bool, cx: &App) -> Option<AnyElement> {
        if !(self.by_keyboard && focused && self.mode == Mode::Idle) {
            return None;
        }
        let at = self.cursor?;
        // A run has the chosen step in full beside the picture or under it.
        if !self.states.is_empty() && self.selected_box() == Some(at) {
            return None;
        }
        let (one, words) = (self.scene.boxes.get(at)?, self.index.words.get(at)?);
        let t = design::tokens(cx);
        let pane = frame.pane.bounds.size;
        let place = frame.local(one.rect);
        let margin = t.space.small.to_pixels(frame.s.rem);
        // Above the box or below it, whichever has more room, and never over
        // the box. With no room for two lines it is left out: that happens in
        // a very short pane, where the box itself is most of the picture.
        let above = place.top() - margin * 2.;
        let below = pane.height - place.bottom() - margin * 2.;
        let (low, room) = if above >= below {
            (true, above)
        } else {
            (false, below)
        };
        if room < t.layout.control_height.to_pixels(frame.s.rem) * 2. {
            return None;
        }
        let described = self.described(at);
        Some(
            v_flex()
                .id("workflow-flow-reading")
                .test_support()
                .role(Role::Note)
                .aria_label(words.name.clone())
                .absolute()
                .left(t.space.small)
                .map(|card| {
                    if low {
                        card.top(t.space.small)
                    } else {
                        card.bottom(t.space.small)
                    }
                })
                .w(t.workflow.reading_width)
                .max_w(pane.width - margin * 2.)
                .max_h(room)
                .overflow_hidden()
                .gap(t.space.hair)
                .sovra_surface(Surface::Elevated, cx)
                .rounded(t.radius.card)
                .p(t.space.small)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(words.name.clone()),
                )
                .when(!described.is_empty(), |card| {
                    card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(described),
                    )
                })
                .into_any_element(),
        )
    }
}

impl Render for FlowCanvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::redraws::note(super::redraws::Built::Picture);
        let t = design::tokens(cx);
        let building = self.looked_at_for == PictureFor::Building;
        v_flex()
            .id("workflow-flow")
            .test_support()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }))
            // While it is being made it is watched, and nothing is asked of
            // the person: no buttons, and no words about what to press.
            .when(!building, |page| page.child(self.toolbar(cx)))
            .child(self.picture(window, cx))
            .when(!building, |page| page.child(self.status_line(cx)))
    }
}
