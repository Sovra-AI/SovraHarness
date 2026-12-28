mod column;
mod places;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use super::*;
use crate::workflows::definition::{
    Comparison, Input, Limits, MAX_DEPTH, MAX_READ_DEPTH, MAX_STEPS, Place, Reference, Value,
    WaitFor, WaitStep,
};
use crate::workflows::effects::UndoSource;
use crate::workflows::summary::sentences;
use crate::workflows::testing::{self, catalogue, invoices, morning, one_step};
use crate::workflows::{FindingKind, check};

fn scene(definition: &Definition) -> FlowScene {
    layout(definition, &catalogue(), &LocalZone::utc())
}

fn saved(scene: &FlowScene) -> String {
    serde_json::to_string(scene).unwrap()
}

// ---------------------------------------------------------------------------
// Building workflows
// ---------------------------------------------------------------------------

fn named(mut step: Step, id: &str) -> Step {
    let id = StepId::from(id);
    match &mut step {
        Step::Do(step) => step.id = id,
        Step::AskMeFirst(step) => step.id = id,
        Step::If(step) => step.id = id,
        Step::Wait(step) => step.id = id,
        Step::Stop(step) => step.id = id,
    }
    step
}

/// A **Do** step called `id` built on `action`.
fn act(id: &str, action: &str) -> Step {
    named(testing::only_step(action), id)
}

fn branch(id: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from(id),
        left: Reference::new("nowhere", []),
        test: Comparison::IsEmpty,
        then,
        otherwise,
    })
}

fn workflow(steps: Vec<Step>) -> Definition {
    Definition {
        steps,
        ..one_step("weather.today")
    }
}

fn with_place(mut definition: Definition, id: &str, x: i32, y: i32) -> Definition {
    definition
        .editor
        .places
        .insert(StepId::from(id), Place { x, y });
    definition
}

/// Numbers that look random and are the same on every run.
struct Seeded(u64);

impl Seeded {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.draw() % u64::try_from(limit).unwrap()).unwrap()
    }
}

/// A workflow of `total` steps with at least one step inside `deepest` **If**
/// steps, and the rest put wherever `seed` says: uneven, with empty columns,
/// and with steps that can and cannot be put back on both sides.
fn grown(seed: u64, total: usize, deepest: usize) -> Definition {
    /// The lists of steps being filled, each with how many **If** steps are
    /// around it, and for every step the two lists it holds when it is an **If**.
    struct Draft {
        lists: Vec<(Vec<usize>, usize)>,
        steps: Vec<Option<[usize; 2]>>,
    }

    impl Draft {
        fn add(&mut self, list: usize, at: usize, is_if: bool) -> Option<[usize; 2]> {
            let inner = is_if.then(|| {
                let depth = self.lists[list].1 + 1;
                self.lists.push((Vec::new(), depth));
                self.lists.push((Vec::new(), depth));
                [self.lists.len() - 2, self.lists.len() - 1]
            });
            self.lists[list].0.insert(at, self.steps.len());
            self.steps.push(inner);
            inner
        }

        fn build(&self, list: usize, rng: &mut Seeded) -> Vec<Step> {
            const ACTIONS: [&str; 9] = [
                "mail.newest_invoice",
                "notify.show",
                "mail.move",
                "message.send",
                "weather.today",
                "files.move",
                "mystery.tool",
                "nobody.knows",
                "mail.move",
            ];
            self.lists[list]
                .0
                .iter()
                .map(|&step| {
                    let id = format!("s{step}");
                    match self.steps[step] {
                        Some([then, otherwise]) => {
                            branch(&id, self.build(then, rng), self.build(otherwise, rng))
                        }
                        None => match rng.below(ACTIONS.len() + 3) {
                            0 | 1 => named(testing::approval("ask"), &id),
                            2 => Step::Wait(WaitStep {
                                id: StepId::new(id),
                                wait: WaitFor::Duration { ms: 60_000 },
                            }),
                            pick => act(&id, ACTIONS[pick - 3]),
                        },
                    }
                })
                .collect()
        }
    }

    let mut rng = Seeded(seed);
    let mut draft = Draft {
        lists: vec![(Vec::new(), 0)],
        steps: Vec::new(),
    };
    let mut list = 0;
    for _ in 0..deepest.min(total.saturating_sub(1)) {
        let inner = draft.add(list, 0, true).unwrap();
        list = inner[rng.below(2)];
    }
    if total > 0 {
        draft.add(list, 0, false);
    }
    while draft.steps.len() < total {
        let list = rng.below(draft.lists.len());
        let (steps, depth) = &draft.lists[list];
        let at = rng.below(steps.len() + 1);
        let is_if = *depth < MAX_DEPTH && rng.below(4) == 0;
        draft.add(list, at, is_if);
    }
    workflow(draft.build(0, &mut rng))
}

/// The largest workflow Sovra allows: as many steps and as deep as the checker
/// lets through.
fn largest(seed: u64) -> Definition {
    let definition = grown(seed, usize::try_from(MAX_STEPS).unwrap(), MAX_DEPTH);
    let rows = definition.outline();
    assert_eq!(rows.len(), usize::try_from(MAX_STEPS).unwrap());
    assert_eq!(rows.iter().map(|row| row.depth).max(), Some(MAX_DEPTH));
    let report = check(&definition, &catalogue());
    assert!(
        !report.findings.iter().any(|finding| matches!(
            finding.kind,
            FindingKind::TooManySteps | FindingKind::TooDeep
        )),
        "the generated workflow must be one Sovra allows"
    );
    definition
}

// ---------------------------------------------------------------------------
// Looking at a scene
// ---------------------------------------------------------------------------

