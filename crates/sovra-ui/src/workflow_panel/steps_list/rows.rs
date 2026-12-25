//! The rows of the step list, worked out once from a workflow so that drawing
//! a frame only reads them.

use std::collections::{BTreeMap, HashMap};

use gpui_kit::SharedString;
use sovra_core::workflows::{
    BoxKind, Definition, Finding, FindingKind, FlowScene, MAX_READ_DEPTH, Mark, Report, Sentence,
    SequenceRef, Severity, Slot, Step, StepId,
};

use super::super::parts::shown;
use super::super::step_words::{blanks_of, kind_of, steps_inside};

/// One thing the checker found, as a row shows it.
#[derive(Debug, Clone)]
pub(super) struct Found {
    pub(super) severity: Severity,
    pub(super) message: SharedString,
}

/// One step, with everything its row shows.
#[derive(Debug, Clone)]
pub(super) struct StepRow {
    pub(super) step: StepId,
    /// "2.1".
    pub(super) number: SharedString,
    pub(super) kind: BoxKind,
    /// The sentence as `sovra_core::workflows::sentences` wrote it, with
    /// nothing in the workflow's own words hidden.
    pub(super) sentence: SharedString,
    /// "Step 2.1. " and the sentence: what a screen reader calls the row.
    pub(super) name: SharedString,
    /// "step 2.1": how another sentence refers to it.
    pub(super) short: SharedString,
    /// The person's own name for the step, in quotes so that it is not taken
    /// for Sovra's words.
    pub(super) label: Option<SharedString>,
    pub(super) marks: Vec<Mark>,
    /// The question of each blank still to be filled in.
    pub(super) blanks: Vec<SharedString>,
    pub(super) findings: Vec<Found>,
    /// Where the step is: its list, and its place in that list.
    pub(super) slot: Slot,
    /// How many steps sit under it. Zero unless it is an **If**.
    pub(super) inside: usize,
}

#[derive(Debug, Clone)]
pub(super) enum RowKind {
    /// What starts the workflow, and what the checker found about the
    /// workflow as a whole.
    When {
        sentence: SharedString,
        findings: Vec<Found>,
    },
    /// "Then" or "Otherwise", over the steps of that branch. `column` is its
    /// position in [`FlowScene::columns`].
    Heading {
        label: SharedString,
        column: usize,
    },
    /// A gap a step can go into: a position in [`FlowScene::drop_targets`].
    Gap {
        target: usize,
    },
    Step(Box<StepRow>),
}

#[derive(Debug, Clone)]
pub(super) struct Row {
    /// How many **If** steps are around it.
    pub(super) depth: usize,
    pub(super) kind: RowKind,
}

/// Every row, top to bottom, and where to find things in them.
#[derive(Debug, Default)]
pub(super) struct Rows {
    pub(super) all: Vec<Row>,
    pub(super) by_step: HashMap<StepId, usize>,
    /// The rows the arrow keys stop on: the **When**, then every step.
    pub(super) stops: Vec<usize>,
    /// Every gap in reading order: its row, then its drop target.
    pub(super) gaps: Vec<(usize, usize)>,
    /// The row of each drop target, when it has one.
    pub(super) gap_row: HashMap<usize, usize>,
    /// What each drop target is called, as the scene names it.
    pub(super) target_names: Vec<SharedString>,
}

/// What building the rows reads.
struct Builder<'a> {
    scene: &'a FlowScene,
    words: HashMap<&'a StepId, (&'a str, &'a str)>,
    labels: &'a BTreeMap<StepId, String>,
    found: HashMap<&'a StepId, Vec<&'a Finding>>,
    targets: HashMap<&'a Slot, usize>,
    boxes: HashMap<&'a StepId, usize>,
    columns: HashMap<&'a SequenceRef, usize>,
    /// Whether gaps get rows: only where a person may change the workflow.
    gaps: bool,
    out: Rows,
}

impl Rows {
    pub(super) fn build(
        definition: &Definition,
        sentences: &[Sentence],
        report: &Report,
        scene: &FlowScene,
        editable: bool,
    ) -> Self {
        let mut words = HashMap::new();
        for sentence in sentences {
            if let (Some(step), Some(number)) = (&sentence.step, &sentence.number) {
                // Two steps with one name: the first keeps it, as everywhere.
                words
                    .entry(step)
                    .or_insert((number.as_str(), sentence.text.as_str()));
            }
        }
        let mut found: HashMap<&StepId, Vec<&Finding>> = HashMap::new();
        let mut about_all = Vec::new();
        for finding in &report.findings {
            match &finding.step {
                // A blank is shown as a blank, which says the same thing.
                Some(_) if finding.kind == FindingKind::Blank => {}
                Some(step) => found.entry(step).or_default().push(finding),
                None => about_all.push(Found::of(finding)),
            }
        }
        let mut boxes = HashMap::new();
        for (at, one) in scene.boxes.iter().enumerate() {
            if let Some(step) = &one.step {
                boxes.entry(step).or_insert(at);
            }
        }
        let mut builder = Builder {
            scene,
            words,
            labels: &definition.editor.labels,
            found,
            targets: scene
                .drop_targets
                .iter()
                .enumerate()
                .map(|(at, target)| (&target.slot, at))
                .collect(),
            boxes,
            columns: scene
                .columns
                .iter()
                .enumerate()
                .map(|(at, column)| (&column.sequence, at))
                .collect(),
            gaps: editable,
            out: Self {
                target_names: scene
                    .drop_targets
                    .iter()
                    .map(|target| SharedString::from(target.name.clone()))
                    .collect(),
                ..Self::default()
            },
        };
        let when = sentences
            .iter()
            .find(|sentence| sentence.step.is_none())
            .map(|sentence| shown(sentence.text.clone()))
            .unwrap_or_default();
        builder.push(
            0,
            RowKind::When {
                sentence: when,
                findings: about_all,
            },
        );
        builder.list(&definition.steps, &SequenceRef::Top, 0);
        builder.out
    }

