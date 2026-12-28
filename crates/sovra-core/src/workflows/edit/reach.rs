//! What of a workflow a person says yes to before it runs: the steps that
//! reach something outside Sovra, and of those only what is new.
//!
//! - Saying something in a chat, showing a notification, saving a note, asking,
//!   waiting, branching and stopping reach nothing outside Sovra. Nobody is
//!   asked about them.
//! - A step for the AI counts when something it is given was read from a file
//!   or came from an app, in the step before it or in any step before that. Not
//!   when all it is given is what the person typed.
//! - Every other step counts.
//!
//! What is new is what [`every_widening`] finds, about those steps. This leaves a
//! sentence out only where nothing outside Sovra is reached: it never decides
//! that a step may do something.

use std::collections::{BTreeMap, BTreeSet};

use super::says::{Folders, Says};
use super::{Widening, WideningKind, every_widening};
use crate::workflows::builtin::BuiltinAction;
use crate::workflows::definition::{Definition, DoStep, Input, Step, StepId, When, references_of};
use crate::workflows::effects::{ActionCatalogue, EffectClass};
use crate::workflows::shown::on_one_line;
use crate::workflows::summary::place_words;

/// What a person is asked to say yes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewInWorkflow {
    /// One sentence for each new thing, which goes on after "this will":
    /// `Move the file "a.pdf" into "Paid".`
    pub sentences: Vec<String>,
    /// The places those steps name that a sentence has only the last name of,
    /// each in full and in quotes: `"/home/sam/Paid"`.
    pub places: Vec<String>,
}

impl NewInWorkflow {
    pub fn is_empty(&self) -> bool {
        self.sentences.is_empty()
    }
}

/// Whether `definition` has a step that sends something out of Sovra or changes
/// something there, as far as anyone has said what its steps do. Reading does
/// not count.
pub fn sends_or_changes_outside(definition: &Definition, catalogue: &ActionCatalogue) -> bool {
    let reach = Reach::of(definition);
    definition.outline().iter().any(|row| match row.step {
        Step::Do(step) if reach.outside(&step.id) => {
            let facts = catalogue.facts(&step.action);
            facts.leaves_computer || facts.strictest_class(&step.inputs) != EffectClass::Reads
        }
        Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => false,
    })
}

/// Everything in `now` that reaches outside Sovra, for a person who has agreed
/// to nothing in it yet.
pub fn all_that_reaches_outside(now: &Definition, catalogue: &ActionCatalogue) -> NewInWorkflow {
    let reach = Reach::of(now);
    let mut said = Said::new(Says::new(now, catalogue), catalogue);
    for row in now.outline() {
        if let Step::Do(step) = row.step
            && reach.outside(&step.id)
        {
            said.step(step);
        }
    }
    said.new
}

/// What `now` can do outside Sovra that `agreed` could not.
pub fn new_outside_since(
    agreed: &Definition,
    now: &Definition,
    catalogue: &ActionCatalogue,
) -> NewInWorkflow {
    let was = Reach::of(agreed);
    let reach = Reach::of(now);
    let found = every_widening(agreed, now, catalogue);
    let about_reach: BTreeSet<&StepId> = found
        .iter()
        .filter(|one| is_about_reach(one.kind))
        .flat_map(|one| &one.steps)
        .collect();
    let mut said = Said::new(Says::new(now, catalogue).since(agreed), catalogue);
    for row in now.outline() {
        if let Step::Do(step) = row.step
            && reach.outside(&step.id)
            && (about_reach.contains(&step.id) || reach.is_given_more(&step.id, &was))
        {
            said.step(step);
        }
    }
    for one in found {
        if !is_about_reach(one.kind) && reach.matters(&one, &was, now.when) {
            said.words(one.words);
        }
    }
    said.new
}

/// Whether a widening of this kind is said by the sentence of the step it is
/// about, which has what it does and where.
pub(super) const fn is_about_reach(kind: WideningKind) -> bool {
    match kind {
        WideningKind::NewAction
        | WideningKind::NewConnection
        | WideningKind::LeavesThisComputer
        | WideningKind::SendsSomewhereNew
        | WideningKind::ReadsSomewhereNew
        | WideningKind::ChangesSomewhereNew
        | WideningKind::LooserClass => true,
        WideningKind::UndoChanged
        | WideningKind::RunsInOtherCases
        | WideningKind::QuestionRemoved
        | WideningKind::QuestionMoved
        | WideningKind::NotYesOrNo
        | WideningKind::MorePeopleMayAnswer
        | WideningKind::LongerToAnswer
        | WideningKind::CarriesOnUnanswered
        | WideningKind::RunsSooner
        | WideningKind::StopRemoved
        | WideningKind::IfChanged
        | WideningKind::LimitRaised
        | WideningKind::WhenChanged => false,
    }
}

/// Which steps of a workflow reach outside Sovra.
pub(super) struct Reach {
    /// Every step's place in the order of the step list.
    order: BTreeMap<StepId, usize>,
    outside: BTreeSet<StepId>,
    /// For each question to the AI: the steps whose reading ends up in it.
    given: BTreeMap<StepId, BTreeSet<StepId>>,
}