fn overlap(a: FlowRect, b: FlowRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn inside(inner: FlowRect, outer: FlowRect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

/// Whether a straight piece of line passes through the inside of a rectangle.
/// Touching its edge does not count: a line ends on the edge of its own box.
fn crosses(from: FlowPoint, to: FlowPoint, rect: FlowRect) -> bool {
    let (left, right) = (from.x.min(to.x), from.x.max(to.x));
    let (top, bottom) = (from.y.min(to.y), from.y.max(to.y));
    left < rect.right() && right > rect.x && top < rect.bottom() && bottom > rect.y
}

fn right_angled(points: &[FlowPoint]) -> bool {
    points.len() >= 2
        && points
            .windows(2)
            .all(|pair| (pair[0].x == pair[1].x) != (pair[0].y == pair[1].y))
}

/// Every run of points in the scene, with words for a failure message.
fn runs(scene: &FlowScene) -> Vec<(String, &[FlowPoint])> {
    let mut runs: Vec<(String, &[FlowPoint])> = scene
        .lines
        .iter()
        .map(|line| {
            (
                format!("the line {:?} to {:?}", line.from, line.to),
                line.points.as_slice(),
            )
        })
        .collect();
    for item in scene.undo_lane.iter().flat_map(|lane| &lane.items) {
        runs.push((format!("the undo line of {}", item.step), &item.line));
    }
    runs
}

/// What holds for every picture nobody has moved a box in.
fn assert_tidy(scene: &FlowScene) {
    for (index, one) in scene.boxes.iter().enumerate() {
        assert!(!one.is_moved());
        for other in &scene.boxes[index + 1..] {
            assert!(
                !overlap(one.rect, other.rect),
                "{:?} and {:?} overlap",
                one.step,
                other.step
            );
        }
    }
    for (name, points) in runs(scene) {
        assert!(right_angled(points), "{name} is not right-angled");
        for pair in points.windows(2) {
            for one in &scene.boxes {
                assert!(
                    !crosses(pair[0], pair[1], one.rect),
                    "{name} passes through {:?}",
                    one.step
                );
            }
        }
    }
    let items: Vec<&UndoItem> = scene
        .undo_lane
        .iter()
        .flat_map(|lane| &lane.items)
        .collect();
    for (index, item) in items.iter().enumerate() {
        assert!(scene.boxes.iter().all(|one| !overlap(one.rect, item.rect)));
        assert!(
            items[index + 1..]
                .iter()
                .all(|other| !overlap(item.rect, other.rect))
        );
        for (name, points) in runs(scene) {
            for pair in points.windows(2) {
                assert!(
                    !crosses(pair[0], pair[1], item.rect),
                    "{name} passes through the undo item of {}",
                    item.step
                );
            }
        }
    }
    for (index, column) in scene.columns.iter().enumerate() {
        for other in &scene.columns[index + 1..] {
            assert!(
                !overlap(column.rect, other.rect)
                    || inside(column.rect, other.rect)
                    || inside(other.rect, column.rect),
                "{:?} and {:?} overlap",
                column.sequence,
                other.sequence
            );
        }
    }
    for (index, target) in scene.drop_targets.iter().enumerate() {
        assert!(
            scene
                .boxes
                .iter()
                .all(|one| !overlap(one.rect, target.rect))
        );
        assert!(
            scene.drop_targets[index + 1..]
                .iter()
                .all(|other| !overlap(target.rect, other.rect)),
            "the drop target {:?} overlaps another",
            target.slot
        );
    }
    assert_bounds(scene);
}

fn assert_bounds(scene: &FlowScene) {
    let mut rects: Vec<FlowRect> = scene.boxes.iter().map(|one| one.rect).collect();
    rects.extend(
        scene
            .columns
            .iter()
            .flat_map(|column| [column.rect, column.heading]),
    );
    rects.extend(scene.drop_targets.iter().map(|target| target.rect));
    let mut points: Vec<FlowPoint> = scene.joins.iter().map(|join| join.at).collect();
    points.extend(
        scene
            .lines
            .iter()
            .flat_map(|line| line.points.iter().copied()),
    );
    points.extend(scene.tail.points.iter().copied());
    let around = |rects: &[FlowRect], points: &[FlowPoint]| {
        let mut all = rects.to_vec();
        all.extend(points.iter().map(|point| FlowRect {
            x: point.x,
            y: point.y,
            width: 0,
            height: 0,
        }));
        let left = all.iter().map(|rect| rect.x).min().unwrap();
        let top = all.iter().map(|rect| rect.y).min().unwrap();
        let right = all.iter().map(|rect| rect.right()).max().unwrap();
        let bottom = all.iter().map(|rect| rect.bottom()).max().unwrap();
        FlowRect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    };
    // The steps alone come first: everything but the undo lane and the
    // lines to it.
    assert_eq!(
        scene.steps_bounds,
        around(&rects, &points),
        "the bounds of the steps are the smallest rectangle round the steps"
    );
    assert!(inside(scene.steps_bounds, scene.bounds));
    match &scene.undo_lane {
        Some(lane) => {
            rects.push(lane.rect);
            for item in &lane.items {
                rects.push(item.rect);
                points.extend(item.line.iter().copied());
            }
        }
        None => assert_eq!(scene.steps_bounds, scene.bounds),
    }
    assert_eq!(
        scene.bounds,
        around(&rects, &points),
        "the bounds are the smallest rectangle round everything"
    );
}

#[test]
fn the_last_gap_hangs_from_the_last_step_and_the_steps_have_bounds_of_their_own() {
    for definition in many() {
        let scene = scene(&definition);
        assert_bounds(&scene);
        let count = definition.steps.len();
        let last_gap = scene
            .drop_targets
            .iter()
            .find(|target| target.slot == Slot::new(SequenceRef::Top, count))
            .expect("the workflow's own list ends in a gap");
        // One short line, straight down, from under the last box of the
        // workflow's own list into that gap.
        let [start, end] = scene.tail.points.as_slice() else {
            panic!("the tail is one straight piece: {:?}", scene.tail.points);
        };
        assert_eq!(start.x, end.x);
        assert!(end.y > start.y, "{:?}", scene.tail);
        assert!(last_gap.rect.contains(end.x, end.y), "{:?}", scene.tail);
        match definition.steps.last() {
            // No steps yet: from the When to the top of the room kept for
            // the first one.
            None => {
                assert_eq!(scene.tail.from, LineEnd::Box(0));
                assert_eq!(*start, scene.boxes[0].rect.bottom_middle());
                assert!(last_gap.empty_list);
                assert_eq!(end.y, last_gap.rect.y);
            }
            Some(last) => {
                let (at, one) = box_of(&scene, last.id().as_str());
                let joined = scene.joins.iter().position(|join| &join.of == last.id());
                // An If ends where its columns meet again, any other step
                // under its own box.
                let (from, under) = joined
                    .map_or((LineEnd::Box(at), one.rect.bottom_middle()), |join| {
                        (LineEnd::Join(join), scene.joins[join].at)
                    });
                assert_eq!(scene.tail.from, from);
                assert_eq!(*start, under);
                // Into the middle of the gap, where its plus is.
                assert_eq!((end.x, end.y), middle(last_gap.rect));
            }
        }
        // The tail crosses no box.
        for one in &scene.boxes {
            assert!(!crosses(*start, *end, one.rect), "{:?}", scene.tail);
        }
    }
    // With an undo lane, the steps' own bounds stop short of it.
    let with_lane = scene(&invoices());
    let lane = with_lane
        .undo_lane
        .as_ref()
        .expect("a step can be put back");
    assert!(with_lane.steps_bounds.right() <= lane.rect.x);
    assert!(with_lane.bounds.right() >= lane.rect.right());
    assert_eq!(
        with_lane.steps_bounds,
        FlowRect {
            x: 0,
            y: 0,
            width: 56,
            height: 70
        }
    );
    // The tail follows a box a person moved, as the gap under it does.
    let moved = scene(&with_place(invoices(), "file", 80, 100));
    assert_eq!(
        moved.tail.points,
        [FlowPoint { x: 92, y: 108 }, FlowPoint { x: 92, y: 110 }]
    );
    assert_bounds(&moved);
}

/// Every gap the workflow has, read from the definition and not the picture.
fn slots_of(definition: &Definition) -> Vec<Slot> {
    let mut sequences = vec![SequenceRef::Top];
    for row in definition.outline() {
        if let Step::If(inner) = row.step {
            sequences.push(SequenceRef::Then {
                of: inner.id.clone(),
            });
            sequences.push(SequenceRef::Otherwise {
                of: inner.id.clone(),
            });
        }
    }
    let mut slots: Vec<Slot> = sequences
        .into_iter()
        .flat_map(|sequence| {
            let count = definition.sequence(&sequence).unwrap().len();
            (0..=count).map(move |index| Slot::new(sequence.clone(), index))
        })
        .collect();
    slots.sort();
    slots
}

fn slots_in(scene: &FlowScene) -> Vec<Slot> {
    let mut slots: Vec<Slot> = scene
        .drop_targets
        .iter()
        .map(|target| target.slot.clone())
        .collect();
    slots.sort();
    slots
}

fn box_of<'s>(scene: &'s FlowScene, id: &str) -> (usize, &'s FlowBox) {
    scene
        .boxes
        .iter()
        .enumerate()
        .find(|(_, one)| one.step.as_ref().is_some_and(|step| step.as_str() == id))
        .unwrap_or_else(|| panic!("no box for {id}"))
}

fn target_of(scene: &FlowScene, slot: &Slot) -> FlowRect {
    scene
        .drop_targets
        .iter()
        .find(|target| &target.slot == slot)
        .unwrap_or_else(|| panic!("no drop target for {slot:?}"))
        .rect
}

fn middle(rect: FlowRect) -> (i32, i32) {
    (rect.x + rect.width / 2, rect.y + rect.height / 2)
}

// ---------------------------------------------------------------------------
// A scene as text, for the snapshots
// ---------------------------------------------------------------------------

/// A scene drawn with letters, two grid units to a letter each way.
struct Canvas {
    cells: Vec<Vec<char>>,
    left: i32,
    top: i32,
}

impl Canvas {
    fn new(bounds: FlowRect) -> Self {
        let columns = usize::try_from(bounds.width / 2 + 1).unwrap();
        let rows = usize::try_from(bounds.height / 2 + 1).unwrap();
        Self {
            cells: vec![vec![' '; columns]; rows],
            left: bounds.x,
            top: bounds.y,
        }
    }

    fn column(&self, x: i32) -> usize {
        usize::try_from((x - self.left).div_euclid(2)).unwrap()
    }

    fn row(&self, y: i32) -> usize {
        usize::try_from((y - self.top).div_euclid(2)).unwrap()
    }

    fn path(&mut self, points: &[FlowPoint], across: char, down: char, corner: char) {
        for pair in points.windows(2) {
            let columns =
                self.column(pair[0].x.min(pair[1].x))..=self.column(pair[0].x.max(pair[1].x));
            let rows = self.row(pair[0].y.min(pair[1].y))..=self.row(pair[0].y.max(pair[1].y));
            let mark = if pair[0].y == pair[1].y { across } else { down };
            for row in rows {
                for column in columns.clone() {
                    self.cells[row][column] = mark;
                }
            }
        }
        for point in &points[1..points.len() - 1] {
            let (row, column) = (self.row(point.y), self.column(point.x));
            self.cells[row][column] = corner;
        }
    }

    fn words(&mut self, row: usize, column: usize, room: usize, words: &str) {
        for (offset, letter) in words.chars().take(room).enumerate() {
            self.cells[row][column + offset] = letter;
        }
    }

    fn frame(&mut self, rect: FlowRect, edges: [char; 3], lines: &[String]) {
        let [corner, across, down] = edges;
        let (left, right) = (self.column(rect.x), self.column(rect.right()));
        let (top, bottom) = (self.row(rect.y), self.row(rect.bottom()));
        for row in top..=bottom {
            for column in left..=right {
                let on_row = row == top || row == bottom;
                let on_column = column == left || column == right;
                self.cells[row][column] = match (on_row, on_column) {
                    (true, true) => corner,
                    (true, false) => across,
                    (false, true) => down,
                    (false, false) => ' ',
                };
            }
        }
        for (offset, line) in lines.iter().enumerate() {
            self.words(top + 1 + offset, left + 1, right - left - 1, line);
        }
    }

    fn text(&self) -> String {
        let rows: Vec<String> = self
            .cells
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect();
        rows.join("\n").trim_end().to_owned()
    }
}

fn sequence_words(sequence: &SequenceRef) -> String {
    match sequence {
        SequenceRef::Top => "top".to_owned(),
        SequenceRef::Then { of } => format!("then of {of}"),
        SequenceRef::Otherwise { of } => format!("otherwise of {of}"),
    }
}

fn end_words(end: LineEnd) -> String {
    match end {
        LineEnd::Box(at) => format!("box {at}"),
        LineEnd::Join(at) => format!("join {at}"),
    }
}

fn point_words(points: &[FlowPoint]) -> String {
    let points: Vec<String> = points
        .iter()
        .map(|point| format!("({},{})", point.x, point.y))
        .collect();
    points.join(" ")
}

fn rect_words(rect: FlowRect) -> String {
    format!("({},{}) {}x{}", rect.x, rect.y, rect.width, rect.height)
}

/// The scene as a drawing, then as a list of everything in it.
fn described(scene: &FlowScene) -> String {
    let mut canvas = Canvas::new(scene.bounds);
    for line in &scene.lines {
        canvas.path(&line.points, '-', '|', '+');
    }
    canvas.path(&scene.tail.points, '-', '|', '+');
    for item in scene.undo_lane.iter().flat_map(|lane| &lane.items) {
        canvas.path(&item.line, '.', ':', '.');
    }
    for join in &scene.joins {
        let (row, column) = (canvas.row(join.at.y), canvas.column(join.at.x));
        canvas.cells[row][column] = 'o';
    }
    for target in &scene.drop_targets {
        if target.empty_list {
            canvas.frame(target.rect, ['.', '.', ':'], &["drop here".to_owned()]);
        } else {
            let (x, y) = middle(target.rect);
            let (row, column) = (canvas.row(y), canvas.column(x));
            canvas.cells[row][column] = '*';
        }
    }
    for column in &scene.columns {
        let row = canvas.row(column.heading.y);
        let start = canvas.column(column.heading.x);
        let room = canvas.column(column.heading.right()) - start;
        let start = start + room.saturating_sub(column.label.len()) / 2;
        canvas.words(row, start, room, &column.label);
    }
    for one in &scene.boxes {
        let name = one.step.as_ref().map(ToString::to_string);
        let title = match &one.number {
            Some(number) => format!("{number} {}", one.kind.words()),
            None => one.kind.words().to_owned(),
        };
        canvas.frame(
            one.rect,
            ['+', '-', '|'],
            &[title, name.unwrap_or_default()],
        );
    }
    for item in scene.undo_lane.iter().flat_map(|lane| &lane.items) {
        let number = scene.boxes[item.beside].number.clone().unwrap_or_default();
        canvas.frame(item.rect, ['+', '-', '|'], &[format!("undo {number}")]);
    }

    let mut text = canvas.text();
    let _ = write!(text, "\n\nbounds {}", rect_words(scene.bounds));
    let _ = write!(text, "\nsteps alone {}", rect_words(scene.steps_bounds));
    for (index, one) in scene.boxes.iter().enumerate() {
        let name = one
            .step
            .as_ref()
            .map_or(String::new(), |id| format!(" {id}"));
        let number = one
            .number
            .as_ref()
            .map_or(String::new(), |number| format!(" {number}"));
        let moved = if one.is_moved() {
            format!(", tidy at ({},{})", one.tidy.x, one.tidy.y)
        } else {
            String::new()
        };
        let _ = write!(
            text,
            "\nbox {index}: {}{number}{name} at {}{moved}\n    {}",
            one.kind.words(),
            rect_words(one.rect),
            one.sentence
        );
        if !one.marks.is_empty() {
            let marks: Vec<&str> = one.marks.iter().map(|mark| mark.words()).collect();
            let _ = write!(text, "\n    marks: {}", marks.join(", "));
        }
        let ways = [
            ("previous", one.neighbours.previous),
            ("next", one.neighbours.next),
            ("left", one.neighbours.left),
            ("right", one.neighbours.right),
        ];
        let ways: Vec<String> = ways
            .into_iter()
            .filter_map(|(way, to)| to.map(|to| format!("{way} {to}")))
            .collect();
        let _ = write!(text, "\n    keys: {}", ways.join(", "));
        if let Some(slot) = &one.slot {
            let _ = write!(
                text,
                "\n    in: {} {}",
                sequence_words(&slot.sequence),
                slot.index
            );
        }
    }
    for column in &scene.columns {
        let _ = write!(
            text,
            "\ncolumn {}: \"{}\" at {}, heading at {}",
            sequence_words(&column.sequence),
            column.label,
            rect_words(column.rect),
            rect_words(column.heading)
        );
    }
    for (index, join) in scene.joins.iter().enumerate() {
        let _ = write!(
            text,
            "\njoin {index}: of {} at ({},{})",
            join.of, join.at.x, join.at.y
        );
    }
    for line in &scene.lines {
        let enters = line.enters.as_ref().map_or(String::new(), |sequence| {
            format!(" into {}", sequence_words(sequence))
        });
        let _ = write!(
            text,
            "\nline {} to {}{enters}: {}",
            end_words(line.from),
            end_words(line.to),
            point_words(&line.points)
        );
    }
    let _ = write!(
        text,
        "\ntail from {} into the last gap: {}",
        end_words(scene.tail.from),
        point_words(&scene.tail.points)
    );
    for item in scene.undo_lane.iter().flat_map(|lane| &lane.items) {
        let _ = write!(
            text,
            "\nundo beside box {} at {}: {}\n    line: {}",
            item.beside,
            rect_words(item.rect),
            item.text,
            point_words(&item.line)
        );
    }
    for target in &scene.drop_targets {
        let _ = write!(
            text,
            "\ndrop {} {} \"{}\" at {}{}",
            sequence_words(&target.slot.sequence),
            target.slot.index,
            target.name,
            rect_words(target.rect),
            if target.empty_list {
                " (empty list)"
            } else {
                ""
            }
        );
    }
    text
}

// ---------------------------------------------------------------------------
// The two examples
// ---------------------------------------------------------------------------

#[test]
fn the_invoice_workflow_as_a_picture() {
    assert_eq!(
        format!("\n{}\n", described(&scene(&invoices()))),
        r#"
        +-----------+
        |When       |
        |           |
        |           |
        +-----------+
              *
        +-----------+
        |1 Do       |
        |read       |
        |           |
        +-----------+
              *
        +-----------+
        |2 If       |
        |large      |
        |           |
        +-----------+
      +-------+-------+
    Then         Otherwise
      |               |
      *               *
+-----------+   +-----------+
|2.1 Ask me |   |2.2 Do     |
|approve    |   |tell       |
|           |   |           |
+-----------+   +-----------+
      *               *
      +-------o-------+
              *
        +-----------+
        |3 Do       |           +-----------+
        |file       |...........|undo 3     |
        |           |           +-----------+
        +-----------+
              *

bounds (0,0) 88x70
steps alone (0,0) 56x70
box 0: When at (16,0) 24x8
    Weekdays at 9:00.
    keys: next 1
box 1: Do 1 read at (16,12) 24x8
    Read the newest email labelled "Invoices".
    marks: Leaves this computer
    keys: previous 0, next 2
    in: top 0
box 2: If 2 large at (16,24) 24x8
    [the total from step 1] is more than 500:
    keys: previous 1, next 3
    in: top 1
box 3: Ask me first 2.1 approve at (0,42) 24x8
    "Pay [the sender from step 1] [the total from step 1]?" The answer is yes or no. If nobody answers within 1 day, the workflow stops.
    keys: previous 2, next 4, right 4
    in: then of large 0
box 4: Do 2.2 tell at (32,42) 24x8
    Show a notification saying "Small invoice from [the sender from step 1]: [the total from step 1]".
    keys: previous 3, next 5, left 3
    in: otherwise of large 0
box 5: Do 3 file at (16,58) 24x8
    Move the email called [the subject from step 1] to the label "Paid".
    marks: Leaves this computer
    keys: previous 4
    in: top 2
column then of large: "Then" at (0,36) 24x18, heading at (2,36) 20x2
column otherwise of large: "Otherwise" at (32,36) 24x18, heading at (34,36) 20x2
join 0: of large at (28,54)
line box 0 to box 1: (28,8) (28,12)
line box 1 to box 2: (28,20) (28,24)
line join 0 to box 5: (28,54) (28,58)
line box 2 to box 3 into then of large: (28,32) (28,34) (12,34) (12,42)
line box 3 to join 0: (12,50) (12,54) (28,54)
line box 2 to box 4 into otherwise of large: (28,32) (28,34) (44,34) (44,42)
line box 4 to join 0: (44,50) (44,54) (28,54)
tail from box 5 into the last gap: (28,66) (28,68)
undo beside box 5 at (64,60) 24x4: The way back: move the email called [the subject from step 1] back out of the label "Paid".
    line: (40,62) (64,62)
drop top 0 "Before step 1" at (16,8) 24x4
drop top 1 "Before step 2" at (16,20) 24x4
drop top 2 "Before step 3" at (16,54) 24x4
drop top 3 "After step 3" at (16,66) 24x4
drop then of large 0 "Before step 2.1" at (0,38) 24x4
drop then of large 1 "After step 2.1" at (0,50) 24x4
drop otherwise of large 0 "Before step 2.2" at (32,38) 24x4
drop otherwise of large 1 "After step 2.2" at (32,50) 24x4
"#
    );
}

#[test]
fn the_morning_workflow_as_a_picture() {
    assert_eq!(
        format!("\n{}\n", described(&scene(&morning()))),
        r#"
        +-----------+
        |When       |
        |           |
        |           |
        +-----------+
              *
        +-----------+
        |1 Do       |
        |weather    |
        |           |
        +-----------+
              *
        +-----------+
        |2 If       |
        |wet        |
        |           |
        +-----------+
      +-------+-------+
    Then         Otherwise
      |               |
      *               |
+-----------+   .............
|2.1 Ask me |   :drop here  :
|plan       |   :           :
|           |   :           :
+-----------+   .............
      *               |
+-----------+         |
|2.2 Do     |         |
|send       |         |
|           |         |
+-----------+         |
      *               |
      +-------o-------+
              *
        +-----------+
        |3 Wait     |
        |pause      |
        |           |
        +-----------+
              *
        +-----------+
        |4 Stop     |
        |done       |
        |           |
        +-----------+
              *

bounds (0,0) 56x94
steps alone (0,0) 56x94
box 0: When at (16,0) 24x8
    I press Run.
    keys: next 1
box 1: Do 1 weather at (16,12) 24x8
    Look up today's weather in "Dubai".
    marks: Leaves this computer
    keys: previous 0, next 2
    in: top 0
box 2: If 2 wet at (16,24) 24x8
    [the rain from step 1] is yes:
    keys: previous 1, next 3
    in: top 1
box 3: Ask me first 2.1 plan at (0,42) 24x8
    "It will rain. What should the family do?" The answer is one of: "Take an umbrella" or "Stay in". It can be answered by me or "Sam". If nobody answers within 2 hours, it asks "Sam" and waits 1 hour more. If there is still no answer, the workflow stops.
    keys: previous 2, next 4
    in: then of wet 0
box 4: Do 2.2 send at (0,54) 24x8
    Send [the choice from step 2.1] to "Family".
    marks: Cannot be undone, Leaves this computer
    keys: previous 3, next 5
    in: then of wet 1
box 5: Wait 3 pause at (16,70) 24x8
    10 minutes.
    keys: previous 4, next 6
    in: top 2
box 6: Stop 4 done at (16,82) 24x8
    Say: "Morning summary finished: [the summary from step 1]".
    keys: previous 5
    in: top 3
column then of wet: "Then" at (0,36) 24x30, heading at (2,36) 20x2
column otherwise of wet: "Otherwise" at (32,36) 24x30, heading at (34,36) 20x2
join 0: of wet at (28,66)
line box 0 to box 1: (28,8) (28,12)
line box 1 to box 2: (28,20) (28,24)
line join 0 to box 5: (28,66) (28,70)
line box 5 to box 6: (28,78) (28,82)
line box 2 to box 3 into then of wet: (28,32) (28,34) (12,34) (12,42)
line box 3 to box 4: (12,50) (12,54)
line box 4 to join 0: (12,62) (12,66) (28,66)
line box 2 to join 0 into otherwise of wet: (28,32) (28,34) (44,34) (44,66) (28,66)
tail from box 6 into the last gap: (28,90) (28,92)
drop top 0 "Before step 1" at (16,8) 24x4
drop top 1 "Before step 2" at (16,20) 24x4
drop top 2 "Before step 3" at (16,66) 24x4
drop top 3 "Before step 4" at (16,78) 24x4
drop top 4 "After step 4" at (16,90) 24x4
drop then of wet 0 "Before step 2.1" at (0,38) 24x4
drop then of wet 1 "Before step 2.2" at (0,50) 24x4
drop then of wet 2 "After step 2.2" at (0,62) 24x4
drop otherwise of wet 0 "In Otherwise of step 2" at (32,42) 24x8 (empty list)
"#
    );
}

#[test]
fn an_undo_line_goes_round_a_box_and_straight_past_an_empty_column() {
    // Drawn only, so the shape of a deep and uneven workflow can be seen.
    let drawn = described(&scene(&lopsided()));
    let picture = drawn.split("\n\nbounds").next().unwrap();
    assert_eq!(
        format!("\n{picture}\n"),
        r"
                        +-----------+
                        |When       |
                        |           |
                        |           |
                        +-----------+
                              *
                        +-----------+
                        |1 If       |
                        |a          |
                        |           |
                        +-----------+
                      +-------+-----------------------+
                    Then                         Otherwise
                      |                               |
                      *                               |
                +-----------+                   .............
                |1.1 Do     |                   :drop here  :   +-----------+
                |a1         |...................:           :...|undo 1.1   |
                |           |                   :           :   +-----------+
                +-----------+                   .............
                      *                               |
                +-----------+                         |
                |1.2 If     |                         |
                |b          |                         |
                |           |                         |
                +-----------+                         |
              +-------+---------------+               |
            Then                 Otherwise            |
              |                       |               |
              *                       *               |
        +-----------+           +-----------+         |
        |1.2.1 If   |           |1.2.3 Do   |         |
        |c          |           |b2         |         |
        |           |           |           |         |
        +-----------+           +-----------+         |
      +-------+-------+               *               |
    Then         Otherwise            |               |
      |               |               |               |
      *               |               |               |
+-----------+   .............         |               |
|1.2.1.1 Do |   :drop here  :         |               |         +-----------+
|c1         |...:           :...................................|undo 1.2.1.|
|           |   :           :         |               |         +-----------+
+-----------+   .............         |               |
      *               |               |               |
+-----------+         |               |               |
|1.2.1.2 Do |         |               |               |         +-----------+
|c2         |...................................................|undo 1.2.1.|
|           |         |               |               |         +-----------+
+-----------+         |               |               |
      *               |               |               |
      +-------o-------+               |               |
              *                       |               |
        +-----------+                 |               |
        |1.2.2 Do   |                 |               |         +-----------+
        |b1         |...........................................|undo 1.2.2 |
        |           |                 |               |         +-----------+
        +-----------+                 |               |
              *                       |               |
              +-------o---------------+               |
                      *                               |
                      +-------o-----------------------+
                              *
                        +-----------+
                        |2 If       |
                        |d          |
                        |           |
                        +-----------+
              +---------------+-------+
            Then                 Otherwise
              |                       |
              |                       *
        .............           +-----------+
        :drop here  :           |2.1 If     |
        :           :           |e          |
        :           :           |           |
        .............           +-----------+
              |               +-------+-------+
              |             Then         Otherwise
              |               |               |
              |               *               *
              |         +-----------+   +-----------+
              |         |2.1.1 Do   |   |2.1.2 Do   |           +-----------+
              |         |e1         |.  |e2         |         ..|undo 2.1.1 |
              |         |           |:  |           |         : +-----------+
              |         +-----------+:  +-----------+         :
              |               *      :        *               :
              |               |      :  +-----------+         :
              |               |      :  |2.1.3 Do   |         : +-----------+
              |               |      :  |e3         |...........|undo 2.1.3 |
              |               |      :  |           |         : +-----------+
              |               |      :  +-----------+         :
              |               |      :        *               :
              |               |      :  +-----------+         :
              |               |      :  |2.1.4 Do   |         :
              |               |      :  |e4         |         :
              |               |      :  |           |         :
              |               |      :  +-----------+         :
              |               |      :        *               :
              |               +------:o-------+               :
              |                      .*........................
              +---------------o-------+
                              *
                        +-----------+
                        |3 If       |
                        |f          |
                        |           |
                        +-----------+
                      +-------+-------+
                    Then         Otherwise
                      |               |
                      |               |
                .............   .............
                :drop here  :   :drop here  :
                :           :   :           :
                :           :   :           :
                .............   .............
                      |               |
                      +-------o-------+
                              *
"
    );
}

#[test]
fn a_workflow_with_only_a_when_is_one_box_and_one_place_to_drop() {
    let scene = scene(&workflow(Vec::new()));
    assert_eq!(scene.boxes.len(), 1);
    assert_eq!(scene.drop_targets.len(), 1);
    assert_tidy(&scene);
    // The saved form, whole, so a change to it is seen here.
    assert_eq!(
        serde_json::to_string_pretty(&scene).unwrap(),
        r#"{
  "bounds": {
    "x": 0,
    "y": 0,
    "width": 24,
    "height": 20
  },
  "steps_bounds": {
    "x": 0,
    "y": 0,
    "width": 24,
    "height": 20
  },
  "boxes": [
    {
      "step": null,
      "kind": "when",
      "number": null,
      "slot": null,
      "sentence": "I press Run.",
      "marks": [],
      "rect": {
        "x": 0,
        "y": 0,
        "width": 24,
        "height": 8
      },
      "tidy": {
        "x": 0,
        "y": 0
      },
      "neighbours": {
        "previous": null,
        "next": null,
        "left": null,
        "right": null
      }
    }
  ],
  "columns": [],
  "joins": [],
  "lines": [],
  "tail": {
    "from": {
      "box": 0
    },
    "points": [
      {
        "x": 12,
        "y": 8
      },
      {
        "x": 12,
        "y": 12
      }
    ]
  },
  "undo_lane": null,
  "drop_targets": [
    {
      "slot": {
        "sequence": "top",
        "index": 0
      },
      "name": "The first step",
      "rect": {
        "x": 0,
        "y": 12,
        "width": 24,
        "height": 8
      },
      "empty_list": true
    }
  ],
  "not_shown": 0
}"#
    );
}

