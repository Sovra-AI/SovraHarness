//! A workflow as a picture: boxes, the lines between them, an undo lane and the
//! gaps a step can be dropped into.
//!
//! [`layout`] writes the picture from the definition and the action catalogue
//! by fixed rules, the way `summary` writes the sentences. The words in each
//! box are those sentences without their leading kind word, which the box
//! shows as its own heading, so the picture and the step list cannot disagree.
//! A line that then starts with a letter starts with a capital, because it
//! stands by itself under that heading.
//! Nothing is drawn here: a [`FlowScene`] is positions and sizes for a canvas
//! to draw and let a person drag.
//!
//! Everything is measured in grid units, never pixels. A box is
//! [`FLOW_BOX_WIDTH`] units wide and [`FLOW_BOX_HEIGHT`] tall, and the screen
//! multiplies by one size of its own. A saved [`Place`](super::Place) is the
//! top-left corner of a box in the same units.
//!
//! The shape:
//!
//! - It reads from the top down. The **When** is the first box and a list of
//!   steps is a column under it.
//! - An **If** is a box with its two lists side by side under it, each a
//!   [`FlowColumn`] with a heading in room of its own at the top. The columns
//!   meet again at a [`FlowJoin`] before the next step. An empty list still
//!   has its column.
//! - Every box says where its step is ([`FlowBox::slot`]), and every gap a
//!   step can go into is a [`DropTarget`] carrying the [`Slot`] it stands for
//!   and its name in plain words. A drag ends as the same edit a sentence
//!   typed in chat makes.
//! - A step whose action declares a way back has an [`UndoItem`] in a lane on
//!   the right. [`FlowScene::steps_bounds`] is the room the steps take
//!   without that lane, for a view to centre on.
//! - The gap after the last step hangs from that step by a short line
//!   ([`FlowScene::tail`]), so the last place to add a step is joined to the
//!   picture.
//! - A pane too narrow for that asks for one column ([`FlowShape`]): the same
//!   boxes, words and gaps under each other (`column.rs`).
//!
//! The picture holds exactly the steps `Definition::outline` lists. An **If**
//! nested deeper than the outline reads is drawn closed, and
//! [`FlowScene::not_shown`] counts what is inside it.
//!
//! The kinds of step still to come that hold other steps (For each, At the
//! same time) fit without changing what a scene means today: each of their
//! lists is one more [`FlowColumn`], whose rectangle is the frame drawn round
//! it, under a new [`SequenceRef`] and a new [`BoxKind`].

mod column;
mod places;

use std::collections::BTreeSet;

use serde::Serialize;

use super::address::{SequenceRef, Slot};
use super::builtin::BuiltinAction;
use super::connected::{connected_app, connected_tool};
use super::definition::{AskKind, Branch, Definition, IfStep, OnExpiry, OutlineRow, Step, StepId};
use super::effects::{ActionCatalogue, ActionName, EffectClass, UndoDeclaration};
use super::summary::{Writer, when_without_kind};
use crate::time_zone::LocalZone;

pub use places::Moves;

/// How wide every box is, in grid units.
pub const FLOW_BOX_WIDTH: i32 = 24;
/// How tall every box is, in grid units.
pub const FLOW_BOX_HEIGHT: i32 = 8;
/// How far from a drop target a drag may end and still count, in grid units.
pub const FLOW_DROP_REACH: i32 = 6;

// Every size below is even, so the middle of anything is a whole unit.

/// The space between one step and the next in a list. A drop target fills it.
const ROW_GAP: i32 = 4;
/// The space between the two columns of an **If**.
const COLUMN_GAP: i32 = 8;
/// From the bottom of an **If** box to the top of its columns.
const HEAD_HEIGHT: i32 = 4;
/// How far under an **If** box its line splits in two.
const FORK_DROP: i32 = 2;
const LABEL_WIDTH: i32 = 20;
/// The room at the top of a column that is its heading's alone. The steps of
/// the column, and the gap above the first of them, start under it.
const LABEL_HEIGHT: i32 = 2;
/// The space between the steps and the undo lane.
const LANE_GAP: i32 = 8;
const UNDO_WIDTH: i32 = 24;
const UNDO_HEIGHT: i32 = 4;
/// The space between two undo items that would otherwise touch.
const UNDO_GAP: i32 = 2;
/// How far into the space between two columns an undo line runs down.
const UNDO_TRACK: i32 = 2;
/// How far under an **If** an undo line passes its other column.
const UNDO_UNDER: i32 = 2;
/// The shortest piece of line before a turn, for a line to a box a person moved.
const TURN: i32 = 2;
/// A saved place further out than this is drawn here. A file can hold any
/// number, and adding a box's width to the largest one must not overflow.
const FARTHEST: i32 = 1_000_000;

/// A point in the picture, in grid units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FlowPoint {
    pub x: i32,
    pub y: i32,
}

/// A rectangle in the picture, in grid units. `x` and `y` are its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FlowRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl FlowRect {
    pub const fn right(self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.height
    }

    /// Whether the point is inside or on the edge.
    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    const fn top_middle(self) -> FlowPoint {
        FlowPoint {
            x: self.x + self.width / 2,
            y: self.y,
        }
    }

    const fn bottom_middle(self) -> FlowPoint {
        FlowPoint {
            x: self.x + self.width / 2,
            y: self.bottom(),
        }
    }

    const fn right_middle(self) -> FlowPoint {
        FlowPoint {
            x: self.right(),
            y: self.y + self.height / 2,
        }
    }
}

/// What kind of box this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxKind {
    When,
    Do,
    AskMeFirst,
    If,
    Wait,
    Stop,
}

impl BoxKind {
    /// The word on screen beside the box's icon.
    pub const fn words(self) -> &'static str {
        match self {
            Self::When => "When",
            Self::Do => "Do",
            Self::AskMeFirst => "Ask me first",
            Self::If => "If",
            Self::Wait => "Wait",
            Self::Stop => "Stop",
        }
    }
}

/// Something a person should know about a step before it runs. Shown as an
/// icon and these words, never as a colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// The step, as it is written, could do something that cannot be put back.
    CannotBeUndone,
    /// The step hands something to another computer, even only to look it up.
    LeavesThisComputer,
    /// The AI the person chose for their chats reads what the step gives it. That AI may
    /// be a program on this computer or an online one, so this says who and not where.
    ReadByYourAi,
    /// The step directly before it is a question that silence cannot get past.
    AsksYouFirst,
}

