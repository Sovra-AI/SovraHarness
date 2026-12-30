//! What of a workflow a person says yes to before it runs, or before a test
//! run: the steps that reach something outside Sovra, and of those only what is
//! new.
//!
//! - Saying something in a chat, showing a notification, saving a note, asking,
//!   waiting, branching and stopping reach nothing outside Sovra. Nobody is
//!   asked about them.
//! - A step for the AI counts when something it is given was read from a file
//!   or came from an app, in the step before it or in any step before that. Not
//!   when all it is given is what the person typed.
//! - A step for the AI counts as well when its answer goes on to such a step, or
//!   decides in an **If** whether one is done: what it is asked is then part of
//!   what leaves Sovra. The same when a question shows it and such a step can
//!   still come after the question.
//! - Every other step counts.
//! - A question to a person reaches nothing by itself. What it asks counts all the
//!   same where a step that does can still come after it, whatever kind of answer
//!   it takes ([`Questions`]): answering it lets the run go on to that step. A step
//!   in the other way of an **If** never does, nor one past a **Stop**.
//!
//! What is new is what [`every_widening`] finds about those steps, other words
//! that are handed over among it, and two things beside that:
//!
//! - a question to the AI whose answer did not go anywhere before. Nobody was
//!   asked about its words then, even where what it was given to read was said;
//! - what an app or the AI is given of the result of a step that is new. The
//!   same step then sends something else.
//!
//! This leaves a sentence out only where nothing outside Sovra is reached, and
//! where the person wrote the other words with their own hand
//! ([`Asks::wrote`]): it never decides that a step may do something.
//!
//! A test run carries out only the steps that look ([`AskedFor::TestRun`]), so
//! only those count before one.

use std::collections::{BTreeMap, BTreeSet};

use super::questions::{Decides, Questions, Wrote};
use super::says::{Folders, Says};
use super::{Widening, WideningKind, every_widening_asked, given_otherwise};
use crate::workflows::builtin::BuiltinAction;
use crate::workflows::connected::only_looks;
use crate::workflows::definition::{
    Definition, DoStep, Input, Reference, Step, StepId, When, input_references, references_of,
};
use crate::workflows::effects::{ActionCatalogue, EffectClass};
use crate::workflows::shown::on_one_line;
use crate::workflows::summary::place_words;

/// What the person is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskedFor {
    /// Run it, or let it start by itself.
    Run,
    /// A test run, which really looks in folders and apps, really gives the AI
    /// what was read, and does nothing else.
    TestRun,
}

/// What is asked about, and what needs no question.
#[derive(Clone, Copy)]
pub(crate) struct Asks<'a> {
    pub about: AskedFor,
    pub wrote: Wrote<'a>,
}

/// What a person is asked to say yes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewInWorkflow {
    /// One sentence for each new thing, which goes on after "this will":
    /// `Move the file "a.pdf" into "Paid".`
    pub sentences: Vec<String>,
    /// The places those steps name that a sentence has only the last name of,
    /// each in full and in quotes: `"/home/sam/Paid"`.
    pub places: Vec<String>,
    /// A text or a list in the sentences was too long and is cut. Each says how
    /// much of it is missing.
    pub cut: bool,
    /// By its place in the list, the step a sentence that is cut is about. All
    /// of it can be read there.
    pub whole_in: BTreeMap<usize, StepId>,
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
#[cfg(test)]
pub(crate) fn all_that_reaches_outside(
    now: &Definition,
    catalogue: &ActionCatalogue,
) -> NewInWorkflow {
    new_outside(None, now, catalogue, Asks::before_a_run())
}

/// What `now` can do outside Sovra that `agreed` could not, whoever wrote it.
#[cfg(test)]
pub(crate) fn new_outside_since(
    agreed: &Definition,
    now: &Definition,
    catalogue: &ActionCatalogue,
) -> NewInWorkflow {
    new_outside(Some(agreed), now, catalogue, Asks::before_a_run())
}

