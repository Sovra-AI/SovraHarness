//! What only a trial run has: the run behind **Try it**.
//!
//! A trial is a run with a journal like any other. It is a trial because its
//! first entry says so, and from there three things differ:
//!
//! - **Nothing is changed or sent.** A step is really carried out only when
//!   the call reads and stays on this computer. Every other step is written
//!   down as what it would do ([`WouldStep`]) and nobody carries it out. As
//!   with every rule of a run, this is held twice: [`next`](super::next)
//!   never asks for more, and the fold refuses the start of anything else.
//! - **A step that was not done gives back a stand-in**, built from what its
//!   action says it gives back, so later steps can still be shown. Which
//!   values are stand-ins is tracked by step, and every entry says which of
//!   its inputs rest on one.
//! - **An If that rests on a stand-in is not guessed.** Both of its lists are
//!   followed, each entry saying which answer it assumes, and everything
//!   after it is shown and not done. Each step is visited once, so a trial
//!   writes at most one entry of this kind for each step of the workflow,
//!   however the Ifs are nested.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    AttemptOutcome, Covered, Effect, Flow, Occurrence, Outcome, Prepared, RunEvent, RunState,
    WaitEnd, WaitId, Walk, WhenExpired, cut_to, later, when_unanswered,
};
use crate::Timestamp;
use crate::workflows::WorkflowError;
use crate::workflows::definition::{
    AskKind, AskStep, Comparison, ConnectionKind, Definition, DoStep, IfStep, Input,
    MAX_ENTRY_BYTES, MAX_REASON_BYTES, MAX_SAID_BYTES, Part, Reference, Shape, Step, StepId,
    StepPath, StopStep, Value, WaitFor, WaitStep, Who, canonical_json, unique_map,
};
use crate::workflows::effects::{
    ActionCatalogue, ActionFacts, ActionName, ActionSpec, EffectClass, Phrase, UndoDeclaration,
    UndoSource,
};
use crate::workflows::run::LimitHit;
use crate::workflows::shown::in_quotes;
use crate::workflows::summary::{
    Called, MadeBy, Said, action_words, call_words, not_known, value_in, way_back_words,
};

/// What a trial run records about one action when it starts: what it needs
/// to say what a step would do and to stand in for what the step would give
/// back. A run keeps to these whatever the catalogue becomes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialAction {
    /// The pieces of the action's sentence.
    pub sentence: Vec<Phrase>,
    /// The named values the action says it gives back.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub gives_back: BTreeMap<String, Shape>,
}

impl TrialAction {
    fn of(spec: &ActionSpec) -> Self {
        Self {
            sentence: spec.sentence.clone(),
            gives_back: spec.output.clone(),
        }
    }
}

/// What makes a run a trial. It is written into the run's first entry and
/// nowhere else: there for a trial, left out for a real run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialFacts {
    /// Every action a step uses, and every action one of those declares as
    /// its way back.
    #[serde(deserialize_with = "unique_map")]
    pub actions: BTreeMap<ActionName, TrialAction>,
}

impl TrialFacts {
    /// What a trial of `definition` records, as `catalogue` has its actions
    /// now.
    pub fn of(definition: &Definition, catalogue: &ActionCatalogue) -> Self {
        let mut actions = BTreeMap::new();
        for name in definition.actions() {
            let Some(spec) = catalogue.get(name) else {
                continue;
            };
            if let Some(back) = spec
                .undo
                .as_ref()
                .and_then(|undo| catalogue.get(&undo.action))
            {
                actions
                    .entry(back.name.clone())
                    .or_insert_with(|| TrialAction::of(back));
            }
            actions.insert(name.clone(), TrialAction::of(spec));
        }
        Self { actions }
    }
}

/// One input of a step that rests on a step that was not really done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandIn {
    /// The earlier results it stands for: which step, which field.
    pub from: Vec<Reference>,
    /// The words shown in place of the input, when the whole input is a
    /// stand-in: `[the total step 1 would give back]`. `None` when the input
    /// is text with stand-ins dropped into it, which already reads as that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_as: Option<String>,
}

/// The answer a trial assumes an **If** has, where it cannot know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assumed {
    /// The steps under the **If** itself.
    Yes,
    /// The steps under **Otherwise**.
    No,
    /// Whatever comes after the **If**, whichever way it goes.
    EitherWay,
}

/// One answer a trial assumed on the way to a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assumption {
    /// The **If** whose answer is assumed.
    pub step: StepId,
    pub answer: Assumed,
}

/// Why a trial did not really do a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotDone {
    /// It would change something.
    Changes,
    /// It only looks something up, and on another computer: that hands over
    /// what it asks for.
    LeavesComputer,
    /// It only reads, and what it would read depends on a step that was not
    /// really done.
    RestsOnStandIn,
    /// It only reads, and the trial cannot tell whether a real run would
    /// come to it.
    NotSure,
}