#[test]
fn every_part_of_a_scene_is_saved_under_a_plain_name() {
    let saved: serde_json::Value = serde_json::to_value(scene(&invoices())).unwrap();
    assert_eq!(
        saved["boxes"][5],
        serde_json::json!({
            "step": "file",
            "kind": "do",
            "number": "3",
            "slot": {"sequence": "top", "index": 2},
            "sentence": "Move the email called [the subject from step 1] to the label \"Paid\".",
            "marks": ["leaves_this_computer"],
            "rect": {"x": 16, "y": 58, "width": 24, "height": 8},
            "tidy": {"x": 16, "y": 58},
            "neighbours": {"previous": 4, "next": null, "left": null, "right": null},
        })
    );
    assert_eq!(
        saved["columns"][1],
        serde_json::json!({
            "sequence": {"otherwise": {"of": "large"}},
            "label": "Otherwise",
            "heading": {"x": 34, "y": 36, "width": 20, "height": 2},
            "rect": {"x": 32, "y": 36, "width": 24, "height": 18},
        })
    );
    assert_eq!(
        saved["joins"][0],
        serde_json::json!({"of": "large", "at": {"x": 28, "y": 54}})
    );
    assert_eq!(
        saved["lines"][4],
        serde_json::json!({
            "from": {"box": 3},
            "to": {"join": 0},
            "enters": null,
            "points": [{"x": 12, "y": 50}, {"x": 12, "y": 54}, {"x": 28, "y": 54}],
        })
    );
    assert_eq!(
        saved["lines"][3]["enters"],
        serde_json::json!({"then": {"of": "large"}})
    );
    assert_eq!(
        saved["undo_lane"],
        serde_json::json!({
            "rect": {"x": 64, "y": 0, "width": 24, "height": 70},
            "items": [{
                "step": "file",
                "beside": 5,
                "text": "The way back: move the email called [the subject from step 1] back out of the label \"Paid\".",
                "rect": {"x": 64, "y": 60, "width": 24, "height": 4},
                "line": [{"x": 40, "y": 62}, {"x": 64, "y": 62}],
            }],
        })
    );
    assert_eq!(
        saved["drop_targets"][4],
        serde_json::json!({
            "slot": {"sequence": {"then": {"of": "large"}}, "index": 0},
            "name": "Before step 2.1",
            "rect": {"x": 0, "y": 38, "width": 24, "height": 4},
            "empty_list": false,
        })
    );
}

