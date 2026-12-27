//! The same picture in one column, for a pane too narrow to draw the two lists
//! of an **If** side by side.
//!
//! Every step is one box under another, in the order of the step list, and as
//! wide as the column. The steps under an **If** are set in from it, each list
//! under its own heading: first **Then**, below that **Otherwise**. A line runs
//! down beside them from the **If** to where the workflow goes on, with a turn
//! into each list. No line leads out of a list, because on its way down it
//! would pass the other one and seem to lead into it: the words, and how far a
//! step is set in, say where a list ends.
//!
//! It has the same boxes, words and gaps as the wide picture, and the gaps come
//! in the same order. Places a person gave to boxes are for the wide picture:
//! they are left as they are and not used here. There is no undo lane, for
//! which there is no room.

use super::{
    Bounds, BoxKind, Care, DropTarget, FLOW_BOX_HEIGHT, FlowBox, FlowColumn, FlowJoin, FlowLine,
    FlowPoint, FlowRect, FlowScene, FlowTail, LABEL_HEIGHT, LABEL_WIDTH, LineEnd, Neighbours,
    ROW_GAP, SequenceRef, Side, Slot, Tree, Words, corners, kind_of,
};

/// The narrowest column. Steps nested as deep as Sovra accepts still have a
/// box in it that holds their number and their kind.
pub(super) const LEAST_WIDTH: i32 = 18;
/// The narrowest box in a column.
const LEAST_BOX: i32 = 8;
/// How far the steps of a list are set in from their **If**, where there is
/// room for it, and where there is not.
const SET_IN: i32 = 4;
const SET_IN_LEAST: i32 = 2;
/// From the bottom of an **If** to the heading of its first list.
const HEAD: i32 = 2;

/// Where one step is, with everything under it.
#[derive(Clone, Copy, Default)]
struct Spot {
    x: i32,
    y: i32,
    height: i32,
}

/// One list of steps: the workflow's own, or one of the two of an **If**.
struct List<'a> {
    sequence: SequenceRef,
    steps: &'a [usize],
    x: i32,
    /// Where its first gap starts.
    top: i32,
    when_empty: String,
}

struct Column<'a> {
    tree: &'a Tree<'a>,
    width: i32,
    set_in: i32,
    spots: Vec<Spot>,
}

/// The picture of the workflow in one column `width` units wide.
pub(super) fn draw(tree: &Tree<'_>, cares: &[Care], words: Words, width: i32) -> FlowScene {
    Column::place(tree, width).scene(cares, words)
}

fn list_height(spots: &[Spot], list: &[usize]) -> i32 {
    if list.is_empty() {
        // Room for one box, so there is somewhere to put the first step.
        return ROW_GAP + FLOW_BOX_HEIGHT + ROW_GAP;
    }
    list.iter().fold(ROW_GAP, |height, &node| {
        height + spots[node].height + ROW_GAP
    })
}