/// What a **Do** step would do: everything a real step would have been
/// given, and nothing done with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WouldDo {
    pub action: ActionName,
    pub connection: Option<ConnectionKind>,
    /// The inputs with every reference looked up. An input named in
    /// `stand_ins` holds a stand-in and never real data.
    #[serde(deserialize_with = "unique_map")]
    pub inputs: BTreeMap<String, Value>,
    /// The class of this call. With a stand-in among its inputs it is the
    /// strictest the call could turn out to be.
    pub class: EffectClass,
    pub leaves_computer: bool,
    /// The way back the action declares for this call.
    pub undo: Option<UndoDeclaration>,
    /// The inputs that rest on a step that was not really done.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub stand_ins: BTreeMap<String, StandIn>,
    /// The call as a person reads it: `move "a.pdf" from "Inbox" into
    /// "Paid"`. Written by the writer of every other sentence about an
    /// action, from what the trial recorded when it started.
    pub sentence: String,
    /// What would put the step back, in the words the picture's undo lane
    /// uses: `The way back: move "a.pdf" back out of "Paid" into "Inbox".` It
    /// is shown and never done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_back: Option<String>,
    /// The question a person really said yes to for this step, in this
    /// trial. That yes lets nothing through in any real run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<WaitId>,
    /// The question a real run would ask first, when the trial only showed
    /// that question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub would_ask: Option<StepId>,
    pub why: NotDone,
    /// What stands in for the step's result. Every piece of text in it says
    /// that it is a stand-in.
    pub gives_back: Value,
}

impl WouldDo {
    /// This call as a yes would have had to cover it.
    fn as_covered(&self, step: &WouldStep) -> Covered {
        Covered {
            step: step.step.clone(),
            occurrence: step.occurrence.clone(),
            action: self.action.clone(),
            connection: self.connection,
            inputs: self.inputs.clone(),
            class: self.class,
            leaves_computer: self.leaves_computer,
            undo: self.undo.clone(),
            stand_ins: self.stand_ins.clone(),
        }
    }
}

/// A question a real run would ask, shown and not asked, because the trial
/// cannot tell whether a real run would come to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WouldAsk {
    /// The question with every earlier result dropped in.
    pub text: String,
    pub answer: AskKind,
    pub who: Vec<Who>,
    /// How long a real run waits for the answer.
    pub expires_after_ms: u64,
    /// What a real run does when nobody answers in that time.
    pub then: WhenExpired,
    /// The action a yes would let through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covers: Option<Covered>,
    /// What stands in for the answer.
    pub gives_back: Value,
}

/// A wait a real run would make. A trial does not wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WouldWait {
    /// How long a real run would wait here.
    pub ms: u64,
    /// The wait's own limit comes before the moment it waits for, so a real
    /// run would stop here and say so.
    pub cut_short: bool,
}

/// Why a real run would stop at a step the trial only assumed it reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WouldEnd {
    /// The step could not be done.
    Failed { reason: String },
    /// The run would reach one of its limits.
    Limit { limit: LimitHit },
}

/// What one step would do in a real run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Would {
    Do(Box<WouldDo>),
    Ask(Box<WouldAsk>),
    Wait(WouldWait),
    /// A **Stop** on a way through that the trial only assumed.
    Stop {
        message: String,
    },
    /// An **If** whose answer depends on a step that was not really done.
    /// The trial does not guess it: both lists under it are followed.
    EitherWay {
        /// What it looks at that is only a stand-in.
        because: Vec<Reference>,
    },
    /// A real run that came this way would stop here.
    End {
        why: WouldEnd,
    },
}

/// One entry of a trial run for a step that was not really done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WouldStep {
    pub step: StepId,
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    /// The answers the trial assumed on the way here. Empty means a real run
    /// started the same way certainly comes to this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assuming: Vec<Assumption>,
    pub would: Would,
}

impl WouldStep {
    /// Whether this says a real run would stop here for a fault or a limit,
    /// on a way through that the trial only assumed.
    pub fn stops_a_real_run(&self) -> bool {
        match &self.would {
            Would::End { .. } => true,
            // Where nothing is assumed, the trial itself reaches the limit
            // and its own ending says so.
            Would::Wait(wait) => wait.cut_short && !self.assuming.is_empty(),
            Would::Do(_) | Would::Ask(_) | Would::Stop { .. } | Would::EitherWay { .. } => false,
        }
    }
}

/// What a step would do, and when the trial wrote it down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::workflows) struct WouldRecord {
    pub(in crate::workflows) step: WouldStep,
    pub(in crate::workflows) at: Timestamp,
}

impl RunState {
    /// Whether this is a trial run: the run behind **Try it**. It is one
    /// from its first entry, and nothing written later changes that.
    pub fn is_trial(&self) -> bool {
        self.head.as_ref().is_some_and(|head| head.trial.is_some())
    }

    /// What this trial recorded about its actions when it started.
    pub fn trial_facts(&self) -> Option<&TrialFacts> {
        self.head.as_ref().and_then(|head| head.trial.as_ref())
    }

    /// What `step` would do, when the trial showed it and did not do it.
    /// This is the exact content: everything the real step would have been
    /// given.
    pub fn would_of(&self, step: &StepId) -> Option<&WouldStep> {
        self.would.get(step).map(|record| &record.step)
    }

    pub(in crate::workflows) fn would_record(&self, step: &StepId) -> Option<&WouldRecord> {
        self.would.get(step)
    }

    /// Whether what `step` gave back is a stand-in: the step was not really
    /// done. Whatever is taken from such a result is never real data.
    pub fn is_stand_in(&self, step: &StepId) -> bool {
        self.stand_ins.contains(step)
    }

    /// The entry that treats the open question `wait` as having run out of
    /// time **now**, without waiting for its limit. Only a trial takes it.
    ///
    /// What follows is what follows a question nobody answered: the run
    /// stops, carries on or asks someone else, as the workflow says. So a
    /// person trying a workflow sees what silence does without waiting a
    /// day for it. Refused in a real run, where a question always gets its
    /// full time, and for a question that is not open or has no time limit.
    pub fn cut_short(&self, wait: &WaitId) -> Result<RunEvent, WorkflowError> {
        if !self.is_trial() {
            return Err(WorkflowError::OnlyInATrial);
        }
        let state = self.waits.get(wait).ok_or(WorkflowError::UnknownWait)?;
        match state.end {
            Some(WaitEnd::Answered { .. }) => return Err(WorkflowError::AlreadyAnswered),
            Some(WaitEnd::Expired) => return Err(WorkflowError::QuestionExpired),
            Some(WaitEnd::Settled { .. }) => return Err(WorkflowError::NoLongerAsked),
            None => {}
        }
        // A step that went wrong waits for a person, in a trial too.
        if state.opened.expires_at().is_none() {
            return Err(WorkflowError::UnknownTimer);
        }
        Ok(RunEvent::WaitCutShort { wait: wait.clone() })
    }