impl Reach {
    pub(super) fn of(definition: &Definition) -> Self {
        let mut order = BTreeMap::new();
        let mut outside = BTreeSet::new();
        let mut given = BTreeMap::new();
        // Where what each step gives back was read, as far back as it goes. A
        // step only uses results of steps before it, so one pass finds all.
        let mut read_by: BTreeMap<&StepId, BTreeSet<StepId>> = BTreeMap::new();
        for (index, row) in definition.outline().into_iter().enumerate() {
            order.entry(row.step.id().clone()).or_insert(index);
            // An answer is what a person said, whatever the question shows.
            let Step::Do(step) = row.step else {
                continue;
            };
            let mut from: BTreeSet<StepId> = references_of(row.step)
                .into_iter()
                .filter_map(|reference| read_by.get(&reference.step))
                .flatten()
                .cloned()
                .collect();
            let reaches = match kind_of(step) {
                Kind::StaysInSovra => false,
                Kind::AsksTheAi => {
                    given.insert(step.id.clone(), from.clone());
                    !from.is_empty()
                }
                Kind::Outside => {
                    from.insert(step.id.clone());
                    true
                }
            };
            if reaches {
                outside.insert(step.id.clone());
            }
            read_by.insert(&step.id, from);
        }
        Self {
            order,
            outside,
            given,
        }
    }

    pub(super) fn outside(&self, step: &StepId) -> bool {
        self.outside.contains(step)
    }

    /// The steps whose reading ends up in the question to the AI `step`, in
    /// the order of the step list.
    pub(super) fn given_to(&self, step: &StepId) -> Vec<&StepId> {
        let mut from: Vec<&StepId> = self.given.get(step).into_iter().flatten().collect();
        from.sort_by_key(|step| self.order.get(*step));
        from
    }

    /// Whether a question to the AI is given what some step read that it was
    /// not given in the workflow `was` is about.
    fn is_given_more(&self, step: &StepId, was: &Self) -> bool {
        self.given.get(step).is_some_and(|now| {
            was.given
                .get(step)
                .map_or(!now.is_empty(), |before| !now.is_subset(before))
        })
    }

    /// Whether anything outside Sovra is reached at or after `step`.
    fn reaches_from(&self, step: &StepId) -> bool {
        self.order.get(step).is_some_and(|from| {
            self.outside
                .iter()
                .any(|outside| self.order.get(outside).is_some_and(|at| at >= from))
        })
    }

    /// Whether `one` lets a step do something outside Sovra that it could not
    /// do in the workflow `was` is about.
    pub(super) fn matters(&self, one: &Widening, was: &Self, when: When) -> bool {
        match one.kind {
            // A person who starts it by hand is there each time.
            WideningKind::WhenChanged => match when {
                When::ByHand => false,
                When::AtATime { .. } => !self.outside.is_empty(),
            },
            WideningKind::LimitRaised => !self.outside.is_empty(),
            // What stood in the way of the steps after it.
            WideningKind::QuestionRemoved
            | WideningKind::QuestionMoved
            | WideningKind::NotYesOrNo
            | WideningKind::MorePeopleMayAnswer
            | WideningKind::LongerToAnswer
            | WideningKind::CarriesOnUnanswered
            | WideningKind::StopRemoved
            | WideningKind::IfChanged => one
                .steps
                .iter()
                .any(|step| was.reaches_from(step) || self.reaches_from(step)),
            WideningKind::NewAction
            | WideningKind::NewConnection
            | WideningKind::LeavesThisComputer
            | WideningKind::SendsSomewhereNew
            | WideningKind::ReadsSomewhereNew
            | WideningKind::ChangesSomewhereNew
            | WideningKind::LooserClass
            | WideningKind::UndoChanged
            | WideningKind::RunsInOtherCases
            | WideningKind::RunsSooner => one.steps.iter().any(|step| self.outside(step)),
        }
    }
}

enum Kind {
    StaysInSovra,
    AsksTheAi,
    Outside,
}

fn kind_of(step: &DoStep) -> Kind {
    match BuiltinAction::named(&step.action) {
        Some(
            BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteSave
            | BuiltinAction::NoteRemove,
        ) => Kind::StaysInSovra,
        Some(BuiltinAction::AiAnswer | BuiltinAction::AiYesNo) => Kind::AsksTheAi,
        Some(
            BuiltinAction::FilesList
            | BuiltinAction::FilesReadText
            | BuiltinAction::FilesCopy
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMove
            | BuiltinAction::FilesMoveBack
            | BuiltinAction::FilesMakeFolder,
        )
        // An app's, or one nobody has described.
        | None => Kind::Outside,
    }
}

/// The sentences as they are gathered, each once.
struct Said<'a> {
    says: Says<'a>,
    catalogue: &'a ActionCatalogue,
    new: NewInWorkflow,
}

impl<'a> Said<'a> {
    fn new(says: Says<'a>, catalogue: &'a ActionCatalogue) -> Self {
        Self {
            says,
            catalogue,
            new: NewInWorkflow::default(),
        }
    }

    fn step(&mut self, does: &DoStep) {
        let words = self.says.step(does, Folders::ByLastName);
        // Where what it gives the AI was read counts as well.
        let reads = self.says.read_for(does);
        let places = std::iter::once(does)
            .chain(reads)
            .filter_map(|does| Some((self.catalogue.get(&does.action)?, does)))
            .flat_map(|(spec, does)| {
                spec.places()
                    .filter_map(|(name, _)| does.inputs.get(name))
                    // One that is still to be chosen has no name in full.
                    .filter(|given| !matches!(given, Input::Blank { .. }))
                    .map(place_words)
            });
        for place in places {
            let place = on_one_line(&place);
            if !words.contains(&place) && !self.new.places.contains(&place) {
                self.new.places.push(place);
            }
        }
        self.words(words);
    }

    fn words(&mut self, words: String) {
        if !self.new.sentences.contains(&words) {
            self.new.sentences.push(words);
        }
    }
}

#[cfg(test)]
mod tests;