// ---------------------------------------------------------------------------
// What every picture promises
// ---------------------------------------------------------------------------

/// Workflows of many sizes and shapes, the same ones on every run.
fn many() -> Vec<Definition> {
    let mut all = vec![invoices(), morning(), workflow(Vec::new()), lopsided()];
    for seed in 0..30_u64 {
        let total = 1 + usize::try_from(seed * 7 % 60).unwrap();
        let deepest = usize::try_from(seed).unwrap() % (MAX_DEPTH + 1);
        all.push(grown(seed, total, deepest));
    }
    all.extend([largest(1), largest(2), largest(3)]);
    all
}

/// Deep on one side and empty on the other, at every level, with steps that
/// can be put back in the first column so their undo lines have to go round.
fn lopsided() -> Definition {
    workflow(vec![
        branch(
            "a",
            vec![
                act("a1", "mail.move"),
                branch(
                    "b",
                    vec![
                        branch(
                            "c",
                            vec![act("c1", "files.move"), act("c2", "mail.move")],
                            Vec::new(),
                        ),
                        act("b1", "mail.move"),
                    ],
                    vec![act("b2", "notify.show")],
                ),
            ],
            Vec::new(),
        ),
        branch(
            "d",
            Vec::new(),
            vec![branch(
                "e",
                vec![act("e1", "mail.move")],
                vec![
                    act("e2", "message.send"),
                    act("e3", "files.move"),
                    act("e4", "weather.today"),
                ],
            )],
        ),
        branch("f", Vec::new(), Vec::new()),
    ])
}

