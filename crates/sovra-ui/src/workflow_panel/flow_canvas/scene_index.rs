//! What the picture works out once from a scene, so that drawing a frame only
//! reads: the words read out for every box, the order the keyboard walks the
//! gaps in, and the room each line takes.

use std::collections::HashMap;

use gpui_kit::SharedString;
use sovra_core::workflows::{FlowBox, FlowRect, FlowScene, StepApp, StepId};

use super::super::words::visible;
use super::viewport::around;

/// The words read out and shown for one box.
#[derive(Debug, Clone)]
pub(super) struct BoxWords {
    /// "When. I press Run.", or "Step 2.1, Do. " and the sentence: the box's
    /// accessible name.
    pub(super) name: SharedString,
    /// "step 2.1", or "the start" for the **When**: how a sentence refers to it.
    pub(super) short: SharedString,
    /// The sentence in the box. It has no kind word: the header says the kind.
    pub(super) sentence: SharedString,
    /// What the box is called beside its number: "Do", or "Do in Notion" for a step in
    /// a connected app.
    pub(super) kind: SharedString,
    /// Its marks in one sentence, empty when it has none.
    pub(super) marks: String,
}

/// "Do", or "Do in Notion": a step in a connected app is told from Sovra's own by its
/// words, wherever its box is drawn or read out.
fn kind_words(one: &FlowBox) -> String {
    let kind = one.kind.words();
    match &one.app {
        None => kind.to_owned(),
        Some(StepApp::Named(app)) => format!("{kind} in {}", visible(app)),
        Some(app @ StepApp::NotHere) => format!("{kind}: {}", app.words()),
    }
}

#[derive(Debug)]
pub(super) struct SceneIndex {
    pub(super) by_step: HashMap<StepId, usize>,
    pub(super) words: Vec<BoxWords>,
    /// What each drop target is called, as the scene names it.
    pub(super) target_names: Vec<SharedString>,
    /// For each column, the drop target directly under its heading: the gap
    /// above the column's first step. `None` for a column with no steps.
    pub(super) gap_under_heading: Vec<Option<usize>>,
    /// The room each line takes, to leave out the ones off screen.
    pub(super) line_bounds: Vec<FlowRect>,
    /// The same for the line to each undo item.
    pub(super) undo_bounds: Vec<FlowRect>,
    /// The same for the short line into the gap after the last step.
    pub(super) tail_bounds: FlowRect,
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
                // A sentence can hold the workflow's own words.
                let sentence = visible(one.sentence.trim());
                let kind = kind_words(one);
                let (name, short) = match &one.number {
                    Some(number) => (
                        format!("Step {number}, {kind}. {sentence}"),
                        format!("step {number}"),
                    ),
                    None => (format!("{kind}. {sentence}"), "the start".to_owned()),
                };
                let marks = one
                    .marks
                    .iter()
                    .map(|mark| format!("{}.", mark.words()))
                    .collect::<Vec<_>>()
                    .join(" ");
                BoxWords {
                    name: name.into(),
                    kind: kind.into(),
                    short: short.into(),
                    sentence: SharedString::from(sentence.into_owned()),
                    marks,
                }
            })
            .collect();
        let gap_under_heading = scene
            .columns
            .iter()
            .map(|column| {
                let heading = column.heading;
                scene.drop_targets.iter().position(|target| {
                    !target.empty_list
                        && target.slot.sequence == column.sequence
                        && target.rect.y == heading.bottom()
                })
            })
            .collect();
        Self {
            by_step,
            words,
            target_names: scene
                .drop_targets
                .iter()
                .map(|target| SharedString::from(target.name.clone()))
                .collect(),
            gap_under_heading,
            line_bounds: scene
                .lines
                .iter()
                .map(|line| around(&line.points))
                .collect(),
            undo_bounds: scene.undo_lane.as_ref().map_or_else(Vec::new, |lane| {
                lane.items.iter().map(|item| around(&item.line)).collect()
            }),
            tail_bounds: around(&scene.tail.points),
            any_moved: scene.boxes.iter().any(FlowBox::is_moved),
        }
    }
}