    /// The rows under the step at `row`: everything up to the next row that is
    /// no deeper than it.
    pub(super) fn under(&self, row: usize) -> std::ops::Range<usize> {
        let depth = self.all.get(row).map_or(0, |row| row.depth);
        let end = self
            .all
            .iter()
            .enumerate()
            .skip(row + 1)
            .find(|(_, later)| later.depth <= depth)
            .map_or(self.all.len(), |(at, _)| at);
        row + 1..end
    }

    pub(super) fn step(&self, row: usize) -> Option<&StepRow> {
        match &self.all.get(row)?.kind {
            RowKind::Step(step) => Some(step),
            RowKind::When { .. } | RowKind::Heading { .. } | RowKind::Gap { .. } => None,
        }
    }
}

impl Found {
    fn of(finding: &Finding) -> Self {
        Self {
            severity: finding.severity,
            message: shown(finding.message.clone()),
        }
    }
}

impl<'a> Builder<'a> {
    fn push(&mut self, depth: usize, kind: RowKind) {
        let at = self.out.all.len();
        match &kind {
            RowKind::When { .. } => self.out.stops.push(at),
            RowKind::Step(step) => {
                self.out.stops.push(at);
                self.out.by_step.entry(step.step.clone()).or_insert(at);
            }
            RowKind::Gap { target } => {
                self.out.gaps.push((at, *target));
                self.out.gap_row.insert(*target, at);
            }
            RowKind::Heading { .. } => {}
        }
        self.out.all.push(Row { depth, kind });
    }

    fn gap(&mut self, slot: &Slot, depth: usize) {
        if !self.gaps {
            return;
        }
        if let Some(target) = self.targets.get(slot).copied() {
            self.push(depth, RowKind::Gap { target });
        }
    }

    fn heading(&mut self, sequence: &SequenceRef, fallback: &str, depth: usize) {
        // The scene heads each column with the same word. A branch nested
        // too deep to draw has no column, and still has its word here.
        let column = self.columns.get(sequence).copied();
        let label = column
            .and_then(|at| self.scene.columns.get(at))
            .map_or(fallback, |column| column.label.as_str());
        self.push(
            depth,
            RowKind::Heading {
                label: SharedString::from(label.to_owned()),
                column: column.unwrap_or(usize::MAX),
            },
        );
    }

    fn list(&mut self, steps: &'a [Step], sequence: &SequenceRef, depth: usize) {
        for (index, step) in steps.iter().enumerate() {
            let slot = Slot::new(sequence.clone(), index);
            self.gap(&slot, depth);
            let id = step.id();
            let (number, sentence) = self.words.get(id).copied().unwrap_or_default();
            let sentence = shown(sentence.to_owned());
            let marks = self
                .boxes
                .get(id)
                .and_then(|at| self.scene.boxes.get(*at))
                .map(|one| one.marks.clone())
                .unwrap_or_default();
            let findings = self
                .found
                .get(id)
                .map(|found| found.iter().map(|finding| Found::of(finding)).collect())
                .unwrap_or_default();
            self.push(
                depth,
                RowKind::Step(Box::new(StepRow {
                    step: id.clone(),
                    number: SharedString::from(number.to_owned()),
                    kind: kind_of(step),
                    name: SharedString::from(format!("Step {number}. {sentence}")),
                    sentence,
                    short: SharedString::from(format!("step {number}")),
                    label: self
                        .labels
                        .get(id)
                        .filter(|label| !label.trim().is_empty())
                        .map(|label| shown(format!("\u{201c}{}\u{201d}", label.trim()))),
                    marks,
                    blanks: blanks_of(step).into_iter().map(shown).collect(),
                    findings,
                    slot,
                    inside: steps_inside(step),
                })),
            );
            if let Step::If(inner) = step
                && depth < MAX_READ_DEPTH
            {
                let then = SequenceRef::Then { of: id.clone() };
                self.heading(&then, "Then", depth + 1);
                self.list(&inner.then, &then, depth + 1);
                let otherwise = SequenceRef::Otherwise { of: id.clone() };
                self.heading(&otherwise, "Otherwise", depth + 1);
                self.list(&inner.otherwise, &otherwise, depth + 1);
            }
        }
        self.gap(&Slot::new(sequence.clone(), steps.len()), depth);
    }
}