impl Mark {
    pub const fn words(self) -> &'static str {
        match self {
            Self::CannotBeUndone => "Cannot be undone",
            Self::LeavesThisComputer => "Leaves this computer",
            Self::ReadByYourAi => "Read by your AI",
            Self::AsksYouFirst => "Asks you first",
        }
    }

    /// Where what `action` is given goes, when it goes anywhere.
    pub(super) fn of_where_it_goes(action: &ActionName, leaves_computer: bool) -> Option<Self> {
        if BuiltinAction::named(action).is_some_and(BuiltinAction::asks_the_ai) {
            Some(Self::ReadByYourAi)
        } else {
            leaves_computer.then_some(Self::LeavesThisComputer)
        }
    }
}

/// The connected app a **Do** step uses. A screen says it in words beside the step, so
/// that a step that leaves for another app is told from one of Sovra's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepApp {
    /// By the name the person knows it by: "Notion".
    Named(String),
    /// It is not connected here, or does not offer this any more.
    NotHere,
}

impl StepApp {
    fn of(step: &Step, catalogue: &ActionCatalogue) -> Option<Self> {
        let Step::Do(step) = step else {
            return None;
        };
        connected_tool(&step.action)?;
        let app = catalogue
            .get(&step.action)
            .and_then(|spec| connected_app(&spec.name, &spec.sentence));
        Some(app.map_or(Self::NotHere, |app| Self::Named(app.to_owned())))
    }

    /// For a label beside the step.
    pub fn words(&self) -> String {
        match self {
            Self::Named(app) => format!("In {app}"),
            Self::NotHere => "App not connected here".to_owned(),
        }
    }
}

/// Where the arrow keys go from a box. Each is a position in
/// [`FlowScene::boxes`].
///
/// `previous` and `next` follow the step list, so they reach every box.
/// `left` and `right` cross between the two columns of an **If**. Both are
/// worked out from the tidy layout, so moving a box never changes where a key
/// goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Neighbours {
    pub previous: Option<usize>,
    pub next: Option<usize>,
    pub left: Option<usize>,
    pub right: Option<usize>,
}

/// One box: the **When**, or one step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowBox {
    /// The step this box is. `None` for the **When**.
    pub step: Option<StepId>,
    pub kind: BoxKind,
    /// "1", "2.1": the number the step list shows. `None` for the **When**.
    pub number: Option<String>,
    /// Where the step is: the list it is in and its place in that list.
    /// `None` for the **When**, which is in no list.
    pub slot: Option<Slot>,
    /// The sentence the step list shows, without its leading kind word: the
    /// box says its kind once, in [`Self::kind`]. `Move the file "a.pdf" into
    /// "Paid".` for the step the list reads as `Do: move the file …`. It
    /// starts with a capital when it starts with a letter.
    pub sentence: String,
    /// The connected app the step uses, when it uses one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<StepApp>,
    pub marks: Vec<Mark>,
    /// Where the box is drawn: where a person put it, or its tidy place.
    pub rect: FlowRect,
    /// Its top-left corner in the tidy layout, which **Tidy** returns it to.
    pub tidy: FlowPoint,
    pub neighbours: Neighbours,
}

impl FlowBox {
    /// Whether a person has moved this box away from its tidy place.
    pub const fn is_moved(&self) -> bool {
        self.rect.x != self.tidy.x || self.rect.y != self.tidy.y
    }
}

/// One list of steps inside another step, such as the steps under an **If**
/// when it is true. It is there even when the list is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowColumn {
    pub sequence: SequenceRef,
    /// The words that head the column: "Then", "Otherwise".
    pub label: String,
    /// Where the heading goes: at the top of the column, in room of its own,
    /// on the line that enters the column. No box and no drop target shares
    /// that room.
    pub heading: FlowRect,
    /// The room the column takes in the tidy layout: its heading, then its
    /// steps.
    pub rect: FlowRect,
}

/// The point where the columns of an **If** meet again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowJoin {
    /// The **If** whose columns meet here.
    pub of: StepId,
    pub at: FlowPoint,
}

/// What one end of a line is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnd {
    /// A position in [`FlowScene::boxes`].
    Box(usize),
    /// A position in [`FlowScene::joins`].
    Join(usize),
}

/// A line from one box or join down to the next. Every piece of it runs
/// straight across or straight down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowLine {
    pub from: LineEnd,
    pub to: LineEnd,
    /// The column this line leads into, when it is the way into one.
    pub enters: Option<SequenceRef>,
    pub points: Vec<FlowPoint>,
}

/// What would put one step back, shown in the lane beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoItem {
    pub step: StepId,
    /// The step's position in [`FlowScene::boxes`].
    pub beside: usize,
    /// "The way back: move the email …". Nothing in this version does it.
    pub text: String,
    pub rect: FlowRect,
    /// The line from the step's box to this item.
    pub line: Vec<FlowPoint>,
}

/// The column on the right that holds every [`UndoItem`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoLane {
    pub rect: FlowRect,
    /// From the top of the lane down.
    pub items: Vec<UndoItem>,
}

/// A gap a step can be dropped into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DropTarget {
    pub slot: Slot,
    /// The gap in plain words, the same on screen and read aloud: "Before
    /// step 2", "After step 3", "In Otherwise of step 2", "The first step".
    pub name: String,
    pub rect: FlowRect,
    /// The list has no steps yet, and this is the room kept for its first.
    pub empty_list: bool,
}

/// The short line from the last box of the workflow's own list down into the
/// gap after it. Without it the last place to add a step hangs in the air
/// under the picture, joined to nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowTail {
    /// What the line hangs from: the last step of the workflow's own list
    /// (the join of its columns, for an **If**), or the **When** while there
    /// are no steps.
    pub from: LineEnd,
    /// Straight down from there to the middle of the last drop target of the
    /// workflow's own list, where its plus is drawn. While there are no
    /// steps, to the top of the room kept for the first one.
    pub points: Vec<FlowPoint>,
}

/// A whole workflow as a picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowScene {
    /// The smallest rectangle that holds everything below.
    pub bounds: FlowRect,
    /// The smallest rectangle that holds the steps alone: every box, column,
    /// line and drop target, and not the undo lane or the lines to it. A view
    /// centres on this, so the steps sit in the middle of the page whether or
    /// not anything can be put back.
    pub steps_bounds: FlowRect,
    /// The **When** first, then every step in the order of the step list.
    pub boxes: Vec<FlowBox>,
    pub columns: Vec<FlowColumn>,
    pub joins: Vec<FlowJoin>,
    pub lines: Vec<FlowLine>,
    /// The line into the gap after the last step. It is apart from `lines`
    /// because it ends at no box and no join.
    pub tail: FlowTail,
    /// `None` when no step can be put back.
    pub undo_lane: Option<UndoLane>,
    pub drop_targets: Vec<DropTarget>,
    /// Where the next step goes, while Sovra's helper is still adding them
    /// ([`FlowScene::with_room_for_the_next`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coming: Option<FlowRect>,
    /// Drawn in one column, where no box can be put anywhere else.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub one_column: bool,
    /// Steps nested deeper than Sovra reads, which have no box. The checker
    /// refuses such a workflow long before this is more than zero.
    pub not_shown: usize,
}

