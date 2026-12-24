//! What the picture works out once from a scene, so that drawing a frame only
//! reads: the words for every box and every gap, and the order the keyboard
//! walks the gaps in.

use std::collections::HashMap;

use gpui_kit::SharedString;
use sovra_core::workflows::{FlowRect, FlowScene, SequenceRef, StepId};

use super::viewport::around;

/// The words read out and shown for one box.
#[derive(Debug, Clone)]
pub(super) struct BoxWords {
    /// "When", or "Step 2.1. " and the sentence: the box's accessible name.
    pub(super) name: SharedString,
    /// "step 2.1", or "the start" for the **When**: how a sentence refers to it.
    pub(super) short: SharedString,
    pub(super) sentence: SharedString,
    /// Its marks in one sentence, empty when it has none.
    pub(super) marks: String,
}

#[derive(Debug, Default)]
pub(super) struct SceneIndex {
    pub(super) by_step: HashMap<StepId, usize>,
    pub(super) words: Vec<BoxWords>,
    /// What each drop target is called: "Before step 3", "In Otherwise of step 2".
    pub(super) target_names: Vec<SharedString>,
    /// Drop targets from the top down, then from left to right.
    pub(super) target_order: Vec<usize>,
    /// For each drop target, the column whose heading sits in the same room:
    /// the first gap of a column has the column's heading at its top.
    pub(super) heading_over: Vec<Option<usize>>,
    /// The room each line takes, to leave out the ones off screen.
    pub(super) line_bounds: Vec<FlowRect>,
    /// The same for the line to each undo item.
    pub(super) undo_bounds: Vec<FlowRect>,
    pub(super) any_moved: bool,
}

impl SceneIndex {
    pub(super) fn of(scene: &FlowScene) -> Self {
        let mut by_step = HashMap::new();
        for (index, one) in scene.boxes.iter().enumerate() {
            if let Some(step) = &one.step {
                // Two steps with one name: the first keeps it, as in the layout.
                by_step.entry(step.clone()).or_insert(index);
            }
        }
        let words = scene
            .boxes
            .iter()
            .map(|one| {
                let sentence = one.sentence.trim();
                let (name, short) = match &one.number {
                    Some(number) => (
                        format!("Step {number}. {sentence}"),
                        format!("step {number}"),
                    ),
                    None => (sentence.to_owned(), "the start".to_owned()),
                };
                let marks = one
                    .marks
                    .iter()
                    .map(|mark| format!("{}.", mark.words()))
                    .collect::<Vec<_>>()
                    .join(" ");
                BoxWords {
                    name: name.into(),
                    short: short.into(),
                    sentence: SharedString::from(sentence.to_owned()),
                    marks,
                }
            })
            .collect();
        let target_names = scene
            .drop_targets
            .iter()
            .map(|target| {
                let members = members(scene, &by_step, &target.slot.sequence);
                let number = |at: usize| scene.boxes[at].number.as_deref().unwrap_or_default();
                match (members.get(target.slot.index), members.last()) {
                    (Some(&next), _) => format!("Before step {}", number(next)),
                    (None, Some(&last)) => format!("After step {}", number(last)),
                    (None, None) => empty_list_name(scene, &by_step, &target.slot.sequence),
                }
                .into()
            })
            .collect();
        let mut target_order: Vec<usize> = (0..scene.drop_targets.len()).collect();
        target_order.sort_by_key(|&at| {
            let rect = scene.drop_targets[at].rect;
            (rect.y, rect.x)
        });
        let heading_over = scene
            .drop_targets
            .iter()
            .map(|target| {
                let gap = target.rect;
                scene.columns.iter().position(|column| {
                    let heading = column.heading;
                    heading.x < gap.right()
                        && gap.x < heading.right()
                        && heading.y < gap.bottom()
                        && gap.y < heading.bottom()
                })
            })
            .collect();
        Self {
            by_step,
            words,
            target_names,
            target_order,
            heading_over,
            line_bounds: scene
                .lines
                .iter()
                .map(|line| around(&line.points))
                .collect(),
            undo_bounds: scene.undo_lane.as_ref().map_or_else(Vec::new, |lane| {
                lane.items.iter().map(|item| around(&item.line)).collect()
            }),
            any_moved: scene
                .boxes
                .iter()
                .any(sovra_core::workflows::FlowBox::is_moved),
        }
    }
}

/// The boxes of one list of steps, in order.
///
/// A scene does not say which list a box is in, so this reads it from what the
/// scene does say: a step's number is its parent's number and one more part,
/// and a step under an **If** sits in the column its tidy place is in.
fn members(
    scene: &FlowScene,
    by_step: &HashMap<StepId, usize>,
    sequence: &SequenceRef,
) -> Vec<usize> {
    let numbered = scene
        .boxes
        .iter()
        .enumerate()
        .filter_map(|(index, one)| Some((index, one, one.number.as_deref()?)));
    let (of, column) = match sequence {
        SequenceRef::Top => {
            return numbered
                .filter(|(_, _, number)| !number.contains('.'))
                .map(|(index, ..)| index)
                .collect();
        }
        SequenceRef::Then { of } | SequenceRef::Otherwise { of } => (
            of,
            scene
                .columns
                .iter()
                .find(|column| &column.sequence == sequence),
        ),
    };
    let (Some(column), Some(parent)) = (
        column,
        by_step
            .get(of)
            .and_then(|&at| scene.boxes[at].number.as_deref()),
    ) else {
        return Vec::new();
    };
    numbered
        .filter(|(_, one, number)| {
            let middle = one.tidy.x + one.rect.width / 2;
            number
                .strip_prefix(parent)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|rest| !rest.contains('.'))
                && middle >= column.rect.x
                && middle <= column.rect.right()
        })
        .map(|(index, ..)| index)
        .collect()
}

fn empty_list_name(
    scene: &FlowScene,
    by_step: &HashMap<StepId, usize>,
    sequence: &SequenceRef,
) -> String {
    match sequence {
        SequenceRef::Top => "The first step".to_owned(),
        SequenceRef::Then { of } | SequenceRef::Otherwise { of } => {
            let label = scene
                .columns
                .iter()
                .find(|column| &column.sequence == sequence)
                .map_or("this list", |column| column.label.as_str());
            match by_step
                .get(of)
                .and_then(|&at| scene.boxes[at].number.as_deref())
            {
                Some(number) => format!("In {label} of step {number}"),
                None => format!("In {label}"),
            }
        }
    }
}