#[cfg(test)]
impl Asks<'static> {
    /// What is asked before a run, for a workflow nobody knows the writer of.
    const fn before_a_run() -> Self {
        Self {
            about: AskedFor::Run,
            wrote: &|_, _| false,
        }
    }
}

/// What `now` can do outside Sovra that the person has not agreed to. `agreed`
/// is what they last said yes to, when there is that and it can be read.
pub(crate) fn new_outside(
    agreed: Option<&Definition>,
    now: &Definition,
    catalogue: &ActionCatalogue,
    asks: Asks<'_>,
) -> NewInWorkflow {
    let reach_of = |definition| match asks.about {
        AskedFor::Run => Reach::of(definition),
        AskedFor::TestRun => Reach::of_a_test_run(definition, catalogue),
    };
    let reach = reach_of(now);
    let says = Says::new(now, catalogue);
    let Some(agreed) = agreed else {
        let mut said = Said::new(says, catalogue, asks.about);
        for step in does(now).filter(|step| reach.outside(&step.id)) {
            said.step(step);
        }
        return said.new;
    };
    let was = reach_of(agreed);
    let questions = Questions::new(agreed, now, asks.wrote);
    let found = every_widening_asked(agreed, now, catalogue, &reach);
    let own_words = |one: &Widening| {
        one.kind == WideningKind::OtherWords
            && one
                .steps
                .iter()
                .all(|step| only_own_words(agreed, now, step, asks.wrote))
    };
    let about_reach: BTreeSet<&StepId> = found
        .iter()
        .map(|(one, _)| one)
        .filter(|one| is_about_reach(one.kind) && !own_words(one))
        .flat_map(|one| &one.steps)
        .collect();
    let before = Reach::of(agreed);
    // Under its name, or it is a new one and said for that.
    let only_now = |step: &DoStep| {
        matches!(agreed.find(&step.id), Some(Step::Do(old)) if old.action == step.action)
            && reach.tells_more(&step.id, &before, &step.id)
    };
    let mut said = Said::new(says.since(agreed), catalogue, asks.about);
    let mut told: BTreeSet<&StepId> = BTreeSet::new();
    for step in does(now).filter(|step| reach.outside(&step.id)) {
        if about_reach.contains(&step.id)
            || only_now(step)
            || reach.is_given_more(&step.id, &was)
            || questions.hands_another_answer(step)
            || reach.sends_on(step, &told, catalogue)
        {
            said.step(step);
            told.insert(&step.id);
        }
    }
    for (one, cut) in &found {
        let counts = match one.kind {
            // Nothing starts a test run but the person, once.
            WideningKind::WhenChanged | WideningKind::LimitRaised
                if asks.about == AskedFor::TestRun =>
            {
                false
            }
            // Not what the person wrote themselves.
            WideningKind::OtherQuestion => {
                let mut asked = one.steps.iter();
                asked.any(|ask| questions.is_another(ask, &reach))
            }
            WideningKind::IfChanged => {
                let mut ifs = one.steps.iter();
                reach.matters(one, &was, now.when)
                    && ifs.any(|step| questions.decides(step) != Decides::AsBefore)
            }
            kind => !is_about_reach(kind) && reach.matters(one, &was, now.when),
        };
        if counts {
            said.words(one.words.clone(), *cut, one.steps.first());
        }
    }
    said.new
}

/// Every **Do** step of `definition`, in the order of the step list.
fn does(definition: &Definition) -> impl Iterator<Item = &DoStep> {
    let rows = definition.outline().into_iter();
    rows.filter_map(|row| match row.step {
        Step::Do(step) => Some(step),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    })
}

/// Whether all that `step` is given otherwise than in `agreed` is what the
/// person wrote themselves. What an earlier step gives is not anybody's own
/// words: handing over another result than before is asked about.
fn only_own_words(agreed: &Definition, now: &Definition, step: &StepId, wrote: Wrote<'_>) -> bool {
    let (Some(Step::Do(old)), Some(Step::Do(step))) = (agreed.find(step), now.find(step)) else {
        return false;
    };
    old.action == step.action
        && old.connection == step.connection
        && given_otherwise(old, step).into_iter().all(|name| {
            let (before, now) = (results_in(old, name), results_in(step, name));
            wrote(&step.id, name) && now.iter().all(|result| before.contains(result))
        })
}