impl FlowScene {
    /// The same picture with room for one more step at its end, joined to the
    /// last one: Sovra's helper is adding it. In an empty workflow it is the
    /// room that is kept for the first step.
    #[must_use]
    pub fn with_room_for_the_next(mut self) -> Self {
        if self.coming.is_some() {
            return self;
        }
        let last_gap = self
            .drop_targets
            .iter()
            .rfind(|target| target.slot.sequence == SequenceRef::Top);
        let Some(gap) = last_gap else {
            return self;
        };
        let room = if gap.empty_list {
            gap.rect
        } else {
            FlowRect {
                y: gap.rect.bottom(),
                height: FLOW_BOX_HEIGHT,
                ..gap.rect
            }
        };
        // Straight on where it came down, and with a corner where it came across.
        let comes_down =
            |points: &[FlowPoint]| matches!(points, [.., from, end] if from.x == end.x);
        if let Some(end) = self.tail.points.last().copied() {
            if comes_down(&self.tail.points) {
                self.tail.points.pop();
            }
            self.tail.points.push(FlowPoint { y: room.y, ..end });
        }
        for bounds in [&mut self.bounds, &mut self.steps_bounds] {
            let mut around = Bounds(*bounds);
            around.rect(room);
            *bounds = around.0;
        }
        self.coming = Some(room);
        self
    }
}

/// How the two lists of an **If** are put.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlowShape {
    /// Beside each other, where a person can also move boxes about.
    #[default]
    SideBySide,
    /// Under each other, in one column this many grid units wide.
    OneColumn { width: i32 },
}

/// The workflow as a picture.
///
/// `zone` is the person's time zone. It is used only to read out a moment a
/// **Wait** names, exactly as the step list does.
///
/// With no saved places, no two boxes overlap and no line passes through a
/// box. A box with a saved place is drawn there: its lines still reach it and
/// still turn at right angles, and they may then cross other boxes. A saved
/// place for a step that is gone is ignored, and no saved place changes which
/// drop targets there are.
pub fn layout(definition: &Definition, catalogue: &ActionCatalogue, zone: &LocalZone) -> FlowScene {
    layout_as(definition, catalogue, zone, FlowShape::SideBySide)
}

/// The workflow as a picture of one shape. In one column no saved place is
/// used, and nothing says what can be put back: there is no room for it.
pub fn layout_as(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
    shape: FlowShape,
) -> FlowScene {
    let rows = definition.outline();
    let tree = Tree::grow(&rows);
    let cares: Vec<Care> = tree
        .nodes
        .iter()
        .map(|node| Care::of(node, &tree.nodes, catalogue))
        .collect();
    let words = Words::write(definition, catalogue, zone, &tree, &cares);
    let mut scene = match shape {
        FlowShape::SideBySide => Picture::new(definition, &tree, &cares, words).draw(),
        FlowShape::OneColumn { width } => column::draw(&tree, &cares, words, width),
    };
    scene.not_shown = tree
        .nodes
        .iter()
        .filter(|node| !node.open)
        .map(|node| match node.step {
            Step::If(inner) => steps_within(inner),
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => 0,
        })
        .sum();
    scene
}

/// The gap a drag that ends at this point would put a step into: the nearest
/// drop target no further than [`FLOW_DROP_REACH`] away. When two are equally
/// near, the one earlier in [`FlowScene::drop_targets`] wins.
pub fn slot_at(scene: &FlowScene, x: i32, y: i32) -> Option<Slot> {
    let reach = i64::from(FLOW_DROP_REACH).pow(2);
    scene
        .drop_targets
        .iter()
        .map(|target| (distance_squared(target.rect, x, y), target))
        .filter(|(distance, _)| *distance <= reach)
        // `min_by_key` keeps the first of equals.
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, target)| target.slot.clone())
}

/// How far a point is from a rectangle, squared. Zero inside it.
fn distance_squared(rect: FlowRect, x: i32, y: i32) -> i64 {
    let outside = |low: i32, high: i32, at: i32| {
        i64::from(low)
            .saturating_sub(i64::from(at))
            .max(i64::from(at).saturating_sub(i64::from(high)))
            .max(0)
    };
    let across = outside(rect.x, rect.right(), x);
    let down = outside(rect.y, rect.bottom(), y);
    across
        .saturating_mul(across)
        .saturating_add(down.saturating_mul(down))
}

/// How many steps are inside an **If**, at any depth. Counted with a list of
/// work still to do, so a deep file cannot run the stack out.
fn steps_within(step: &IfStep) -> usize {
    let mut lists: Vec<&[Step]> = vec![&step.then, &step.otherwise];
    let mut count = 0;
    while let Some(list) = lists.pop() {
        count += list.len();
        for inner in list {
            match inner {
                Step::If(inner) => {
                    lists.push(&inner.then);
                    lists.push(&inner.otherwise);
                }
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => {}
            }
        }
    }
    count
}

/// Which of an **If**'s two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Then,
    Otherwise,
}

impl Side {
    const BOTH: [Self; 2] = [Self::Then, Self::Otherwise];

    fn sequence(self, of: &StepId) -> SequenceRef {
        let of = of.clone();
        match self {
            Self::Then => SequenceRef::Then { of },
            Self::Otherwise => SequenceRef::Otherwise { of },
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Then => "Then",
            Self::Otherwise => "Otherwise",
        }
    }
}

/// One step, and where it hangs in the tree.
struct Node<'a> {
    step: &'a Step,
    number: &'a str,
    /// The **If** this step is under, and which of its lists it is in.
    parent: Option<(usize, Side)>,
    /// The step before this one in the same list.
    before: Option<usize>,
    /// How many steps come before this one in the same list.
    place: usize,
    then: Vec<usize>,
    otherwise: Vec<usize>,
    /// An **If** whose lists are drawn. Any other step, and an **If** too deep
    /// for the outline to have read what is inside it, is one plain box.
    open: bool,
}

impl Node<'_> {
    /// Where the step is, as an edit names it.
    fn slot(&self, tree: &Tree<'_>) -> Slot {
        let sequence = self.parent.map_or(SequenceRef::Top, |(parent, side)| {
            side.sequence(tree.nodes[parent].step.id())
        });
        Slot::new(sequence, self.place)
    }
}

