//! The board: a workflow as a column of small cards, joined by a line with a
//! **+** on it. It is the one place where a person reads a workflow, changes
//! it, watches it run and sees what came back.
//!
//! The board is given a workflow as `sovra_core::workflows::board` lays it out
//! and reports what the person did ([`BoardEvent`]). It never changes a
//! workflow. What is open on it, a card or the list of steps at a **+**, is
//! what the [`StepEditor`] it holds is showing, so the two can never disagree.
//!
//! **One function says whether the board can be changed**
//! ([`BoardView::may_change`]). Everything that draws a **+** and everything
//! that takes a press asks it, so a **+** is either there and works or is not
//! there, and then the line under the workflow's name says why.
//!
//! - `cards`: a card, its marks and what is said on it.
//! - `lanes`: the cards under each other, the lines, the **+** and the forks.
//! - `gave`: what a step gave in a run, under its card.
//! - `keys`: the whole board by keyboard.
//! - `carry`: carrying a card to another place.

mod cards;
mod carry;
mod gave;
mod keys;
mod lanes;
mod newest;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, list,
};
use sovra_core::LocalZone;
use sovra_core::workflows::{
    Board, Card, Definition, Edit, Lane, SequenceRef, Slot, Start, StepId, StepView,
};

use super::parts::pressed_once;
use super::step_editor::Moves;
use super::{EditorSubject, StepEditor};
use crate::design::{self, PopupSide, Sight, SovraStyled as _, Spot, TextRole};
use carry::Carry;
use keys::Stop;

/// What the person did on the board. The board has changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardEvent {
    /// Open this card, what starts the workflow, or the list of steps for a
    /// place.
    Open(EditorSubject),
    /// The person is done with what is open.
    Close,
    /// Make these edits, as one change.
    Edits(Vec<Edit>),
    /// Go to the question this step waits with.
    Answer(StepId),
    /// Take a card away with these edits. It was called `title`, and this many
    /// others were on its paths.
    Remove {
        edits: Vec<Edit>,
        title: String,
        inside: usize,
    },
}

/// Whether a person may change the workflow on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changes {
    Allowed,
    /// It shows how the workflow was when an older run was made from it.
    Shown,
}

/// Why a card stands out since the last press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fresh {
    New,
    Changed,
}

impl Fresh {
    const fn word(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Changed => "Changed",
        }
    }
}

/// What every step did in a run, or would do in a test run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunOnBoard {
    steps: HashMap<StepId, StepView>,
    /// The person's own clock, for when each step started.
    zone: LocalZone,
    /// The connected app each step is in, for those that are in one.
    apps: Rc<HashMap<StepId, String>>,
    trial: bool,
}

impl RunOnBoard {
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
}

/// How many frames after a card is asked for the board looks at it again: it
/// grows when it opens, and its row has no height before it was drawn.
const SHOW_FRAMES: u8 = 3;

/// See the module documentation.
pub struct BoardView {
    board: Rc<Board>,
    /// The stops of the keyboard in reading order, each with the row it is in.
    stops: Rc<[(Stop, usize)]>,
    editor: Entity<StepEditor>,
    changes: Changes,
    run: Option<Rc<RunOnBoard>>,
    /// The paths the run did not take.
    faded: BTreeSet<SequenceRef>,
    fresh: HashMap<StepId, Fresh>,
    /// The cards whose whole answer is shown.
    all_of: HashSet<StepId>,
    /// The cards that show when their step ran and what it was given.
    looked_into: HashSet<StepId>,
    focus: FocusHandle,
    list: ListState,
    /// How wide the board is, in whole rems.
    room: u16,
    /// How high it is.
    height: u16,
    /// The card the keyboard is on.
    cursor: Option<Stop>,
    /// The card being moved with the keys, or the place chosen for a new one.
    choosing: Option<keys::Choosing>,
    carry: Carry,
    /// Where each place for a step was last drawn, for a card that is carried.
    drawn: Rc<RefCell<HashMap<Slot, Bounds<Pixels>>>>,
    /// Where the **+** is that the list of steps is open at.
    pressed: Spot,
    pane: Spot,
    /// Where the pane is that the board is a part of.
    whole: Spot,
    /// Whether the keyboard is on the board and was the last thing used. Read
    /// once for each frame.
    by_keys: bool,
    /// Where the card is that the keyboard is on.
    marked: Spot,
    /// What to bring into sight, and for how many more frames to look.
    show: Option<(Stop, u8)>,
    newest: newest::Newest,
}