    /// Whether the question `wait` was treated as unanswered before its time
    /// had come.
    pub fn was_cut_short(&self, wait: &WaitId) -> bool {
        self.waits.get(wait).is_some_and(|wait| wait.cut_short)
    }

    /// At how many steps a real run would stop for a fault or a limit, on
    /// the ways through that the trial showed.
    pub(super) fn would_stop_at(&self) -> u32 {
        let count = self
            .would
            .values()
            .filter(|record| record.step.stops_a_real_run())
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// How often `action` was shown as what a step would do.
    pub(super) fn would_calls_of(&self, action: &ActionName) -> usize {
        self.would
            .values()
            .filter(|record| match &record.step.would {
                Would::Do(call) => &call.action == action,
                Would::Ask(_)
                | Would::Wait(_)
                | Would::Stop { .. }
                | Would::EitherWay { .. }
                | Would::End { .. } => false,
            })
            .count()
    }

    /// `outcome` with the trial taken off, when it is an ending this run may
    /// have: a trial ends as a trial that counts what the journal counts,
    /// and a real run never ends as one.
    pub(super) fn how_it_ends<'o>(
        &self,
        outcome: &'o Outcome,
    ) -> Result<&'o Outcome, WorkflowError> {
        let fits = match outcome {
            Outcome::Trial { would_stop_at, .. } => {
                self.is_trial() && *would_stop_at == self.would_stop_at()
            }
            Outcome::Done
            | Outcome::StoppedByStep { .. }
            | Outcome::Stopped { .. }
            | Outcome::Refused { .. }
            | Outcome::NobodyAnswered { .. }
            | Outcome::RefusedByGate { .. }
            | Outcome::Failed { .. }
            | Outcome::WorkflowGone => !self.is_trial(),
        };
        if fits {
            Ok(outcome.without_trial())
        } else {
            Err(WorkflowError::NotATrialEnding)
        }
    }

    /// Takes in what a step would do. It is an entry of a trial and of no
    /// other run, a step has one at most, and never beside a real try.
    ///
    /// What it says the call is cannot be milder than what the run recorded
    /// about the action, as for a real step. Nothing is carried out for it,
    /// so that is not what keeps a trial from changing anything: it is what
    /// keeps a person from being shown a call as safer than it is.
    pub(super) fn on_would(
        &mut self,
        would: &WouldStep,
        at: Timestamp,
    ) -> Result<(), WorkflowError> {
        let Some(head) = &self.head else {
            return Err(WorkflowError::NotStarted);
        };
        let Some(trial) = &head.trial else {
            return Err(WorkflowError::OnlyInATrial);
        };
        let step = &would.step;
        let asked = self.waits.contains_key(&WaitId::question(step, 1));
        if self.would.contains_key(step) || !self.attempts(step).is_empty() || asked {
            return Err(WorkflowError::AlreadyTried);
        }
        match &would.would {
            Would::Do(call) => {
                Value::check_named(&call.inputs)?;
                call.gives_back.check_size()?;
                let put_back = call.put_back.as_ref().map_or(0, String::len);
                if call.sentence.len() > MAX_SAID_BYTES || put_back > MAX_SAID_BYTES {
                    return Err(WorkflowError::EntryTooLarge);
                }
                let unknown = ActionFacts::UNKNOWN;
                let facts = head.actions.get(&call.action).unwrap_or(&unknown);
                let least = facts.class_of_call(&call.inputs);
                if call.class < least || (facts.leaves_computer && !call.leaves_computer) {
                    return Err(WorkflowError::ClassTooMild);
                }
                if call.undo != facts.undo_of_call(call.class) {
                    return Err(WorkflowError::WrongUndo);
                }
                let fits = trial.actions.get(&call.action).is_none_or(|known| {
                    call.gives_back
                        .fits(&Shape::Record(known.gives_back.clone()))
                });
                if !fits {
                    return Err(WorkflowError::StandInDoesNotFit);
                }
                self.approval_of(call.approved_by.as_ref(), &call.as_covered(would))?;
                self.activity = self.activity.saturating_add(1);
                if call.leaves_computer {
                    self.sends = self.sends.saturating_add(1);
                }
                self.results.insert(step.clone(), call.gives_back.clone());
                self.stand_ins.insert(step.clone());
            }
            Would::Ask(ask) => {
                if ask.text.len() > MAX_SAID_BYTES {
                    return Err(WorkflowError::EntryTooLarge);
                }
                if let Some(covers) = &ask.covers {
                    // Only a yes or no covers an action, here as anywhere.
                    let is_approval = match ask.answer {
                        AskKind::Approval => true,
                        AskKind::Choice { .. } | AskKind::Form { .. } => false,
                    };
                    if !is_approval {
                        return Err(WorkflowError::OutOfTurn);
                    }
                    covers.occurrence.must_be_top()?;
                    Value::check_named(&covers.inputs)?;
                }
                ask.gives_back.check_size()?;
                if !ask.gives_back.fits(&ask.answer.result_shape()) {
                    return Err(WorkflowError::StandInDoesNotFit);
                }
                self.activity = self.activity.saturating_add(1);
                self.results.insert(step.clone(), ask.gives_back.clone());
                self.stand_ins.insert(step.clone());
            }
            Would::Wait(_) => self.activity = self.activity.saturating_add(1),
            Would::Stop { message } => {
                if message.len() > MAX_SAID_BYTES {
                    return Err(WorkflowError::EntryTooLarge);
                }
            }
            Would::EitherWay { .. } => {}
            Would::End { why } => match why {
                WouldEnd::Failed { reason } => {
                    if reason.len() > MAX_REASON_BYTES {
                        return Err(WorkflowError::EntryTooLarge);
                    }
                }
                WouldEnd::Limit { .. } => {}
            },
        }
        self.would.insert(
            step.clone(),
            WouldRecord {
                step: would.clone(),
                at,
            },
        );
        Ok(())
    }
}