const fn kind_of(step: &Step) -> BoxKind {
    match step {
        Step::Do(_) => BoxKind::Do,
        Step::AskMeFirst(_) => BoxKind::AskMeFirst,
        Step::If(_) => BoxKind::If,
        Step::Wait(_) => BoxKind::Wait,
        Step::Stop(_) => BoxKind::Stop,
    }
}

/// The room a step takes in the tidy layout, with everything under it.
#[derive(Clone, Copy, Default)]
struct Block {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    /// How wide the first of an **If**'s two columns is.
    then_width: i32,
}

/// The steps as a tree with a tidy place for each. Steps are kept in the order
/// of the step list, so a step always comes before the steps inside it.
struct Tree<'a> {
    nodes: Vec<Node<'a>>,
    blocks: Vec<Block>,
    top: Vec<usize>,
    top_width: i32,
    top_height: i32,
}

impl<'a> Tree<'a> {
    /// Builds the tree from the outline. The outline is already flat and in
    /// order, so this walks it once and never calls itself.
    fn grow(rows: &'a [OutlineRow<'a>]) -> Self {
        let mut nodes: Vec<Node<'a>> = Vec::with_capacity(rows.len());
        let mut top = Vec::new();
        // The **If** steps around the row being read, outermost first.
        let mut around: Vec<usize> = Vec::new();
        for row in rows {
            around.truncate(row.depth);
            let parent = match (around.last().copied(), row.branch) {
                (Some(parent), Branch::Then) => Some((parent, Side::Then)),
                (Some(parent), Branch::Otherwise) => Some((parent, Side::Otherwise)),
                (Some(_), Branch::Main)
                | (None, Branch::Main | Branch::Then | Branch::Otherwise) => None,
            };
            let index = nodes.len();
            let list = match parent {
                Some((parent, Side::Then)) => &mut nodes[parent].then,
                Some((parent, Side::Otherwise)) => &mut nodes[parent].otherwise,
                None => &mut top,
            };
            let before = list.last().copied();
            let place = list.len();
            list.push(index);
            nodes.push(Node {
                step: row.step,
                number: &row.number,
                parent,
                before,
                place,
                then: Vec::new(),
                otherwise: Vec::new(),
                open: false,
            });
            around.push(index);
        }
        for node in &mut nodes {
            node.open = match node.step {
                // The outline stops reading far past any depth Sovra accepts.
                // An If it did not look inside is not drawn as if it were empty.
                Step::If(inner) => {
                    inner.then.len() == node.then.len()
                        && inner.otherwise.len() == node.otherwise.len()
                }
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => false,
            };
        }

        // Sizes from the innermost steps outwards: a step's inner steps all
        // come after it, so going backwards meets them first.
        let mut blocks = vec![Block::default(); nodes.len()];
        for (index, node) in nodes.iter().enumerate().rev() {
            blocks[index] = if node.open {
                let (then_width, then_height) = list_size(&blocks, &node.then);
                let (other_width, other_height) = list_size(&blocks, &node.otherwise);
                Block {
                    width: then_width + COLUMN_GAP + other_width,
                    height: FLOW_BOX_HEIGHT
                        + HEAD_HEIGHT
                        + LABEL_HEIGHT
                        + then_height.max(other_height),
                    then_width,
                    ..Block::default()
                }
            } else {
                Block {
                    width: FLOW_BOX_WIDTH,
                    height: FLOW_BOX_HEIGHT,
                    ..Block::default()
                }
            };
        }

        // Places from the outermost steps inwards.
        let (top_width, top_height) = list_size(&blocks, &top);
        place_list(&mut blocks, &top, 0, FLOW_BOX_HEIGHT, top_width);
        for (index, node) in nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            let block = blocks[index];
            // The steps of a column start under its heading.
            let columns_top = block.y + FLOW_BOX_HEIGHT + HEAD_HEIGHT + LABEL_HEIGHT;
            place_list(
                &mut blocks,
                &node.then,
                block.x,
                columns_top,
                block.then_width,
            );
            place_list(
                &mut blocks,
                &node.otherwise,
                block.x + block.then_width + COLUMN_GAP,
                columns_top,
                block.width - block.then_width - COLUMN_GAP,
            );
        }
        Self {
            nodes,
            blocks,
            top,
            top_width,
            top_height,
        }
    }

    fn list(&self, parent: usize, side: Side) -> &[usize] {
        match side {
            Side::Then => &self.nodes[parent].then,
            Side::Otherwise => &self.nodes[parent].otherwise,
        }
    }

    /// The step's own box in the tidy layout: at the top of its block, in the
    /// middle.
    fn tidy(&self, node: usize) -> FlowRect {
        let block = self.blocks[node];
        FlowRect {
            x: block.x + block.width / 2 - FLOW_BOX_WIDTH / 2,
            y: block.y,
            width: FLOW_BOX_WIDTH,
            height: FLOW_BOX_HEIGHT,
        }
    }

    /// Where the columns of an open **If** meet again.
    fn join(&self, node: usize) -> FlowPoint {
        let block = self.blocks[node];
        FlowPoint {
            x: block.x + block.width / 2,
            y: block.y + block.height,
        }
    }

    /// The room one column of an open **If** takes: its heading at the top,
    /// then its steps.
    fn column(&self, node: usize, side: Side) -> FlowRect {
        let block = self.blocks[node];
        let (x, width) = match side {
            Side::Then => (block.x, block.then_width),
            Side::Otherwise => (
                block.x + block.then_width + COLUMN_GAP,
                block.width - block.then_width - COLUMN_GAP,
            ),
        };
        FlowRect {
            x,
            y: block.y + FLOW_BOX_HEIGHT + HEAD_HEIGHT,
            width,
            height: block.height - FLOW_BOX_HEIGHT - HEAD_HEIGHT,
        }
    }

    /// The step in `list` that is level with `y`, or the nearest one above or
    /// below it. The upper one when both are as near.
    fn level_with(&self, list: &[usize], y: i32) -> Option<usize> {
        let bottom = |node: usize| self.blocks[node].y + self.blocks[node].height;
        let first_below = list.partition_point(|&node| bottom(node) <= y);
        let under = list.get(first_below).copied();
        let over = first_below
            .checked_sub(1)
            .and_then(|at| list.get(at))
            .copied();
        match (over, under) {
            (Some(over), Some(under)) => {
                let up = y - bottom(over);
                let down = (self.blocks[under].y - y).max(0);
                Some(if down < up { under } else { over })
            }
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        }
    }

    /// The box in `list` nearest to height `y`, looking inside any **If** that
    /// reaches that height. `near` is the column of such an **If** that is
    /// closer to where the person is coming from.
    fn beside(&self, list: &[usize], y: i32, near: Side) -> Option<usize> {
        let mut list = list;
        loop {
            let found = self.level_with(list, y)?;
            let node = &self.nodes[found];
            if !node.open || y < self.blocks[found].y + FLOW_BOX_HEIGHT {
                return Some(found);
            }
            let (first, second) = match near {
                Side::Then => (&node.then, &node.otherwise),
                Side::Otherwise => (&node.otherwise, &node.then),
            };
            list = if !first.is_empty() {
                first
            } else if !second.is_empty() {
                second
            } else {
                return Some(found);
            };
        }
    }

    /// Whether a line straight across at height `y` misses every box in `list`
    /// and in the lists inside it. Running along the edge of a box counts as
    /// hitting it.
    fn clear_across(&self, list: &[usize], y: i32) -> bool {
        let mut lists = vec![list];
        while let Some(list) = lists.pop() {
            // The steps of a list are one under another, so at most one of
            // them reaches any one height: the first that ends at or below it.
            let reaches =
                list.partition_point(|&node| self.blocks[node].y + self.blocks[node].height < y);
            let Some(&node) = list.get(reaches) else {
                continue;
            };
            let block = self.blocks[node];
            if y < block.y {
                continue;
            }
            if y <= block.y + FLOW_BOX_HEIGHT {
                return false;
            }
            // Below its own box, so it is an open If: look in both columns.
            lists.push(&self.nodes[node].then);
            lists.push(&self.nodes[node].otherwise);
        }
        true
    }

    /// The box to go to from `node` towards the other column of an **If**
    /// around it: the innermost **If** that has anything there.
    fn sideways(&self, node: usize, towards: Side) -> Option<usize> {
        let y = self.blocks[node].y + FLOW_BOX_HEIGHT / 2;
        let mut at = node;
        while let Some((parent, side)) = self.nodes[at].parent {
            if side != towards
                && let Some(found) = self.beside(self.list(parent, towards), y, side)
            {
                return Some(found);
            }
            at = parent;
        }
        None
    }
}