impl std::fmt::Debug for BoardView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoardView")
            .field("cards", &self.stops.len())
            .field("changes", &self.changes)
            .field("cursor", &self.cursor)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<BoardEvent> for BoardView {}

impl Focusable for BoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The part of an id that says which step it is about.
fn named(prefix: &str, step: &StepId) -> SharedString {
    SharedString::from(format!("{prefix}-{step}"))
}

/// The part of an id that says which place it is about: "top-2", "ask-yes-0".
#[must_use]
pub fn place_key(slot: &Slot) -> String {
    match &slot.sequence {
        SequenceRef::Top => format!("top-{}", slot.index),
        SequenceRef::Then { of } => format!("{of}-yes-{}", slot.index),
        SequenceRef::Otherwise { of } => format!("{of}-no-{}", slot.index),
    }
}

impl BoardView {
    /// An empty board. `editor` fills in the card that is open, and chooses
    /// the step for a place. The board shows what the editor shows.
    pub fn new(editor: Entity<StepEditor>, window: &Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&editor, |board, _, cx| {
            board.say_where_it_can_go(cx);
            cx.notify();
        })
        .detach();
        let rows = design::list_state(2, window, cx);
        editor.update(cx, |editor, _| editor.lies_in(rows.clone()));
        Self::notice_scrolling(&rows, cx);
        let nothing = Board {
            start: Start {
                words: String::new(),
                by_hand: true,
            },
            top: Lane {
                sequence: SequenceRef::Top,
                cards: Vec::new(),
                end: Some(Slot::new(SequenceRef::Top, 0)),
            },
        };
        let stops: Rc<[(Stop, usize)]> = keys::stops(&nothing).into();
        Self {
            board: Rc::new(nothing),
            stops,
            editor,
            changes: Changes::Allowed,
            run: None,
            faded: BTreeSet::new(),
            fresh: HashMap::new(),
            all_of: HashSet::new(),
            looked_into: HashSet::new(),
            // The board is one stop for the Tab key.
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            list: rows,
            room: 0,
            height: 0,
            cursor: None,
            choosing: None,
            carry: Carry::Nothing,
            drawn: Rc::default(),
            pressed: Spot::default(),
            pane: Spot::default(),
            whole: Spot::default(),
            by_keys: false,
            marked: Spot::default(),
            show: None,
            newest: newest::Newest::default(),
        }
    }

    /// Tells the board where the pane is that it is a part of.
    pub(super) fn lies_in(&mut self, whole: Spot) {
        self.whole = whole;
    }

    // -----------------------------------------------------------------------
    // What the pane tells it
    // -----------------------------------------------------------------------

    /// Shows a workflow. Where the person was reading is kept, and so is the
    /// card the keyboard is on, for as long as it is there.
    pub fn set_board(&mut self, board: Board, cx: &mut Context<Self>) {
        if *self.board == board {
            return;
        }
        let rows = board.top.cards.len() + 2;
        self.board = Rc::new(board);
        self.stops = keys::stops(&self.board).into();
        if self
            .cursor
            .as_ref()
            .is_some_and(|on| self.row_of(on).is_none())
        {
            self.cursor = None;
        }
        // What was being moved may be gone, and so may the places.
        self.choosing = None;
        self.carry = Carry::Nothing;
        self.read_the_run();
        self.say_where_it_can_go(cx);
        if self.list.item_count() == rows {
            self.list.remeasure();
        } else {
            let top = self.list.logical_scroll_top();
            self.list.reset(rows);
            self.list.scroll_to(top);
        }
        cx.notify();
    }

    /// The board starts from the top, for another workflow.
    pub fn start_over(&mut self, cx: &mut Context<Self>) {
        self.cursor = None;
        self.choosing = None;
        self.carry = Carry::Nothing;
        self.show = None;
        self.newest = newest::Newest::default();
        self.run = None;
        self.fresh.clear();
        self.all_of.clear();
        self.looked_into.clear();
        self.faded.clear();
        self.pressed.forget();
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: Pixels::ZERO,
        });
        cx.notify();
    }

    pub fn set_changes(&mut self, changes: Changes, cx: &mut Context<Self>) {
        if self.changes != changes {
            self.changes = changes;
            self.choosing = None;
            self.carry = Carry::Nothing;
            self.list.remeasure();
            cx.notify();
        }
    }

    /// Shows how a run stands on the cards. `None` takes it away again.
    pub fn set_run(&mut self, run: Option<RunOnBoard>, cx: &mut Context<Self>) {
        if self.run.as_deref() == run.as_ref() {
            return;
        }
        if run.is_none() {
            self.all_of.clear();
            self.looked_into.clear();
        }
        self.run = run.map(Rc::new);
        self.read_the_run();
        self.list.remeasure();
        cx.notify();
    }

    fn read_the_run(&mut self) {
        self.faded = self.run.as_ref().map_or_else(BTreeSet::new, |run| {
            let steps: Vec<StepView> = run.steps.values().cloned().collect();
            self.board.paths_not_taken(&steps)
        });
    }

    /// The cards that were made or changed since the person's last press.
    pub fn set_fresh(&mut self, fresh: HashMap<StepId, Fresh>, cx: &mut Context<Self>) {
        if self.fresh != fresh {
            self.fresh = fresh;
            self.list.remeasure();
            cx.notify();
        }
    }

    /// Brings a card into sight, and puts the keyboard's mark on it.
    pub fn show_step(&mut self, step: &StepId, cx: &mut Context<Self>) {
        let Some(card) = self.board.card(step) else {
            return;
        };
        let stop = Stop::Card(card.step.clone());
        self.cursor = Some(stop.clone());
        self.show = Some((stop, SHOW_FRAMES));
        cx.notify();
    }

    /// Brings what starts the workflow into sight.
    pub fn show_start(&mut self, cx: &mut Context<Self>) {
        self.cursor = Some(Stop::Start);
        self.show = Some((Stop::Start, SHOW_FRAMES));
        cx.notify();
    }

    /// Brings the place the list of steps is open at into sight.
    pub fn show_place(&mut self, slot: &Slot, cx: &mut Context<Self>) {
        self.cursor = None;
        self.show = Some((Stop::Place(slot.clone()), SHOW_FRAMES));
        cx.notify();
    }

    /// The workflow as it is laid out.
    #[must_use]
    pub fn shown(&self) -> &Board {
        &self.board
    }

    // -----------------------------------------------------------------------
    // What is open, and whether it can be changed
    // -----------------------------------------------------------------------

    /// Whether the person may change what is on the board. The one answer for
    /// everything that is drawn and everything that is pressed.
    #[must_use]
    pub fn may_change(&self) -> bool {
        match self.changes {
            Changes::Allowed => true,
            Changes::Shown => false,
        }
    }

    fn open_card<'a>(&'a self, cx: &App) -> Option<&'a Card> {
        match self.editor.read(cx).subject()? {
            EditorSubject::Step(step) if self.may_change() => self.board.card(step),
            EditorSubject::Step(_)
            | EditorSubject::When
            | EditorSubject::Limits
            | EditorSubject::NewStep(_) => None,
        }
    }

    /// Tells the open card where it can go to by one press.
    fn say_where_it_can_go(&self, cx: &mut Context<Self>) {
        let ways = self.open_card(cx).map(|card| {
            [true, false].map(|up| {
                let slot = self.board.next_place(&card.step, up)?;
                let words = self.board.place_words(&slot);
                Some((slot, words))
            })
        });
        let [up, down] = ways.unwrap_or_default();
        self.editor
            .update(cx, |editor, cx| editor.set_moves(Moves { up, down }, cx));
    }

    fn is_open(&self, card: &Card, cx: &App) -> bool {
        self.open_card(cx)
            .is_some_and(|open| open.step == card.step)
    }

    fn start_is_open(&self, cx: &App) -> bool {
        self.may_change()
            && matches!(
                self.editor.read(cx).subject(),
                Some(EditorSubject::When | EditorSubject::Limits)
            )
    }

    /// The place the list of steps is open at.
    fn open_place(&self, cx: &App) -> Option<Slot> {
        match self.editor.read(cx).subject()? {
            EditorSubject::NewStep(slot) if self.may_change() => Some(slot.clone()),
            EditorSubject::NewStep(_)
            | EditorSubject::Step(_)
            | EditorSubject::When
            | EditorSubject::Limits => None,
        }
    }

    /// A **+** was pressed: the list of steps opens there, whatever was open
    /// before. Pressed again, it closes.
    fn press_place(&mut self, slot: &Slot, cx: &mut Context<Self>) {
        if !self.may_change() {
            return;
        }
        if self.open_place(cx).as_ref() == Some(slot) {
            cx.emit(BoardEvent::Close);
            return;
        }
        // Whatever was marked is not what the person is at any more.
        self.cursor = None;
        self.choosing = None;
        self.pressed.forget();
        cx.emit(BoardEvent::Open(EditorSubject::NewStep(slot.clone())));
        cx.notify();
    }

    /// A card was pressed: it opens, and closes when it was open.
    fn press_card(&mut self, step: &StepId, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(Stop::Card(step.clone()));
        if !self.may_change() {
            // How it was: a press shows what its step did.
            if !self.looked_into.remove(step) {
                self.looked_into.insert(step.clone());
            }
            self.list.remeasure();
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        let open = self.open_card(cx).is_some_and(|card| card.step == *step);
        cx.emit(if open {
            BoardEvent::Close
        } else {
            self.show = Some((Stop::Card(step.clone()), SHOW_FRAMES));
            BoardEvent::Open(EditorSubject::Step(step.clone()))
        });
        cx.notify();
    }

    fn press_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(Stop::Start);
        if !self.may_change() {
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        cx.emit(if self.start_is_open(cx) {
            BoardEvent::Close
        } else {
            self.show = Some((Stop::Start, SHOW_FRAMES));
            BoardEvent::Open(EditorSubject::When)
        });
        cx.notify();
    }

    /// The empty board was pressed, beside every card: what is open closes.
    fn press_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).subject().is_some() {
            cx.emit(BoardEvent::Close);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Takes the card of `step` away. There is no question: it can be undone,
    /// and the pane says so.
    pub(crate) fn remove(&mut self, step: &StepId, cx: &mut Context<Self>) {
        if !self.may_change() {
            return;
        }
        let Some(card) = self.board.card(step) else {
            return;
        };
        let event = BoardEvent::Remove {
            edits: self.board.removal(step),
            title: card.title.clone(),
            inside: card.cards_inside(),
        };
        // The keyboard goes on from the card before it.
        let at = self
            .stops
            .iter()
            .position(|(stop, _)| *stop == Stop::Card(card.step.clone()));
        self.cursor = at
            .and_then(|at| at.checked_sub(1))
            .and_then(|at| self.stops.get(at))
            .map(|(stop, _)| stop.clone());
        self.show = self.cursor.clone().map(|stop| (stop, SHOW_FRAMES));
        cx.emit(event);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Keeping things in sight
    // -----------------------------------------------------------------------

    /// The row of the list `stop` is drawn in.
    fn row_of(&self, stop: &Stop) -> Option<usize> {
        if let Some((_, row)) = self.stops.iter().find(|(one, _)| one == stop) {
            return Some(*row);
        }
        let Stop::Place(slot) = stop else {
            return None;
        };
        // A place between two cards is no stop of its own.
        let lane = self.board.top.cards.iter().position(|card| {
            card.slot == *slot
                || card.fork.as_ref().is_some_and(|fork| {
                    holds(&fork.yes, &slot.sequence) || holds(&fork.no, &slot.sequence)
                })
        });
        lane.map(|at| at + 1).or_else(|| {
            (self.board.top.end.as_ref() == Some(slot)).then(|| self.board.top.cards.len() + 1)
        })
    }

    /// Before the rows are laid out: goes to the row that is asked for, when
    /// it is nowhere near.
    fn go_to_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((stop, left)) = self.show.take() else {
            return;
        };
        let Some(row) = self.row_of(&stop) else {
            return;
        };
        // The list also knows rows that lie a little outside of what it draws.
        let drawn = self.list.viewport_bounds();
        let is_near = self
            .list
            .bounds_for_item(row)
            .is_some_and(|row| row.bottom() > drawn.top() && row.top() < drawn.bottom());
        if !is_near {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: Pixels::ZERO,
            });
        }
        if left > 0 {
            self.show = Some((stop, left - 1));
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// Placed in the card, the **+** or the pill `stop` stands for: moves the
    /// board by as little as shows it, when it was asked for.
    fn comes_into_sight(&self, stop: &Stop, cx: &Context<Self>) -> Option<AnyElement> {
        self.show.as_ref().filter(|(wanted, _)| wanted == stop)?;
        let view = cx.weak_entity();
        Some(
            design::sight_probe(move |sight: Sight, window, cx| {
                let far = sight.into_view();
                if far == Pixels::ZERO {
                    return;
                }
                let moved = view.update(cx, |view, _| view.list.scroll_by(-far));
                if moved.is_ok() {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .into_any_element(),
        )
    }

    /// The card the keyboard is on is to be in sight in what lies around the
    /// board as well.
    fn mark_in_sight(&self) -> impl IntoElement + use<> {
        let at = self
            .cursor
            .as_ref()
            .filter(|_| self.by_keys)
            .and_then(|on| self.stops.iter().position(|(stop, _)| stop == on));
        let marked = self.marked.clone();
        design::mark_in_sight("workflow-board-sight", at, move |drawn, _| {
            Some(marked.get()?.intersect(&drawn))
        })
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let board = self.board.clone();
        let cards = &board.top.cards;
        let t = design::tokens(cx);
        let row = v_flex()
            .relative()
            .w_full()
            .min_w_0()
            .items_center()
            .px(t.space.medium);
        let row = if at == 0 {
            row.pt(t.space.large).child(self.start(window, cx))
        } else if let Some(card) = at.checked_sub(1).and_then(|at| cards.get(at)) {
            // Two paths come together again for a step that follows, and for
            // the place where one can come.
            let followed = at < cards.len() || self.can_go_on(&board.top);
            let room = f32::from(self.room) - 2. * t.space.medium.0;
            row.children(self.step(card, followed, room, window, cx))
        } else {
            row.pb(t.board.page_top).children(self.last(window, cx))
        };
        row.child(design::row_follows_keyboard(
            &self.list,
            at,
            &design::Covered::default(),
        ))
        .into_any_element()
    }

    /// The list of steps at the **+** that was pressed.
    fn picker(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = self.open_place(cx)?;
        let t = design::tokens(cx);
        let b = &t.board;
        let rem = window.rem_size();
        let margin = b.popup_margin.to_pixels(rem);
        // In a small window with large words there is not enough left of the
        // board for the list. It lies over what stands above the board then.
        let least = b.picker_least.to_pixels(rem);
        let low = |pane: Bounds<Pixels>| pane.size.height < least;
        let pane = if self.pane.get().is_some_and(low) && self.whole.get().is_some() {
            &self.whole
        } else {
            &self.pane
        };
        let room = pane
            .get()
            .map_or_else(|| window.bounds().size, |pane| pane.size);
        let widest = (room.width - margin * 2.).max(Pixels::ZERO);
        let tallest = (room.height - margin * 2.).max(Pixels::ZERO);
        let name = SharedString::from(format!("Add a step {}", self.board.place_words(&slot)));
        let spot = self.pressed.clone();
        Some(
            design::popup(
                &self.pressed,
                pane,
                PopupSide::Middle,
                b.popup_gap.to_pixels(rem),
                margin,
                v_flex()
                    .id("workflow-picker")
                    .test_support()
                    .role(Role::Dialog)
                    .aria_label(name)
                    .occlude()
                    .w(b.picker_width.to_pixels(rem).min(widest))
                    .max_h(b.picker_height.to_pixels(rem).min(tallest))
                    .overflow_hidden()
                    .rounded(b.picker_radius)
                    .border_1()
                    .border_color(b.line)
                    .bg(b.raise)
                    .shadow(b.popup_shadow.clone())
                    .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                        // A press on the same + closes it by itself, and the
                        // second one of a double click closes nothing.
                        if event.click_count == 1
                            && !spot
                                .get()
                                .is_some_and(|plus| plus.contains(&event.position))
                        {
                            cx.emit(BoardEvent::Close);
                        }
                    }))
                    .child(self.editor.clone()),
            )
            .into_any_element(),
        )
    }

    /// What to do next while a card is being moved or a place chosen. There is
    /// nothing to say the rest of the time.
    fn hint(&self, cx: &App) -> Option<AnyElement> {
        let words = self.carry_words().or_else(|| self.choosing_words())?;
        let t = design::tokens(cx);
        let b = &t.board;
        let words = SharedString::from(words);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(t.space.medium)
                .flex()
                .justify_center()
                .px(t.space.medium)
                .child(
                    design::announced(
                        div()
                            .id("workflow-board-hint")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(words.clone()),
                    )
                    .min_w_0()
                    .px(t.space.medium)
                    .py(t.space.compact)
                    .rounded(b.field_radius)
                    .border_1()
                    .border_color(b.line)
                    .bg(b.raise)
                    .shadow(b.popup_shadow.clone())
                    .sovra_text(TextRole::Detail, cx)
                    .child(words),
                )
                .into_any_element(),
        )
    }
}