/// What earlier steps give that `step` hands over as `name`.
fn results_in<'a>(step: &'a DoStep, name: &str) -> Vec<&'a Reference> {
    let mut found = Vec::new();
    if let Some(input) = step.inputs.get(name) {
        input_references(input, &mut found);
    }
    found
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
        | WideningKind::LooserClass
        | WideningKind::OtherWords => true,
        WideningKind::UndoChanged
        | WideningKind::RunsInOtherCases
        | WideningKind::RunsMoreOften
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
        | WideningKind::WhenChanged
        | WideningKind::OtherQuestion => false,
    }
}

/// Which steps of a workflow reach outside Sovra.
pub(super) struct Reach {
    /// Every step's place in the order of the step list.
    order: BTreeMap<StepId, usize>,
    outside: BTreeSet<StepId>,
    /// The steps whose result goes on to one that reaches outside, or decides
    /// whether one is done, by itself or in what a question shows.
    goes_on: BTreeSet<StepId>,
    /// Those of them an **If** looks at to decide that.
    decides: BTreeSet<StepId>,
    /// By step: what of its result is given to the steps that reach outside.
    handed: BTreeMap<StepId, Vec<Reference>>,
    /// For each question to the AI: the steps whose reading ends up in it.
    given: BTreeMap<StepId, BTreeSet<StepId>>,
    /// Every step whose result ends up in what this one is given, however many
    /// steps it goes through.
    rests_on: BTreeMap<StepId, BTreeSet<StepId>>,
    /// The steps from which one that reaches outside can still be reached.
    leads: BTreeSet<StepId>,
}

impl Reach {
    pub(super) fn of(definition: &Definition) -> Self {
        Self::through(definition, &|_| true)
    }

    /// The same of a test run, which carries out only the steps that look, and
    /// of those none that needs what a step gives that was not carried out.
    fn of_a_test_run(definition: &Definition, catalogue: &ActionCatalogue) -> Self {
        let shown_only = only_shown_in_a_test_run(definition, catalogue);
        Self::through(definition, &|step| !shown_only.contains(step))
    }

