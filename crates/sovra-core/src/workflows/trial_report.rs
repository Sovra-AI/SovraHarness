//! What a trial run adds up to: whether it worked, and what it could not show.
//!
//! A trial run changes nothing, so it cannot prove that a workflow works. It
//! can show what each step would be given, and it can find the faults that
//! show before anything is done. Both functions here say which is which in
//! plain words, so that no screen has to decide what a trial did and did not
//! check.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::acted_from::ActedFrom;
use super::connected::{connected_app, connected_tool, only_looks};
use super::definition::{Definition, DefinitionHash, Step, StepId, When};
use super::effects::ActionName;
use super::run::{
    Asked, Assumption, AttemptOutcome, NotDone, Outcome, RunState, StopReason, WaitEnd, WaitId,
    Would, WouldDo, WouldEnd, WouldStep, cut_to,
};
use super::shown::{in_quotes, on_one_line, shortened};
use super::summary::{all_of_words, named_in, span_words, when_phrase};
use super::view::assumption_words;

/// The most steps one sentence names before it says "and 4 more".
const MAX_STEPS_NAMED: usize = 6;
/// The most places one sentence lists.
const MAX_PLACES_NAMED: usize = 4;
/// The longest one place is written out as, in bytes.
const MAX_PLACE_BYTES: usize = 200;
/// The most sentences [`trial_result`] gives as reasons.
const MAX_PROBLEMS: usize = 12;

/// The longest a sentence writes out the question a trial ended at, in
/// letters.
const MAX_QUESTION_CHARS: usize = 160;

/// How a trial ended, for the one sign and the one heading a screen gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TryEnd {
    /// It was shown to its end, and nothing was wrong.
    Worked,
    /// Something is wrong, and is to be put right before it can work.
    DidNotWork,
    /// Nobody answered its question, and the workflow ends there then.
    NobodyAnswered,
    /// A person said no to its question.
    SaidNo,
    /// A person pressed **Stop**.
    Stopped,
}

/// Why a trial ended before it had shown the whole workflow, when that was
/// what a person did, or did not do. The workflow did as it says, so there is
/// nothing to fix. It did not work either: what comes after was not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyEarly {
    NobodyAnswered,
    SaidNo,
    Stopped,
}

impl WhyEarly {
    /// What a person can do about it.
    const fn again(self) -> &'static str {
        match self {
            Self::NobodyAnswered => "Start it again and answer, to see the rest.",
            Self::SaidNo => "Start it again and answer yes, to see the rest.",
            Self::Stopped => "Start it again, to see the rest.",
        }
    }
}

/// A trial that ended early.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedEarly {
    pub why: WhyEarly,
    /// That it did, why, and what to do: `The test run ended early, because nobody
    /// answered "Send it?". Start the test run again and answer, to see the rest.` What
    /// keeps the workflow from being turned on is said in the same words.
    pub words: String,
}

impl EndedEarly {
    fn new(why: WhyEarly, because: &str) -> Self {
        Self {
            why,
            words: format!(
                "The test run ended early, because {because}. {}",
                why.again()
            ),
        }
    }

    /// `None` for any other way of ending.
    pub(super) fn of(state: &RunState, end: &Outcome) -> Option<Self> {
        let place = |from: &ActedFrom| {
            from.words()
                .map_or_else(String::new, |from| format!(", {from}"))
        };
        match end {
            Outcome::NobodyAnswered { step } => Some(Self::new(
                WhyEarly::NobodyAnswered,
                &format!("nobody answered {}", question_at(state, step)),
            )),
            Outcome::Refused { step, by, from } => Some(Self::new(
                WhyEarly::SaidNo,
                &format!(
                    "{} said no to {}{}",
                    named_in(by, "you"),
                    question_at(state, step),
                    place(from)
                ),
            )),
            Outcome::Stopped {
                why: StopReason::ByPerson { by, from },
            } => Some(Self::new(
                WhyEarly::Stopped,
                &format!("{} stopped it{}", named_in(by, "you"), place(from)),
            )),
            Outcome::Stopped {
                why: StopReason::Limit { .. },
            }
            | Outcome::Done
            | Outcome::StoppedByStep { .. }
            | Outcome::RefusedByGate { .. }
            | Outcome::Failed { .. }
            | Outcome::WorkflowGone
            | Outcome::Trial { .. } => None,
        }
    }
}