#[test]
fn the_same_workflow_gives_the_same_picture_byte_for_byte() {
    let mut all = many();
    all.push(with_place(
        with_place(invoices(), "tell", 3, 91),
        "read",
        -7,
        2,
    ));
    for definition in all {
        let first = saved(&scene(&definition));
        assert_eq!(first, saved(&scene(&definition)));
        // Read back from its own saved form, it is still the same picture.
        let reread = Definition::from_json(&serde_json::to_string(&definition).unwrap()).unwrap();
        assert_eq!(first, saved(&scene(&reread)));
    }
    // Built again from nothing, not only drawn again.
    assert_eq!(saved(&scene(&largest(9))), saved(&scene(&largest(9))));
}

#[test]
fn every_step_has_exactly_one_box_with_the_words_of_the_step_list() {
    let (catalogue, zone) = (catalogue(), LocalZone::utc());
    for definition in many() {
        let scene = scene(&definition);
        assert_eq!(scene.not_shown, 0);
        let rows = definition.outline();
        assert_eq!(scene.boxes.len(), rows.len() + 1);
        assert_eq!(
            (scene.boxes[0].kind, &scene.boxes[0].step),
            (BoxKind::When, &None)
        );
        let numbers = definition.numbers();
        let lines = sentences(&definition, &catalogue, &zone);
        // A box holds the step list's own line, less the kind word the box
        // shows as its heading and the few letters that join it on.
        // Standing by itself under that heading, it starts with a capital
        // when it starts with a letter, and is otherwise the same letters.
        let small_start = |words: &str| {
            let mut letters = words.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_lowercase().chain(letters).collect()
            })
        };
        let kind_then_words = |one: &FlowBox, line: &str| {
            let cut = line
                .len()
                .checked_sub(one.sentence.len())
                .filter(|cut| line.is_char_boundary(*cut))
                .unwrap_or_else(|| panic!("{:?} is not the end of {line:?}", one.sentence));
            let (lead, end) = line.split_at(cut);
            assert_eq!(
                small_start(end),
                small_start(&one.sentence),
                "{:?} is not the end of {line:?}",
                one.sentence
            );
            let first = one.sentence.chars().next().expect("a box says something");
            assert!(
                !first.is_alphabetic() || first.is_uppercase(),
                "{:?} starts with a small letter",
                one.sentence
            );
            assert!(
                lead.starts_with(one.kind.words()) && lead.len() <= one.kind.words().len() + 5,
                "{lead:?} is more than the kind word of {:?}",
                one.kind
            );
            assert_ne!(one.sentence, "");
        };
        kind_then_words(&scene.boxes[0], &lines[0].text);
        assert_eq!(scene.boxes[0].slot, None);
        let lines: Vec<&str> = lines
            .iter()
            .filter(|line| line.step.is_some())
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(lines.len(), rows.len());
        for ((one, row), line) in scene.boxes[1..].iter().zip(&rows).zip(lines) {
            let id = row.step.id();
            assert_eq!(one.step.as_ref(), Some(id));
            assert_eq!(one.number.as_ref(), numbers.get(id));
            kind_then_words(one, line);
            // The box says where its step is, and that is where it is.
            let slot = one.slot.as_ref().expect("a step is in a list");
            let list = definition
                .sequence(&slot.sequence)
                .expect("the list exists");
            assert!(std::ptr::eq(&raw const list[slot.index], row.step));
            assert_eq!(
                one.kind,
                match row.step {
                    Step::Do(_) => BoxKind::Do,
                    Step::AskMeFirst(_) => BoxKind::AskMeFirst,
                    Step::If(_) => BoxKind::If,
                    Step::Wait(_) => BoxKind::Wait,
                    Step::Stop(_) => BoxKind::Stop,
                }
            );
        }
    }
}

#[test]
fn a_tidy_picture_has_no_overlaps_and_no_line_through_a_box() {
    let mut turned = 0;
    for definition in many() {
        let scene = scene(&definition);
        assert_tidy(&scene);
        turned += scene
            .undo_lane
            .iter()
            .flat_map(|lane| &lane.items)
            .filter(|item| item.line.len() > 2)
            .count();
    }
    // The undo lines that had another column in their way are among them.
    assert!(turned > 20, "only {turned} undo lines had to go round");
}

#[test]
fn branch_columns_never_overlap_however_deep_or_uneven() {
    for definition in many() {
        let scene = scene(&definition);
        let rows = definition.outline();
        for pair in scene.columns.chunks(2) {
            let (then, otherwise) = (pair[0].rect, pair[1].rect);
            assert!(then.right() + COLUMN_GAP <= otherwise.x);
            assert_eq!((then.y, then.height), (otherwise.y, otherwise.height));
        }
        for column in &scene.columns {
            let (SequenceRef::Then { of } | SequenceRef::Otherwise { of }) = &column.sequence
            else {
                panic!("the top list is not a column");
            };
            let steps = definition.sequence(&column.sequence).unwrap();
            for (row, one) in rows.iter().zip(&scene.boxes[1..]) {
                let within = &row.path.0[..row.path.0.len() - 1];
                // A box touches a column only when that If is around it, and
                // then it is wholly inside one of that If's two columns.
                if overlap(one.rect, column.rect) {
                    assert!(within.contains(of), "{} is in a column of {of}", row.number);
                    assert!(inside(one.rect, column.rect));
                }
                if steps.iter().any(|step| std::ptr::eq(step, row.step)) {
                    assert!(inside(one.rect, column.rect));
                }
            }
        }
    }
}

