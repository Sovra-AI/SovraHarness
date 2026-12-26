//! The picture in one column: the same workflow, one box under another.

use super::*;
use crate::workflows::flow::column::LEAST_WIDTH;

/// From the narrowest pane there is to one that is nearly wide enough for two
/// lists side by side.
const WIDTHS: [i32; 5] = [LEAST_WIDTH, 22, 30, 40, 54];

fn in_one_column(definition: &Definition, width: i32) -> FlowScene {
    layout_as(
        definition,
        &catalogue(),
        &LocalZone::utc(),
        FlowShape::OneColumn { width },
    )
}

#[test]
fn everything_is_inside_the_column_and_nothing_is_on_top_of_anything() {
    for definition in many() {
        for width in WIDTHS {
            let scene = in_one_column(&definition, width);
            assert_tidy(&scene);
            assert!(scene.one_column);
            assert_eq!(scene.undo_lane, None);
            assert_eq!((scene.bounds.x, scene.bounds.y), (0, 0));
            assert_eq!(scene.bounds.width, width);
            assert_eq!(scene.steps_bounds, scene.bounds);
            for one in &scene.boxes {
                assert_eq!(one.rect.right(), width, "{:?} ends short", one.step);
                assert!(one.rect.width >= 8, "nothing is left of {:?}", one.step);
                assert_eq!(one.rect.height, FLOW_BOX_HEIGHT);
            }
            for column in &scene.columns {
                assert!(inside(column.heading, column.rect));
                for one in &scene.boxes {
                    assert!(!overlap(one.rect, column.heading));
                }
                for target in &scene.drop_targets {
                    assert!(!overlap(target.rect, column.heading));
                }
            }
            for line in &scene.lines {
                for point in &line.points {
                    assert!((0..=width).contains(&point.x), "{line:?} leaves the column");
                }
            }
        }
    }
}

#[test]
fn one_column_has_the_boxes_the_words_and_the_gaps_of_the_wide_picture() {
    for definition in many() {
        let wide = scene(&definition);
        for width in WIDTHS {
            let column = in_one_column(&definition, width);
            let of = |scene: &FlowScene| -> Vec<_> {
                scene
                    .boxes
                    .iter()
                    .map(|one| {
                        (
                            one.step.clone(),
                            one.kind,
                            one.number.clone(),
                            one.slot.clone(),
                            one.sentence.clone(),
                            one.marks.clone(),
                        )
                    })
                    .collect()
            };
            assert_eq!(of(&column), of(&wide));
            let gaps = |scene: &FlowScene| -> Vec<_> {
                scene
                    .drop_targets
                    .iter()
                    .map(|target| (target.slot.clone(), target.name.clone(), target.empty_list))
                    .collect()
            };
            assert_eq!(gaps(&column), gaps(&wide));
            let headings = |scene: &FlowScene| -> Vec<_> {
                scene
                    .columns
                    .iter()
                    .map(|column| (column.sequence.clone(), column.label.clone()))
                    .collect()
            };
            assert_eq!(headings(&column), headings(&wide));
            assert_eq!(column.not_shown, wide.not_shown);
        }
    }
}

#[test]
fn a_step_is_under_the_one_before_it_and_set_in_from_its_if() {
    for definition in many() {
        for width in WIDTHS {
            let scene = in_one_column(&definition, width);
            for pair in scene.boxes.windows(2) {
                assert!(pair[1].rect.y >= pair[0].rect.bottom() + ROW_GAP);
            }
            for (at, one) in scene.boxes.iter().enumerate() {
                assert_eq!(one.neighbours.previous, at.checked_sub(1));
                assert_eq!(
                    one.neighbours.next,
                    (at + 1 < scene.boxes.len()).then_some(at + 1)
                );
                assert_eq!((one.neighbours.left, one.neighbours.right), (None, None));
                let around = match one.slot.as_ref().map(|slot| &slot.sequence) {
                    Some(SequenceRef::Then { of } | SequenceRef::Otherwise { of }) => of,
                    Some(SequenceRef::Top) | None => {
                        assert_eq!(one.rect.x, 0);
                        continue;
                    }
                };
                let (_, holder) = box_of(&scene, around.as_str());
                assert!(one.rect.x > holder.rect.x, "{:?} is not set in", one.step);
                assert!(one.rect.y > holder.rect.bottom());
            }
        }
    }
}

/// Every step is led to by one line, and no line leads out of a list of an
/// **If** into the other one.
#[test]
fn one_line_leads_into_every_step_and_none_from_one_list_to_the_other() {
    for definition in many() {
        let scene = in_one_column(&definition, 40);
        for at in 1..scene.boxes.len() {
            let into: Vec<&FlowLine> = scene
                .lines
                .iter()
                .filter(|line| line.to == LineEnd::Box(at))
                .collect();
            assert_eq!(into.len(), 1, "{:?}", scene.boxes[at].step);
            assert_eq!(
                into[0].points.last(),
                Some(&scene.boxes[at].rect.top_middle())
            );
        }
        for line in &scene.lines {
            let list = |end: LineEnd| match end {
                LineEnd::Box(at) => scene.boxes[at]
                    .slot
                    .as_ref()
                    .map_or(SequenceRef::Top, |slot| slot.sequence.clone()),
                LineEnd::Join(at) => {
                    let (_, of) = box_of(&scene, scene.joins[at].of.as_str());
                    of.slot.as_ref().unwrap().sequence.clone()
                }
            };
            match (&line.enters, line.to) {
                (Some(into), LineEnd::Box(at)) => assert_eq!(list(LineEnd::Box(at)), *into),
                (Some(_), LineEnd::Join(_)) => {}
                (None, to) => assert_eq!(list(line.from), list(to), "{line:?}"),
            }
        }
    }
}

#[test]
fn places_a_person_gave_to_boxes_are_for_the_wide_picture() {
    let plain = in_one_column(&invoices(), 40);
    let moved = in_one_column(&with_place(invoices(), "read", 90, 300), 40);
    assert_eq!(saved(&plain), saved(&moved));
}

#[test]
fn a_column_is_never_narrower_than_its_deepest_step_needs_and_always_even() {
    for width in [i32::MIN, -4, 0, 17, LEAST_WIDTH] {
        assert_eq!(in_one_column(&lopsided(), width).bounds.width, LEAST_WIDTH);
    }
    assert_eq!(in_one_column(&lopsided(), 41).bounds.width, 40);
    let started = Instant::now();
    assert_tidy(&in_one_column(&largest(4), 40));
    assert!(started.elapsed() < Duration::from_secs(1));
}

/// The room for the step that is on its way is under everything else, joined to
/// it, in either form.
#[test]
fn the_step_that_is_coming_has_room_after_the_last_one() {
    for definition in many() {
        for scene in [scene(&definition), in_one_column(&definition, 30)] {
            let before = scene.clone();
            let scene = scene.with_room_for_the_next();
            let coming = scene.coming.unwrap();
            assert!(inside(coming, scene.bounds) && inside(coming, scene.steps_bounds));
            assert_eq!(scene.boxes, before.boxes);
            assert_eq!(scene.lines, before.lines);
            for one in &scene.boxes {
                assert!(!overlap(one.rect, coming));
                assert!(one.rect.bottom() <= coming.y);
            }
            assert!(right_angled(&scene.tail.points), "{:?}", scene.tail);
            let end = scene.tail.points.last().unwrap();
            assert_eq!((end.x, end.y), (coming.x + coming.width / 2, coming.y));
            // Asked twice, it is still one step.
            assert_eq!(scene.clone().with_room_for_the_next(), scene);
        }
    }
}