/// How much room a list of steps takes: a gap, then each step and a gap. An
/// empty list keeps room for one box, so there is somewhere to drop the first.
fn list_size(blocks: &[Block], list: &[usize]) -> (i32, i32) {
    if list.is_empty() {
        return (FLOW_BOX_WIDTH, ROW_GAP + FLOW_BOX_HEIGHT + ROW_GAP);
    }
    list.iter()
        .fold((FLOW_BOX_WIDTH, ROW_GAP), |(width, height), &node| {
            (
                width.max(blocks[node].width),
                height + blocks[node].height + ROW_GAP,
            )
        })
}

/// Puts the steps of a list one under another, each in the middle of a column
/// `width` wide whose top-left corner is (`x`, `y`).
fn place_list(blocks: &mut [Block], list: &[usize], x: i32, y: i32, width: i32) {
    let mut top = y + ROW_GAP;
    for &node in list {
        blocks[node].x = x + (width - blocks[node].width) / 2;
        blocks[node].y = top;
        top += blocks[node].height + ROW_GAP;
    }
}

/// What a person should know about one step, and its way back if it has one.
#[derive(Default)]
struct Care {
    marks: Vec<Mark>,
    undo: Option<UndoDeclaration>,
}

impl Care {
    fn of(node: &Node<'_>, nodes: &[Node<'_>], catalogue: &ActionCatalogue) -> Self {
        match node.step {
            Step::Do(step) => {
                // Judged as the checker and the card judge it: by the worst
                // this step could be as it is written.
                let facts = catalogue.facts(&step.action);
                let class = facts.strictest_class(&step.inputs);
                let mut marks = Vec::new();
                if class == EffectClass::Final {
                    marks.push(Mark::CannotBeUndone);
                }
                marks.extend(Mark::of_where_it_goes(&step.action, facts.leaves_computer));
                if asks_first(node.before.map(|before| nodes[before].step)) {
                    marks.push(Mark::AsksYouFirst);
                }
                Self {
                    marks,
                    undo: facts.undo_of_call(class),
                }
            }
            Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => Self::default(),
        }
    }
}

/// Whether the step before is a question that covers the step after it, by the
/// checker's own rule: a yes-or-no question directly before, and not one that
/// carries on when nobody answers. A choice or a form does not count, because
/// only a yes lets the step run.
fn asks_first(before: Option<&Step>) -> bool {
    match before {
        Some(Step::AskMeFirst(asked)) => {
            let yes_or_no = match asked.answer {
                AskKind::Approval => true,
                AskKind::Choice { .. } | AskKind::Form { .. } => false,
            };
            let waits_for_it = match asked.on_expiry {
                OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => true,
                OnExpiry::Skip => false,
            };
            yes_or_no && waits_for_it
        }
        Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => false,
    }
}

/// The words in the picture, all written by `summary`.
struct Words {
    /// The **When** line without its "When:".
    when: String,
    /// One sentence per step, in the order of the step list, each without its
    /// leading kind word.
    steps: Vec<String>,
    /// The connected app each step uses.
    apps: Vec<Option<StepApp>>,
    /// What putting each step back would do, for the steps that have a way back.
    undos: Vec<Option<String>>,
}

impl Words {
    fn write(
        definition: &Definition,
        catalogue: &ActionCatalogue,
        zone: &LocalZone,
        tree: &Tree<'_>,
        cares: &[Care],
    ) -> Self {
        let writer = Writer::new(definition, catalogue, zone);
        let steps = tree
            .nodes
            .iter()
            .map(|node| writer.step_without_kind(node.step))
            .collect();
        let apps = tree
            .nodes
            .iter()
            .map(|node| StepApp::of(node.step, catalogue))
            .collect();
        // An undo is an action with inputs, so it is read out as one.
        let undos = tree
            .nodes
            .iter()
            .zip(cares)
            .map(|(node, care)| match (node.step, &care.undo) {
                (Step::Do(step), Some(undo)) => Some(writer.way_back(step, undo)),
                (
                    Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_),
                    _,
                ) => None,
            })
            .collect();
        Self {
            when: when_without_kind(definition.when),
            steps,
            apps,
            undos,
        }
    }
}

/// A line before it is known whether a person moved either of its ends.
struct Wire {
    from: LineEnd,
    to: LineEnd,
    enters: Option<SequenceRef>,
    /// The way it runs in the tidy layout.
    tidy: Vec<FlowPoint>,
    /// How many of the last tidy points stay put when its first box is moved:
    /// the way down an empty column, which has no box to follow.
    fixed_end: usize,
}