/// What [`next`](super::next) is about to ask of a trial run, looked at one
/// last time: a trial ends as a trial, starts nothing but a read that stays
/// on this computer, and sets no timer.
///
/// The walk below never asks for anything else. This is the second line: if
/// a change to the walk ever let one through, `next` refuses to hand it out.
pub(super) fn held_to_a_trial(
    state: &RunState,
    effects: Vec<Effect>,
) -> Result<Vec<Effect>, WorkflowError> {
    effects
        .into_iter()
        .map(|effect| match effect {
            Effect::RunStep { planned } => {
                if planned.class == EffectClass::Reads && !planned.leaves_computer {
                    Ok(Effect::RunStep { planned })
                } else {
                    Err(WorkflowError::TrialChangesNothing)
                }
            }
            Effect::SetTimer { .. } | Effect::FireTimer { .. } => {
                Err(WorkflowError::TrialDoesNotWait)
            }
            Effect::Finish { outcome } => Ok(Effect::Finish {
                outcome: state.as_this_run_ends(outcome),
            }),
            Effect::GiveUpWaiting { .. }
            | Effect::OpenWait { .. }
            | Effect::ExpireWait { .. }
            | Effect::ReachLimit { .. }
            | Effect::WouldDo { .. } => Ok(effect),
        })
        .collect()
}

/// Whether a call only reads, stays on this computer, and is given nothing
/// but real values: the one kind of call a trial carries out.
fn is_a_look_from_here(call: &Prepared) -> bool {
    call.class == EffectClass::Reads && !call.leaves_computer && call.stand_ins.is_empty()
}

/// Room kept in an entry for what the journal adds around what a step would
/// do: the run's name, the entry's number, the hash of the entry before, the
/// owner and the time. A run's name is at most 1,024 bytes in a store.
const ROOM_FOR_THE_REST: usize = 4 * 1024;

/// How far a trial has come along one way through the workflow: the answers
/// it assumed, and what a real run that came this way would have used up.
///
/// The counts are kept for each way apart. The journal holds the entries of
/// both lists of an **If** that was followed both ways, and a real run only
/// ever takes one of them, so counting the journal would report a limit no
/// real run reaches.
#[derive(Debug, Clone, Default)]
struct Route {
    assuming: Vec<Assumption>,
    steps: u32,
    calls: BTreeMap<ActionName, u32>,
    sends: u32,
    /// How long a real run would have waited on this way so far.
    waited_ms: u64,
}

impl Route {
    /// Whether a real run started the same way certainly comes here.
    fn certain(&self) -> bool {
        self.assuming.is_empty()
    }

    fn count_step(&mut self) {
        self.steps = self.steps.saturating_add(1);
    }

    fn count_call(&mut self, action: &ActionName, leaves_computer: bool) {
        self.count_step();
        let calls = self.calls.entry(action.clone()).or_default();
        *calls = calls.saturating_add(1);
        if leaves_computer {
            self.sends = self.sends.saturating_add(1);
        }
    }

    /// The most either of two ways has used up: what a real run could have
    /// used by the time the two meet again.
    fn most_of(mut self, other: &Self) -> Self {
        self.steps = self.steps.max(other.steps);
        self.sends = self.sends.max(other.sends);
        self.waited_ms = self.waited_ms.max(other.waited_ms);
        for (action, count) in &other.calls {
            let calls = self.calls.entry(action.clone()).or_default();
            *calls = (*calls).max(*count);
        }
        self
    }
}

/// What a trial's walk found at one step.
enum Way {
    /// Go on to the next step.
    On,
    /// A real run that came this way would go no further. The trial goes on
    /// with whatever does not depend on this way.
    Ends,
    /// Stop walking: do these, or wait if there are none.
    Halt(Vec<Effect>),
}

impl From<Flow> for Way {
    fn from(flow: Flow) -> Self {
        match flow {
            Flow::Continue => Self::On,
            Flow::Halt(effects) => Self::Halt(effects),
        }
    }
}