#[test]
fn there_is_a_drop_target_for_every_gap_and_no_other() {
    for definition in many() {
        let scene = scene(&definition);
        assert_eq!(slots_in(&scene), slots_of(&definition));
        for target in &scene.drop_targets {
            assert!(definition.has_slot(&target.slot));
            let list = definition.sequence(&target.slot.sequence).unwrap();
            assert_eq!(target.empty_list, list.is_empty());
            // Dropping in the middle of a target lands in it.
            let (x, y) = middle(target.rect);
            assert!(target.rect.contains(x, y));
            assert_eq!(slot_at(&scene, x, y).as_ref(), Some(&target.slot));
        }
    }
}

#[test]
fn every_gap_is_named_in_plain_words_by_the_steps_beside_it() {
    for definition in many() {
        let scene = scene(&definition);
        let numbers = definition.numbers();
        let number = |step: &Step| numbers[step.id()].as_str();
        let mut names = Vec::new();
        for target in &scene.drop_targets {
            let list = definition.sequence(&target.slot.sequence).unwrap();
            let expected = match (list.get(target.slot.index), list.last()) {
                (Some(next), _) => format!("Before step {}", number(next)),
                (None, Some(last)) => format!("After step {}", number(last)),
                (None, None) => match &target.slot.sequence {
                    SequenceRef::Top => "The first step".to_owned(),
                    SequenceRef::Then { of } => format!("In Then of step {}", numbers[of]),
                    SequenceRef::Otherwise { of } => {
                        format!("In Otherwise of step {}", numbers[of])
                    }
                },
            };
            assert_eq!(target.name, expected);
            names.push(target.name.as_str());
        }
        // No two gaps of one picture share a name.
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
    let names: Vec<String> = scene(&morning())
        .drop_targets
        .into_iter()
        .map(|target| target.name)
        .collect();
    assert_eq!(
        names,
        [
            "Before step 1",
            "Before step 2",
            "Before step 3",
            "Before step 4",
            "After step 4",
            "Before step 2.1",
            "Before step 2.2",
            "After step 2.2",
            "In Otherwise of step 2",
        ]
    );
}

#[test]
fn a_column_heading_has_room_of_its_own() {
    for definition in many() {
        let scene = scene(&definition);
        for column in &scene.columns {
            assert!(inside(column.heading, column.rect));
            assert_eq!(column.heading.y, column.rect.y, "at the top of its column");
            assert!(
                scene
                    .boxes
                    .iter()
                    .all(|one| !overlap(one.rect, column.heading)),
                "a box is in the room of a heading"
            );
            assert!(
                scene
                    .drop_targets
                    .iter()
                    .all(|target| !overlap(target.rect, column.heading)),
                "a drop target shares the room of a heading"
            );
            // The line into the column runs through the middle of the heading.
            let (x, _) = middle(column.heading);
            assert_eq!(x, column.rect.x + column.rect.width / 2);
        }
        // So the first gap of a column is as tall as every other gap.
        for target in scene
            .drop_targets
            .iter()
            .filter(|target| !target.empty_list)
        {
            assert_eq!(target.rect.height, ROW_GAP);
        }
    }
}

#[test]
fn the_way_into_each_column_is_marked() {
    for definition in many() {
        let scene = scene(&definition);
        let entries: Vec<&SequenceRef> = scene
            .lines
            .iter()
            .filter_map(|line| line.enters.as_ref())
            .collect();
        let columns: Vec<&SequenceRef> = scene
            .columns
            .iter()
            .map(|column| &column.sequence)
            .collect();
        assert_eq!(entries, columns);
        for line in scene.lines.iter().filter(|line| line.enters.is_some()) {
            let LineEnd::Box(from) = line.from else {
                panic!("a column is entered from its If");
            };
            assert_eq!(scene.boxes[from].kind, BoxKind::If);
        }
        // Each If has its join, and exactly its two columns end there.
        assert_eq!(scene.joins.len() * 2, scene.columns.len());
        for (index, _) in scene.joins.iter().enumerate() {
            let ending = scene
                .lines
                .iter()
                .filter(|line| line.to == LineEnd::Join(index))
                .count();
            assert_eq!(ending, 2);
        }
    }
}

#[test]
fn the_largest_workflow_lays_out_quickly() {
    let definition = largest(11);
    let (catalogue, zone) = (catalogue(), LocalZone::utc());
    // The best of a few goes, so another program busy at the same moment does
    // not fail this.
    let best = (0..5)
        .map(|_| {
            let started = Instant::now();
            let scene = layout(&definition, &catalogue, &zone);
            let took = started.elapsed();
            assert_eq!(scene.boxes.len(), definition.outline().len() + 1);
            took
        })
        .min()
        .unwrap();
    assert!(best < Duration::from_millis(50), "it took {best:?}");
}

/// A workflow file with `depth` **If** steps inside one another, a step that
/// can be put back at the top, and one step at the very bottom.
fn nested_file(depth: usize) -> String {
    let mut steps = r#"{"wait":{"id":"last","wait":{"duration":{"ms":1000}}}}"#.to_owned();
    for level in (0..depth).rev() {
        steps = format!(
            r#"{{"if":{{"id":"if{level}","left":{{"step":"file"}},"test":"is_empty","then":[{steps}]}}}}"#
        );
    }
    let file = serde_json::to_string(&act("file", "mail.move")).unwrap();
    let limits = serde_json::to_string(&Limits::starter()).unwrap();
    format!(
        r#"{{"schema_version":1,"id":"deep","title":"Deep","when":"by_hand","steps":[{file},{steps}],"limits":{limits}}}"#
    )
}

#[test]
fn the_deepest_file_sovra_reads_lays_out_and_says_what_it_left_out() {
    let deepest = (1..500)
        .take_while(|depth| Definition::from_json(&nested_file(*depth)).is_ok())
        .last()
        .unwrap();
    assert!(deepest < 400, "a file is read however deep it is");
    assert!(
        deepest > MAX_READ_DEPTH,
        "the deepest file is deeper than the step list reads"
    );
    let definition = Definition::from_json(&nested_file(deepest)).unwrap();
    let scene = scene(&definition);
    let listed = definition.outline().len();
    assert_eq!(scene.boxes.len(), listed + 1);
    // The step at the top, every If, and the step at the bottom.
    assert_eq!(scene.not_shown, deepest + 2 - listed);
    assert!(scene.not_shown > 0);
    assert_tidy(&scene);
    // The If that is drawn closed offers nowhere to drop a step, and every
    // gap that is offered is a real one.
    assert_eq!(scene.columns.len(), scene.joins.len() * 2);
    let closed = scene
        .boxes
        .iter()
        .filter(|one| one.kind == BoxKind::If)
        .count()
        - scene.joins.len();
    assert_eq!(closed, 1);
    assert!(
        scene
            .drop_targets
            .iter()
            .all(|target| definition.has_slot(&target.slot))
    );
    assert!(scene.undo_lane.is_some());
}

#[test]
fn the_walk_over_the_steps_never_calls_itself() {
    // Far deeper than any file can be. A walk that called itself once for
    // each If would run out of stack long before the end of this.
    let depth = 100_000;
    let mut steps = vec![act("last", "weather.today")];
    for level in 0..depth {
        steps = vec![branch(&format!("if{level}"), steps, Vec::new())];
    }
    let mut definition = workflow(steps);
    let scene = scene(&definition);
    assert_eq!(scene.boxes.len() + scene.not_shown, depth + 2);
    // Taken apart one layer at a time: letting go of it all at once is itself
    // too deep, which is why no file is read this deep.
    let mut steps = std::mem::take(&mut definition.steps);
    while let Some(Step::If(mut inner)) = steps.pop() {
        steps = std::mem::take(&mut inner.then);
    }
}

// ---------------------------------------------------------------------------
// Boxes a person moved
// ---------------------------------------------------------------------------

/// Every line still starts and ends on what it joins, and still turns at
/// right angles.
fn assert_attached(scene: &FlowScene) {
    for line in &scene.lines {
        let start = match line.from {
            LineEnd::Box(at) => scene.boxes[at].rect.bottom_middle(),
            LineEnd::Join(at) => scene.joins[at].at,
        };
        let end = match line.to {
            LineEnd::Box(at) => scene.boxes[at].rect.top_middle(),
            LineEnd::Join(at) => scene.joins[at].at,
        };
        assert_eq!(line.points.first(), Some(&start));
        assert_eq!(line.points.last(), Some(&end));
        assert!(right_angled(&line.points), "{:?}", line.points);
    }
    for item in scene.undo_lane.iter().flat_map(|lane| &lane.items) {
        let end = FlowPoint {
            x: item.rect.x,
            y: item.rect.y + item.rect.height / 2,
        };
        assert_eq!(
            item.line.first(),
            Some(&scene.boxes[item.beside].rect.right_middle())
        );
        assert_eq!(item.line.last(), Some(&end));
        assert!(right_angled(&item.line), "{:?}", item.line);
    }
}

#[test]
fn a_box_a_person_moved_is_drawn_where_they_put_it() {
    let tidy = scene(&invoices());
    let definition = with_place(invoices(), "approve", -40, 71);
    let moved = scene(&definition);
    let (at, one) = box_of(&moved, "approve");
    assert_eq!((one.rect.x, one.rect.y), (-40, 71));
    assert!(one.is_moved());
    // Where Tidy would put it back is still known.
    assert_eq!(
        one.tidy,
        FlowPoint {
            x: tidy.boxes[at].rect.x,
            y: tidy.boxes[at].rect.y
        }
    );
    // Nothing else moved, and the arrow keys go where they went.
    for (index, (before, after)) in tidy.boxes.iter().zip(&moved.boxes).enumerate() {
        assert_eq!(before.neighbours, after.neighbours);
        assert_eq!(before.tidy, after.tidy);
        if index != at {
            assert_eq!(before, after);
        }
    }
    assert_attached(&moved);
    assert_bounds(&moved);
    assert_eq!(moved.bounds.x, -40);
    // The same gaps are there, and the one before the moved step moved with it.
    assert_eq!(slots_in(&moved), slots_in(&tidy));
    let before_it = Slot::new(
        SequenceRef::Then {
            of: StepId::from("large"),
        },
        0,
    );
    assert_eq!(
        target_of(&moved, &before_it),
        FlowRect {
            x: -40,
            y: 71 - ROW_GAP,
            width: FLOW_BOX_WIDTH,
            height: ROW_GAP
        }
    );
    assert_eq!(slot_at(&moved, -30, 69), Some(before_it));
    // Taking the place away is Tidy.
    let mut tidied = definition;
    tidied.editor.places.clear();
    assert_eq!(scene(&tidied), tidy);
}

#[test]
fn lines_stay_attached_wherever_boxes_are_put() {
    for seed in 0..40_u64 {
        let total = 1 + usize::try_from(seed * 5 % 70).unwrap();
        let mut definition = grown(
            seed,
            total,
            usize::try_from(seed).unwrap() % (MAX_DEPTH + 1),
        );
        let tidy = scene(&definition);
        let mut rng = Seeded(seed ^ 0xD1CE);
        for row in tidy.boxes.iter().skip(1) {
            if rng.below(3) == 0 {
                let place = Place {
                    x: i32::try_from(rng.below(1_200)).unwrap() - 300,
                    y: i32::try_from(rng.below(1_200)).unwrap() - 300,
                };
                definition
                    .editor
                    .places
                    .insert(row.step.clone().unwrap(), place);
            }
        }
        let moved = scene(&definition);
        assert_attached(&moved);
        assert_bounds(&moved);
        assert_eq!(slots_in(&moved), slots_in(&tidy));
        for (before, after) in tidy.boxes.iter().zip(&moved.boxes) {
            assert_eq!(before.tidy, after.tidy);
            let place = after
                .step
                .as_ref()
                .and_then(|id| definition.editor.places.get(id));
            match place {
                Some(place) => assert_eq!((after.rect.x, after.rect.y), (place.x, place.y)),
                None => assert_eq!(before.rect, after.rect),
            }
        }
    }
}

#[test]
fn a_saved_place_for_a_step_that_is_gone_changes_nothing() {
    let stale = with_place(invoices(), "removed-last-week", 5, 5);
    assert_eq!(scene(&stale), scene(&invoices()));
}

#[test]
fn a_saved_place_far_off_the_page_is_brought_within_reach() {
    let definition = with_place(
        with_place(invoices(), "read", i32::MAX, i32::MIN),
        "file",
        i32::MIN,
        i32::MAX,
    );
    let scene = scene(&definition);
    let (_, read) = box_of(&scene, "read");
    assert_eq!((read.rect.x, read.rect.y), (FARTHEST, -FARTHEST));
    let (_, file) = box_of(&scene, "file");
    assert_eq!((file.rect.x, file.rect.y), (-FARTHEST, FARTHEST));
    assert_attached(&scene);
    assert_bounds(&scene);
    assert_eq!(slot_at(&scene, i32::MAX, i32::MIN), None);
    assert_eq!(slot_at(&scene, i32::MIN, i32::MAX), None);
}

#[test]
fn when_two_steps_share_a_name_each_has_a_box_and_the_first_keeps_the_place() {
    let twins = with_place(
        workflow(vec![
            act("twin", "weather.today"),
            act("twin", "notify.show"),
        ]),
        "twin",
        100,
        100,
    );
    let scene = scene(&twins);
    assert_eq!(scene.boxes.len(), 3);
    assert_eq!((scene.boxes[1].rect.x, scene.boxes[1].rect.y), (100, 100));
    assert!(!scene.boxes[2].is_moved());
    assert_eq!(scene.boxes[2].number.as_deref(), Some("2"));
    assert_attached(&scene);
}

// ---------------------------------------------------------------------------
// Dropping, keys, marks and the undo lane
// ---------------------------------------------------------------------------

#[test]
fn a_drag_ends_in_the_nearest_gap_within_reach() {
    let empty = scene(&workflow(Vec::new()));
    let only = empty.drop_targets[0].rect;
    let first = Slot::new(SequenceRef::Top, 0);
    let (x, y) = middle(only);
    assert_eq!(slot_at(&empty, x, y), Some(first.clone()));
    assert_eq!(
        slot_at(&empty, only.right() + FLOW_DROP_REACH, y),
        Some(first.clone())
    );
    assert_eq!(slot_at(&empty, only.right() + FLOW_DROP_REACH + 1, y), None);
    assert_eq!(slot_at(&empty, x, only.y - FLOW_DROP_REACH - 1), None);
    // Reach is measured in a straight line, not along each side.
    assert_eq!(
        slot_at(&empty, only.right() + 4, only.bottom() + 4),
        Some(first)
    );
    assert_eq!(slot_at(&empty, only.right() + 5, only.bottom() + 5), None);

    let invoices = scene(&invoices());
    let then = |index| {
        Slot::new(
            SequenceRef::Then {
                of: StepId::from("large"),
            },
            index,
        )
    };
    let (_, approve) = box_of(&invoices, "approve");
    let (x, y) = middle(approve.rect);
    // Dropped on a box: the top half goes before it, the bottom half after.
    assert_eq!(slot_at(&invoices, x, approve.rect.y + 1), Some(then(0)));
    assert_eq!(
        slot_at(&invoices, x, approve.rect.bottom() - 1),
        Some(then(1))
    );
    // Exactly half way is as near to both, and goes before.
    assert_eq!(slot_at(&invoices, x, y), Some(then(0)));
    assert_eq!(slot_at(&invoices, -500, -500), None);

    // An empty column takes a drop anywhere in the room kept for its first step.
    let morning = scene(&morning());
    let otherwise = Slot::new(
        SequenceRef::Otherwise {
            of: StepId::from("wet"),
        },
        0,
    );
    let room = target_of(&morning, &otherwise);
    assert_eq!((room.width, room.height), (FLOW_BOX_WIDTH, FLOW_BOX_HEIGHT));
    assert_eq!(
        slot_at(&morning, room.x + 1, room.bottom() - 1),
        Some(otherwise)
    );
}

#[test]
fn the_arrow_keys_reach_every_box_in_the_order_of_the_step_list() {
    for definition in many() {
        let scene = scene(&definition);
        let mut visited = vec![0];
        let mut at = 0;
        assert_eq!(scene.boxes[0].neighbours.previous, None);
        while let Some(next) = scene.boxes[at].neighbours.next {
            assert_eq!(scene.boxes[next].neighbours.previous, Some(at));
            visited.push(next);
            at = next;
        }
        assert_eq!(visited, (0..scene.boxes.len()).collect::<Vec<_>>());
        for (row, one) in definition.outline().iter().zip(&scene.boxes[1..]) {
            // Sideways is only for a box under an If, and it goes that way.
            if row.depth == 0 {
                assert_eq!((one.neighbours.left, one.neighbours.right), (None, None));
            }
            if let Some(left) = one.neighbours.left {
                assert!(scene.boxes[left].rect.right() <= one.rect.x);
            }
            if let Some(right) = one.neighbours.right {
                assert!(scene.boxes[right].rect.x >= one.rect.right());
            }
        }
    }
}

#[test]
fn left_and_right_go_to_the_nearest_box_in_the_other_column() {
    let definition = workflow(vec![branch(
        "a",
        vec![
            act("x1", "weather.today"),
            branch(
                "b",
                vec![act("b1", "weather.today")],
                vec![act("b2", "weather.today"), act("b3", "weather.today")],
            ),
            act("x2", "weather.today"),
        ],
        vec![
            act("y1", "weather.today"),
            act("y2", "weather.today"),
            act("y3", "weather.today"),
            act("y4", "weather.today"),
        ],
    )]);
    let scene = scene(&definition);
    let name = |at: Option<usize>| {
        at.and_then(|at| scene.boxes[at].step.as_ref())
            .map(StepId::as_str)
    };
    let sideways = |id: &str| {
        let (_, one) = box_of(&scene, id);
        (name(one.neighbours.left), name(one.neighbours.right))
    };
    assert_eq!(sideways("a"), (None, None));
    assert_eq!(sideways("x1"), (None, Some("y1")));
    // The If box itself is a box in the first column.
    assert_eq!(sideways("b"), (None, Some("y2")));
    // The nearer If answers first.
    assert_eq!(sideways("b1"), (None, Some("b2")));
    assert_eq!(sideways("b2"), (Some("b1"), Some("y3")));
    assert_eq!(sideways("b3"), (Some("b1"), Some("y4")));
    assert_eq!(sideways("x2"), (None, Some("y4")));
    assert_eq!(sideways("y1"), (Some("x1"), None));
    // Level with the If box: the If. Lower down: the column of it that is
    // nearer, and the box level with this one there.
    assert_eq!(sideways("y2"), (Some("b"), None));
    assert_eq!(sideways("y3"), (Some("b2"), None));
    // The heading of the inner column puts its boxes half a row out of step
    // with the outer one, so y4 sits exactly between b2 and b3. The upper one
    // wins a tie; b3 is still one Down away.
    assert_eq!(sideways("y4"), (Some("b2"), None));

    // An empty column has nothing to go to.
    let morning = self::scene(&morning());
    let (_, plan) = box_of(&morning, "plan");
    assert_eq!((plan.neighbours.left, plan.neighbours.right), (None, None));
}

fn marks_of(definition: &Definition, id: &str) -> Vec<Mark> {
    box_of(&scene(definition), id).1.marks.clone()
}

#[test]
fn marks_say_what_a_person_should_know_before_a_step_runs() {
    use Mark::{AsksYouFirst, CannotBeUndone, LeavesThisComputer, ReadByYourAi};
    let morning = morning();
    assert_eq!(marks_of(&morning, "weather"), [LeavesThisComputer]);
    // The morning workflow asks with a choice, and only a yes covers a step
    // that cannot be undone, so its send does not earn the mark.
    assert_eq!(
        marks_of(&morning, "send"),
        [CannotBeUndone, LeavesThisComputer]
    );
    assert_eq!(
        marks_of(&testing::morning_with_a_yes(), "send"),
        [CannotBeUndone, LeavesThisComputer, AsksYouFirst]
    );
    for plain in ["wet", "plan", "pause", "done"] {
        assert_eq!(marks_of(&morning, plain), []);
    }
    assert_eq!(marks_of(&invoices(), "tell"), []);
    assert_eq!(marks_of(&invoices(), "file"), [LeavesThisComputer]);

    // An action nobody has described is shown at its worst.
    let unknown = workflow(vec![act("a", "nobody.knows"), act("b", "mystery.tool")]);
    for id in ["a", "b"] {
        assert_eq!(marks_of(&unknown, id), [CannotBeUndone, LeavesThisComputer]);
    }

    // The AI for chats can be a program on this computer, so nothing is said of leaving it.
    for asks in ["ai.answer", "ai.yes_no"] {
        let scene = layout(
            &workflow(vec![act("only", asks)]),
            &crate::workflows::builtin_actions(),
            &LocalZone::utc(),
        );
        assert_eq!(box_of(&scene, "only").1.marks, [ReadByYourAi], "{asks}");
    }

    // The same action, written as the call that cannot be put back.
    let mut moving = one_step("files.move");
    assert_eq!(marks_of(&moving, "only"), []);
    let Step::Do(step) = &mut moving.steps[0] else {
        panic!("expected a Do step");
    };
    step.inputs
        .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
    assert_eq!(marks_of(&moving, "only"), [CannotBeUndone]);

    // "Asks you first" is the checker's rule: a yes-or-no question directly
    // before, and not one that carries on when nobody answers.
    let mut asked = testing::asked_first("message.send");
    assert!(marks_of(&asked, "only").contains(&AsksYouFirst));
    let Step::AskMeFirst(question) = &mut asked.steps[0] else {
        panic!("expected a question");
    };
    question.on_expiry = OnExpiry::Skip;
    assert!(!marks_of(&asked, "only").contains(&AsksYouFirst));
    let mut apart = testing::asked_first("message.send");
    apart.steps.insert(
        1,
        Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 1_000 },
        }),
    );
    assert!(!marks_of(&apart, "only").contains(&AsksYouFirst));

    assert_eq!(CannotBeUndone.words(), "Cannot be undone");
    assert_eq!(LeavesThisComputer.words(), "Leaves this computer");
    assert_eq!(ReadByYourAi.words(), "Read by your AI");
    assert_eq!(AsksYouFirst.words(), "Asks you first");
}