/// The question the step `id` asked last, in quotes.
fn question_at(state: &RunState, id: &StepId) -> String {
    let asked = (1..)
        .map_while(|round| state.wait(&WaitId::question(id, round)))
        .last()
        .map(|wait| &wait.opened.asked);
    match asked {
        Some(Asked::Question { text, .. }) => {
            in_quotes(&shortened(on_one_line(text).trim(), MAX_QUESTION_CHARS))
        }
        Some(Asked::CannotTell { .. } | Asked::Failed { .. }) | None => "a question".to_owned(),
    }
}

/// What turning a workflow on needs to know about a trial run of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrialResult {
    /// The version of the workflow that was tried. A trial of one version
    /// says nothing about another.
    pub definition: DefinitionHash,
    /// The trial was shown to its end with nothing failed, nothing refused,
    /// and nothing a real run could not do.
    pub worked: bool,
    /// Set when a person's silence, no or **Stop** ended it before it had
    /// shown everything.
    pub ended_early: Option<EndedEarly>,
    /// What is wrong, one sentence each. Empty when it worked, and when all
    /// there is to say is that it ended early.
    pub problems: Vec<String>,
}

impl TrialResult {
    /// How it ended, in one word. A fault counts before anything a person
    /// did: it is what there is to put right.
    pub fn end(&self) -> TryEnd {
        try_end(
            self.worked,
            !self.problems.is_empty(),
            self.ended_early.as_ref(),
        )
    }
}

/// How a trial ended, from what is known of it.
pub(crate) fn try_end(worked: bool, fault: bool, ended_early: Option<&EndedEarly>) -> TryEnd {
    if worked {
        return TryEnd::Worked;
    }
    if fault {
        return TryEnd::DidNotWork;
    }
    match ended_early.map(|early| early.why) {
        Some(WhyEarly::NobodyAnswered) => TryEnd::NobodyAnswered,
        Some(WhyEarly::SaidNo) => TryEnd::SaidNo,
        Some(WhyEarly::Stopped) => TryEnd::Stopped,
        None => TryEnd::DidNotWork,
    }
}

/// Whether a trial that ended like this shows that something is wrong.
///
/// The workflow has its own ways of ending. What a person did or did not do is
/// no fault either: it is in [`TrialResult::ended_early`].
const fn is_a_fault(end: &Outcome) -> bool {
    match end {
        Outcome::Done
        | Outcome::StoppedByStep { .. }
        | Outcome::Refused { .. }
        | Outcome::NobodyAnswered { .. }
        | Outcome::Stopped {
            why: StopReason::ByPerson { .. },
        } => false,
        Outcome::Stopped {
            why: StopReason::Limit { .. },
        }
        | Outcome::RefusedByGate { .. }
        | Outcome::Failed { .. }
        | Outcome::WorkflowGone
        | Outcome::Trial { .. } => true,
    }
}

/// Whether the trial run in `state` went through, for turning the workflow
/// on. `None` for a run that is not a trial, a trial that has not ended, and
/// a `definition` that is not the version the trial ran.
///
/// A trial that worked found no fault. It did not carry out any step that
/// changes or sends something: [`trial_notes`] says what that leaves open.
pub fn trial_result(state: &RunState, definition: &Definition) -> Option<TrialResult> {
    let tried = state.definition_hash()?;
    let outcome = state.outcome()?;
    if !state.is_trial() || definition.hash() != tried {
        return None;
    }
    let numbers = definition.numbers();
    let mut problems = Vec::new();
    let ended_early = EndedEarly::of(state, outcome.without_trial());
    let end = outcome.without_trial();
    if end.is_workflow_gone() {
        problems.push(
            "Sovra was closed before the test run got to the end of the workflow, and the copy it \
             was made from was not kept."
                .to_owned(),
        );
    } else if is_a_fault(end) {
        problems.push(format!(
            "The test run did not get to the end of the workflow. {}",
            outcome.words()
        ));
    }
    for row in definition.outline() {
        let Some(would) = state.would_of(row.step.id()) else {
            continue;
        };
        if !would.stops_a_real_run() {
            continue;
        }
        let why = match &would.would {
            Would::End {
                why: WouldEnd::Failed { reason },
            } => reason.clone(),
            Would::End {
                why: WouldEnd::Limit { limit },
            } => limit.words(),
            Would::Wait(_) => "What it waits for is further off than it may wait.".to_owned(),
            Would::Do(_) | Would::Ask(_) | Would::Stop { .. } | Would::EitherWay { .. } => {
                continue;
            }
        };
        problems.push(format!(
            "A real run would stop at step {}{}. {why}",
            row.number,
            on_which_way(&numbers, &would.assuming)
        ));
    }
    if problems.len() > MAX_PROBLEMS {
        let more = problems.len() - MAX_PROBLEMS;
        problems.truncate(MAX_PROBLEMS);
        problems.push(format!("And {more} more."));
    }
    Some(TrialResult {
        definition: tried,
        worked: problems.is_empty() && ended_early.is_none(),
        ended_early,
        problems,
    })
}