impl<'a> Column<'a> {
    fn place(tree: &'a Tree<'a>, width: i32) -> Self {
        // Even, so that the middle of everything is a whole unit.
        let width = width.max(LEAST_WIDTH) / 2 * 2;
        let depth_of = |mut node: usize| {
            let mut depth = 0;
            while let Some((parent, _)) = tree.nodes[node].parent {
                depth += 1;
                node = parent;
            }
            depth
        };
        let depths: Vec<i32> = (0..tree.nodes.len()).map(depth_of).collect();
        // An empty list of the innermost **If** is one further in than it.
        let deepest = depths
            .iter()
            .zip(&tree.nodes)
            .map(|(depth, node)| depth + i32::from(node.open))
            .max()
            .unwrap_or(0);
        let set_in = if width - deepest * SET_IN >= LEAST_BOX * 2 {
            SET_IN
        } else {
            SET_IN_LEAST
        };

        // Heights from the innermost steps outwards: a step's inner steps all
        // come after it, so going backwards meets them first.
        let mut spots = vec![Spot::default(); tree.nodes.len()];
        for (index, node) in tree.nodes.iter().enumerate().rev() {
            spots[index].height = if node.open {
                FLOW_BOX_HEIGHT
                    + HEAD
                    + LABEL_HEIGHT
                    + list_height(&spots, &node.then)
                    + LABEL_HEIGHT
                    + list_height(&spots, &node.otherwise)
            } else {
                FLOW_BOX_HEIGHT
            };
        }
        let mut column = Self {
            tree,
            width,
            set_in,
            spots,
        };
        // Places from the outermost steps inwards.
        column.place_list(&tree.top, 0, FLOW_BOX_HEIGHT);
        for (index, node) in tree.nodes.iter().enumerate() {
            if node.open {
                for side in Side::BOTH {
                    let (x, heading) = column.heading(index, side);
                    column.place_list(tree.list(index, side), x, heading + LABEL_HEIGHT);
                }
            }
        }
        column
    }

    fn place_list(&mut self, list: &[usize], x: i32, top: i32) {
        let mut y = top + ROW_GAP;
        for &node in list {
            self.spots[node].x = x;
            self.spots[node].y = y;
            y += self.spots[node].height + ROW_GAP;
        }
    }

    /// Where the heading of one list of an open **If** starts: how far in, and
    /// how far down.
    fn heading(&self, node: usize, side: Side) -> (i32, i32) {
        let spot = self.spots[node];
        // Never so far in that nothing is left of a box.
        let x = (spot.x + self.set_in).min(self.width - LEAST_BOX);
        let first = spot.y + FLOW_BOX_HEIGHT + HEAD;
        let y = match side {
            Side::Then => first,
            Side::Otherwise => {
                first + LABEL_HEIGHT + list_height(&self.spots, &self.tree.nodes[node].then)
            }
        };
        (x, y)
    }

    fn rect(&self, x: i32, y: i32, height: i32) -> FlowRect {
        FlowRect {
            x,
            y,
            width: self.width - x,
            height,
        }
    }

    fn of(&self, node: usize) -> FlowRect {
        let spot = self.spots[node];
        self.rect(spot.x, spot.y, FLOW_BOX_HEIGHT)
    }

    /// The line beside the lists of an **If** runs down here.
    fn rail(&self, node: usize) -> i32 {
        self.spots[node].x + self.set_in / 2
    }

    /// Where the workflow goes on after a step: under its box, or at the end of
    /// the line beside its lists.
    fn way_out(&self, node: usize) -> FlowPoint {
        let spot = self.spots[node];
        if self.tree.nodes[node].open {
            FlowPoint {
                x: self.rail(node),
                y: spot.y + spot.height,
            }
        } else {
            self.of(node).bottom_middle()
        }
    }

