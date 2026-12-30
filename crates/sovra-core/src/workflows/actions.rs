//! The port a running workflow asks through when one action is to be carried out.
//!
//! The journal decides what is done and in which order. A runner does one call
//! and says how it ended, and it says so in one of exactly three ways, because
//! the journal keeps those three apart: it happened, it did not happen, or
//! nobody can tell. Which of the three a failure is decides whether the step
//! may be tried again, so a runner never rounds "I do not know" down to "it
//! did not happen".
//!
//! A runner is the only place a secret, a connection or a disk is touched. It
//! is given the kind of connection a call works through and never a key.
//!
//! Nothing here does anything: the implementations live in the runtime.

use std::collections::BTreeMap;

use async_trait::async_trait;

use super::WorkflowError;
use super::builtin::BuiltinAction;
use super::connected::only_looks;
use super::definition::{ConnectionKind, Definition, StepId, Value, WorkflowId};
use super::effects::{ActionCatalogue, ActionName, ActionSpec, EffectClass};
use super::run::{
    Covered, PersonSaid, RepeatKey, RunEvent, RunId, RunState, StepPlanned, UndoStarted,
};
use super::seen::FilesSeen;
use super::shown::in_quotes;
use crate::Timestamp;

/// One call of an action: exactly what the journal wrote down before it, and
/// the run it belongs to.
///
/// Build one with [`ActionCall::for_step`] or [`ActionCall::for_undo`]. Both
/// read every field from the journal, so a driver cannot leave one out or
/// hand a runner something the journal does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCall {
    /// The run this call belongs to. For a runner's own record of what it
    /// did; never part of what is sent anywhere.
    pub run: RunId,
    /// The workflow the run is of. For the same record.
    pub workflow: WorkflowId,
    pub action: ActionName,
    /// The kind of connection the call works through, when it needs one. The
    /// runner finds the person's own connection of that kind and attaches
    /// whatever it needs; a call never carries a key.
    pub connection: Option<ConnectionKind>,
    /// The inputs with every reference already looked up.
    pub inputs: BTreeMap<String, Value>,
    /// The key under which doing this twice counts once. A runner hands it to
    /// wherever the call goes, when that place honours keys, and uses it for
    /// its own record when it does not.
    pub key: RepeatKey,
    /// The instant at which the driver stops waiting. A runner gives up then
    /// too, and says which of the three outcomes that leaves.
    pub deadline: Timestamp,
    /// The class of this call, which can be stricter than its action's.
    pub class: EffectClass,
    pub leaves_computer: bool,
    /// The call belongs to a trial run: the run behind **Try it**. Such a
    /// call only ever reads, here or in a connected app. A runner that is
    /// handed one and would do anything else with it must refuse instead:
    /// see [`Self::refused_in_a_trial`].
    pub trial: bool,
    /// What was in the files of this step when a person said yes to it. A
    /// runner compares that with what is there now, before it changes
    /// anything, and leaves any other file alone
    /// ([`FilesSeen::refuses`], [`FilesSeen::refuses_replacing`]). `None` for
    /// a step no yes stands behind, and for one that works on no file.
    pub asked_about: Option<FilesSeen>,
    /// The chat the run was started from, when it was started from one. What
    /// the run says is written there, and otherwise where its workflow last
    /// talked. Never part of what is sent anywhere.
    pub chat: Option<String>,
    /// What the person said themselves, when that is all the text is that this step has the
    /// AI look at. It is answered as one answers a person, and not reported on. Empty for
    /// every other text and every other action.
    pub said: Vec<PersonSaid>,
}

impl ActionCall {
    /// The call that carries out the try `planned` started, in the run `state`
    /// is the state of.
    ///
    /// Refused for a trial run unless the call reads and changes nothing.
    /// The journal of a trial never holds the start of anything
    /// else, so this only fails for a driver that did not write the entry
    /// first.
    pub fn for_step(state: &RunState, planned: &StepPlanned) -> Result<Self, WorkflowError> {
        let (run, workflow) = ids(state)?;
        let trial = state.is_trial();
        if trial && !only_looks(&planned.action, planned.class, planned.leaves_computer) {
            return Err(WorkflowError::TrialChangesNothing);
        }
        Ok(Self {
            trial,
            run,
            workflow,
            action: planned.action.clone(),
            connection: planned.connection,
            inputs: planned.inputs.clone(),
            key: planned.key,
            deadline: planned.deadline,
            class: planned.class,
            leaves_computer: planned.leaves_computer,
            asked_about: state.asked_about(planned),
            chat: state.chat().map(str::to_owned),
            said: Vec::new(),
        })
    }

    /// The same, with what the person said themselves in what it is given. Only the
    /// workflow says where that comes from, so without it nothing counts as theirs.
    #[must_use]
    pub fn with_what_was_said(
        mut self,
        state: &RunState,
        definition: Option<&Definition>,
        step: &StepId,
    ) -> Self {
        if self.action.as_str() == BuiltinAction::AiAnswer.name()
            && let Some(definition) = definition
        {
            self.said = state.said_by_the_person(definition, step, "text");
        }
        self
    }