fn undo_texts(scene: &FlowScene) -> Vec<(&str, &str)> {
    scene
        .undo_lane
        .iter()
        .flat_map(|lane| &lane.items)
        .map(|item| (item.step.as_str(), item.text.as_str()))
        .collect()
}

#[test]
fn the_undo_lane_names_each_way_back_beside_its_step() {
    let invoices = scene(&invoices());
    assert_eq!(
        undo_texts(&invoices),
        [(
            "file",
            "The way back: move the email called [the subject from step 1] back out of the label \
             \"Paid\"."
        )]
    );
    let lane = invoices.undo_lane.as_ref().unwrap();
    let (at, file) = box_of(&invoices, "file");
    assert_eq!(lane.items[0].beside, at);
    assert_eq!(middle(lane.items[0].rect).1, middle(file.rect).1);
    assert!(
        lane.rect.x
            >= invoices
                .boxes
                .iter()
                .map(|one| one.rect.right())
                .max()
                .unwrap()
    );
    assert!(inside(lane.items[0].rect, lane.rect));
    // Nothing in the morning workflow can be put back, so it has no lane.
    assert_eq!(scene(&morning()).undo_lane, None);

    // Two steps level with each other in two columns: one item under the
    // other, in the order of the rows.
    let level = scene(&workflow(vec![
        branch(
            "pick",
            vec![act("left", "mail.move")],
            vec![act("right", "files.move")],
        ),
        act("after", "mail.move"),
    ]));
    assert_tidy(&level);
    assert_eq!(
        undo_texts(&level),
        [
            (
                "left",
                "The way back: move the email called \"Invoice 12\" back out of the label \"Paid\"."
            ),
            (
                "right",
                "The way back: move the file \"a.pdf\" back out of \"Archive\"."
            ),
            (
                "after",
                "The way back: move the email called \"Invoice 12\" back out of the label \"Paid\"."
            ),
        ]
    );
    let items = &level.undo_lane.as_ref().unwrap().items;
    assert_eq!(
        items[1].rect.y,
        items[0].rect.bottom() + UNDO_GAP,
        "the second item sits under the first"
    );
    // The line from the first column goes round the box in the second.
    assert!(items[0].line.len() > 2);

    // A step written as the call that cannot be put back has no item.
    let mut moving = one_step("files.move");
    assert_eq!(undo_texts(&scene(&moving)).len(), 1);
    let Step::Do(step) = &mut moving.steps[0] else {
        panic!("expected a Do step");
    };
    step.inputs
        .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
    assert_eq!(scene(&moving).undo_lane, None);
}