    /// `carried_out` says which steps are done and not only shown.
    fn through(definition: &Definition, carried_out: &dyn Fn(&StepId) -> bool) -> Self {
        let rows = definition.outline();
        let mut order = BTreeMap::new();
        let mut outside = BTreeSet::new();
        let mut given = BTreeMap::new();
        let mut rests_on: BTreeMap<StepId, BTreeSet<StepId>> = BTreeMap::new();
        // Where what each step gives back was read, as far back as it goes. A
        // step only uses results of steps before it, so one pass finds all.
        let mut read_by: BTreeMap<&StepId, BTreeSet<StepId>> = BTreeMap::new();
        for (index, row) in rows.iter().enumerate() {
            order.entry(row.step.id().clone()).or_insert(index);
            // An answer is what a person said, whatever the question shows.
            let Step::Do(step) = row.step else {
                continue;
            };
            if !carried_out(&step.id) {
                continue;
            }
            let mut under = BTreeSet::new();
            for used in references_of(row.step) {
                under.insert(used.step.clone());
                under.extend(rests_on.get(&used.step).into_iter().flatten().cloned());
            }
            rests_on.insert(step.id.clone(), under);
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
        // The other way round: a step uses only results of steps before it, and
        // an If decides about the steps in it and after it.
        let mut goes_on = BTreeSet::new();
        let mut decides = BTreeSet::new();
        let mut handed: BTreeMap<StepId, Vec<Reference>> = BTreeMap::new();
        let leads = leading_to(definition, &outside);
        for row in rows.iter().rev() {
            match row.step {
                Step::Do(step) => {
                    let sends_it_on =
                        outside.contains(&step.id) && matches!(kind_of(step), Kind::Outside);
                    if sends_it_on || (carried_out(&step.id) && goes_on.contains(&step.id)) {
                        for from in references_of(row.step) {
                            goes_on.insert(from.step.clone());
                            let handed = handed.entry(from.step.clone()).or_default();
                            handed.push(from.clone());
                        }
                    }
                }
                Step::If(step) if leads.contains(&step.id) => {
                    for from in references_of(row.step) {
                        goes_on.insert(from.step.clone());
                        decides.insert(from.step.clone());
                    }
                }
                // A person answers what the question shows, and that lets the run go
                // on to whatever comes after.
                Step::AskMeFirst(ask) if leads.contains(&ask.id) => {
                    let shown = references_of(row.step).into_iter();
                    goes_on.extend(shown.map(|from| from.step.clone()));
                }
                Step::If(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => {}
            }
        }
        let going_on = does(definition).filter(|step| carried_out(&step.id));
        let going_on = going_on.filter(|step| goes_on.contains(&step.id));
        outside.extend(going_on.map(|step| step.id.clone()));
        Self {
            order,
            outside,
            goes_on,
            decides,
            handed,
            given,
            rests_on,
            leads,
        }
    }

    pub(super) fn outside(&self, step: &StepId) -> bool {
        self.outside.contains(step)
    }

    /// Whether the sentence of `step` has everything it is given, because that leaves
    /// Sovra. Of an AI step whose answer stays here it only says what was read for it.
    pub(super) fn tells_all(&self, step: &StepId) -> bool {
        if self.given.contains_key(step) {
            self.goes_on(step)
        } else {
            self.outside(step)
        }
    }

    /// Whether the sentence of `step` has something the one of `old`, the same step in
    /// the workflow `was` is about, did not have.
    pub(super) fn tells_more(&self, step: &StepId, was: &Self, old: &StepId) -> bool {
        !was.outside(old) || (self.tells_all(step) && !was.tells_all(old))
    }

    /// Whether what `step` gives goes on to a step that reaches outside Sovra,
    /// or decides whether one is done.
    pub(super) fn goes_on(&self, step: &StepId) -> bool {
        self.goes_on.contains(step)
    }

    /// Whether an **If** looks at what `step` gives to decide whether something
    /// outside Sovra is reached.
    pub(super) fn is_decided_by(&self, step: &StepId) -> bool {
        self.decides.contains(step)
    }

    /// What of the result of `step` is given to the steps that reach outside
    /// Sovra, or to the AI on the way there.
    pub(super) fn handed(&self, step: &StepId) -> &[Reference] {
        self.handed.get(step).map_or(&[], Vec::as_slice)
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

    /// Whether `step` hands what one of the `new` steps gives to an app or the AI.
    pub(super) fn sends_on(
        &self,
        step: &DoStep,
        new: &BTreeSet<&StepId>,
        catalogue: &ActionCatalogue,
    ) -> bool {
        catalogue.facts(&step.action).leaves_computer
            && self
                .rests_on
                .get(&step.id)
                .is_some_and(|under| under.iter().any(|from| new.contains(from)))
    }

    /// Whether anything outside Sovra can still be reached once a run is at `step`.
    pub(super) fn reaches_from(&self, step: &StepId) -> bool {
        self.leads.contains(step)
    }

    /// Whether anything outside Sovra stands at or after `step` in the step list,
    /// whichever way leads there.
    fn stands_before_some(&self, step: &StepId) -> bool {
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
            // They are there still, so what matters is what they lead to.
            WideningKind::IfChanged | WideningKind::OtherQuestion => one
                .steps
                .iter()
                .any(|step| was.reaches_from(step) || self.reaches_from(step)),
            // What stood in the way of the steps after it. It can be what kept one of
            // them from being reached, so here its place in the list counts.
            WideningKind::QuestionMoved
            | WideningKind::NotYesOrNo
            | WideningKind::MorePeopleMayAnswer
            | WideningKind::LongerToAnswer
            | WideningKind::CarriesOnUnanswered => one
                .steps
                .iter()
                .any(|step| was.stands_before_some(step) || self.stands_before_some(step)),
            // It is gone, and what has its name now is something else.
            WideningKind::QuestionRemoved | WideningKind::StopRemoved => {
                let mut gone = one.steps.iter();
                gone.any(|step| was.stands_before_some(step))
            }
            WideningKind::NewAction
            | WideningKind::NewConnection
            | WideningKind::LeavesThisComputer
            | WideningKind::SendsSomewhereNew
            | WideningKind::ReadsSomewhereNew
            | WideningKind::ChangesSomewhereNew
            | WideningKind::LooserClass
            | WideningKind::OtherWords
            | WideningKind::UndoChanged
            | WideningKind::RunsInOtherCases
            | WideningKind::RunsMoreOften
            | WideningKind::RunsSooner => one.steps.iter().any(|step| self.outside(step)),
        }
    }
}

/// The steps from which one of `wanted` can still be reached: it is one of them, or one
/// comes later on a way that goes through it. The two ways of an **If** never lead to each
/// other, and nothing comes after a **Stop**. A test run goes no other way: where it
/// follows both ways of an **If** it carries out nothing in them and nothing after them.
fn leading_to(definition: &Definition, wanted: &BTreeSet<StepId>) -> BTreeSet<StepId> {
    /// Whether one of them can be reached from the start of `steps`, when `after` says
    /// whether one can from their end.
    fn walk(
        steps: &[Step],
        mut after: bool,
        wanted: &BTreeSet<StepId>,
        found: &mut BTreeSet<StepId>,
    ) -> bool {
        for step in steps.iter().rev() {
            after = match step {
                Step::Do(step) => after || wanted.contains(&step.id),
                Step::If(step) => {
                    let then = walk(&step.then, after, wanted, found);
                    let otherwise = walk(&step.otherwise, after, wanted, found);
                    then || otherwise
                }
                Step::Stop(_) => false,
                Step::AskMeFirst(_) | Step::Wait(_) => after,
            };
            if after {
                found.insert(step.id().clone());
            }
        }
        after
    }
    let mut found = BTreeSet::new();
    walk(&definition.steps, false, wanted, &mut found);
    found
}

/// The steps a test run only shows: every one that does more than look, and those
/// that need what such a step gives.
pub(in crate::workflows) fn only_shown_in_a_test_run<'a>(
    definition: &'a Definition,
    catalogue: &ActionCatalogue,
) -> BTreeSet<&'a StepId> {
    let mut shown_only: BTreeSet<&StepId> = BTreeSet::new();
    for step in does(definition) {
        // By its mildest class: a step is not left out here because one call of
        // it can turn out to be stricter.
        let looks = catalogue
            .get(&step.action)
            .is_some_and(|spec| only_looks(&step.action, spec.class(), spec.leaves_computer()));
        let mut given = Vec::new();
        for input in step.inputs.values() {
            input_references(input, &mut given);
        }
        if !looks || given.iter().any(|from| shown_only.contains(&from.step)) {
            shown_only.insert(&step.id);
        }
    }
    shown_only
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
    folders: Folders,
    new: NewInWorkflow,
}

impl<'a> Said<'a> {
    fn new(says: Says<'a>, catalogue: &'a ActionCatalogue, about: AskedFor) -> Self {
        Self {
            says,
            catalogue,
            folders: match about {
                AskedFor::Run => Folders::ByLastName,
                // Its sentences are all that is shown.
                AskedFor::TestRun => Folders::InFull,
            },
            new: NewInWorkflow::default(),
        }
    }

    fn step(&mut self, does: &DoStep) {
        let words = self.says.step(does, self.folders);
        let cut = self.says.has_cut();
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
        self.words(words, cut, Some(&does.id));
    }

    fn words(&mut self, words: String, cut: bool, about: Option<&StepId>) {
        let said = &mut self.new;
        said.cut |= cut;
        let known = said.sentences.iter().position(|one| *one == words);
        let at = known.unwrap_or_else(|| {
            said.sentences.push(words);
            said.sentences.len() - 1
        });
        if let (true, Some(step)) = (cut, about) {
            said.whole_in.entry(at).or_insert_with(|| step.clone());
        }
    }
}

#[cfg(test)]
mod tests;