    /// The call that puts a step back, as `undo` wrote it down. A driver gets
    /// `undo` from [`RunState::undo_for`] and writes it to the journal first.
    ///
    /// The entry that starts an undo holds less than the entry that starts a
    /// step, so the rest is taken from where the run recorded it: the
    /// connection from the try that is being put back, and the class of the
    /// undo action from what the run wrote down about it when it started. No
    /// catalogue is asked, so a step is put back long after the run started
    /// under the class the run started with. An undo action the run recorded
    /// nothing about is judged as every unknown action is: final, and leaving
    /// this computer.
    ///
    /// The inputs are filled in again from the step's own entry and its
    /// result ([`UndoDeclaration::fill`](super::UndoDeclaration::fill)), and
    /// the entry must hold exactly those: a runner is only ever handed what
    /// the step itself recorded.
    ///
    /// `deadline` is the driver's own: the journal gives an undo none.
    ///
    /// Refused when the run has no try of that step, when the step did not
    /// declare this action as its way back, when the undo cannot be filled
    /// in, and when the entry was filled in some other way. The fold refuses
    /// the same entry, so this only fails for a driver that did not write the
    /// entry first.
    pub fn for_undo(
        state: &RunState,
        undo: &UndoStarted,
        deadline: Timestamp,
    ) -> Result<Self, WorkflowError> {
        let (run, workflow) = ids(state)?;
        // A trial changed nothing, so it has nothing to put back, and
        // putting a step back is itself a change.
        if state.is_trial() {
            return Err(WorkflowError::TrialChangesNothing);
        }
        let step = state
            .attempts(&undo.step)
            .last()
            .ok_or(WorkflowError::UnknownStep)?;
        let declared = step
            .planned
            .undo
            .as_ref()
            .filter(|declared| declared.action == undo.action)
            .ok_or(WorkflowError::NothingToPutBack)?;
        let facts = state.action_facts(&undo.action);
        let inputs = declared.fill(
            &step.planned.inputs,
            state.result_of(&undo.step),
            &facts.inputs,
        )?;
        if inputs != undo.inputs {
            return Err(WorkflowError::UndoNotAsRecorded);
        }
        Ok(Self {
            run,
            workflow,
            action: undo.action.clone(),
            connection: step.planned.connection,
            class: facts.class_of_call(&inputs),
            leaves_computer: facts.leaves_computer,
            inputs,
            key: undo.key,
            deadline,
            trial: false,
            // An undo knows its file by what the step itself gave back.
            asked_about: None,
            chat: state.chat().map(str::to_owned),
            said: Vec::new(),
        })
    }

    /// Why this call must not be carried out, when it belongs to a trial run
    /// and is anything but a look. `None` for a call of a real run, and for a
    /// trial's call that may go ahead.
    ///
    /// The journal already keeps a trial to reads, by what the run recorded
    /// about its actions when it started. This asks `catalogue`, which is
    /// what Sovra knows about the action **now**, so a trial is kept to
    /// reads even where that record is wrong or old: an action the catalogue
    /// does not describe, one that changes something, and one that reaches another
    /// computer other than through a connected app are all refused. What a
    /// look-up may hand to such an app is for the gate to say
    /// ([`decide`](super::decide)), in a trial as in a real run. A driver asks
    /// this before it hands a call to a runner, and writes the reason as "it
    /// did not happen".
    pub fn refused_in_a_trial(&self, catalogue: &ActionCatalogue) -> Option<String> {
        if !self.trial {
            return None;
        }
        let looks = catalogue.get(&self.action).is_some_and(|spec| {
            let class = spec.facts().class_of_call(&self.inputs);
            only_looks(&self.action, class, spec.leaves_computer())
        });
        if looks && only_looks(&self.action, self.class, self.leaves_computer) {
            return None;
        }
        Some(
            "This is a test run, and this step could change something or reach another computer, \
             so Sovra did not do it."
                .to_owned(),
        )
    }
}

/// The run and the workflow `state` belongs to.
fn ids(state: &RunState) -> Result<(RunId, WorkflowId), WorkflowError> {
    match (state.run_id(), state.workflow()) {
        (Some(run), Some(workflow)) => Ok((run.clone(), workflow.clone())),
        (Some(_) | None, Some(_) | None) => Err(WorkflowError::NotStarted),
    }
}

/// How one call ended. There are three answers and no fourth.
///
/// Every reason is a sentence a person will read beside the step: what went
/// wrong, in their words. No error codes, no names from the code, nothing a
/// service sent back word for word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    /// It was done, and this is what it gave back.
    ///
    /// The result is checked before it is handed over: small enough to keep
    /// ([`Value::check_size`]) and of the shape the action declares. Build it
    /// with [`ActionOutcome::happened`], which does both.
    Happened { result: Value },
    /// It was certainly not done: nothing was sent and nothing was changed.
    /// The step may be tried again as a new action under a new key.
    ///
    /// A runner says this only when it knows it. See [`ActionRunner::carry_out`]
    /// for which failures count.
    DidNotHappen { reason: String },
    /// Nobody can tell whether it was done. A step that is not safe to do
    /// twice is then never run again by itself.
    CannotTell { reason: String },
}

impl ActionOutcome {
    /// "It happened", once `result` has been checked against what `spec`
    /// says the action gives back.
    ///
    /// A result that is too large to keep, or not of the declared shape, is
    /// not a result Sovra can use. The action was still called, so this is
    /// never turned into "it did not happen": the answer is "cannot tell",
    /// and a person decides before a step that is not safe to repeat runs
    /// again.
    pub fn happened(spec: &ActionSpec, result: Value) -> Self {
        if result.check_size().is_err() {
            return Self::CannotTell {
                reason: "This step was carried out, and what it gave back is too large for Sovra \
                         to keep."
                    .to_owned(),
            };
        }
        if !result.fits(&spec.output_shape()) {
            return Self::CannotTell {
                reason: "This step was carried out, and what it gave back is not what its action \
                         says it gives back, so Sovra cannot use it."
                    .to_owned(),
            };
        }
        Self::Happened { result }
    }