impl Walk<'_> {
    /// Walks a trial run: the same tree as a real run, by the rules at the
    /// top of this file. It stops at the first step that has no entry yet
    /// and asks for that one entry, so a trial is written one step at a time
    /// and can be picked up from its journal anywhere.
    pub(super) fn trial(&self) -> Vec<Effect> {
        let mut route = Route::default();
        match self.trial_sequence(&self.definition.steps, &[], &mut route) {
            Way::On | Way::Ends => vec![Effect::Finish {
                outcome: Outcome::Done,
            }],
            Way::Halt(effects) => effects,
        }
    }

    fn trial_sequence(&self, steps: &[Step], around: &[StepId], route: &mut Route) -> Way {
        for (index, step) in steps.iter().enumerate() {
            let mut path = around.to_vec();
            path.push(step.id().clone());
            let before = index.checked_sub(1).and_then(|at| steps.get(at));
            let after = steps.get(index + 1);
            let way = match step {
                Step::Do(step) => self.trial_do(step, StepPath(path), before, route),
                Step::AskMeFirst(step) => self.trial_ask(step, after, route),
                Step::If(step) => self.trial_if(step, &path, route),
                Step::Wait(step) => self.trial_wait(step, route),
                Step::Stop(step) => self.trial_stop(step, route),
            };
            match way {
                Way::On => {}
                Way::Ends => return Way::Ends,
                Way::Halt(effects) => return Way::Halt(effects),
            }
        }
        Way::On
    }

    /// Asks for the entry that says what `step` would do.
    fn show(step: &StepId, route: &Route, would: Would) -> Way {
        Way::Halt(vec![Effect::WouldDo {
            would: WouldStep {
                step: step.clone(),
                occurrence: Occurrence::default(),
                assuming: route.assuming.clone(),
                would,
            },
        }])
    }

    /// [`Self::show`] for what a step would be given or asked, which can be
    /// large. Each part is bounded where it is made; this holds the whole
    /// entry to what a journal takes in, so a trial never asks a driver to
    /// write an entry the journal would refuse.
    fn show_call(&self, step: &StepId, route: &Route, would: Would) -> Way {
        let entry = WouldStep {
            step: step.clone(),
            occurrence: Occurrence::default(),
            assuming: route.assuming.clone(),
            would,
        };
        if canonical_json(&entry).len() > MAX_ENTRY_BYTES - ROOM_FOR_THE_REST {
            return Self::would_fail(
                step,
                route,
                format!(
                    "{} is given more than Sovra can keep in a run's history, so Sovra could \
                     not show what it would do.",
                    self.called(step)
                ),
            );
        }
        Way::Halt(vec![Effect::WouldDo { would: entry }])
    }

    /// `step` cannot be done. Where a real run certainly comes here, the
    /// trial ends as that run would. Where the trial only assumed the way,
    /// it writes down that a real run would stop here and goes on elsewhere.
    fn would_fail(step: &StepId, route: &Route, reason: String) -> Way {
        if route.certain() {
            Way::Halt(vec![Effect::Finish {
                outcome: Outcome::Failed {
                    step: step.clone(),
                    reason,
                },
            }])
        } else {
            Self::show(
                step,
                route,
                Would::End {
                    why: WouldEnd::Failed {
                        reason: cut_to(reason, MAX_REASON_BYTES),
                    },
                },
            )
        }
    }

    /// A real run would reach `limit` at `step`. As for [`Self::would_fail`].
    fn would_reach(step: &StepId, route: &Route, limit: LimitHit) -> Way {
        if route.certain() {
            Way::Halt(vec![Effect::ReachLimit { limit }])
        } else {
            Self::show(
                step,
                route,
                Would::End {
                    why: WouldEnd::Limit { limit },
                },
            )
        }
    }

    /// The limit a real run would reach before it started `step`, if any.
    /// Checked for every step a trial is about to write down or start, with
    /// what this way through has used up.
    fn over_a_limit(
        &self,
        step: &StepId,
        action: Option<&ActionName>,
        route: &Route,
    ) -> Option<Way> {
        let limits = &self.definition.limits;
        // A trial does not wait, so the time a real run would have spent
        // waiting is added to the clock.
        if later(self.now, route.waited_ms) >= self.head.deadline {
            return Some(Self::would_reach(step, route, LimitHit::RunTime));
        }
        if route.steps >= limits.max_steps {
            return Some(Self::would_reach(step, route, LimitHit::Steps));
        }
        let action = action?;
        if route.calls.get(action).copied().unwrap_or(0) >= limits.budgets.calls_per_action {
            return Some(Self::would_reach(
                step,
                route,
                LimitHit::CallsPerAction {
                    action: action.clone(),
                },
            ));
        }
        let unknown = ActionFacts::UNKNOWN;
        let facts = self.head.actions.get(action).unwrap_or(&unknown);
        if facts.leaves_computer && route.sends >= limits.budgets.sends_per_run {
            return Some(Self::would_reach(step, route, LimitHit::Sends));
        }
        None
    }

    fn trial_do(
        &self,
        step: &DoStep,
        path: StepPath,
        before: Option<&Step>,
        route: &mut Route,
    ) -> Way {
        if let Some(record) = self.state.would.get(&step.id) {
            return match &record.step.would {
                Would::Do(call) => {
                    route.count_call(&step.action, call.leaves_computer);
                    Way::On
                }
                Would::Ask(_)
                | Would::Wait(_)
                | Would::Stop { .. }
                | Would::EitherWay { .. }
                | Would::End { .. } => Way::Ends,
            };
        }
        let attempts = self.state.attempts(&step.id);
        if let Some(last) = attempts.last() {
            for attempt in attempts {
                route.count_call(&step.action, attempt.planned.leaves_computer);
            }
            let finished = matches!(last.outcome, Some(AttemptOutcome::Finished { .. }));
            let would_start_it = route.certain()
                && self
                    .prepare_or_say_why(step)
                    .is_ok_and(|prepared| is_a_look_from_here(&prepared));
            if finished || would_start_it {
                // A read that was really started is carried on as in any
                // run: tried again when it is lost, asked about when it
                // keeps failing.
                return self.do_step(step, path, before).into();
            }
            // The journal holds a try of a step this trial only shows. The
            // walk never asks for one, so some other hand wrote it. It was a
            // read, and it is not tried again: the trial ends here.
            return Way::Halt(vec![Effect::Finish {
                outcome: Outcome::Failed {
                    step: step.id.clone(),
                    reason: format!(
                        "{} was started in this try, and it is a step Sovra only shows. Sovra \
                         did not go on with it.",
                        self.called(&step.id)
                    ),
                },
            }]);
        }
        if let Some(way) = self.over_a_limit(&step.id, Some(&step.action), route) {
            return way;
        }
        let prepared = match self.prepare_or_say_why(step) {
            Ok(prepared) => prepared,
            Err(reason) => return Self::would_fail(&step.id, route, reason),
        };
        // The one kind of step a trial really does: it reads, it stays on
        // this computer, a real run certainly comes to it, and everything it
        // is given is real.
        if route.certain() && is_a_look_from_here(&prepared) {
            return self.plan(step, path, attempts, before).into();
        }
        self.would_do(step, before, route, prepared)
    }

    /// Asks for the entry that says what the call `prepared` of `step`
    /// would do.
    fn would_do(
        &self,
        step: &DoStep,
        before: Option<&Step>,
        route: &Route,
        prepared: Prepared,
    ) -> Way {
        let declared = prepared.class;
        let call = self.as_covered(step, prepared);
        let (approved_by, would_ask) = if route.certain() {
            // The question before it was asked for real, and the step is
            // held to the answer exactly as a real step is.
            match self.approval(step, before, &call, declared) {
                Ok(approved_by) => (approved_by, None),
                Err(flow) => return flow.into(),
            }
        } else {
            let would_ask = match before {
                Some(Step::AskMeFirst(asked)) => match asked.answer {
                    AskKind::Approval => self.shown_question(&asked.id),
                    AskKind::Choice { .. } | AskKind::Form { .. } => None,
                },
                Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => None,
            };
            if would_ask.is_none() && declared == EffectClass::Final {
                return Self::would_fail(
                    &step.id,
                    route,
                    format!(
                        "{} cannot be put back once it is done, and nobody would be asked to \
                         say yes to it, so a real run would not start it.",
                        self.called(&step.id)
                    ),
                );
            }
            (None, would_ask)
        };
        let known = self
            .head
            .trial
            .as_ref()
            .and_then(|trial| trial.actions.get(&step.action));
        let unknown = ActionFacts::UNKNOWN;
        let facts = self.head.actions.get(&step.action).unwrap_or(&unknown);
        let sentence = known.map_or_else(
            || not_known(&step.action),
            |action| {
                call_words(
                    &action.sentence,
                    &call.inputs,
                    &facts.inputs,
                    &call.stand_ins,
                )
            },
        );
        let gives_back = self.stand_in_for(
            &step.id,
            &Shape::Record(
                known
                    .map(|action| action.gives_back.clone())
                    .unwrap_or_default(),
            ),
        );
        // A real result this large would not be kept either. The journal
        // refuses a stand-in it could not keep as a result, so one is never
        // asked for.
        if gives_back.check_size().is_err() {
            return Self::would_fail(
                &step.id,
                route,
                format!(
                    "{} would give back more than Sovra can keep in a run's history, so Sovra \
                     could not show what follows from it.",
                    self.called(&step.id)
                ),
            );
        }
        let put_back = call
            .undo
            .as_ref()
            .map(|undo| self.put_back_words(&step.id, undo, &call));
        let why = if call.class.changes() {
            NotDone::Changes
        } else if call.leaves_computer {
            NotDone::LeavesComputer
        } else if !call.stand_ins.is_empty() {
            NotDone::RestsOnStandIn
        } else {
            NotDone::NotSure
        };
        self.show_call(
            &step.id,
            route,
            Would::Do(Box::new(WouldDo {
                action: call.action,
                connection: call.connection,
                inputs: call.inputs,
                class: call.class,
                leaves_computer: call.leaves_computer,
                undo: call.undo,
                stand_ins: call.stand_ins,
                sentence: cut_to(sentence, MAX_SAID_BYTES),
                put_back,
                approved_by,
                would_ask,
                why,
                gives_back,
            })),
        )
    }

    /// The step `asked` when the trial showed its question and did not ask.
    fn shown_question(&self, asked: &StepId) -> Option<StepId> {
        match self.state.would.get(asked).map(|record| &record.step.would) {
            Some(Would::Ask(_)) => Some(asked.clone()),
            Some(
                Would::Do(_)
                | Would::Wait(_)
                | Would::Stop { .. }
                | Would::EitherWay { .. }
                | Would::End { .. },
            )
            | None => None,
        }
    }

    /// What putting `step` back would do, as the picture's undo lane words
    /// it: the undo action read out with what the step was given, and with
    /// each part of what the step would give back named in brackets.
    fn put_back_words(&self, step: &StepId, undo: &UndoDeclaration, call: &Covered) -> String {
        let known = self
            .head
            .trial
            .as_ref()
            .and_then(|trial| trial.actions.get(&undo.action));
        let unknown = ActionFacts::UNKNOWN;
        let specs = &self
            .head
            .actions
            .get(&undo.action)
            .unwrap_or(&unknown)
            .inputs;
        let phrase = known.map_or_else(
            || not_known(&undo.action),
            |action| {
                action_words(&action.sentence, |name| match undo.inputs.get(name)? {
                    UndoSource::Input(given) => {
                        let value = call.inputs.get(given)?;
                        let stand_in = call.stand_ins.get(given);
                        Some(Said {
                            words: stand_in
                                .and_then(|stand_in| stand_in.shown_as.clone())
                                .unwrap_or_else(|| value_in(value, specs.get(name))),
                            yes: match value {
                                Value::YesNo(yes) if stand_in.is_none() => Some(*yes),
                                Value::YesNo(_)
                                | Value::Text(_)
                                | Value::Number(_)
                                | Value::List(_)
                                | Value::Record(_) => None,
                            },
                        })
                    }
                    UndoSource::Result(field) => Some(Said {
                        words: format!(
                            "[{}]",
                            Called::of(self.made_by(step), field).with_step(&self.named(step))
                        ),
                        yes: None,
                    }),
                })
            },
        );
        cut_to(way_back_words(&phrase), MAX_SAID_BYTES)
    }

    fn trial_ask(&self, step: &AskStep, after: Option<&Step>, route: &mut Route) -> Way {
        if let Some(record) = self.state.would.get(&step.id) {
            return match &record.step.would {
                Would::Ask(_) => {
                    route.count_step();
                    Way::On
                }
                Would::Do(_)
                | Would::Wait(_)
                | Would::Stop { .. }
                | Would::EitherWay { .. }
                | Would::End { .. } => Way::Ends,
            };
        }
        let rounds = self.rounds(&step.id);
        if rounds.is_empty()
            && let Some(way) = self.over_a_limit(&step.id, None, route)
        {
            return way;
        }
        if route.certain() || !rounds.is_empty() {
            // A real run certainly asks this, so it is asked for real.
            for _ in &rounds {
                route.count_step();
            }
            return self.ask_step(step, after).into();
        }
        // Whether a real run asks this depends on an answer the trial only
        // assumed. A person cannot answer a question that may never be put,
        // so it is shown, with what a yes would cover, and not asked.
        let text = match self.question_text(step) {
            Ok(text) => text,
            Err(reason) => return Self::would_fail(&step.id, route, reason),
        };
        let covers = match self.covered_or_say_why(step, after) {
            Ok(covers) => covers,
            Err((_, reason)) => return Self::would_fail(&step.id, route, reason),
        };
        self.show_call(
            &step.id,
            route,
            Would::Ask(Box::new(WouldAsk {
                text,
                answer: step.answer.clone(),
                who: step.who.clone(),
                expires_after_ms: step.expires_after_ms,
                then: when_unanswered(step, 1),
                covers,
                gives_back: self.stand_in_for(&step.id, &step.answer.result_shape()),
            })),
        )
    }

    fn trial_wait(&self, step: &WaitStep, route: &mut Route) -> Way {
        if let Some(record) = self.state.would.get(&step.id) {
            return match &record.step.would {
                Would::Wait(wait) => {
                    route.count_step();
                    route.waited_ms = route.waited_ms.saturating_add(wait.ms);
                    if !wait.cut_short {
                        Way::On
                    } else if route.certain() {
                        // A real run stops here, so the trial does too.
                        Way::Halt(vec![Effect::ReachLimit {
                            limit: LimitHit::Wait {
                                step: step.id.clone(),
                            },
                        }])
                    } else {
                        Way::Ends
                    }
                }
                Would::Do(_)
                | Would::Ask(_)
                | Would::Stop { .. }
                | Would::EitherWay { .. }
                | Would::End { .. } => Way::Ends,
            };
        }
        if let Some(way) = self.over_a_limit(&step.id, None, route) {
            return way;
        }
        // When a real run would be here: now, and every wait before this one.
        let now = later(self.now, route.waited_ms);
        let (ms, cut_short) = match step.wait {
            WaitFor::Duration { ms } => (ms, false),
            WaitFor::Until { at, at_most_ms } => {
                if at > later(now, at_most_ms) {
                    (at_most_ms, true)
                } else {
                    (
                        u64::try_from(at.0.saturating_sub(now.0)).unwrap_or(0),
                        false,
                    )
                }
            }
        };
        Self::show(&step.id, route, Would::Wait(WouldWait { ms, cut_short }))
    }

    fn trial_stop(&self, step: &StopStep, route: &Route) -> Way {
        if self.state.would.contains_key(&step.id) {
            return Way::Ends;
        }
        if route.certain() {
            return self.stop_step(step).into();
        }
        match self.render(&step.message) {
            Ok(message) => Self::show(
                &step.id,
                route,
                Would::Stop {
                    message: cut_to(message, MAX_SAID_BYTES),
                },
            ),
            Err(reason) => Self::would_fail(&step.id, route, reason),
        }
    }

    fn trial_if(&self, step: &IfStep, path: &[StepId], route: &mut Route) -> Way {
        if let Some(record) = self.state.would.get(&step.id) {
            return match &record.step.would {
                Would::EitherWay { .. } => self.both_ways(step, path, route),
                Would::Do(_)
                | Would::Ask(_)
                | Would::Wait(_)
                | Would::Stop { .. }
                | Would::End { .. } => Way::Ends,
            };
        }
        // What the If looks at was never really made, so the trial does not
        // pretend to know the answer.
        let because = self.stand_ins_under(step);
        if !because.is_empty() {
            return Self::show(&step.id, route, Would::EitherWay { because });
        }
        match self.holds(step) {
            Ok(true) => self.trial_sequence(&step.then, path, route),
            Ok(false) => self.trial_sequence(&step.otherwise, path, route),
            Err(reason) => Self::would_fail(&step.id, route, reason),
        }
    }

    /// Follows both lists of an **If** whose answer the trial cannot know,
    /// the steps under it first and then the steps under **Otherwise**. Each
    /// entry written on the way says which answer it assumes. After it,
    /// everything rests on the If having gone one way or the other.
    fn both_ways(&self, step: &IfStep, path: &[StepId], route: &mut Route) -> Way {
        let assumed = |answer: Assumed| {
            let mut way = route.clone();
            way.assuming.push(Assumption {
                step: step.id.clone(),
                answer,
            });
            way
        };
        let mut yes = assumed(Assumed::Yes);
        let then = match self.trial_sequence(&step.then, path, &mut yes) {
            Way::Halt(effects) => return Way::Halt(effects),
            Way::On => Some(yes),
            Way::Ends => None,
        };
        let mut no = assumed(Assumed::No);
        let otherwise = match self.trial_sequence(&step.otherwise, path, &mut no) {
            Way::Halt(effects) => return Way::Halt(effects),
            Way::On => Some(no),
            Way::Ends => None,
        };
        let used = match (then, otherwise) {
            // A real run would go no further whichever way this went.
            (None, None) => return Way::Ends,
            (Some(only), None) | (None, Some(only)) => only,
            (Some(yes), Some(no)) => yes.most_of(&no),
        };
        // What follows is reached by either list, so only this If's own
        // answer is carried on, and no longer which way it went.
        let mut after = assumed(Assumed::EitherWay);
        after.steps = used.steps;
        after.calls = used.calls;
        after.sends = used.sends;
        after.waited_ms = used.waited_ms;
        *route = after;
        Way::On
    }

    /// The stand-ins the **If** `step` looks at: in what it tests, and in
    /// what it compares that with.
    fn stand_ins_under(&self, step: &IfStep) -> Vec<Reference> {
        let mut found = Vec::new();
        let mut note = |reference: &Reference| {
            if self.state.stand_ins.contains(&reference.step) && !found.contains(reference) {
                found.push(reference.clone());
            }
        };
        note(&step.left);
        let compared = match &step.test {
            Comparison::Equals { value }
            | Comparison::Contains { value }
            | Comparison::IsMoreThan { value } => Some(value),
            Comparison::IsEmpty | Comparison::IsOneOf { .. } => None,
        };
        match compared {
            Some(Input::From(reference)) => note(reference),
            Some(Input::Template(template)) => {
                for part in &template.0 {
                    match part {
                        Part::From(reference) => note(reference),
                        Part::Text(_) => {}
                    }
                }
            }
            Some(Input::Value(_) | Input::Blank { .. }) | None => {}
        }
        found
    }

    /// Whether the **If** `step` looks at a stand-in, so that it has no
    /// answer a trial could know. Never true in a real run.
    pub(in crate::workflows) fn rests_on_a_stand_in(&self, step: &IfStep) -> bool {
        !self.stand_ins_under(step).is_empty()
    }

    /// "step 2.1", or the step's own name in quotes when it has no number.
    fn named(&self, step: &StepId) -> String {
        self.numbers.get(step).map_or_else(
            || in_quotes(step.as_str()),
            |number| format!("step {number}"),
        )
    }

    /// The words that stand in for the result `reference` names:
    /// `[the file step 2 would give back]`.
    pub(super) fn stand_in_words(&self, reference: &Reference) -> String {
        stand_in_text(
            self.made_by(&reference.step),
            &self.named(&reference.step),
            &reference.field,
        )
    }

    /// What stands in for the result of `step`, which would be of `shape`.
    fn stand_in_for(&self, step: &StepId, shape: &Shape) -> Value {
        stand_in(
            shape,
            self.made_by(step),
            &self.named(step),
            &mut Vec::new(),
        )
    }

    /// The stand-in `input` rests on, when it rests on one. Always `None`
    /// in a real run, where no step's result is a stand-in.
    pub(super) fn stand_in_in(&self, input: &Input) -> Option<StandIn> {
        let is_one = |reference: &Reference| self.state.stand_ins.contains(&reference.step);
        match input {
            Input::Value(_) | Input::Blank { .. } => None,
            Input::From(reference) => is_one(reference).then(|| StandIn {
                from: vec![reference.clone()],
                shown_as: Some(self.stand_in_words(reference)),
            }),
            Input::Template(template) => {
                let mut from = Vec::new();
                for part in &template.0 {
                    match part {
                        Part::From(reference) if is_one(reference) && !from.contains(reference) => {
                            from.push(reference.clone());
                        }
                        Part::From(_) | Part::Text(_) => {}
                    }
                }
                (!from.is_empty()).then_some(StandIn {
                    from,
                    shown_as: None,
                })
            }
        }
    }
}