/// Everything needed to turn the tree into a scene.
struct Picture<'a> {
    definition: &'a Definition,
    tree: &'a Tree<'a>,
    cares: &'a [Care],
    words: Words,
    /// The **When**, then one box per step.
    boxes: Vec<FlowBox>,
    joins: Vec<FlowJoin>,
    /// Which join belongs to which step, for the open **If** steps.
    join_of: Vec<Option<usize>>,
}

impl<'a> Picture<'a> {
    fn new(
        definition: &'a Definition,
        tree: &'a Tree<'a>,
        cares: &'a [Care],
        words: Words,
    ) -> Self {
        Self {
            definition,
            tree,
            cares,
            words,
            boxes: Vec::with_capacity(tree.nodes.len() + 1),
            joins: Vec::new(),
            join_of: vec![None; tree.nodes.len()],
        }
    }

    fn draw(mut self) -> FlowScene {
        self.draw_boxes();
        self.draw_joins();
        let columns = self.columns();
        let lines = self.lines();
        let undo_lane = self.undo_lane();
        let drop_targets = self.drop_targets();
        let tail = self.tail(&drop_targets);

        // The steps first, then the whole picture with the undo lane.
        let mut bounds = Bounds::around(self.boxes[0].rect);
        for one in &self.boxes {
            bounds.rect(one.rect);
        }
        for column in &columns {
            bounds.rect(column.rect);
        }
        for line in &lines {
            bounds.points(&line.points);
        }
        for target in &drop_targets {
            bounds.rect(target.rect);
        }
        bounds.points(&tail.points);
        let steps_bounds = bounds.0;
        if let Some(lane) = &undo_lane {
            bounds.rect(lane.rect);
            for item in &lane.items {
                bounds.points(&item.line);
            }
        }
        FlowScene {
            bounds: bounds.0,
            steps_bounds,
            boxes: self.boxes,
            columns,
            joins: self.joins,
            lines,
            tail,
            undo_lane,
            drop_targets,
            coming: None,
            one_column: false,
            not_shown: 0,
        }
    }

    /// The line from the last box of the workflow's own list into the gap
    /// after it. It follows a box a person moved, as that gap does.
    fn tail(&self, targets: &[DropTarget]) -> FlowTail {
        let top = &self.tree.top;
        let (from, start) = match top.last() {
            Some(&last) => self.way_out(last),
            None => (LineEnd::Box(0), self.boxes[0].rect.bottom_middle()),
        };
        let last_gap = Slot::new(SequenceRef::Top, top.len());
        // The target is always there: the workflow's own list has one for
        // every gap. Should it ever not be, the line has no length.
        let end = targets
            .iter()
            .find(|target| target.slot == last_gap)
            .map_or(start, |target| FlowPoint {
                x: start.x,
                // Into the middle of a gap, where its plus is. The room kept
                // for a first step is a whole box, and the line stops at its
                // top as it would at a box.
                y: if target.empty_list {
                    target.rect.y
                } else {
                    target.rect.y + target.rect.height / 2
                },
            });
        FlowTail {
            from,
            points: vec![start, end],
        }
    }

    fn draw_boxes(&mut self) {
        let tree = self.tree;
        let when = FlowRect {
            x: tree.top_width / 2 - FLOW_BOX_WIDTH / 2,
            y: 0,
            width: FLOW_BOX_WIDTH,
            height: FLOW_BOX_HEIGHT,
        };
        let count = tree.nodes.len();
        self.boxes.push(FlowBox {
            step: None,
            kind: BoxKind::When,
            number: None,
            slot: None,
            sentence: std::mem::take(&mut self.words.when),
            app: None,
            marks: Vec::new(),
            rect: when,
            tidy: FlowPoint { x: when.x, y: 0 },
            neighbours: Neighbours {
                next: (count > 0).then_some(1),
                ..Neighbours::default()
            },
        });
        // When two steps share a name, the first one keeps the saved place,
        // as it keeps the number.
        let mut placed: BTreeSet<&StepId> = BTreeSet::new();
        for (index, node) in tree.nodes.iter().enumerate() {
            let tidy = tree.tidy(index);
            let id = node.step.id();
            let place = placed
                .insert(id)
                .then(|| self.definition.editor.places.get(id))
                .flatten();
            let rect = place.map_or(tidy, |place| FlowRect {
                x: place.x.clamp(-FARTHEST, FARTHEST),
                y: place.y.clamp(-FARTHEST, FARTHEST),
                ..tidy
            });
            self.boxes.push(FlowBox {
                step: Some(id.clone()),
                kind: kind_of(node.step),
                // The outline's own number for this row. It is what
                // `Definition::numbers` holds whenever names are unique.
                number: Some(node.number.to_owned()),
                slot: Some(node.slot(tree)),
                sentence: std::mem::take(&mut self.words.steps[index]),
                app: self.words.apps[index].take(),
                marks: self.cares[index].marks.clone(),
                rect,
                tidy: FlowPoint {
                    x: tidy.x,
                    y: tidy.y,
                },
                neighbours: Neighbours {
                    previous: Some(index),
                    next: (index + 1 < count).then_some(index + 2),
                    left: tree.sideways(index, Side::Then).map(|node| node + 1),
                    right: tree.sideways(index, Side::Otherwise).map(|node| node + 1),
                },
            });
        }
    }

    fn draw_joins(&mut self) {
        for (index, node) in self.tree.nodes.iter().enumerate() {
            if node.open {
                self.join_of[index] = Some(self.joins.len());
                self.joins.push(FlowJoin {
                    of: node.step.id().clone(),
                    at: self.tree.join(index),
                });
            }
        }
    }

    /// The box drawn for a step. The **When** is box 0, so a step is one on.
    fn rect(&self, node: usize) -> FlowRect {
        self.boxes[node + 1].rect
    }

    /// Where a line leaves a step from: under its box, or where its columns meet.
    fn way_out(&self, node: usize) -> (LineEnd, FlowPoint) {
        match self.join_of[node] {
            Some(join) => (LineEnd::Join(join), self.joins[join].at),
            None => (LineEnd::Box(node + 1), self.rect(node).bottom_middle()),
        }
    }

    /// The same, in the tidy layout.
    fn tidy_way_out(&self, node: usize) -> FlowPoint {
        match self.join_of[node] {
            Some(join) => self.joins[join].at,
            None => self.tree.tidy(node).bottom_middle(),
        }
    }