    /// The journal entry that records this as the end of the try `planned`
    /// started.
    pub fn event(&self, planned: &StepPlanned) -> RunEvent {
        match self {
            Self::Happened { result } => RunEvent::finished(planned, result.clone()),
            Self::DidNotHappen { reason } => RunEvent::failed(planned, reason.clone()),
            Self::CannotTell { reason } => RunEvent::unknown(planned, reason.clone()),
        }
    }

    /// The journal entry that records this as the end of the undo `undo`
    /// started.
    ///
    /// Putting a step back is tried once, and the journal has two words for
    /// how it ended. Only "it happened" is a step that was put back. Anything
    /// else leaves the step as needing to be fixed by hand, and an undo nobody
    /// can vouch for says so.
    pub fn undo_event(&self, undo: &UndoStarted) -> RunEvent {
        // A reason of any length is cut to what a run's history keeps.
        let failed = |reason: String| RunEvent::undo_failed(undo, reason);
        match self {
            Self::Happened { .. } => RunEvent::UndoFinished {
                step: undo.step.clone(),
                occurrence: undo.occurrence.clone(),
            },
            Self::DidNotHappen { reason } => failed(reason.clone()),
            Self::CannotTell { reason } => failed(format!(
                "Sovra cannot tell whether this step was put back. {reason}"
            )),
        }
    }
}

/// What carries actions out. Implementations live in the runtime; a driver
/// holds one and never names what is behind it.
///
/// A runner does not decide whether a call may be made. The journal has
/// already written the call down and the gate has already been asked. A
/// runner still checks what it is given as if nobody had: every input against
/// what its action declares, and every name against the place it names.
#[async_trait]
pub trait ActionRunner: Send + Sync {
    /// The actions this runner can carry out.
    ///
    /// Sovra compares this with the catalogue when it starts (see
    /// [`runner_gaps`]): every action the catalogue describes has a runner,
    /// and a runner carries out nothing the catalogue does not describe.
    fn actions(&self) -> Vec<ActionName>;

    /// Carries out one call and says how it ended.
    ///
    /// Which answer a failure is:
    ///
    /// - **[`ActionOutcome::DidNotHappen`]** only when the runner knows that
    ///   nothing was sent and nothing was changed. The call was refused
    ///   before it started: an input is not what the action takes, a file is
    ///   not there, a name is already taken, the connection is not linked,
    ///   the deadline had passed before anything was sent. Or the place it
    ///   went to answered, and its answer means "nothing was done". A change
    ///   made in several parts counts only when every part is known to have
    ///   been taken back. A working file of Sovra's own that could not be
    ///   cleared away is no part of the change: the reason names it.
    /// - **[`ActionOutcome::CannotTell`]** for everything after the first
    ///   thing was sent or changed that did not end in a clear answer: the
    ///   deadline came while waiting, the connection was lost, the answer
    ///   could not be read, the answer was not of the declared shape, a
    ///   change in several parts stopped half-way and could not be checked.
    /// - **Never guess.** When a runner is not sure which of the two it is,
    ///   it is "cannot tell". The cost of that is a question to a person. The
    ///   cost of a wrong "did not happen" is a message sent twice.
    ///
    /// An action whose class says doing it twice counts once must keep that
    /// promise under `call.key`: a second call with a key it has already
    /// carried out changes nothing more and gives back what the first gave.
    ///
    /// A runner gives up at `call.deadline`. It does not return an error and
    /// it does not panic: every way a call can end is one of the three.
    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome;

    /// Asks the place `call` went to whether a call with `call.key` has
    /// already been carried out. It changes nothing.
    ///
    /// A driver uses it to settle a try nobody could vouch for before it
    /// asks a person: [`ActionOutcome::Happened`] with what the call gave
    /// back, [`ActionOutcome::DidNotHappen`] when that place is certain it
    /// never saw the key, and [`ActionOutcome::CannotTell`] otherwise.
    ///
    /// Most places cannot be asked, so this says so unless a runner can do
    /// better. "It is not there now" is not "it did not happen": only a place
    /// that keeps a record of the keys it has seen can say that.
    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        let _ = call;
        ActionOutcome::CannotTell {
            reason: "Sovra did not hear back, and this action cannot be asked whether it \
                     happened."
                .to_owned(),
        }
    }

    /// The run `call` belongs to was stopped while [`Self::carry_out`] still
    /// works on it. A runner that only waits, for a connection or for an
    /// answer from somewhere else, answers `carry_out` at once with what is
    /// true at that moment: "it did not happen" when nothing was sent, and
    /// "cannot tell" when something was.
    ///
    /// This returns at once and says nothing. It may be asked more than once
    /// for one call, and for a call that has ended. A runner whose calls are
    /// over soon does nothing here, which is what this does unless a runner
    /// says otherwise.
    fn give_up(&self, call: &ActionCall) {
        let _ = call;
    }

    /// Clears away what `call` left of Sovra's own when it was cut off or did
    /// not work: part of a file under a working name. Never anything a person
    /// or the step itself put there, so it is not undoing the step.
    ///
    /// A driver asks for this when Sovra starts again, before the next try,
    /// which may have another key and so never meets what this one left, and
    /// when the run ends. It waits only a short time and does not hear how it
    /// went. Most actions leave nothing, so this does nothing unless a runner
    /// says otherwise.
    async fn clear_away(&self, call: &ActionCall) {
        let _ = call;
    }

    /// Looks at the files the step `covers` would work on, before a person is
    /// asked about it. What is found is written into the question, and the
    /// step is handed it again with the yes ([`ActionCall::asked_about`]). It
    /// changes nothing.
    ///
    /// `None` at once for a step that is held to no file, so a question about
    /// anything else waits for nothing; that is every step, unless a runner
    /// says otherwise. At `deadline` a runner gives up and answers
    /// [`FilesSeen::NOT_READ`]. A driver that no longer wants the answer
    /// drops the call, and a look that is still going then stops.
    async fn look_at(&self, covers: &Covered, deadline: Timestamp) -> Option<FilesSeen> {
        let _ = (covers, deadline);
        None
    }
}