#[test]
fn an_undo_reads_out_what_the_step_gave_back_and_says_when_it_is_missing() {
    use crate::workflows::effects::{ActionSpec, Phrase};
    use crate::workflows::{ActionName, Shape};

    let bare = |name: &str, sentence: Vec<Phrase>, class: EffectClass| ActionSpec {
        name: ActionName::from(name),
        sentence,
        touches: "drafts on this computer".to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::new(),
        output: BTreeMap::from([("draft".to_owned(), Shape::Text)]),
        declared_class: Some(class),
        stricter: Vec::new(),
        undo: None,
    };
    let make = ActionSpec {
        undo: Some(UndoDeclaration {
            action: ActionName::from("draft.delete"),
            inputs: BTreeMap::from([(
                "draft".to_owned(),
                UndoSource::Result(vec!["draft".to_owned()]),
            )]),
        }),
        ..bare(
            "draft.make",
            vec![Phrase::Words("make a draft".to_owned())],
            EffectClass::CanBeUndone,
        )
    };
    let delete = bare(
        "draft.delete",
        vec![
            Phrase::Words("delete".to_owned()),
            Phrase::Input("draft".to_owned()),
        ],
        EffectClass::RepeatSafe,
    );
    let definition = workflow(vec![
        act("look", "weather.today"),
        act("draft", "draft.make"),
    ]);
    let zone = LocalZone::utc();

    let both = ActionCatalogue::new([make.clone(), delete]);
    let scene = layout(&definition, &both, &zone);
    assert_eq!(
        undo_texts(&scene),
        [("draft", "The way back: delete the draft from step 2.")]
    );

    let alone = ActionCatalogue::new([make]);
    let scene = layout(&definition, &alone, &zone);
    assert_eq!(
        undo_texts(&scene),
        [(
            "draft",
            "The way back: use \"draft.delete\", which this Sovra does not have."
        )]
    );
}