    fn columns(&self) -> Vec<FlowColumn> {
        let tree = self.tree;
        let mut columns = Vec::new();
        for (index, node) in tree.nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            for side in Side::BOTH {
                let rect = tree.column(index, side);
                columns.push(FlowColumn {
                    sequence: side.sequence(node.step.id()),
                    label: side.label().to_owned(),
                    heading: FlowRect {
                        x: rect.x + rect.width / 2 - LABEL_WIDTH / 2,
                        y: rect.y,
                        width: LABEL_WIDTH,
                        height: LABEL_HEIGHT,
                    },
                    rect,
                });
            }
        }
        columns
    }

    fn lines(&self) -> Vec<FlowLine> {
        let tree = self.tree;
        let mut wires = Vec::new();
        if let Some(&first) = tree.top.first() {
            wires.push(Wire {
                from: LineEnd::Box(0),
                to: LineEnd::Box(first + 1),
                enters: None,
                tidy: vec![
                    self.boxes[0].rect.bottom_middle(),
                    tree.tidy(first).top_middle(),
                ],
                fixed_end: 0,
            });
        }
        self.chain(&tree.top, &mut wires);
        for (index, node) in tree.nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            let out = tree.tidy(index).bottom_middle();
            let fork = out.y + FORK_DROP;
            let join = tree.join(index);
            let join_end = self.join_of[index].map_or(LineEnd::Box(index + 1), LineEnd::Join);
            for side in Side::BOTH {
                let column = tree.column(index, side);
                let middle = column.x + column.width / 2;
                let enters = Some(side.sequence(node.step.id()));
                let split = [
                    out,
                    FlowPoint { x: out.x, y: fork },
                    FlowPoint { x: middle, y: fork },
                ];
                let down_to_join = [
                    FlowPoint {
                        x: middle,
                        y: join.y,
                    },
                    join,
                ];
                let list = tree.list(index, side);
                let (Some(&first), Some(&last)) = (list.first(), list.last()) else {
                    // Nothing in this column: the line runs straight down it.
                    let mut tidy = split.to_vec();
                    tidy.extend(down_to_join);
                    wires.push(Wire {
                        from: LineEnd::Box(index + 1),
                        to: join_end,
                        enters,
                        tidy,
                        fixed_end: down_to_join.len(),
                    });
                    continue;
                };
                let mut tidy = split.to_vec();
                tidy.push(tree.tidy(first).top_middle());
                wires.push(Wire {
                    from: LineEnd::Box(index + 1),
                    to: LineEnd::Box(first + 1),
                    enters,
                    tidy,
                    fixed_end: 0,
                });
                self.chain(list, &mut wires);
                let (from, _) = self.way_out(last);
                let mut tidy = vec![self.tidy_way_out(last)];
                tidy.extend(down_to_join);
                wires.push(Wire {
                    from,
                    to: join_end,
                    enters: None,
                    tidy,
                    fixed_end: 0,
                });
            }
        }
        wires.into_iter().map(|wire| self.run(wire)).collect()
    }

    /// The lines from each step of a list to the next.
    fn chain(&self, list: &[usize], wires: &mut Vec<Wire>) {
        for pair in list.windows(2) {
            let (from, _) = self.way_out(pair[0]);
            wires.push(Wire {
                from,
                to: LineEnd::Box(pair[1] + 1),
                enters: None,
                tidy: vec![
                    self.tidy_way_out(pair[0]),
                    self.tree.tidy(pair[1]).top_middle(),
                ],
                fixed_end: 0,
            });
        }
    }

    fn is_moved(&self, end: LineEnd) -> bool {
        match end {
            LineEnd::Box(at) => self.boxes[at].is_moved(),
            LineEnd::Join(_) => false,
        }
    }

    /// The line a wire becomes: its tidy run, or a fresh one when a person
    /// moved the box at either end.
    fn run(&self, wire: Wire) -> FlowLine {
        let points = if self.is_moved(wire.from) || self.is_moved(wire.to) {
            let start = match wire.from {
                LineEnd::Box(at) => self.boxes[at].rect.bottom_middle(),
                LineEnd::Join(at) => self.joins[at].at,
            };
            let kept = wire.tidy.len().saturating_sub(wire.fixed_end);
            let (lead, fixed) = wire.tidy.split_at(kept);
            // Down an empty column: head for the top of the column, then
            // follow it as before.
            let top_of_column = if fixed.is_empty() {
                None
            } else {
                lead.last().copied()
            };
            let end = top_of_column.unwrap_or_else(|| match wire.to {
                LineEnd::Box(at) => self.boxes[at].rect.top_middle(),
                LineEnd::Join(at) => self.joins[at].at,
            });
            let mut points = elbow(start, end);
            points.extend_from_slice(fixed);
            corners(points)
        } else {
            wire.tidy
        };
        FlowLine {
            from: wire.from,
            to: wire.to,
            enters: wire.enters,
            points,
        }
    }

    fn undo_lane(&self) -> Option<UndoLane> {
        let tree = self.tree;
        let lane_x = tree.top_width + LANE_GAP;
        let track = tree.top_width + LANE_GAP / 2;
        // From the top down, so an item pushed below another keeps the order
        // of the rows they sit beside.
        let mut beside: Vec<(i32, usize)> = self
            .words
            .undos
            .iter()
            .enumerate()
            .filter(|(_, undo)| undo.is_some())
            .map(|(node, _)| (tree.blocks[node].y, node))
            .collect();
        beside.sort_unstable();
        let mut free_from = 0;
        let mut items = Vec::with_capacity(beside.len());
        for (row, node) in beside {
            let Some(text) = &self.words.undos[node] else {
                continue;
            };
            let rect = FlowRect {
                x: lane_x,
                y: (row + (FLOW_BOX_HEIGHT - UNDO_HEIGHT) / 2).max(free_from),
                width: UNDO_WIDTH,
                height: UNDO_HEIGHT,
            };
            free_from = rect.bottom() + UNDO_GAP;
            items.push(UndoItem {
                step: tree.nodes[node].step.id().clone(),
                beside: node + 1,
                text: text.clone(),
                rect,
                line: self.undo_line(node, rect, track),
            });
        }
        let last = items.last()?;
        Some(UndoLane {
            rect: FlowRect {
                x: lane_x,
                y: 0,
                width: UNDO_WIDTH,
                height: (FLOW_BOX_HEIGHT + tree.top_height).max(last.rect.bottom()),
            },
            items,
        })
    }

    /// The line from a step's box to its undo item.
    ///
    /// It leaves the box to the right. The only boxes that can be in its way
    /// are in the second column of an **If** the step is in the first column
    /// of. When one is level with the line, the line runs down the space
    /// between the two columns and passes under the **If**, in the gap that
    /// follows every step. So it never crosses a box, however the steps are
    /// nested, and it is straight whenever nothing is in its way.
    fn undo_line(&self, node: usize, item: FlowRect, track: i32) -> Vec<FlowPoint> {
        let tree = self.tree;
        let start = self.rect(node).right_middle();
        let end = FlowPoint {
            x: item.x,
            y: item.y + item.height / 2,
        };
        let mut points = vec![start];
        let mut level = start.y;
        // A box a person moved is somewhere this rule knows nothing about, so
        // its line goes straight to the lane.
        if !self.boxes[node + 1].is_moved() {
            let mut at = node;
            while let Some((parent, side)) = tree.nodes[at].parent {
                match side {
                    Side::Then if tree.clear_across(&tree.nodes[parent].otherwise, level) => {}
                    Side::Then => {
                        let block = tree.blocks[parent];
                        let between = block.x + block.then_width + UNDO_TRACK;
                        let under = block.y + block.height + UNDO_UNDER;
                        points.push(FlowPoint {
                            x: between,
                            y: level,
                        });
                        points.push(FlowPoint {
                            x: between,
                            y: under,
                        });
                        level = under;
                    }
                    Side::Otherwise => {}
                }
                at = parent;
            }
        }
        points.push(FlowPoint { x: track, y: level });
        points.push(FlowPoint { x: track, y: end.y });
        points.push(end);
        corners(points)
    }

    fn drop_targets(&self) -> Vec<DropTarget> {
        let tree = self.tree;
        let mut targets = Vec::new();
        self.targets_in(
            &SequenceRef::Top,
            &tree.top,
            tree.top_width / 2,
            FLOW_BOX_HEIGHT,
            "The first step",
            &mut targets,
        );
        for (index, node) in tree.nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            for side in Side::BOTH {
                let column = tree.column(index, side);
                self.targets_in(
                    &side.sequence(node.step.id()),
                    tree.list(index, side),
                    column.x + column.width / 2,
                    // Under the heading, which has the top of the column.
                    column.y + LABEL_HEIGHT,
                    &format!("In {} of step {}", side.label(), node.number),
                    &mut targets,
                );
            }
        }
        targets
    }

    /// The drop targets of one list: above each of its boxes and under the
    /// last. They follow a box a person moved, so "before this step" stays
    /// directly above that step wherever it is. `when_empty` is what the one
    /// target of a list with no steps is called.
    fn targets_in(
        &self,
        sequence: &SequenceRef,
        list: &[usize],
        middle: i32,
        top: i32,
        when_empty: &str,
        targets: &mut Vec<DropTarget>,
    ) {
        let gap_at = |x: i32, y: i32| FlowRect {
            x: x - FLOW_BOX_WIDTH / 2,
            y,
            width: FLOW_BOX_WIDTH,
            height: ROW_GAP,
        };
        let number = |node: usize| self.tree.nodes[node].number;
        let Some(&last) = list.last() else {
            targets.push(DropTarget {
                slot: Slot::new(sequence.clone(), 0),
                name: when_empty.to_owned(),
                rect: FlowRect {
                    x: middle - FLOW_BOX_WIDTH / 2,
                    y: top + ROW_GAP,
                    width: FLOW_BOX_WIDTH,
                    height: FLOW_BOX_HEIGHT,
                },
                empty_list: true,
            });
            return;
        };
        for (index, &node) in list.iter().enumerate() {
            let above = self.rect(node).top_middle();
            targets.push(DropTarget {
                slot: Slot::new(sequence.clone(), index),
                name: format!("Before step {}", number(node)),
                rect: gap_at(above.x, above.y - ROW_GAP),
                empty_list: false,
            });
        }
        let (_, under) = self.way_out(last);
        targets.push(DropTarget {
            slot: Slot::new(sequence.clone(), list.len()),
            name: format!("After step {}", number(last)),
            rect: gap_at(under.x, under.y),
            empty_list: false,
        });
    }
}