    fn lists(&self) -> Vec<List<'a>> {
        let tree = self.tree;
        let mut lists = vec![List {
            sequence: SequenceRef::Top,
            steps: &tree.top,
            x: 0,
            top: FLOW_BOX_HEIGHT,
            when_empty: "The first step".to_owned(),
        }];
        for (index, node) in tree.nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            for side in Side::BOTH {
                let (x, heading) = self.heading(index, side);
                lists.push(List {
                    sequence: side.sequence(node.step.id()),
                    steps: tree.list(index, side),
                    x,
                    top: heading + LABEL_HEIGHT,
                    when_empty: format!("In {} of step {}", side.label(), node.number),
                });
            }
        }
        lists
    }

    fn drop_targets(&self, lists: &[List<'_>]) -> Vec<DropTarget> {
        let number = |node: usize| self.tree.nodes[node].number;
        let mut targets = Vec::new();
        for list in lists {
            let Some(&last) = list.steps.last() else {
                targets.push(DropTarget {
                    slot: Slot::new(list.sequence.clone(), 0),
                    name: list.when_empty.clone(),
                    rect: self.rect(list.x, list.top + ROW_GAP, FLOW_BOX_HEIGHT),
                    empty_list: true,
                });
                continue;
            };
            for (at, &node) in list.steps.iter().enumerate() {
                targets.push(DropTarget {
                    slot: Slot::new(list.sequence.clone(), at),
                    name: format!("Before step {}", number(node)),
                    rect: self.rect(list.x, self.spots[node].y - ROW_GAP, ROW_GAP),
                    empty_list: false,
                });
            }
            let end = self.spots[last];
            targets.push(DropTarget {
                slot: Slot::new(list.sequence.clone(), list.steps.len()),
                name: format!("After step {}", number(last)),
                rect: self.rect(list.x, end.y + end.height, ROW_GAP),
                empty_list: false,
            });
        }
        targets
    }

    fn boxes(&self, cares: &[Care], words: Words) -> Vec<FlowBox> {
        let tree = self.tree;
        let count = tree.nodes.len();
        let mut boxes = Vec::with_capacity(count + 1);
        boxes.push(FlowBox {
            step: None,
            kind: BoxKind::When,
            number: None,
            slot: None,
            sentence: words.when,
            app: None,
            marks: Vec::new(),
            rect: self.rect(0, 0, FLOW_BOX_HEIGHT),
            tidy: FlowPoint { x: 0, y: 0 },
            neighbours: Neighbours {
                next: (count > 0).then_some(1),
                ..Neighbours::default()
            },
        });
        let said = words.steps.into_iter().zip(words.apps);
        for (index, (node, (sentence, app))) in tree.nodes.iter().zip(said).enumerate() {
            let rect = self.of(index);
            boxes.push(FlowBox {
                step: Some(node.step.id().clone()),
                kind: kind_of(node.step),
                number: Some(node.number.to_owned()),
                slot: Some(node.slot(tree)),
                sentence,
                app,
                marks: cares[index].marks.clone(),
                rect,
                tidy: FlowPoint {
                    x: rect.x,
                    y: rect.y,
                },
                // Nothing is beside anything here.
                neighbours: Neighbours {
                    previous: Some(index),
                    next: (index + 1 < count).then_some(index + 2),
                    ..Neighbours::default()
                },
            });
        }
        boxes
    }

    fn lines(&self, joins: &[FlowJoin], join_of: &[Option<usize>]) -> Vec<FlowLine> {
        let tree = self.tree;
        let out = |node: usize| join_of[node].map_or(LineEnd::Box(node + 1), LineEnd::Join);
        let mut lines = Vec::new();
        let chain = |list: &[usize], lines: &mut Vec<FlowLine>| {
            for pair in list.windows(2) {
                lines.push(FlowLine {
                    from: out(pair[0]),
                    to: LineEnd::Box(pair[1] + 1),
                    enters: None,
                    points: down_into(self.way_out(pair[0]), self.of(pair[1])),
                });
            }
        };
        if let Some(&first) = tree.top.first() {
            lines.push(FlowLine {
                from: LineEnd::Box(0),
                to: LineEnd::Box(first + 1),
                enters: None,
                points: vec![
                    self.rect(0, 0, FLOW_BOX_HEIGHT).bottom_middle(),
                    self.of(first).top_middle(),
                ],
            });
        }
        chain(&tree.top, &mut lines);
        for (index, node) in tree.nodes.iter().enumerate() {
            let Some(join) = join_of[index] else {
                continue;
            };
            let start = FlowPoint {
                x: self.rail(index),
                y: self.of(index).bottom(),
            };
            for side in Side::BOTH {
                let (x, heading) = self.heading(index, side);
                let level = heading + LABEL_HEIGHT / 2;
                let list = tree.list(index, side);
                let (to, end) = match list.first() {
                    Some(&first) => (LineEnd::Box(first + 1), self.of(first).top_middle()),
                    // Nothing in this list: the line ends at the room for its
                    // first step.
                    None => (
                        LineEnd::Join(join),
                        self.rect(x, heading + LABEL_HEIGHT + ROW_GAP, FLOW_BOX_HEIGHT)
                            .top_middle(),
                    ),
                };
                lines.push(FlowLine {
                    from: LineEnd::Box(index + 1),
                    to,
                    enters: Some(side.sequence(node.step.id())),
                    points: corners(vec![
                        start,
                        FlowPoint {
                            x: start.x,
                            y: level,
                        },
                        FlowPoint { x: end.x, y: level },
                        end,
                    ]),
                });
                chain(list, &mut lines);
            }
            // Past both lists, to where the workflow goes on.
            lines.push(FlowLine {
                from: LineEnd::Box(index + 1),
                to: LineEnd::Join(join),
                enters: None,
                points: vec![start, joins[join].at],
            });
        }
        lines
    }

    fn scene(self, cares: &[Care], words: Words) -> FlowScene {
        let tree = self.tree;
        let mut join_of = vec![None; tree.nodes.len()];
        let mut joins = Vec::new();
        let mut columns = Vec::new();
        for (index, node) in tree.nodes.iter().enumerate() {
            if !node.open {
                continue;
            }
            join_of[index] = Some(joins.len());
            joins.push(FlowJoin {
                of: node.step.id().clone(),
                at: self.way_out(index),
            });
            for side in Side::BOTH {
                let (x, y) = self.heading(index, side);
                let rect = self.rect(
                    x,
                    y,
                    LABEL_HEIGHT + list_height(&self.spots, tree.list(index, side)),
                );
                let width = LABEL_WIDTH.min(rect.width);
                columns.push(FlowColumn {
                    sequence: side.sequence(node.step.id()),
                    label: side.label().to_owned(),
                    heading: FlowRect {
                        x: rect.x + (rect.width - width) / 2,
                        y,
                        width,
                        height: LABEL_HEIGHT,
                    },
                    rect,
                });
            }
        }
        let lists = self.lists();
        let drop_targets = self.drop_targets(&lists);
        let lines = self.lines(&joins, &join_of);
        let boxes = self.boxes(cares, words);
        let tail = if let Some(&last) = tree.top.last() {
            let start = self.way_out(last);
            let turn = start.y + ROW_GAP / 2;
            FlowTail {
                from: join_of[last].map_or(LineEnd::Box(last + 1), LineEnd::Join),
                points: corners(vec![
                    start,
                    FlowPoint {
                        x: start.x,
                        y: turn,
                    },
                    FlowPoint {
                        x: self.width / 2,
                        y: turn,
                    },
                ]),
            }
        } else {
            let start = boxes[0].rect.bottom_middle();
            FlowTail {
                from: LineEnd::Box(0),
                points: vec![
                    start,
                    FlowPoint {
                        x: start.x,
                        y: start.y + ROW_GAP,
                    },
                ],
            }
        };
        // Everything is inside the column, and the last gap is its end.
        let mut bounds = Bounds::around(boxes[0].rect);
        for target in &drop_targets {
            bounds.rect(target.rect);
        }
        for one in &boxes {
            bounds.rect(one.rect);
        }
        FlowScene {
            bounds: bounds.0,
            steps_bounds: bounds.0,
            boxes,
            columns,
            joins,
            lines,
            tail,
            undo_lane: None,
            drop_targets,
            coming: None,
            one_column: true,
            not_shown: 0,
        }
    }
}

/// The line from where the workflow goes on to the box under it.
fn down_into(from: FlowPoint, to: FlowRect) -> Vec<FlowPoint> {
    let end = to.top_middle();
    let turn = from.y + ROW_GAP / 2;
    corners(vec![
        from,
        FlowPoint { x: from.x, y: turn },
        FlowPoint { x: end.x, y: turn },
        end,
    ])
}