/// ", if the answer to step 2 is yes": the last answer a trial assumed on the
/// way to a step, to go inside a sentence. Empty when nothing was assumed.
fn on_which_way(numbers: &BTreeMap<StepId, String>, assuming: &[Assumption]) -> String {
    let Some(last) = assuming.last() else {
        return String::new();
    };
    let words = assumption_words(numbers, last);
    let words = words.trim_end_matches('.');
    let mut letters = words.chars();
    let lowered: String = letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default();
    format!(", {lowered}")
}

/// What one sentence of [`trial_notes`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialNoteKind {
    /// Steps that were really carried out: they only read.
    ReallyDone,
    /// Steps that would change something, and were only shown.
    NotDone,
    /// Steps that reach another computer, and were only shown.
    NotSent,
    /// Steps that only read and were still not done.
    NotRead,
    /// Steps that were shown with a stand-in among what they are given.
    StandIns,
    /// **If** steps whose answer was assumed both ways.
    AssumedBothWays,
    /// Questions that were shown and not asked.
    NotAsked,
    /// Questions a person answered: the answer counted only for the trial.
    AnsweredForTheTry,
    /// Questions treated as unanswered without waiting.
    NotWaitedFor,
    /// Waits that were noted and not made.
    DidNotWait,
    /// The trial was started by hand, whatever starts the workflow.
    StartedByHand,
    /// Nothing that changes or sends was checked for how it came out.
    OutcomeNotChecked,
}

/// One thing a trial run did not show, or did not check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrialNote {
    pub kind: TrialNoteKind,
    /// The steps it is about, in reading order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepId>,
    /// The sentence a person reads.
    pub text: String,
}