/// A line from `from` down to `to` that only runs straight across and straight
/// down, for when a person has put a box anywhere at all.
fn elbow(from: FlowPoint, to: FlowPoint) -> Vec<FlowPoint> {
    if from.x == to.x && to.y >= from.y {
        return vec![from, to];
    }
    if to.y - from.y >= 2 * TURN {
        let turn = from.y + (to.y - from.y) / 2;
        return vec![
            from,
            FlowPoint { x: from.x, y: turn },
            FlowPoint { x: to.x, y: turn },
            to,
        ];
    }
    // The next box is level with this one or above it: leave downwards, go
    // round the side, and still arrive from above.
    let side = if from.x == to.x {
        from.x + FLOW_BOX_WIDTH
    } else {
        from.x + (to.x - from.x) / 2
    };
    vec![
        from,
        FlowPoint {
            x: from.x,
            y: from.y + TURN,
        },
        FlowPoint {
            x: side,
            y: from.y + TURN,
        },
        FlowPoint {
            x: side,
            y: to.y - TURN,
        },
        FlowPoint {
            x: to.x,
            y: to.y - TURN,
        },
        to,
    ]
}

/// A run of points with only its ends and its turns left: no point twice, and
/// none in the middle of a straight piece.
fn corners(points: Vec<FlowPoint>) -> Vec<FlowPoint> {
    let mut kept: Vec<FlowPoint> = Vec::with_capacity(points.len());
    for point in points {
        while let [.., before, last] = kept.as_slice() {
            let across = before.y == last.y && last.y == point.y;
            let down = before.x == last.x && last.x == point.x;
            if across || down {
                kept.pop();
            } else {
                break;
            }
        }
        if kept.last() != Some(&point) {
            kept.push(point);
        }
    }
    kept
}

/// The smallest rectangle round everything it is shown.
struct Bounds(FlowRect);

impl Bounds {
    const fn around(rect: FlowRect) -> Self {
        Self(rect)
    }

    fn rect(&mut self, rect: FlowRect) {
        self.stretch(rect.x, rect.y, rect.right(), rect.bottom());
    }

    fn points(&mut self, points: &[FlowPoint]) {
        for point in points {
            self.stretch(point.x, point.y, point.x, point.y);
        }
    }

    fn stretch(&mut self, left: i32, top: i32, right: i32, bottom: i32) {
        let right = right.max(self.0.right());
        let bottom = bottom.max(self.0.bottom());
        self.0.x = self.0.x.min(left);
        self.0.y = self.0.y.min(top);
        self.0.width = right - self.0.x;
        self.0.height = bottom - self.0.y;
    }
}

#[cfg(test)]
mod tests;