/// A value of `shape` in which nothing is real.
///
/// Every piece of text says what it stands for, in square brackets. A number
/// is 0, a yes-or-no is no and a list is empty: those cannot say what they
/// are, which is why a trial tracks stand-ins by step and never lets one be
/// read out as a value. The result is of the declared shape, so the steps
/// after it take it as they would take the real one.
fn stand_in(shape: &Shape, made_by: MadeBy<'_>, named: &str, field: &mut Vec<String>) -> Value {
    match shape {
        Shape::Text => Value::Text(stand_in_text(made_by, named, field)),
        Shape::Number => Value::number(0),
        Shape::YesNo => Value::YesNo(false),
        Shape::List(_) => Value::List(Vec::new()),
        Shape::Record(fields) => Value::Record(
            fields
                .iter()
                .map(|(name, shape)| {
                    field.push(name.clone());
                    let value = stand_in(shape, made_by, named, field);
                    field.pop();
                    (name.clone(), value)
                })
                .collect(),
        ),
    }
}

/// `[the file step 2 would give back]`, and `[what step 2 would give back]`
/// for the whole result. It holds no letter a file name may not hold, so it
/// passes for the kind of text it replaces.
fn stand_in_text(made_by: MadeBy<'_>, named: &str, field: &[String]) -> String {
    if field.is_empty() {
        format!("[what {named} would give back]")
    } else {
        format!("[{}]", Called::of(made_by, field).not_given(named))
    }
}