/// What the trial run in `state` did and did not check, in plain words: at
/// most one note of each [`TrialNoteKind`], in a fixed order. What was done or not done in
/// a connected app is a note of its own beside what was on this computer. Empty for a run
/// that is not a trial and for a `definition` that is not the version the
/// trial ran.
///
/// A screen shows these as they are under a finished trial. They are the
/// honest half of **Try it**: a trial shows what each step would be given,
/// and it does not show that a folder is there, that a message arrives, or
/// that anything ends up where it should.
pub fn trial_notes(state: &RunState, definition: &Definition) -> Vec<TrialNote> {
    if !state.is_trial() || state.definition_hash() != Some(definition.hash()) {
        return Vec::new();
    }
    let mut found = Found::default();
    for row in definition.outline() {
        let id = row.step.id();
        let number = row.number.as_str();
        if let Some(would) = state.would_of(id) {
            found.shown(state, id, number, would);
            continue;
        }
        match row.step {
            Step::Do(_) => {
                let done = state.attempts(id).iter().find(|attempt| {
                    matches!(attempt.outcome, Some(AttemptOutcome::Finished { .. }))
                });
                match done {
                    Some(done) if done.planned.leaves_computer => {
                        found.looked_up.add(id, number);
                        name_app(&mut found.looked_in, state, &done.planned.action);
                    }
                    Some(_) => found.really_done.add(id, number),
                    None => {}
                }
            }
            Step::AskMeFirst(_) => found.asked(state, id, number),
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
    }
    found.notes(definition)
}

/// Steps one note is about: their names, and their numbers as a person
/// reads them.
#[derive(Debug, Default)]
struct Steps {
    ids: Vec<StepId>,
    numbers: Vec<String>,
}

impl Steps {
    fn add(&mut self, id: &StepId, number: &str) {
        self.ids.push(id.clone());
        self.numbers.push(number.to_owned());
    }

    fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    fn one(&self) -> bool {
        self.ids.len() == 1
    }

    /// "Step 4", "Steps 4 and 5", "Steps 1, 2, 3, 4, 5, 6 and 3 more".
    fn words(&self) -> String {
        let lead = if self.one() { "Step" } else { "Steps" };
        format!("{lead} {}", self.listed())
    }

    /// "step 4", "steps 4 and 5": for the middle of a sentence.
    fn inside(&self) -> String {
        let lead = if self.one() { "step" } else { "steps" };
        format!("{lead} {}", self.listed())
    }

    fn listed(&self) -> String {
        let mut named: Vec<String> = self.numbers.iter().take(MAX_STEPS_NAMED).cloned().collect();
        if self.numbers.len() > MAX_STEPS_NAMED {
            named.push(format!("{} more", self.numbers.len() - MAX_STEPS_NAMED));
        }
        all_of_words(&named)
    }

    fn note(self, kind: TrialNoteKind, text: String) -> TrialNote {
        TrialNote {
            kind,
            steps: self.ids,
            text,
        }
    }
}

/// Adds the app `action` is in to `apps`, once, as the trial wrote it down.
fn name_app(apps: &mut Vec<String>, state: &RunState, action: &ActionName) {
    let app = state
        .trial_facts()
        .and_then(|trial| trial.actions.get(action))
        .and_then(|written| connected_app(action, &written.sentence));
    if let Some(app) = app
        && !apps.iter().any(|named| named == app)
    {
        apps.push(app.to_owned());
    }
}

/// "Notion", "Notion and Letters", "Notion, Letters and 3 more".
fn apps_named(apps: &[String]) -> String {
    if apps.is_empty() {
        return "a connected app".to_owned();
    }
    let mut named: Vec<String> = apps.iter().take(MAX_PLACES_NAMED).cloned().collect();
    if apps.len() > MAX_PLACES_NAMED {
        named.push(format!("{} more", apps.len() - MAX_PLACES_NAMED));
    }
    all_of_words(&named)
}

/// What a trial left behind, sorted by what there is to say about it.
#[derive(Debug, Default)]
struct Found {
    really_done: Steps,
    /// Really done too, in a connected app.
    looked_up: Steps,
    /// The connected apps the steps in `looked_up` really looked in.
    looked_in: Vec<String>,
    /// Steps that would change something in a connected app.
    not_changed: Steps,
    /// The connected apps the steps in `not_changed` would change something in.
    would_change: Vec<String>,
    not_done: Steps,
    /// The places the steps in `not_done` and `not_sent` would have reached,
    /// in full.
    places: Vec<String>,
    not_sent: Steps,
    not_read: Steps,
    stand_ins: Steps,
    both_ways: Steps,
    not_asked: Steps,
    answered: Steps,
    not_waited_for: Steps,
    did_not_wait: Steps,
    /// How long a real run would wait in all, over every wait that was noted.
    would_wait_ms: u64,
}

impl Found {
    fn shown(&mut self, state: &RunState, id: &StepId, number: &str, would: &WouldStep) {
        match &would.would {
            Would::Do(call) => {
                // One reason is given for each step: the one that would
                // hold even if every other were gone.
                let looks = only_looks(&call.action, call.class, call.leaves_computer);
                if !looks && connected_tool(&call.action).is_some() {
                    self.not_changed.add(id, number);
                    name_app(&mut self.would_change, state, &call.action);
                } else if call.leaves_computer && !looks {
                    self.not_sent.add(id, number);
                } else {
                    match call.why {
                        NotDone::Changes | NotDone::LeavesComputer => {
                            self.not_done.add(id, number);
                        }
                        NotDone::RestsOnStandIn | NotDone::NotSure => {
                            self.not_read.add(id, number);
                        }
                    }
                }
                if !call.stand_ins.is_empty() {
                    self.stand_ins.add(id, number);
                }
                self.places_of(state, call);
            }
            Would::Ask(ask) => {
                self.not_asked.add(id, number);
                let rests = ask
                    .covers
                    .as_ref()
                    .is_some_and(|covers| !covers.stand_ins.is_empty());
                if rests {
                    self.stand_ins.add(id, number);
                }
            }
            Would::Wait(wait) => {
                self.did_not_wait.add(id, number);
                self.would_wait_ms = self.would_wait_ms.saturating_add(wait.ms);
            }
            Would::EitherWay { .. } => self.both_ways.add(id, number),
            // What a real run would say or stop on is in the step itself
            // and in `trial_result`: there is nothing left unshown.
            Would::Stop { .. } | Would::End { .. } => {}
        }
    }

    /// A question that was asked for real.
    fn asked(&mut self, state: &RunState, id: &StepId, number: &str) {
        let rounds = (1..).map_while(|round| {
            let wait = WaitId::question(id, round);
            state.wait(&wait).map(|asked| (wait, asked))
        });
        let mut answered = false;
        let mut cut_short = false;
        for (wait, asked) in rounds {
            answered |= matches!(asked.end, Some(WaitEnd::Answered { .. }));
            cut_short |= state.was_cut_short(&wait);
        }
        if answered {
            self.answered.add(id, number);
        }
        if cut_short {
            self.not_waited_for.add(id, number);
        }
    }

    /// Notes every place `call` would have reached, written in the workflow.
    fn places_of(&mut self, state: &RunState, call: &WouldDo) {
        let facts = state.action_facts(&call.action);
        for (name, spec) in &facts.inputs {
            if spec.place.is_none() {
                continue;
            }
            let Some(super::definition::Value::Text(place)) = call.inputs.get(name) else {
                continue;
            };
            let place = in_quotes(&cut_to(place.clone(), MAX_PLACE_BYTES));
            if !self.places.contains(&place) {
                self.places.push(place);
            }
        }
    }

    fn notes(self, definition: &Definition) -> Vec<TrialNote> {
        let mut notes = Vec::new();
        let changed_or_sent =
            !self.not_done.is_empty() || !self.not_sent.is_empty() || !self.not_changed.is_empty();
        if !self.really_done.is_empty() {
            let text = if self.really_done.one() {
                format!(
                    "{} was really done: it only reads, and it stays on this computer.",
                    self.really_done.words()
                )
            } else {
                format!(
                    "{} were really done: they only read, and they stay on this computer.",
                    self.really_done.words()
                )
            };
            notes.push(self.really_done.note(TrialNoteKind::ReallyDone, text));
        }
        if !self.looked_up.is_empty() {
            let text = format!(
                "{} really looked in {}, which {} given the words to look for. Nothing was \
                 changed there.",
                self.looked_up.words(),
                apps_named(&self.looked_in),
                if self.looked_in.len() > 1 {
                    "were"
                } else {
                    "was"
                },
            );
            notes.push(self.looked_up.note(TrialNoteKind::ReallyDone, text));
        }
        if !self.not_changed.is_empty() {
            let apps = apps_named(&self.would_change);
            let text = if self.not_changed.one() {
                format!(
                    "{} was not really done, because it would change something in {apps}. Sovra \
                     could not check that it would work.",
                    self.not_changed.words()
                )
            } else {
                format!(
                    "{} were not really done, because they would change something in {apps}. \
                     Sovra could not check that they would work.",
                    self.not_changed.words()
                )
            };
            notes.push(self.not_changed.note(TrialNoteKind::NotDone, text));
        }
        if !self.not_done.is_empty() {
            let text = if self.not_done.one() {
                format!(
                    "{} was not really done, because it would change something. Sovra could \
                     not check that it would work.",
                    self.not_done.words()
                )
            } else {
                format!(
                    "{} were not really done, because they would change something. Sovra \
                     could not check that they would work.",
                    self.not_done.words()
                )
            };
            notes.push(self.not_done.note(TrialNoteKind::NotDone, text));
        }
        if !self.not_sent.is_empty() {
            let text = if self.not_sent.one() {
                format!(
                    "{} was not really done, because it reaches another computer. Sovra could \
                     not check that the connection works, or what would come back.",
                    self.not_sent.words()
                )
            } else {
                format!(
                    "{} were not really done, because they reach another computer. Sovra \
                     could not check that the connection works, or what would come back.",
                    self.not_sent.words()
                )
            };
            notes.push(self.not_sent.note(TrialNoteKind::NotSent, text));
        }
        if !self.not_read.is_empty() {
            let text = if self.not_read.one() {
                format!(
                    "{} only reads, and it was still not done: what it would read depends on \
                     something a real run has not made yet, or Sovra cannot tell whether a \
                     real run would get to it.",
                    self.not_read.words()
                )
            } else {
                format!(
                    "{} only read, and they were still not done: what they would read depends \
                     on something a real run has not made yet, or Sovra cannot tell whether a \
                     real run would get to them.",
                    self.not_read.words()
                )
            };
            notes.push(self.not_read.note(TrialNoteKind::NotRead, text));
        }
        if !self.stand_ins.is_empty() {
            let text = format!(
                "{} {} what an earlier step would give back. That step was not really done, \
                 so Sovra put a stand-in in its place. What would really be given is not \
                 known, and Sovra could not check that it can be used: that a name is a file \
                 name, for one.",
                self.stand_ins.words(),
                if self.stand_ins.one() { "uses" } else { "use" }
            );
            notes.push(self.stand_ins.note(TrialNoteKind::StandIns, text));
        }
        if !self.both_ways.is_empty() {
            let text = if self.both_ways.one() {
                format!(
                    "The answer to {} was assumed both ways, because it depends on something \
                     a step that was not really done would have made. Everything after it was \
                     shown and not done.",
                    self.both_ways.inside()
                )
            } else {
                format!(
                    "The answers to {} were assumed both ways, because they depend on \
                     something a step that was not really done would have made. Everything \
                     after the first of them was shown and not done.",
                    self.both_ways.inside()
                )
            };
            notes.push(self.both_ways.note(TrialNoteKind::AssumedBothWays, text));
        }
        if !self.not_asked.is_empty() {
            let text = if self.not_asked.one() {
                format!(
                    "The question at {} was shown and not asked, because Sovra cannot tell \
                     whether a real run would ask it.",
                    self.not_asked.inside()
                )
            } else {
                format!(
                    "The questions at {} were shown and not asked, because Sovra cannot tell \
                     whether a real run would ask them.",
                    self.not_asked.inside()
                )
            };
            notes.push(self.not_asked.note(TrialNoteKind::NotAsked, text));
        }
        if !self.answered.is_empty() {
            let text = format!(
                "What was answered at {} counted only for this test run. A real run asks \
                 again, and nothing was allowed by it.",
                self.answered.inside()
            );
            notes.push(self.answered.note(TrialNoteKind::AnsweredForTheTry, text));
        }
        if !self.not_waited_for.is_empty() {
            let text = if self.not_waited_for.one() {
                format!(
                    "The question at {} was treated as unanswered straight away. A real run \
                     waits its full time for an answer.",
                    self.not_waited_for.inside()
                )
            } else {
                format!(
                    "The questions at {} were treated as unanswered straight away. A real run \
                     waits its full time for an answer.",
                    self.not_waited_for.inside()
                )
            };
            notes.push(self.not_waited_for.note(TrialNoteKind::NotWaitedFor, text));
        }
        if !self.did_not_wait.is_empty() {
            let text = format!(
                "A real run would wait at {}, {} in all. Sovra did not wait.",
                self.did_not_wait.inside(),
                span_words(self.would_wait_ms)
            );
            notes.push(self.did_not_wait.note(TrialNoteKind::DidNotWait, text));
        }
        match definition.when {
            When::ByHand => {}
            When::AtATime { .. } => notes.push(TrialNote {
                kind: TrialNoteKind::StartedByHand,
                steps: Vec::new(),
                text: format!(
                    "This test run was started by hand and did not wait for its time. A real \
                     run starts {}",
                    when_phrase(definition.when)
                ),
            }),
        }
        if changed_or_sent {
            let mut text = "Nothing was changed or sent, so Sovra could not check that \
                            anything would end up where it should."
                .to_owned();
            if !self.places.is_empty() {
                let mut named: Vec<String> =
                    self.places.iter().take(MAX_PLACES_NAMED).cloned().collect();
                if self.places.len() > MAX_PLACES_NAMED {
                    named.push(format!("{} more", self.places.len() - MAX_PLACES_NAMED));
                }
                text.push_str(" It did not check that these are there and can be used: ");
                text.push_str(&all_of_words(&named));
                text.push('.');
            }
            notes.push(TrialNote {
                kind: TrialNoteKind::OutcomeNotChecked,
                steps: Vec::new(),
                text,
            });
        }
        notes
    }
}