/// Whether `sequence` is `lane` or a path somewhere under it.
fn holds(lane: &Lane, sequence: &SequenceRef) -> bool {
    lane.sequence == *sequence
        || lane.cards.iter().any(|card| {
            card.fork
                .as_ref()
                .is_some_and(|fork| holds(&fork.yes, sequence) || holds(&fork.no, sequence))
        })
}

/// The workflow a board is laid out from, in the words of its cards.
#[must_use]
pub fn lay_out(
    definition: &Definition,
    catalogue: &sovra_core::workflows::ActionCatalogue,
    report: &sovra_core::workflows::Report,
    zone: &LocalZone,
) -> Board {
    sovra_core::workflows::board(definition, catalogue, report, zone)
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::redraws::note(super::redraws::Built::Board);
        self.stay_with_the_newest();
        self.go_to_row(window, cx);
        // The rows say where their places are as they are laid out again.
        self.drawn.borrow_mut().clear();
        self.by_keys = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let t = design::tokens(cx);
        let b = &t.board;
        let picker = self.picker(window, cx);
        let can = self.may_change();
        div()
            .id("workflow-board")
            .test_support()
            .role(Role::ListBox)
            .aria_label("The steps of this workflow")
            .aria_description(if can {
                "Arrow keys move between steps. Enter opens one. A adds a step after it, M moves \
                 it and Delete takes it away."
            } else {
                "Arrow keys move between steps. Enter shows what a step did."
            })
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when(matches!(self.carry, Carry::Carried { .. }), |board| {
                board.cursor_grabbing()
            })
            // The list of steps can become shorter under a double click, and
            // the second press falls beside it. The list keeps the keyboard.
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.click_count > 1 && this.open_place(cx).is_some() {
                    window.prevent_default();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.pointer_moved(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_go(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.put_back(cx)),
            )
            .on_click(pressed_once(cx.listener(
                |this, _: &ClickEvent, window, cx| this.press_beside(window, cx),
            )))
            .child(design::dots(b.dot_step, b.dot, b.dots))
            .child(self.pane.probe())
            .child(design::room_probe(cx, |board: &mut Self| &mut board.room))
            .child(design::height_probe(cx, |board: &mut Self| {
                &mut board.height
            }))
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, at: usize, window, cx| this.row(at, window, cx)),
                )
                .size_full()
                .map(design::list_beside_others),
            )
            .child(self.mark_in_sight())
            .children(self.carried_card(window, cx))
            .children(self.hint(cx).or_else(|| self.way_to_the_newest(cx)))
            .children(picker)
    }
}
