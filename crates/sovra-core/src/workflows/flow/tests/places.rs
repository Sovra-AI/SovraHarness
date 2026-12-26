//! Where the keyboard puts a step: one rule for the picture and the list.

use super::*;

/// Every gap of `steps` in the order it is read, from the definition itself. The
/// steps in `closed` are read without what is inside them.
fn read(steps: &[Step], sequence: &SequenceRef, closed: Option<&StepId>, found: &mut Vec<Slot>) {
    for (index, step) in steps.iter().enumerate() {
        found.push(Slot::new(sequence.clone(), index));
        if let Step::If(inner) = step
            && closed != Some(&inner.id)
        {
            let of = &inner.id;
            read(
                &inner.then,
                &SequenceRef::Then { of: of.clone() },
                closed,
                found,
            );
            read(
                &inner.otherwise,
                &SequenceRef::Otherwise { of: of.clone() },
                closed,
                found,
            );
        }
    }
    found.push(Slot::new(sequence.clone(), steps.len()));
}

fn read_of(definition: &Definition, closed: Option<&StepId>) -> Vec<Slot> {
    let mut found = Vec::new();
    read(&definition.steps, &SequenceRef::Top, closed, &mut found);
    found
}

fn slots(scene: &FlowScene, places: &[usize]) -> Vec<Slot> {
    places
        .iter()
        .map(|at| scene.drop_targets[*at].slot.clone())
        .collect()
}

#[test]
fn the_places_come_in_the_order_the_steps_are_read_in_either_shape() {
    for definition in many() {
        let column = layout_as(
            &definition,
            &catalogue(),
            &LocalZone::utc(),
            FlowShape::OneColumn { width: 30 },
        );
        for scene in [scene(&definition), column] {
            assert_eq!(
                slots(&scene, &scene.places()),
                read_of(&definition, None),
                "every place once, as it is read"
            );
        }
    }
}

#[test]
fn a_step_is_offered_no_place_that_leaves_it_where_it_is_and_none_inside_it() {
    for definition in many() {
        let scene = scene(&definition);
        for one in &scene.boxes {
            let (Some(step), Some(own)) = (&one.step, &one.slot) else {
                continue;
            };
            let moves = scene.moves(step);
            let all = read_of(&definition, Some(step));
            let stays = |slot: &Slot| {
                slot.sequence == own.sequence
                    && (slot.index == own.index || slot.index == own.index + 1)
            };
            let at = all.iter().position(|slot| slot == own).unwrap();
            let (before, after) = all.split_at(at);
            let before: Vec<Slot> = before.iter().filter(|slot| !stays(slot)).cloned().collect();
            let after: Vec<Slot> = after.iter().filter(|slot| !stays(slot)).cloned().collect();
            let slot = |at: Option<usize>| at.map(|at| scene.drop_targets[at].slot.clone());
            assert_eq!(slot(moves.up()), before.last().cloned());
            assert_eq!(slot(moves.down()), after.first().cloned());
            assert_eq!(
                slot(moves.first()),
                after.first().or(before.last()).cloned()
            );
            assert_eq!(
                slots(&scene, moves.places()),
                [before, after].concat(),
                "{step} in {own:?}"
            );
            // A new step goes after it, wherever it is.
            assert_eq!(
                slot(scene.place_after(Some(step))),
                Some(Slot::new(own.sequence.clone(), own.index + 1))
            );
        }
        assert_eq!(
            scene
                .place_after(None)
                .map(|at| &scene.drop_targets[at].slot),
            Some(&Slot::new(SequenceRef::Top, 0))
        );
    }
    let empty = scene(&workflow(Vec::new()));
    assert_eq!(empty.moves(&StepId::from("gone")), Moves::default());
    assert_eq!(empty.place_after(Some(&StepId::from("gone"))), None);
}

#[test]
fn two_steps_of_one_name_inside_each_other_are_walked_once() {
    let inner = branch("same", vec![act("a", "weather.today")], Vec::new());
    let definition = workflow(vec![branch("same", vec![inner], Vec::new())]);
    let scene = scene(&definition);
    let places = scene.places();
    let mut once = places.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), places.len());
}