/// One way a runner and the catalogue disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerGap {
    /// A workflow may name this action, and nothing can carry it out.
    NoRunner { action: ActionName },
    /// The runner would carry this out, and the catalogue does not describe
    /// it: its class, its undo and what it takes are unknown.
    NotInCatalogue { action: ActionName },
}

impl RunnerGap {
    /// The gap in a sentence.
    pub fn words(&self) -> String {
        match self {
            Self::NoRunner { action } => {
                format!(
                    "Sovra lists {} as something a workflow can do, and has nothing that does it.",
                    in_quotes(action.as_str())
                )
            }
            Self::NotInCatalogue { action } => format!(
                "Sovra has something that does {}, and no description of what that is.",
                in_quotes(action.as_str())
            ),
        }
    }
}

/// Where `runner` and the catalogue disagree. Empty means they agree: every
/// action in the catalogue has a runner, the ones that only put another
/// action back included, and the runner carries out nothing the catalogue
/// does not describe.
pub fn runner_gaps(catalogue: &ActionCatalogue, runner: &dyn ActionRunner) -> Vec<RunnerGap> {
    let offered = runner.actions();
    let missing = catalogue
        .names()
        .filter(|name| !offered.contains(name))
        .map(|name| RunnerGap::NoRunner {
            action: name.clone(),
        });
    let unknown = offered
        .iter()
        .filter(|name| catalogue.get(name).is_none())
        .map(|name| RunnerGap::NotInCatalogue {
            action: name.clone(),
        });
    missing.chain(unknown).collect()
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::workflows::definition::{MAX_RESULT_BYTES, StepId};
    use crate::workflows::effects::ActionFacts;
    use crate::workflows::run::{
        Answer, Asked, AttemptOutcome, Effect, Occurrence, Outcome, undo_key,
    };
    use crate::workflows::testing::{Trial, asked_first, catalogue, one_step};

    /// How the next call of an action ends at the [`Desk`].
    #[derive(Debug, Clone)]
    enum Ending {
        /// It is done and the answer comes back.
        Works(Value),
        /// It is refused before anything is done.
        Refused(&'static str),
        /// It is done, and the answer is lost on the way back.
        AnswerLost(Value),
        /// It is sent, and nobody knows whether it arrived. It did not.
        Vanishes,
    }

    /// A runner that keeps everything in memory, used only here. Like a real
    /// place that honours keys, it remembers what it did under each one.
    #[derive(Debug, Default)]
    struct Desk {
        /// How the coming calls of each action end, first one first. A call
        /// with nothing written for it works and gives nothing back.
        script: Mutex<BTreeMap<ActionName, Vec<Ending>>>,
        done: Mutex<BTreeMap<RepeatKey, Value>>,
        calls: Mutex<Vec<ActionCall>>,
    }

    impl Desk {
        fn expecting<const N: usize>(action: &str, endings: [Ending; N]) -> Self {
            let desk = Self::default();
            desk.script
                .lock()
                .unwrap()
                .insert(ActionName::from(action), endings.into_iter().collect());
            desk
        }

        fn keys(&self) -> Vec<RepeatKey> {
            let calls = self.calls.lock().unwrap();
            calls.iter().map(|call| call.key).collect()
        }

        fn spec(action: &ActionName) -> ActionSpec {
            catalogue()
                .get(action)
                .expect("the desk is only asked for actions the test catalogue has")
                .clone()
        }
    }

    #[async_trait]
    impl ActionRunner for Desk {
        fn actions(&self) -> Vec<ActionName> {
            [
                "notify.show",
                "weather.today",
                "message.send",
                "mail.move",
                "mail.move_back",
            ]
            .into_iter()
            .map(ActionName::from)
            .collect()
        }

        async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
            self.calls.lock().unwrap().push(call.clone());
            // The same key again is the same action: nothing more is done.
            if let Some(result) = self.done.lock().unwrap().get(&call.key) {
                return ActionOutcome::Happened {
                    result: result.clone(),
                };
            }
            let ending = {
                let mut script = self.script.lock().unwrap();
                let coming = script.entry(call.action.clone()).or_default();
                if coming.is_empty() {
                    Ending::Works(Value::record([]))
                } else {
                    coming.remove(0)
                }
            };
            match ending {
                Ending::Works(result) => {
                    let outcome = ActionOutcome::happened(&Self::spec(&call.action), result);
                    if let ActionOutcome::Happened { result } = &outcome {
                        self.done.lock().unwrap().insert(call.key, result.clone());
                    }
                    outcome
                }
                Ending::Refused(reason) => ActionOutcome::DidNotHappen {
                    reason: reason.to_owned(),
                },
                Ending::AnswerLost(result) => {
                    self.done.lock().unwrap().insert(call.key, result);
                    ActionOutcome::CannotTell {
                        reason: "The connection was lost before an answer came back.".to_owned(),
                    }
                }
                Ending::Vanishes => ActionOutcome::CannotTell {
                    reason: "No answer came back in the time this step was given.".to_owned(),
                },
            }
        }

        async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
            self.done.lock().unwrap().get(&call.key).map_or_else(
                || ActionOutcome::DidNotHappen {
                    reason: "The place it was sent to has no record of it.".to_owned(),
                },
                |result| ActionOutcome::Happened {
                    result: result.clone(),
                },
            )
        }
    }

    /// A runner that can carry out one action and cannot be asked afterwards.
    #[derive(Debug)]
    struct OnlyNotifies;

    #[async_trait]
    impl ActionRunner for OnlyNotifies {
        fn actions(&self) -> Vec<ActionName> {
            vec![ActionName::from("notify.show")]
        }

        async fn carry_out(&self, _call: &ActionCall) -> ActionOutcome {
            ActionOutcome::Happened {
                result: Value::record([]),
            }
        }
    }

    /// Runs a future that never has to wait, as every one of these runners'
    /// is. Core has no async runtime, and this needs none.
    fn now_or_panic<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("a runner in memory never waits"),
        }
    }

    fn only() -> StepId {
        StepId::from("only")
    }

    /// A trial that has been asked for its yes and is about to run its step.
    fn approved(action: &str) -> Trial {
        let mut trial = Trial::new(asked_first(action));
        let wait = trial.open_wait();
        trial.answer(&wait, Answer::Yes);
        trial
    }

    fn weather() -> Value {
        Value::record([
            ("summary", Value::text("Sunny")),
            ("rain", Value::YesNo(false)),
            ("high", Value::number(31)),
        ])
    }

    #[test]
    fn a_call_holds_exactly_what_the_journal_planned() {
        let mut trial = approved("message.send");
        let planned = trial.run_step();
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        assert_eq!(
            call,
            ActionCall {
                run: RunId::from("run-1"),
                workflow: WorkflowId::from("one-step"),
                action: planned.action.clone(),
                connection: planned.connection,
                inputs: planned.inputs.clone(),
                key: planned.key,
                deadline: planned.deadline,
                class: planned.class,
                leaves_computer: planned.leaves_computer,
                trial: false,
                asked_about: None,
                chat: None,
                said: Vec::new(),
            }
        );
        assert_eq!(call.action.as_str(), "message.send");
        assert!(call.connection.is_some());
        assert_eq!(call.class, EffectClass::Final);
        assert!(call.leaves_computer);
        assert_eq!(call.inputs.get("to"), Some(&Value::text("Family")));
        // A run that never started has no call to make.
        assert_eq!(
            ActionCall::for_step(&RunState::default(), &planned),
            Err(WorkflowError::NotStarted)
        );
    }

    #[test]
    fn it_happened_is_written_as_the_steps_result() {
        let mut trial = Trial::new(one_step("weather.today"));
        let planned = trial.run_step();
        let desk = Desk::expecting("weather.today", [Ending::Works(weather())]);
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        let outcome = now_or_panic(desk.carry_out(&call));
        assert_eq!(outcome, ActionOutcome::Happened { result: weather() });
        assert_eq!(
            outcome.event(&planned),
            RunEvent::finished(&planned, weather())
        );
        trial.write(outcome.event(&planned));
        assert_eq!(trial.state().result_of(&only()), Some(&weather()));
        assert_eq!(
            trial.act(),
            [Effect::Finish {
                outcome: Outcome::Done
            }]
        );
    }

    #[test]
    fn it_did_not_happen_is_tried_again_under_a_fresh_key() {
        let mut trial = Trial::new(one_step("notify.show"));
        let desk = Desk::expecting(
            "notify.show",
            [Ending::Refused(
                "Notifications are switched off on this computer.",
            )],
        );
        let first = trial.run_step();
        let call = ActionCall::for_step(&trial.state(), &first).unwrap();
        let outcome = now_or_panic(desk.carry_out(&call));
        assert_eq!(
            outcome,
            ActionOutcome::DidNotHappen {
                reason: "Notifications are switched off on this computer.".to_owned()
            }
        );
        assert_eq!(
            outcome.event(&first),
            RunEvent::failed(&first, "Notifications are switched off on this computer.")
        );
        trial.write(outcome.event(&first));

        // Nothing was done, so the next try is a new action with a new key.
        let second = trial.run_step();
        assert_eq!(second.attempt, 2);
        assert_ne!(second.key, first.key);
        let call = ActionCall::for_step(&trial.state(), &second).unwrap();
        let outcome = now_or_panic(desk.carry_out(&call));
        trial.write(outcome.event(&second));
        assert_eq!(desk.keys(), [first.key, second.key]);
        assert_eq!(trial.state().result_of(&only()), Some(&Value::record([])));
    }

    #[test]
    fn cannot_tell_is_settled_by_asking_before_a_person_is_asked() {
        let mut trial = approved("message.send");
        let planned = trial.run_step();
        let desk = Desk::expecting("message.send", [Ending::AnswerLost(Value::record([]))]);
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        let outcome = now_or_panic(desk.carry_out(&call));
        assert_eq!(
            outcome,
            ActionOutcome::CannotTell {
                reason: "The connection was lost before an answer came back.".to_owned()
            }
        );
        assert_eq!(
            outcome.event(&planned),
            RunEvent::unknown(
                &planned,
                "The connection was lost before an answer came back."
            )
        );
        trial.write(outcome.event(&planned));
        assert_eq!(trial.state().cannot_tell(), [&only()]);

        // The place it went to remembers the key, so nobody has to be asked.
        let settled = now_or_panic(desk.already_happened(&call));
        assert_eq!(
            settled,
            ActionOutcome::Happened {
                result: Value::record([])
            }
        );
        trial.write(settled.event(&planned));
        assert_eq!(trial.state().result_of(&only()), Some(&Value::record([])));
        assert_eq!(trial.state().cannot_tell(), [] as [&StepId; 0]);
        assert_eq!(
            trial.act(),
            [Effect::Finish {
                outcome: Outcome::Done
            }]
        );
        // The message went once: asking is not sending.
        assert_eq!(desk.keys(), [planned.key]);
    }

    #[test]
    fn a_call_that_never_arrived_is_settled_as_not_having_happened() {
        let mut trial = approved("message.send");
        let planned = trial.run_step();
        let desk = Desk::expecting("message.send", [Ending::Vanishes]);
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        let outcome = now_or_panic(desk.carry_out(&call));
        trial.write(outcome.event(&planned));
        let settled = now_or_panic(desk.already_happened(&call));
        assert_eq!(
            settled,
            ActionOutcome::DidNotHappen {
                reason: "The place it was sent to has no record of it.".to_owned()
            }
        );
        trial.write(settled.event(&planned));
        let attempts = trial.state().attempts(&only()).to_vec();
        assert_eq!(
            attempts[0].outcome,
            Some(AttemptOutcome::Failed {
                reason: "The place it was sent to has no record of it.".to_owned()
            })
        );
        assert!(!attempts[0].may_have_happened());
    }

    #[test]
    fn a_runner_that_cannot_be_asked_says_so_and_a_person_is_asked() {
        let mut trial = approved("message.send");
        let planned = trial.run_step();
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        trial.write(RunEvent::unknown(&planned, "No answer came back."));
        let asked = now_or_panic(OnlyNotifies.already_happened(&call));
        assert_eq!(
            asked,
            ActionOutcome::CannotTell {
                reason: "Sovra did not hear back, and this action cannot be asked whether it \
                         happened."
                    .to_owned()
            }
        );
        // Still not known, so the journal keeps what it has and asks.
        let state = trial.state();
        let entry = state.entry(trial.owner, Timestamp(trial.now), asked.event(&planned));
        assert_eq!(state.check(&entry), Err(WorkflowError::AlreadyHasResult));
        match trial.act().as_slice() {
            [Effect::OpenWait { wait }] => {
                assert!(matches!(wait.asked, Asked::CannotTell { .. }));
            }
            other => panic!("expected a question, got {other:?}"),
        }
    }

    #[test]
    fn the_same_key_twice_is_one_action() {
        let mut trial = Trial::new(one_step("weather.today"));
        let planned = trial.run_step();
        let desk = Desk::expecting(
            "weather.today",
            [Ending::Works(weather()), Ending::Refused("never reached")],
        );
        let call = ActionCall::for_step(&trial.state(), &planned).unwrap();
        let first = now_or_panic(desk.carry_out(&call));
        let again = now_or_panic(desk.carry_out(&call));
        assert_eq!(first, again);
        assert_eq!(desk.done.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_result_is_checked_before_it_is_called_a_result() {
        let catalogue = catalogue();
        let spec = catalogue.get(&ActionName::from("weather.today")).unwrap();
        assert_eq!(
            ActionOutcome::happened(spec, weather()),
            ActionOutcome::Happened { result: weather() }
        );
        // Not what the action says it gives back.
        let wrong = Value::record([("summary", Value::text("Sunny"))]);
        assert_eq!(
            ActionOutcome::happened(spec, wrong),
            ActionOutcome::CannotTell {
                reason: "This step was carried out, and what it gave back is not what its action \
                         says it gives back, so Sovra cannot use it."
                    .to_owned()
            }
        );
        // Too large to keep, whatever its shape.
        let huge = Value::record([
            ("summary", Value::text("x".repeat(MAX_RESULT_BYTES))),
            ("rain", Value::YesNo(false)),
            ("high", Value::number(31)),
        ]);
        assert_eq!(
            ActionOutcome::happened(spec, huge),
            ActionOutcome::CannotTell {
                reason: "This step was carried out, and what it gave back is too large for Sovra \
                         to keep."
                    .to_owned()
            }
        );
        // Neither is ever called "did not happen": the action was called.
    }

    /// A finished `mail.move` and the entry that starts putting it back.
    fn moved() -> (Trial, StepPlanned, UndoStarted) {
        let mut trial = Trial::new(one_step("mail.move"));
        let planned = trial.run_step();
        trial.write(RunEvent::finished(
            &planned,
            Value::record([("moved", Value::YesNo(true))]),
        ));
        let state = trial.state();
        // The journal fills the entry in: nothing is typed in by a driver.
        let undo = state.undo_for(&planned.step).unwrap();
        assert_eq!(
            undo,
            UndoStarted {
                step: planned.step.clone(),
                occurrence: Occurrence::default(),
                key: undo_key(
                    state.workflow().unwrap(),
                    state.trigger().unwrap(),
                    &planned.path,
                    &Occurrence::default(),
                ),
                action: ActionName::from("mail.move_back"),
                inputs: planned.inputs.clone(),
            }
        );
        (trial, planned, undo)
    }

    #[test]
    fn an_undo_is_a_call_like_any_other() {
        let (mut trial, planned, undo) = moved();
        trial.write(RunEvent::UndoStarted(undo.clone()));
        let call = ActionCall::for_undo(&trial.state(), &undo, Timestamp(9_000)).unwrap();
        assert_eq!(
            call,
            ActionCall {
                run: RunId::from("run-1"),
                workflow: WorkflowId::from("one-step"),
                action: ActionName::from("mail.move_back"),
                // The undo works through the connection its step used.
                connection: planned.connection,
                inputs: undo.inputs.clone(),
                key: undo.key,
                deadline: Timestamp(9_000),
                // The class is the undo action's own, not its step's.
                class: EffectClass::RepeatSafe,
                leaves_computer: true,
                trial: false,
                asked_about: None,
                chat: None,
                said: Vec::new(),
            }
        );
        assert!(call.connection.is_some());
        assert_ne!(call.key, planned.key);

        let desk = Desk::default();
        let outcome = now_or_panic(desk.carry_out(&call));
        assert_eq!(
            outcome.undo_event(&undo),
            RunEvent::UndoFinished {
                step: only(),
                occurrence: Occurrence::default()
            }
        );
        trial.write(outcome.undo_event(&undo));
        assert_eq!(trial.state().put_back(), [&only()]);
    }

    #[test]
    fn an_undo_nobody_can_vouch_for_needs_fixing_by_hand() {
        let (mut trial, _, undo) = moved();
        trial.write(RunEvent::UndoStarted(undo.clone()));
        let refused = ActionOutcome::DidNotHappen {
            reason: "That email is no longer in the label.".to_owned(),
        };
        assert_eq!(
            refused.undo_event(&undo),
            RunEvent::UndoFailed {
                step: only(),
                occurrence: Occurrence::default(),
                reason: "That email is no longer in the label.".to_owned()
            }
        );
        let lost = ActionOutcome::CannotTell {
            reason: "The connection was lost before an answer came back.".to_owned(),
        };
        let event = lost.undo_event(&undo);
        assert_eq!(
            event,
            RunEvent::UndoFailed {
                step: only(),
                occurrence: Occurrence::default(),
                reason: "Sovra cannot tell whether this step was put back. The connection was \
                         lost before an answer came back."
                    .to_owned()
            }
        );
        trial.write(event);
        assert_eq!(trial.state().needs_fixing_by_hand(), [&only()]);
        assert_eq!(trial.state().put_back(), [] as [&StepId; 0]);
    }

    #[test]
    fn an_undo_the_step_did_not_declare_is_not_a_call() {
        let (trial, _, undo) = moved();
        let state = trial.state();
        let deadline = Timestamp(9_000);
        let another = UndoStarted {
            action: ActionName::from("message.send"),
            ..undo.clone()
        };
        assert_eq!(
            ActionCall::for_undo(&state, &another, deadline),
            Err(WorkflowError::NothingToPutBack)
        );
        let nowhere = UndoStarted {
            step: StepId::from("ghost"),
            ..undo.clone()
        };
        assert_eq!(
            ActionCall::for_undo(&state, &nowhere, deadline),
            Err(WorkflowError::UnknownStep)
        );
        assert_eq!(
            ActionCall::for_undo(&RunState::default(), &undo, deadline),
            Err(WorkflowError::NotStarted)
        );
        assert_eq!(
            RunState::default().undo_for(&only()),
            Err(WorkflowError::NotStarted)
        );
        assert_eq!(
            state.undo_for(&StepId::from("ghost")),
            Err(WorkflowError::UnknownStep)
        );
        // An entry that was filled in some other way is not a call either:
        // an undo is handed what its own step recorded and nothing else. The
        // journal refuses the same entry.
        let mut elsewhere = undo.clone();
        elsewhere
            .inputs
            .insert("label".to_owned(), Value::text("Somewhere else"));
        let mut with_more = undo;
        with_more
            .inputs
            .insert("extra".to_owned(), Value::text("and this"));
        for altered in [elsewhere, with_more] {
            assert_eq!(
                ActionCall::for_undo(&state, &altered, deadline),
                Err(WorkflowError::UndoNotAsRecorded)
            );
            let entry = state.entry(1, Timestamp(1_000), RunEvent::UndoStarted(altered));
            assert_eq!(state.check(&entry), Err(WorkflowError::UndoNotAsRecorded));
        }
        assert_eq!(
            WorkflowError::UndoNotAsRecorded.to_string(),
            "putting that step back must be given exactly what the step itself recorded, and \
             nothing else"
        );
    }

    #[test]
    fn an_undo_keeps_the_class_the_run_started_with() {
        // A run writes down what the undo of each of its steps is when it
        // starts, and no catalogue is asked when the step is put back: next
        // month's catalogue cannot change what this run's undo is.
        let (trial, _, undo) = moved();
        let state = trial.state();
        let back = ActionName::from("mail.move_back");
        assert_eq!(state.action_facts(&back), catalogue().facts(&back));
        assert_eq!(state.action_facts(&back).class, EffectClass::RepeatSafe);
        let call = ActionCall::for_undo(&state, &undo, Timestamp(9_000)).unwrap();
        assert_eq!(call.class, EffectClass::RepeatSafe);

        // A run that recorded nothing about its undo action judges it at its
        // worst, as every action nobody has described is judged.
        let definition = one_step("mail.move");
        let catalogue = catalogue();
        let first = RunEvent::Started {
            run: RunId::from("run-1"),
            workflow: definition.id.clone(),
            definition: definition.hash(),
            trigger: crate::workflows::run::TriggerEventId::by_hand("press-1"),
            input: BTreeMap::new(),
            started_by: crate::workflows::run::StartedBy::ByHand {
                by: crate::workflows::definition::Who::Me,
                from: crate::workflows::acted_from::ActedFrom::ThisComputer,
                chat: None,
            },
            run_time_ms: definition.limits.run_time_ms,
            // Only the actions its steps use, as a run started before undo
            // actions were recorded would hold.
            actions: definition
                .actions()
                .into_iter()
                .map(|name| (name.clone(), catalogue.facts(name)))
                .collect(),
            trial: None,
        };
        let mut older = Trial {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: 1_000,
        };
        older.write(first);
        let planned = older.run_step();
        older.write(RunEvent::finished(
            &planned,
            Value::record([("moved", Value::YesNo(true))]),
        ));
        let state = older.state();
        assert_eq!(state.action_facts(&back), ActionFacts::UNKNOWN);
        let undo = state.undo_for(&planned.step).unwrap();
        let call = ActionCall::for_undo(&state, &undo, Timestamp(9_000)).unwrap();
        assert_eq!(call.class, EffectClass::Final);
        assert!(call.leaves_computer);
    }

    #[test]
    fn a_step_that_did_not_happen_or_has_no_way_back_has_no_undo_to_fill() {
        // Known not to have happened.
        let mut trial = Trial::new(one_step("mail.move"));
        let planned = trial.run_step();
        trial.write(RunEvent::failed(&planned, "The label is not there."));
        assert_eq!(
            trial.state().undo_for(&planned.step),
            Err(WorkflowError::NothingToPutBack)
        );
        // Nobody knows: putting it back may be tried, and this undo needs
        // only what the step was given.
        let mut trial = Trial::new(one_step("mail.move"));
        let planned = trial.run_step();
        trial.write(RunEvent::unknown(&planned, "No answer came back."));
        let undo = trial.state().undo_for(&planned.step).unwrap();
        assert_eq!(undo.inputs, planned.inputs);
        // A step whose action declares no way back.
        let mut trial = Trial::new(one_step("notify.show"));
        let planned = trial.run_step();
        trial.write(RunEvent::finished(&planned, Value::record([])));
        assert_eq!(
            trial.state().undo_for(&planned.step),
            Err(WorkflowError::NothingToPutBack)
        );
    }

    #[test]
    fn the_catalogue_and_the_runner_must_agree() {
        let whole = catalogue();
        // The catalogue lists its own names, so nobody hands a second list
        // in beside it that could disagree with it.
        let only = |names: &[&str]| {
            let picked = names.iter().map(|name| {
                let name = ActionName::from(*name);
                whole.get(&name).expect("the test catalogue has it").clone()
            });
            ActionCatalogue::new(picked)
        };
        let desk = Desk::default();
        let known = only(&["notify.show", "weather.today", "message.send", "mail.move"])
            .with_undo_only(whole.get(&ActionName::from("mail.move_back")).cloned());
        assert_eq!(runner_gaps(&known, &desk), []);

        // An action a workflow may name, with nothing to carry it out.
        let more = only(&["notify.show", "files.move"]);
        let gaps = runner_gaps(&more, &OnlyNotifies);
        assert_eq!(
            gaps,
            [RunnerGap::NoRunner {
                action: ActionName::from("files.move")
            }]
        );
        assert_eq!(
            gaps[0].words(),
            "Sovra lists \"files.move\" as something a workflow can do, and has nothing that \
             does it."
        );
        // An action that only puts another back needs a runner as much as
        // any other: a step that was done must be able to be put back.
        let gaps = runner_gaps(&whole, &desk);
        assert!(
            gaps.contains(&RunnerGap::NoRunner {
                action: ActionName::from("files.move_back")
            }),
            "{gaps:?}"
        );

        // A runner that would carry out something nobody has described.
        let gaps = runner_gaps(&ActionCatalogue::default(), &OnlyNotifies);
        assert_eq!(
            gaps,
            [RunnerGap::NotInCatalogue {
                action: ActionName::from("notify.show")
            }]
        );
        assert_eq!(
            gaps[0].words(),
            "Sovra has something that does \"notify.show\", and no description of what that is."
        );
    }

    #[test]
    fn a_driver_holds_a_runner_without_naming_it() {
        // A driver shares one runner between the tasks that own its runs.
        fn shared_between_tasks<T: Send + Sync>(_: &T) {}
        let runner: std::sync::Arc<dyn ActionRunner> = std::sync::Arc::new(OnlyNotifies);
        assert_eq!(runner.actions(), [ActionName::from("notify.show")]);
        shared_between_tasks(&runner);
    }
}
