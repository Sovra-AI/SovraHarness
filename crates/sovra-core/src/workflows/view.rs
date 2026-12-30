//! A run read back for a person: where each step stands, and the run in a
//! sentence.
//!
//! It is worked out from the journal and the workflow alone, so the list on a
//! phone, the picture on the desktop and a run opened again next week all say
//! the same thing.

use std::collections::BTreeMap;

use serde::Serialize;

use super::connected::{ANSWER, connected_app, connected_tool};
use super::definition::{Definition, Step, StepId, Value, Who};
use super::effects::{ActionName, EffectClass};
use super::gave::{Gave, gave};
use super::marks::Mark;
use super::run::{
    Answer, Asked, Assumed, Assumption, Attempt, AttemptOutcome, Choice, NotDone, Outcome,
    RunState, RunStatus, StandIn, UndoEnd, WaitEnd, WaitId, Walk, WhenExpired, Would, WouldDo,
    WouldEnd, WouldRecord, WouldStep, cut_to, said_done_words,
};
use super::shown::{in_quotes, on_one_line, with_nothing_hidden};
use super::store::RunSummary;
use super::summary::{
    REMOVED_STEP, all_of_words, any_of_words, call_words, input_name_in, moment_words, named_in,
    no_way_back_words, people_words, span_words, value_words,
};
use crate::Timestamp;
use crate::time_zone::LocalZone;

/// The longest any one piece of text is in what a step would do, as a run
/// read back shows it, in bytes: its sentence, what would put it back, the
/// action a yes would cover. A longer one is cut here and ends in "…". The
/// exact content stays in the journal ([`RunState::would_of`]).
pub const MAX_WOULD_TEXT_BYTES: usize = 2_000;
/// The longest one input's value is shown as, in bytes.
pub const MAX_WOULD_VALUE_BYTES: usize = 500;
/// The most inputs of one step a run read back lists.
pub const MAX_WOULD_INPUTS: usize = 16;
/// The longest a run read back shows of what a connected app answered, in bytes.
pub const MAX_CAME_BACK_BYTES: usize = 4_000;
/// The longest a run read back says why a step did not work, in bytes. A
/// longer reason is cut here and ends in "…".
pub const MAX_WHY_BYTES: usize = 500;

/// Where one step of a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// The run is going and has not come to it.
    NotYet,
    /// The run is over and never came to it, or stopped while it was waiting
    /// here.
    NotReached,
    /// It is waiting: for its time, for the next person to be asked, or to be
    /// tried again.
    Waiting,
    /// Its action is running now.
    Running,
    Done,
    /// It did not work, and the run was left there.
    Failed,
    /// It is waiting for a person: a question to answer, or a step that did
    /// not work and needs a decision.
    NeedsYou,
    /// It was done and then put back.
    PutBack,
    /// Sovra does not know whether it happened.
    CannotTell,
    /// Sovra did not allow it.
    Refused,
    /// A person said no to its question.
    SaidNo,
    /// Nobody answered its question in time, and no answer counts as a no.
    NobodyAnswered,
    /// It sits in a branch the run did not take.
    Skipped,
    /// Only in a trial run: the step was not done, and the run says what it
    /// would do. [`StepView::would`] holds what that is.
    WouldDo,
}

impl StepState {
    /// The state in a word or two, for a label beside the step.
    pub fn words(self) -> &'static str {
        match self {
            Self::WouldDo => "Would do",
            Self::NotYet => "Not yet",
            Self::NotReached => "Not reached",
            Self::Waiting => "Waiting",
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Did not work",
            Self::NeedsYou => "Needs you",
            Self::PutBack => "Put back",
            Self::CannotTell => "Cannot tell",
            Self::Refused => "Refused",
            Self::SaidNo => "Said no",
            Self::NobodyAnswered => "Nobody answered",
            Self::Skipped => "Skipped",
        }
    }
}

/// One step of a run, as a person sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepView {
    pub step: StepId,
    /// "1", "2.1": the number shown beside the step.
    pub number: String,
    /// How many **If** steps are around it.
    pub depth: usize,
    pub state: StepState,
    /// How many times an action was tried. 1 for a question that was asked,
    /// also when somebody else was asked after the first: `why` says that. 0
    /// for a step that has not started and for an **If**.
    pub tries: u32,
    /// When it first started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// When the journal last heard how it ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    /// Why the step did not work, was refused or cannot be told, in a
    /// sentence or two on one line, at most [`MAX_WHY_BYTES`]. There only for
    /// a step that ended so or waits for a person to decide about it, for one
    /// that is about to be tried again because of it, for one the run was
    /// waiting at when it stopped, for one that is done because a person said
    /// so (Sovra did not see it), and for a question that nobody answered at
    /// first: what the workflow then did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What the step would do, when a trial run showed it and did not do it:
    /// there exactly when `state` is [`StepState::WouldDo`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub would: Option<WouldView>,
    /// What went to a connected app and what came back, for a step that used one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exchange: Option<AppExchange>,
    /// What the step gave, as a person can read it: an answer, a table, a text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gave: Option<Gave>,
}

/// What the latest try of a step gave to a connected app, and what the app answered.
/// All of it is what somebody else wrote or may have written, so a screen shows it as
/// that app's, as plain text, and never among Sovra's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppExchange {
    /// What the app was given, input by input.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub given: Vec<WouldInput>,
    /// What it answered, line for line, with a mark where a character was that does
    /// not show. `None` while nothing has come back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub came_back: Option<String>,
    /// Something above was cut, or some inputs were left out. The journal has all of it.
    pub shortened: bool,
}

/// What kind of thing a step would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WouldKind {
    /// It would carry out its action.
    Do,
    /// It would ask its question.
    Ask,
    /// It would wait.
    Wait,
    /// It would end the run with its message.
    Stop,
    /// An **If** whose answer the trial could not know. Both of its lists
    /// are shown.
    EitherWay,
    /// A real run that came this way would stop here, for a fault or a limit.
    WouldStopHere,
}

/// One input of a step that was not done, as it would be given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WouldInput {
    /// What the editor calls the input: "Folder to make it in".
    pub name: String,
    /// What it would be given. For an input that is only a stand-in, the
    /// words that say so, and never a value that could be read as real.
    pub shown: String,
    /// Where the real value will come from, when this is not it: "The real
    /// one will come from step 2."
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comes_from: Option<String>,
}

/// What a step would do, for a screen or a phone to show. Every sentence is
/// written here, and everything is bounded: see [`MAX_WOULD_TEXT_BYTES`],
/// [`MAX_WOULD_VALUE_BYTES`] and [`MAX_WOULD_INPUTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WouldView {
    pub kind: WouldKind,
    /// What it would do: `Would move "a.pdf" from "Inbox" into "Paid".`
    pub sentence: String,
    /// Why it was not done, or what the trial could not know.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub because: String,
    /// The answers the trial assumed to get here, one sentence each: "If the
    /// answer to step 2 is yes." Empty when a real run certainly comes here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assuming: Vec<String>,
    /// What an action would be given, input by input.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub given: Vec<WouldInput>,
    /// What would put the step back, in the words of the picture's undo
    /// lane. It is shown and never done. An action that changes something and
    /// declares no way back says here that there is none. Left out for one
    /// that only reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub put_back: Option<String>,
    /// For a question: the action a yes would let through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covers: Option<String>,
    /// For an action: what a person should know about this call, as the
    /// picture marks a step. Here it is judged for the call as it would be
    /// made: it cannot be undone, it leaves this computer, a question stands
    /// before it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// Something above was cut, or some inputs were left out. The journal
    /// has all of it.
    pub shortened: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a field to `skip_serializing_if` by reference"
)]
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// A run, step by step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunView {
    /// Where the run stands, in a sentence. For a trial run every such
    /// sentence makes sense under the word "Simulated".
    pub status: String,
    /// A trial run: a screen shows **Simulated** over the whole of it. Left
    /// out of what is written for a real run.
    #[serde(skip_serializing_if = "is_false")]
    pub trial: bool,
    /// Every step of the workflow, in reading order.
    pub steps: Vec<StepView>,
}

/// The run in `state` set against `definition`, which must be the version the
/// run started with. `zone` is the person's time zone, for saying until when a
/// run waits.
pub fn run_view(state: &RunState, definition: &Definition, zone: &LocalZone) -> RunView {
    let mut reader = Reader {
        state,
        goes_on: goes_on(state),
        walk: Walk::reading(state, definition),
        seen: BTreeMap::new(),
    };
    reader.sequence(&definition.steps, Reach::Reached);
    let numbers = definition.numbers();
    let steps = definition
        .outline()
        .into_iter()
        .map(|row| {
            let seen = reader
                .seen
                .get(row.step.id())
                .copied()
                .unwrap_or_else(|| reader.untouched(Reach::NotReached));
            let would = match seen.state {
                StepState::WouldDo => state
                    .would_of(row.step.id())
                    .map(|would| would_view(state, would, &numbers)),
                StepState::NotYet
                | StepState::NotReached
                | StepState::Waiting
                | StepState::Running
                | StepState::Done
                | StepState::Failed
                | StepState::NeedsYou
                | StepState::PutBack
                | StepState::CannotTell
                | StepState::Refused
                | StepState::SaidNo
                | StepState::NobodyAnswered
                | StepState::Skipped => None,
            };
            StepView {
                step: row.step.id().clone(),
                number: row.number,
                depth: row.depth,
                state: seen.state,
                tries: seen.tries,
                started_at: seen.started_at,
                ended_at: seen.ended_at,
                why: why(state, row.step, seen.state),
                would,
                exchange: exchange(state, row.step),
                gave: matches!(seen.state, StepState::Done)
                    .then(|| gave(state, row.step, zone))
                    .flatten(),
            }
        })
        .collect();
    RunView {
        status: status_words(state, zone),
        trial: state.is_trial(),
        steps,
    }
}

/// What `step` gave to a connected app and what came back, when it did.
fn exchange(state: &RunState, step: &Step) -> Option<AppExchange> {
    let Step::Do(step) = step else {
        return None;
    };
    connected_tool(&step.action)?;
    let last = state.attempts(&step.id).last()?;
    let came_back = match &last.outcome {
        // Sovra did not allow it, so the app was given nothing.
        Some(AttemptOutcome::Refused { .. }) => return None,
        Some(AttemptOutcome::Finished { result }) => match result.at(&[ANSWER.to_owned()]) {
            Some(Value::Text(answer)) => Some(with_nothing_hidden(answer.trim())),
            Some(Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_)) | None => {
                None
            }
        },
        // What it said went wrong is in `why`.
        Some(AttemptOutcome::Failed { .. } | AttemptOutcome::Unknown { .. }) | None => None,
    };
    let mut shortened = came_back
        .as_ref()
        .is_some_and(|answer| answer.len() > MAX_CAME_BACK_BYTES);
    let facts = state.action_facts(&step.action);
    if last.planned.inputs.len() > MAX_WOULD_INPUTS {
        shortened = true;
    }
    let given = last
        .planned
        .inputs
        .iter()
        .take(MAX_WOULD_INPUTS)
        .map(|(name, value)| WouldInput {
            name: shown(
                &input_name_in(&step.action, name, &facts),
                100,
                &mut shortened,
            ),
            shown: shown(&value_words(value), MAX_WOULD_VALUE_BYTES, &mut shortened),
            comes_from: None,
        })
        .collect();
    Some(AppExchange {
        given,
        came_back: came_back.map(|answer| cut_to(answer, MAX_CAME_BACK_BYTES)),
        shortened,
    })
}

/// Whether anything more can happen in the run: it has not ended, nobody and
/// no limit has stopped it, and its history is whole. A step of a run that is
/// over waits for nothing and asks nothing.
fn goes_on(state: &RunState) -> bool {
    match state.status() {
        RunStatus::NotStarted
        | RunStatus::Running
        | RunStatus::WaitingForAnswer { .. }
        | RunStatus::WaitingForTime { .. }
        | RunStatus::NeedsPerson { .. } => true,
        RunStatus::Stopping { .. } | RunStatus::Finished { .. } | RunStatus::Damaged => false,
    }
}

/// Why `step` stands where it does, when that is not where it should, when
/// Sovra has it only from a person, or when a question went another way than to
/// be answered by whoever was asked first.
fn why(state: &RunState, step: &Step, stands: StepState) -> Option<String> {
    match stands {
        StepState::Failed
        | StepState::Refused
        | StepState::SaidNo
        | StepState::NobodyAnswered
        | StepState::CannotTell
        | StepState::NeedsYou
        | StepState::Waiting => {}
        StepState::NotReached => return stopped_while_waiting(state, step).map(str::to_owned),
        StepState::Done => {
            let Some((by, from)) = state.said_done(step.id()) else {
                return passed_on(state, step.id());
            };
            let said = said_done_words(by, Some(from), "this was");
            return Some(cut_to(
                format!("{said} Sovra did not see it happen itself."),
                MAX_WHY_BYTES,
            ));
        }
        StepState::NotYet
        | StepState::Running
        | StepState::PutBack
        | StepState::Skipped
        | StepState::WouldDo => return None,
    }
    if state.is_trial() && matches!(stands, StepState::SaidNo | StepState::NobodyAnswered) {
        // A trial ends there, and what it adds up to says why, once
        // (`trial_result`).
        return None;
    }
    let id = step.id();
    let said = match step {
        Step::Do(_) => tried_in_vain(state, id),
        Step::AskMeFirst(_) if matches!(stands, StepState::SaidNo | StepState::NobodyAnswered) => {
            let ended = not_let_through(state, id);
            match (passed_on(state, id), ended) {
                (Some(first), Some(ended)) => Some(format!("{first} {ended}")),
                (first, ended) => first.or(ended),
            }
        }
        Step::AskMeFirst(_) => passed_on(state, id),
        Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
    }
    // A step that could not even be started, and a wait that would last too
    // long, are only in how the run ended.
    .or_else(|| match state.outcome().map(Outcome::without_trial)? {
        Outcome::Failed { step, reason } | Outcome::RefusedByGate { step, reason }
            if step == id =>
        {
            Some(reason.clone())
        }
        Outcome::Done
        | Outcome::StoppedByStep { .. }
        | Outcome::Stopped { .. }
        | Outcome::Refused { .. }
        | Outcome::NobodyAnswered { .. }
        | Outcome::RefusedByGate { .. }
        | Outcome::Failed { .. }
        | Outcome::WorkflowGone
        | Outcome::Trial { .. } => None,
    })?;
    let said = on_one_line(said.trim());
    (!said.is_empty()).then(|| cut_to(said, MAX_WHY_BYTES))
}

/// What a run was waiting for at `step` when it stopped, and never got. `None`
/// for a step it never came to.
fn stopped_while_waiting(state: &RunState, step: &Step) -> Option<&'static str> {
    match step {
        Step::Wait(_) => state
            .timer(step.id())
            .map(|_| "The run stopped while it was waiting here."),
        Step::AskMeFirst(_) => state
            .wait(&WaitId::question(step.id(), 1))
            .map(|_| "The run stopped before anybody answered."),
        Step::Do(_) | Step::If(_) | Step::Stop(_) => None,
    }
}

/// What the latest try of the **Do** step `id` came to, when it did not work.
fn tried_in_vain(state: &RunState, id: &StepId) -> Option<String> {
    let last = state.attempts(id).last()?;
    match &last.outcome {
        Some(
            AttemptOutcome::Failed { reason }
            | AttemptOutcome::Refused { reason }
            | AttemptOutcome::Unknown { reason },
        ) => Some(reason.clone()),
        Some(AttemptOutcome::Finished { .. }) => None,
        // Still running for the driver that planned it. For a later one it
        // was cut off.
        None => (last.owner < state.owner())
            .then(|| "It was started, and Sovra stopped before it heard back.".to_owned()),
    }
}

/// What the workflow did when nobody answered the question `id` at first: it
/// asked somebody else as well, or it carried on. `None` for a question whose
/// first round was answered, is open, or let nothing through, and for a step
/// that asks nothing.
fn passed_on(state: &RunState, id: &StepId) -> Option<String> {
    let first = state.wait(&WaitId::question(id, 1))?;
    if !matches!(first.end, Some(WaitEnd::Expired)) {
        return None;
    }
    if let Some(second) = state.wait(&WaitId::question(id, 2)) {
        return Some(format!(
            "Nobody answered at first, so it also asked {}.",
            people_words(&second.opened.who)
        ));
    }
    let then = first.opened.expiry.map(|expiry| expiry.then);
    (then == Some(WhenExpired::CarryOn)).then(|| "Nobody answered, so it carried on.".to_owned())
}

/// Why the question `id` let nothing through: the no, or the silence.
fn not_let_through(state: &RunState, id: &StepId) -> Option<String> {
    let latest = (1..)
        .map_while(|round| state.wait(&WaitId::question(id, round)))
        .last()?;
    match latest.end.as_ref()? {
        WaitEnd::Answered { by, from, .. } => {
            let from = from.words();
            Some(match by {
                Who::Me => format!(
                    "You said no{}.",
                    from.map_or_else(String::new, |from| format!(" {from}"))
                ),
                Who::Person { .. } => format!(
                    "{} said no{}.",
                    named_in(by, "you"),
                    from.map_or_else(String::new, |from| format!(", {from}"))
                ),
            })
        }
        WaitEnd::Expired => {
            Some("Nobody answered in time, and no answer counts as a no.".to_owned())
        }
        WaitEnd::Settled { .. } => None,
    }
}

/// "step 2.1", or what a step that is not there is called.
fn named(numbers: &BTreeMap<StepId, String>, step: &StepId) -> String {
    numbers.get(step).map_or_else(
        || REMOVED_STEP.to_owned(),
        |number| format!("step {number}"),
    )
}

/// One assumed answer as a sentence.
pub(super) fn assumption_words(
    numbers: &BTreeMap<StepId, String>,
    assumption: &Assumption,
) -> String {
    let step = named(numbers, &assumption.step);
    match assumption.answer {
        Assumed::Yes => format!("If the answer to {step} is yes."),
        Assumed::No => format!("If the answer to {step} is no."),
        Assumed::EitherWay => format!("After {step}, whichever way it goes."),
    }
}

/// "step 2", "steps 1 and 2": the steps `stand_in` takes the place of.
fn steps_behind(numbers: &BTreeMap<StepId, String>, stand_in: &StandIn) -> String {
    let mut steps: Vec<String> = Vec::new();
    for reference in &stand_in.from {
        let step = named(numbers, &reference.step);
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    all_of_words(&steps)
}

/// `text` on one line and cut to `most` bytes, noting in `shortened` when
/// anything went.
fn shown(text: &str, most: usize, shortened: &mut bool) -> String {
    let text = on_one_line(text);
    if text.len() > most {
        *shortened = true;
    }
    cut_to(text, most)
}

/// What `would` says, for a person.
fn would_view(
    state: &RunState,
    would: &WouldStep,
    numbers: &BTreeMap<StepId, String>,
) -> WouldView {
    let mut shortened = false;
    let mut view = WouldView {
        kind: WouldKind::Do,
        sentence: String::new(),
        because: String::new(),
        assuming: would
            .assuming
            .iter()
            .map(|assumption| assumption_words(numbers, assumption))
            .collect(),
        given: Vec::new(),
        put_back: None,
        covers: None,
        marks: Vec::new(),
        shortened: false,
    };
    let sentence = match &would.would {
        Would::Do(call) => {
            if call.class == EffectClass::Final {
                view.marks.push(Mark::CannotBeUndone);
            }
            view.marks
                .extend(Mark::of_where_it_goes(&call.action, call.leaves_computer));
            if call.approved_by.is_some() || call.would_ask.is_some() {
                view.marks.push(Mark::AsksYouFirst);
            }
            view.because = not_done_words(call, app_of(state, &call.action));
            view.given = given(state, call, numbers, &mut shortened);
            view.put_back = call
                .put_back
                .clone()
                .or_else(|| call.class.changes().then(no_way_back_words))
                .map(|words| shown(&words, MAX_WOULD_TEXT_BYTES, &mut shortened));
            format!("Would {}.", call.sentence)
        }
        Would::Ask(ask) => {
            view.kind = WouldKind::Ask;
            "Sovra cannot tell whether a real run would ask this, so it is shown and not asked."
                .clone_into(&mut view.because);
            view.covers = ask.covers.as_ref().map(|covers| {
                let words = state
                    .trial_facts()
                    .and_then(|trial| trial.actions.get(&covers.action))
                    .map_or_else(
                        || format!("use {}", in_quotes(covers.action.as_str())),
                        |action| {
                            call_words(
                                &action.sentence,
                                &covers.inputs,
                                &state.action_facts(&covers.action).inputs,
                                &covers.stand_ins,
                            )
                        },
                    );
                shown(
                    &format!("A yes would let Sovra {words}."),
                    MAX_WOULD_TEXT_BYTES,
                    &mut shortened,
                )
            });
            let who: Vec<String> = ask
                .who
                .iter()
                // "you" where the journal says "me": the person reads this.
                .map(|who| named_in(who, "you"))
                .collect();
            format!("Would ask {}: {}", any_of_words(&who), in_quotes(&ask.text))
        }
        Would::Wait(wait) => {
            view.kind = WouldKind::Wait;
            "A real run waits here. Sovra did not.".clone_into(&mut view.because);
            if wait.cut_short {
                format!(
                    "Would wait {} and then stop, because what it waits for is further off than \
                     it may wait.",
                    span_words(wait.ms)
                )
            } else {
                format!("Would wait {}.", span_words(wait.ms))
            }
        }
        Would::Stop { message } => {
            view.kind = WouldKind::Stop;
            format!("Would stop and say: {}.", in_quotes(message))
        }
        Would::EitherWay { because } => {
            view.kind = WouldKind::EitherWay;
            let stand_in = StandIn {
                from: because.clone(),
                shown_as: None,
            };
            view.because = format!(
                "Its answer depends on something {} would have made, and that was not really \
                 done.",
                steps_behind(numbers, &stand_in)
            );
            "Sovra cannot tell which way this goes, so it shows both.".to_owned()
        }
        Would::End { why } => {
            view.kind = WouldKind::WouldStopHere;
            match why {
                WouldEnd::Failed { reason } => format!("A real run would stop here. {reason}"),
                WouldEnd::Limit { limit } => {
                    format!("A real run would stop here. {}", limit.words())
                }
            }
        }
    };
    view.sentence = shown(&sentence, MAX_WOULD_TEXT_BYTES, &mut shortened);
    view.shortened = shortened;
    view
}

/// The connected app `action` is in, as the trial wrote it down.
fn app_of<'a>(state: &'a RunState, action: &ActionName) -> Option<&'a str> {
    connected_app(action, &state.trial_facts()?.actions.get(action)?.sentence)
}

/// Why a trial did not really do the call.
fn not_done_words(call: &WouldDo, app: Option<&str>) -> String {
    match (call.why, call.leaves_computer, app) {
        (NotDone::Changes, true, Some(app)) => {
            return format!("It would change something in {app}, so Sovra only shows it.");
        }
        (NotDone::Changes, false, _) => "It would change something, so Sovra only shows it.",
        (NotDone::Changes, true, None) => {
            "It would change or send something on another computer, so Sovra only shows it."
        }
        (NotDone::LeavesComputer, ..) => {
            "It would look something up on another computer, which hands over what it asks \
             for, so Sovra only shows it."
        }
        (NotDone::RestsOnStandIn, ..) => {
            "It only reads, but what it would read depends on a step that was not really done."
        }
        (NotDone::NotSure, ..) => {
            "It only reads, but Sovra cannot tell whether a real run would get here."
        }
    }
    .to_owned()
}

/// What `call` would be given, input by input, in the order of the names.
fn given(
    state: &RunState,
    call: &WouldDo,
    numbers: &BTreeMap<StepId, String>,
    shortened: &mut bool,
) -> Vec<WouldInput> {
    if call.inputs.len() > MAX_WOULD_INPUTS {
        *shortened = true;
    }
    let facts = state.action_facts(&call.action);
    call.inputs
        .iter()
        .take(MAX_WOULD_INPUTS)
        .map(|(name, value)| {
            let stand_in = call.stand_ins.get(name);
            // A stand-in that is the whole input is shown as the words that
            // say so. Its value is never read out: a stand-in number is a 0
            // that means nothing.
            let words = stand_in
                .and_then(|stand_in| stand_in.shown_as.clone())
                .unwrap_or_else(|| value_words(value));
            WouldInput {
                name: shown(&input_name_in(&call.action, name, &facts), 100, shortened),
                shown: shown(&words, MAX_WOULD_VALUE_BYTES, shortened),
                comes_from: stand_in.map(|stand_in| {
                    let steps = steps_behind(numbers, stand_in);
                    if stand_in.shown_as.is_some() {
                        format!("The real one will come from {steps}.")
                    } else {
                        format!("Part of it will come from {steps}.")
                    }
                }),
            }
        })
        .collect()
}

/// The one sentence for where a run stands. What a list can say without the
/// run is taken from there, so the two never say different things.
fn status_words(state: &RunState, zone: &LocalZone) -> String {
    match state.status() {
        RunStatus::NotStarted
        | RunStatus::Running
        | RunStatus::WaitingForAnswer { .. }
        | RunStatus::Damaged => RunSummary::of(state).words(),
        RunStatus::WaitingForTime { until } => {
            format!("Waiting until {}.", moment_words(until, zone))
        }
        RunStatus::NeedsPerson {
            cannot_tell: true, ..
        } => "Needs you: Sovra cannot tell whether a step happened.".to_owned(),
        RunStatus::NeedsPerson {
            cannot_tell: false, ..
        } => "Needs you: a step did not work.".to_owned(),
        RunStatus::Stopping { why } => format!("Stopping. {}", why.words()),
        // Whole here, however long. A list keeps the same words, cut.
        RunStatus::Finished { outcome } => state.ending_words().unwrap_or_else(|| outcome.words()),
    }
}

/// Whether the run has come to a point in the workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Reached,
    NotReached,
    /// In a branch the run did not take.
    Skipped,
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    state: StepState,
    tries: u32,
    started_at: Option<Timestamp>,
    ended_at: Option<Timestamp>,
}

struct Reader<'a> {
    state: &'a RunState,
    /// What [`goes_on`] says of the run.
    goes_on: bool,
    /// `None` for a run that has not started.
    walk: Option<Walk<'a>>,
    seen: BTreeMap<&'a StepId, Seen>,
}

impl<'a> Reader<'a> {
    /// A step nothing has happened at.
    fn untouched(&self, reach: Reach) -> Seen {
        Seen {
            state: match reach {
                Reach::Skipped => StepState::Skipped,
                Reach::Reached | Reach::NotReached if self.goes_on => StepState::NotYet,
                Reach::Reached | Reach::NotReached => StepState::NotReached,
            },
            tries: 0,
            started_at: None,
            ended_at: None,
        }
    }

    /// Reads one list of steps, and says whether the run got past its end.
    fn sequence(&mut self, steps: &'a [Step], mut reach: Reach) -> Reach {
        for step in steps {
            let how_it_ended = self.state.outcome().map(Outcome::without_trial);
            let (mut seen, goes_on) = match (self.state.would_record(step.id()), step) {
                // Only in a trial: the step was shown and not done.
                (Some(record), _) => self.shown(step, record),
                (None, Step::Do(inner)) => self.done(&inner.id, reach),
                (None, Step::AskMeFirst(inner)) => self.asked(&inner.id, reach),
                (None, Step::Wait(inner)) => self.waited(&inner.id, reach),
                (None, Step::Stop(inner)) => {
                    let ended_here = matches!(
                        how_it_ended,
                        Some(Outcome::StoppedByStep { step, .. }) if *step == inner.id
                    );
                    let mut seen = self.untouched(reach);
                    if ended_here {
                        seen.state = StepState::Done;
                    }
                    // Nothing after a Stop is ever reached.
                    (seen, false)
                }
                (None, Step::If(inner)) => {
                    let holds = match (reach, &self.walk) {
                        // In a trial, an If that looks at a stand-in has no
                        // answer, and is about to be shown as that.
                        (Reach::Reached, Some(walk)) if walk.rests_on_a_stand_in(inner) => None,
                        (Reach::Reached, Some(walk)) => walk.holds(inner).ok(),
                        (Reach::Reached, None) | (Reach::NotReached | Reach::Skipped, _) => None,
                    };
                    let (then, otherwise) = match (reach, holds) {
                        (Reach::Reached, Some(true)) => (Reach::Reached, Reach::Skipped),
                        (Reach::Reached, Some(false)) => (Reach::Skipped, Reach::Reached),
                        (Reach::Reached | Reach::NotReached, _) => {
                            (Reach::NotReached, Reach::NotReached)
                        }
                        (Reach::Skipped, _) => (Reach::Skipped, Reach::Skipped),
                    };
                    let after_then = self.sequence(&inner.then, then);
                    let after_otherwise = self.sequence(&inner.otherwise, otherwise);
                    let mut seen = self.untouched(reach);
                    let goes_on = match holds {
                        Some(taken) => {
                            seen.state = StepState::Done;
                            let after = if taken { after_then } else { after_otherwise };
                            after == Reach::Reached
                        }
                        None => false,
                    };
                    (seen, goes_on)
                }
            };
            // A run that ended because this step could not even be started
            // (a result it needed was not there) says so at the step.
            let failed_here = matches!(
                how_it_ended,
                Some(Outcome::Failed { step: failed, .. }) if failed == step.id()
            );
            if failed_here && seen.tries == 0 {
                seen.state = StepState::Failed;
            }
            // The first step keeps a name that is used twice, as everywhere else.
            self.seen.entry(step.id()).or_insert(seen);
            if reach == Reach::Reached && !goes_on {
                reach = Reach::NotReached;
            }
        }
        reach
    }

    /// A step a trial showed and did not do, and whether a real run that
    /// came this way would go on past it.
    fn shown(&mut self, step: &'a Step, record: &WouldRecord) -> (Seen, bool) {
        let goes_on = match &record.step.would {
            Would::EitherWay { .. } => match step {
                // Both lists were followed, so both are read.
                Step::If(inner) => {
                    let then = self.sequence(&inner.then, Reach::Reached);
                    let otherwise = self.sequence(&inner.otherwise, Reach::Reached);
                    then == Reach::Reached || otherwise == Reach::Reached
                }
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => false,
            },
            Would::Do(_) | Would::Ask(_) => true,
            Would::Wait(wait) => !wait.cut_short,
            Would::Stop { .. } | Would::End { .. } => false,
        };
        let seen = Seen {
            state: StepState::WouldDo,
            tries: 0,
            started_at: Some(record.at),
            ended_at: Some(record.at),
        };
        (seen, goes_on)
    }

    /// A **Do** step, and whether the run went on past it.
    fn done(&self, id: &StepId, reach: Reach) -> (Seen, bool) {
        let attempts = self.state.attempts(id);
        let (Some(first), Some(last)) = (attempts.first(), attempts.last()) else {
            return (self.untouched(reach), false);
        };
        let decision = self.state.decision_on(id, last.planned.attempt);
        // What the person is being asked about this try right now, if anything.
        let asking = self
            .state
            .wait(&WaitId::trouble(id, last.planned.attempt))
            .filter(|wait| wait.end.is_none())
            .map(|wait| &wait.opened.asked);
        let (state, goes_on) = match &last.outcome {
            Some(AttemptOutcome::Finished { .. }) => (StepState::Done, true),
            Some(AttemptOutcome::Refused { .. }) => (StepState::Refused, false),
            Some(AttemptOutcome::Failed { .. }) => match (decision, asking) {
                (Some(Choice::CarryOn), _) => (StepState::Done, true),
                (Some(Choice::LeaveIt), _) => (StepState::Failed, false),
                (Some(Choice::TryAgain), _) => (StepState::Waiting, false),
                (None, Some(Asked::CannotTell { .. })) => (StepState::CannotTell, false),
                (None, Some(Asked::Failed { .. } | Asked::Question { .. })) => {
                    (StepState::NeedsYou, false)
                }
                (None, None) => (self.unasked(last, StepState::NeedsYou), false),
            },
            Some(AttemptOutcome::Unknown { .. }) | None => {
                // A stopped run still hears the end of what is running. One
                // whose history is damaged hears nothing more.
                let running = last.outcome.is_none()
                    && last.owner == self.state.owner()
                    && self.state.damage().is_none();
                if running {
                    return (
                        Seen {
                            state: StepState::Running,
                            tries: u32::try_from(attempts.len()).unwrap_or(u32::MAX),
                            started_at: Some(first.at),
                            ended_at: None,
                        },
                        false,
                    );
                }
                match (decision, asking) {
                    (Some(Choice::CarryOn), _) => (StepState::Done, true),
                    (Some(Choice::LeaveIt), _) | (None, Some(Asked::CannotTell { .. })) => {
                        (StepState::CannotTell, false)
                    }
                    (Some(Choice::TryAgain), _) => (StepState::Waiting, false),
                    (None, Some(Asked::Failed { .. } | Asked::Question { .. })) => {
                        (StepState::NeedsYou, false)
                    }
                    (None, None) => (self.unasked(last, StepState::CannotTell), false),
                }
            }
        };
        // Nobody decides any more about a run that is over, and nothing is
        // tried again: the step stays as its last try left it.
        let undecided = matches!(state, StepState::Waiting | StepState::NeedsYou);
        let state = if self.goes_on || !undecided {
            state
        } else if matches!(last.outcome, Some(AttemptOutcome::Failed { .. })) {
            StepState::Failed
        } else {
            StepState::CannotTell
        };
        let put_back = self
            .state
            .undo_of(id)
            .is_some_and(|undo| undo.end == Some(UndoEnd::PutBack));
        let seen = Seen {
            state: if put_back { StepState::PutBack } else { state },
            tries: u32::try_from(attempts.len()).unwrap_or(u32::MAX),
            started_at: Some(first.at),
            ended_at: last.ended_at,
        };
        (seen, goes_on)
    }

    /// A try that went wrong and that nobody has been asked about yet. One
    /// that is safe to repeat is waiting to run again; any other is `stuck`.
    fn unasked(&self, last: &Attempt, stuck: StepState) -> StepState {
        if last.planned.class.may_repeat() && self.goes_on {
            StepState::Waiting
        } else {
            stuck
        }
    }

    /// An **Ask me first** step, and whether the run went on past it.
    fn asked(&self, id: &StepId, reach: Reach) -> (Seen, bool) {
        let rounds: Vec<_> = (1..)
            .map_while(|round| self.state.wait(&WaitId::question(id, round)))
            .collect();
        let (Some(first), Some(latest)) = (rounds.first(), rounds.last()) else {
            return (self.untouched(reach), false);
        };
        let (state, goes_on) = match &latest.end {
            None if self.goes_on => (StepState::NeedsYou, false),
            // The run is over and the question was still open.
            None => (StepState::NotReached, false),
            Some(WaitEnd::Answered { answer, .. }) => match answer {
                Answer::No => (StepState::SaidNo, false),
                Answer::Yes
                | Answer::Choice { .. }
                | Answer::Form { .. }
                | Answer::Decision { .. } => (StepState::Done, true),
            },
            Some(WaitEnd::Settled { .. }) => (StepState::Done, true),
            Some(WaitEnd::Expired) => match latest.opened.expiry.map(|expiry| expiry.then) {
                // Nobody answered and the workflow says to carry on.
                Some(WhenExpired::CarryOn) => (StepState::Done, true),
                // The next person is about to be asked.
                Some(WhenExpired::AskSomeoneElse) if self.goes_on => (StepState::Waiting, false),
                Some(WhenExpired::Refuse | WhenExpired::AskSomeoneElse) | None => {
                    (StepState::NobodyAnswered, false)
                }
            },
        };
        let seen = Seen {
            state,
            tries: 1,
            started_at: Some(first.at),
            ended_at: latest.ended_at,
        };
        (seen, goes_on)
    }

    /// A **Wait** step, and whether the run went on past it.
    fn waited(&self, id: &StepId, reach: Reach) -> (Seen, bool) {
        let Some(timer) = self.state.timer(id) else {
            return (self.untouched(reach), false);
        };
        let (state, goes_on) = match timer.fired_at {
            None if self.goes_on => (StepState::Waiting, false),
            // The run is over and the time had not come.
            None => (StepState::NotReached, false),
            // Its own limit came before the moment it was waiting for.
            Some(_) if timer.set.cut_short => (StepState::Failed, false),
            Some(_) => (StepState::Done, true),
        };
        let seen = Seen {
            state,
            tries: 1,
            started_at: Some(timer.at),
            ended_at: timer.fired_at,
        };
        (seen, goes_on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::acted_from::ActedFrom;
    use crate::workflows::definition::Value;
    use crate::workflows::run::{Effect, RunEvent};
    use crate::workflows::testing::{Trial, asked_first, invoices, morning_with_a_yes, one_step};

    fn seen(trial: &Trial) -> RunView {
        run_view(&trial.state(), &trial.definition, &LocalZone::utc())
    }

    fn states(trial: &Trial) -> Vec<(String, StepState, u32)> {
        seen(trial)
            .steps
            .into_iter()
            .map(|step| (step.number, step.state, step.tries))
            .collect()
    }

    fn row(number: &str, state: StepState, tries: u32) -> (String, StepState, u32) {
        (number.to_owned(), state, tries)
    }

    fn invoice(total: i64) -> Value {
        Value::record([
            ("total", Value::number(total)),
            ("sender", Value::text("Acme")),
            ("subject", Value::text("Invoice 12")),
        ])
    }

    #[test]
    fn a_run_reads_back_step_by_step_as_it_goes() {
        use StepState::{Done, NeedsYou, NotYet, Running, Skipped};
        let mut trial = Trial::new(invoices());
        let view = seen(&trial);
        assert_eq!(view.status, "Running.");
        assert!(view.steps.iter().all(|step| step.state == NotYet));
        assert_eq!(view.steps.len(), 5);
        assert_eq!(
            (view.steps[2].number.as_str(), view.steps[2].depth),
            ("2.1", 1)
        );

        let read = trial.run_step();
        assert_eq!(states(&trial)[0], row("1", Running, 1));
        trial.now += 2_000;
        trial.write(RunEvent::finished(&read, invoice(800)));
        // The branch that is taken is known as soon as the result is in.
        assert_eq!(
            states(&trial),
            [
                row("1", Done, 1),
                row("2", Done, 0),
                row("2.1", NotYet, 0),
                row("2.2", Skipped, 0),
                row("3", NotYet, 0),
            ]
        );
        let first = &seen(&trial).steps[0];
        assert_eq!(first.started_at, Some(Timestamp(1_000)));
        assert_eq!(first.ended_at, Some(Timestamp(3_000)));

        let wait = trial.open_wait();
        assert_eq!(states(&trial)[2], row("2.1", NeedsYou, 1));
        assert_eq!(seen(&trial).status, "Waiting for an answer.");
        trial.answer(&wait, Answer::Yes);
        let file = trial.run_step();
        trial.write(RunEvent::finished(
            &file,
            Value::record([("moved", Value::YesNo(true))]),
        ));
        assert!(matches!(trial.act().as_slice(), [Effect::Finish { .. }]));
        assert_eq!(
            states(&trial),
            [
                row("1", Done, 1),
                row("2", Done, 0),
                row("2.1", Done, 1),
                row("2.2", Skipped, 0),
                row("3", Done, 1),
            ]
        );
        assert_eq!(
            seen(&trial).status,
            "It finished. Every step that should run has run."
        );
    }

    /// Regression: the person's own no was shown as "Refused", as if Sovra
    /// had turned them down.
    #[test]
    fn a_no_shows_as_a_no_and_the_rest_as_not_reached() {
        let mut trial = Trial::new(asked_first("message.send"));
        let wait = trial.open_wait();
        trial.answer(&wait, Answer::No);
        trial.act();
        assert_eq!(
            states(&trial),
            [
                row("1", StepState::SaidNo, 1),
                row("2", StepState::NotReached, 0)
            ]
        );
        assert_eq!(seen(&trial).status, "You said no, so it ended.");
    }

    #[test]
    fn a_step_nobody_can_vouch_for_shows_as_cannot_tell() {
        let mut trial = Trial::new(asked_first("message.send"));
        let wait = trial.open_wait();
        trial.answer(&wait, Answer::Yes);
        let send = trial.run_step();
        trial.crash();
        // Lost, and nobody asked yet.
        assert_eq!(states(&trial)[1], row("2", StepState::CannotTell, 1));
        let question = trial.open_wait();
        assert_eq!(states(&trial)[1], row("2", StepState::CannotTell, 1));
        assert_eq!(
            seen(&trial).status,
            "Needs you: Sovra cannot tell whether a step happened."
        );
        // The person says it did happen.
        trial.answer(
            &question,
            Answer::Decision {
                choice: Choice::CarryOn,
            },
        );
        assert_eq!(states(&trial)[1], row("2", StepState::Done, 1));
        assert_eq!(send.attempt, 1);
    }

    /// Regression: the step read "Done" with nothing beside it, and the run
    /// "Every step that should run has run", as if Sovra had seen it.
    #[test]
    fn a_step_a_person_said_was_done_says_who_said_so_and_so_does_the_run() {
        use crate::workflows::RunSummary;
        use crate::workflows::definition::{StopStep, Template};

        const NOT_SEEN: &str = "Sovra did not see that happen itself.";
        let lost_and_said_done = |definition: Definition, from: &[ActedFrom]| {
            let mut trial = Trial::new(definition);
            for from in from {
                trial.run_step();
                trial.crash();
                let question = trial.open_wait();
                trial.write(RunEvent::WaitAnswered {
                    wait: question.wait,
                    by: Who::Me,
                    from: from.clone(),
                    answer: Answer::Decision {
                        choice: Choice::CarryOn,
                    },
                    content: question.content,
                });
            }
            trial.act();
            assert_eq!(states(&trial)[0], row("1", StepState::Done, 1));
            let status = seen(&trial).status;
            // The list keeps the same sentence.
            assert_eq!(RunSummary::of(&trial.state()).words(), status);
            (whys(&trial), status)
        };
        let phone = || ActedFrom::phone("Sam's phone");
        assert_eq!(
            lost_and_said_done(one_step("mail.move"), &[ActedFrom::ThisComputer]),
            (
                vec![Some(
                    "You said that this was done. Sovra did not see it happen itself.".to_owned()
                )],
                format!("It finished. You said that one of its steps was done. {NOT_SEEN}")
            )
        );
        assert_eq!(
            lost_and_said_done(one_step("mail.move"), &[phone()]),
            (
                vec![Some(
                    "You said from \"Sam's phone\" that this was done. Sovra did not see it \
                     happen itself."
                        .to_owned()
                )],
                format!(
                    "It finished. You said from \"Sam's phone\" that one of its steps was done. \
                     {NOT_SEEN}"
                )
            )
        );

        // Two of them, and where from only when it was the same place.
        let mut twice = one_step("mail.move");
        let mut second = twice.steps[0].clone();
        let Step::Do(step) = &mut second else {
            panic!("a step that does something");
        };
        step.id = StepId::from("second");
        twice.steps.push(second);
        assert_eq!(
            lost_and_said_done(twice.clone(), &[phone(), phone()]).1,
            format!(
                "It finished. You said from \"Sam's phone\" that 2 of its steps were done. \
                 {NOT_SEEN}"
            )
        );
        assert_eq!(
            lost_and_said_done(twice, &[phone(), ActedFrom::ThisComputer]).1,
            format!("It finished. You said that 2 of its steps were done. {NOT_SEEN}")
        );

        // A Stop at the end says its own words after it.
        let mut stops = one_step("mail.move");
        stops.steps.push(Step::Stop(StopStep {
            id: StepId::from("end"),
            message: Template::plain("All done"),
        }));
        assert_eq!(
            lost_and_said_done(stops, &[ActedFrom::ThisComputer]).1,
            format!(
                "It finished. You said that one of its steps was done. {NOT_SEEN} It said: \"All \
                 done\"."
            )
        );
    }

    #[test]
    fn a_failed_step_shows_as_waiting_then_needs_you_then_did_not_work() {
        let mut definition = one_step("notify.show");
        definition.limits.tries_per_step = 2;
        let mut trial = Trial::new(definition);
        let first = trial.run_step();
        trial.write(RunEvent::failed(&first, "The service said no."));
        // Safe to repeat, with a try left: it will run again by itself.
        assert_eq!(states(&trial), [row("1", StepState::Waiting, 1)]);
        let second = trial.run_step();
        trial.write(RunEvent::failed(&second, "The service said no."));
        let question = trial.open_wait();
        assert_eq!(states(&trial), [row("1", StepState::NeedsYou, 2)]);
        assert_eq!(seen(&trial).status, "Needs you: a step did not work.");
        trial.answer(
            &question,
            Answer::Decision {
                choice: Choice::LeaveIt,
            },
        );
        trial.act();
        assert_eq!(states(&trial), [row("1", StepState::Failed, 2)]);
        assert_eq!(
            seen(&trial).status,
            "It ended because a step could not be done. The service said no."
        );
    }

    #[test]
    fn waits_branches_and_a_stop_read_back() {
        use StepState::{Done, NotYet, Skipped, Waiting};
        let mut trial = Trial::new(morning_with_a_yes());
        let weather = trial.run_step();
        trial.write(RunEvent::finished(
            &weather,
            Value::record([
                ("summary", Value::text("Dry")),
                ("rain", Value::YesNo(false)),
                ("high", Value::number(30)),
            ]),
        ));
        // No rain: the whole branch is skipped and the wait starts.
        assert!(matches!(trial.act().as_slice(), [Effect::SetTimer { .. }]));
        let rows = states(&trial);
        assert_eq!(rows[0], row("1", Done, 1));
        assert_eq!(rows[1], row("2", Done, 0));
        assert!(rows[2..5].iter().all(|step| step.1 == Skipped), "{rows:?}");
        assert_eq!(rows[5], row("3", Waiting, 1));
        assert_eq!(rows[6], row("4", NotYet, 0));
        assert_eq!(seen(&trial).status, "Waiting until 1 January 1970 at 0:10.");
        // The same moment on the clock of someone further east, where it may
        // be another day.
        let status = |minutes_east: i32| {
            let zone = LocalZone::fixed_offset(minutes_east);
            run_view(&trial.state(), &trial.definition, &zone).status
        };
        assert_eq!(status(4 * 60), "Waiting until 1 January 1970 at 4:10.");
        assert_eq!(status(-30), "Waiting until 31 December 1969 at 23:40.");
        trial.now += 600_000;
        assert!(matches!(trial.act().as_slice(), [Effect::FireTimer { .. }]));
        assert!(matches!(trial.act().as_slice(), [Effect::Finish { .. }]));
        let rows = states(&trial);
        assert_eq!(rows[5], row("3", Done, 1));
        assert_eq!(rows[6], row("4", Done, 0));
        assert_eq!(
            seen(&trial).status,
            "It finished and said: \"Morning summary finished: Dry\"."
        );
    }

    /// Regression: the steps still ahead in a run that is going said "Not
    /// reached", as if it had ended before them.
    #[test]
    fn a_step_still_ahead_says_not_yet_until_the_run_is_over() {
        let mut trial = Trial::new(asked_first("notify.show"));
        let ahead = |trial: &Trial| {
            let step = seen(trial).steps.remove(1);
            (step.state.words(), step.why)
        };
        assert_eq!(ahead(&trial), ("Not yet", None));
        trial.open_wait();
        assert_eq!(ahead(&trial), ("Not yet", None));
        // From the moment it is stopped, nothing comes to that step any more.
        trial.write(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        });
        assert_eq!(ahead(&trial), ("Not reached", None));
        trial.act();
        assert_eq!(ahead(&trial), ("Not reached", None));
    }

    /// Regression: a step went on saying that it waits, or that it needs the
    /// person, after its run was stopped, as if something were still to come.
    #[test]
    fn once_a_run_is_over_no_step_of_it_waits_or_asks() {
        use crate::workflows::definition::{WaitFor, WaitStep};
        use StepState::{CannotTell, Failed, NeedsYou, NotReached, Waiting};

        let decide = |trial: &mut Trial| {
            let question = trial.open_wait();
            trial.answer(
                &question,
                Answer::Decision {
                    choice: Choice::TryAgain,
                },
            );
        };
        let fails = |trial: &mut Trial| {
            let planned = trial.run_step();
            trial.write(RunEvent::failed(&planned, "The service said no."));
        };
        let mut pausing = one_step("notify.show");
        pausing.steps.insert(
            0,
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 60_000 },
            }),
        );

        let mut waits = Trial::new(pausing);
        waits.act();
        let mut asks = Trial::new(asked_first("notify.show"));
        asks.open_wait();
        let mut tries_again = Trial::new(one_step("notify.show"));
        fails(&mut tries_again);
        let mut needs_you = Trial::new(one_step("mail.move"));
        fails(&mut needs_you);
        let mut parked = Trial::new(one_step("mail.move"));
        fails(&mut parked);
        parked.open_wait();
        let mut told_to_try = Trial::new(one_step("mail.move"));
        fails(&mut told_to_try);
        decide(&mut told_to_try);
        let mut lost = Trial::new(one_step("mail.move"));
        lost.run_step();
        lost.crash();
        decide(&mut lost);

        let refused = "The service said no.";
        let cases = [
            (
                waits,
                Waiting,
                NotReached,
                "The run stopped while it was waiting here.",
            ),
            (
                asks,
                NeedsYou,
                NotReached,
                "The run stopped before anybody answered.",
            ),
            (tries_again, Waiting, Failed, refused),
            (needs_you, NeedsYou, Failed, refused),
            (parked, NeedsYou, Failed, refused),
            (told_to_try, Waiting, Failed, refused),
            (
                lost,
                Waiting,
                CannotTell,
                "It was started, and Sovra stopped before it heard back.",
            ),
        ];
        for (mut trial, before, after, why) in cases {
            let first = |trial: &Trial| seen(trial).steps.remove(0);
            assert_eq!(first(&trial).state, before, "{why}");
            trial.write(RunEvent::Stopped {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
            });
            // Already while the run winds up, and just the same once it has
            // ended: nothing more happens to the step in between.
            let stopping = first(&trial);
            assert_eq!(stopping.state, after, "{why}");
            assert_eq!(stopping.why.as_deref(), Some(why));
            assert!(matches!(trial.act().as_slice(), [Effect::Finish { .. }]));
            assert!(trial.state().outcome().is_some());
            assert_eq!(first(&trial), stopping);
        }
    }

    #[test]
    fn a_step_that_was_put_back_says_so() {
        use crate::workflows::run::{UndoStarted, undo_key};
        let mut trial = Trial::new(one_step("mail.move"));
        let moved = trial.run_step();
        trial.write(RunEvent::finished(
            &moved,
            Value::record([("moved", Value::YesNo(true))]),
        ));
        trial.act();
        let state = trial.state();
        let undo = moved.undo.clone().unwrap();
        trial.write(RunEvent::UndoStarted(UndoStarted {
            step: moved.step.clone(),
            occurrence: moved.occurrence.clone(),
            key: undo_key(
                state.workflow().unwrap(),
                state.trigger().unwrap(),
                &moved.path,
                &moved.occurrence,
            ),
            action: undo.action,
            inputs: moved.inputs.clone(),
        }));
        trial.write(RunEvent::UndoFinished {
            step: moved.step.clone(),
            occurrence: moved.occurrence,
        });
        assert_eq!(states(&trial), [row("1", StepState::PutBack, 1)]);
    }

    #[test]
    fn a_run_that_has_not_started_and_every_state_have_their_words() {
        let definition = one_step("notify.show");
        let view = run_view(&RunState::default(), &definition, &LocalZone::utc());
        assert_eq!(view.status, "Not started yet.");
        assert_eq!(view.steps[0].state, StepState::NotYet);
        let words: Vec<&str> = [
            StepState::NotYet,
            StepState::NotReached,
            StepState::Waiting,
            StepState::Running,
            StepState::Done,
            StepState::Failed,
            StepState::NeedsYou,
            StepState::PutBack,
            StepState::CannotTell,
            StepState::Refused,
            StepState::SaidNo,
            StepState::NobodyAnswered,
            StepState::Skipped,
        ]
        .into_iter()
        .map(StepState::words)
        .collect();
        assert_eq!(
            words,
            [
                "Not yet",
                "Not reached",
                "Waiting",
                "Running",
                "Done",
                "Did not work",
                "Needs you",
                "Put back",
                "Cannot tell",
                "Refused",
                "Said no",
                "Nobody answered",
                "Skipped"
            ]
        );
    }

    /// Why each step stands where it does, when it says so.
    fn whys(trial: &Trial) -> Vec<Option<String>> {
        seen(trial).steps.into_iter().map(|step| step.why).collect()
    }

    #[test]
    fn a_step_that_did_not_work_says_why_until_it_does() {
        // One that may be tried again by itself, and is about to be.
        let mut trial = Trial::new(one_step("notify.show"));
        assert_eq!(whys(&trial), [None]);
        let planned = trial.run_step();
        assert_eq!(whys(&trial), [None], "it is running");
        trial.write(RunEvent::failed(&planned, "The screen is locked."));
        assert_eq!(states(&trial), [row("1", StepState::Waiting, 1)]);
        assert_eq!(whys(&trial), [Some("The screen is locked.".to_owned())]);
        let planned = trial.run_step();
        trial.write(RunEvent::finished(&planned, Value::record([])));
        assert_eq!(whys(&trial), [None], "it worked in the end");

        // One a person has to decide about says it before and after.
        let mut trial = Trial::new(one_step("mail.move"));
        let planned = trial.run_step();
        trial.write(RunEvent::failed(&planned, "There is no such label."));
        let wait = trial.open_wait();
        let because = [Some("There is no such label.".to_owned())];
        assert_eq!(states(&trial)[0].1, StepState::NeedsYou);
        assert_eq!(whys(&trial), because);
        trial.answer(
            &wait,
            Answer::Decision {
                choice: Choice::LeaveIt,
            },
        );
        assert_eq!(states(&trial)[0].1, StepState::Failed);
        assert_eq!(whys(&trial), because);
    }

    #[test]
    fn a_step_sovra_was_cut_off_in_and_one_it_did_not_allow_say_so() {
        let mut trial = Trial::new(one_step("mail.move"));
        trial.run_step();
        trial.crash();
        trial.open_wait();
        assert_eq!(states(&trial)[0].1, StepState::CannotTell);
        assert_eq!(
            whys(&trial),
            [Some(
                "It was started, and Sovra stopped before it heard back.".to_owned()
            )]
        );

        let mut trial = Trial::new(one_step("notify.show"));
        let planned = trial.run_step();
        trial.write(RunEvent::refused_by_gate(&planned, "It may not leave."));
        assert_eq!(states(&trial)[0].1, StepState::Refused);
        assert_eq!(whys(&trial), [Some("It may not leave.".to_owned())]);
    }

    #[test]
    fn a_question_that_let_nothing_through_says_who_said_no_or_that_nobody_answered() {
        let no_from = |by: Who, from: ActedFrom| {
            let mut trial = Trial::new(asked_first("notify.show"));
            let wait = trial.open_wait();
            let event = RunEvent::WaitAnswered {
                wait: wait.wait.clone(),
                by,
                from,
                answer: Answer::No,
                content: wait.content,
            };
            trial.write(event);
            assert_eq!(states(&trial)[0].1, StepState::SaidNo);
            whys(&trial)
        };
        assert_eq!(
            no_from(Who::Me, ActedFrom::ThisComputer),
            [Some("You said no.".to_owned()), None]
        );
        assert_eq!(
            no_from(Who::Me, ActedFrom::phone("Sam's phone")),
            [Some("You said no from \"Sam's phone\".".to_owned()), None]
        );

        let mut trial = Trial::new(asked_first("notify.show"));
        trial.open_wait();
        assert_eq!(whys(&trial), [None, None], "it is waiting for an answer");
        trial.now += 700_000;
        trial.act();
        assert_eq!(states(&trial)[0].1, StepState::NobodyAnswered);
        assert_eq!(
            whys(&trial)[0].as_deref(),
            Some("Nobody answered in time, and no answer counts as a no.")
        );
    }

    /// Regression: a question that is passed on to someone else when nobody
    /// answers, and the no of a person other than the one whose Sovra it is.
    #[test]
    fn a_question_that_was_passed_on_says_who_said_no_in_the_end() {
        use crate::workflows::definition::OnExpiry;

        let sam = Who::Person {
            name: "Sam".to_owned(),
        };
        let mut definition = asked_first("notify.show");
        let Step::AskMeFirst(ask) = &mut definition.steps[0] else {
            panic!("expected the question first");
        };
        ask.on_expiry = OnExpiry::AskSomeoneElse {
            who: vec![sam.clone()],
            expires_after_ms: 600_000,
        };
        let mut trial = Trial::new(definition);
        trial.open_wait();
        trial.now += 700_000;
        assert!(matches!(
            trial.act().as_slice(),
            [Effect::ExpireWait { .. }]
        ));
        // Sam is about to be asked, so silence does not count as a no yet.
        assert_eq!(states(&trial)[0].1, StepState::Waiting);
        assert_eq!(whys(&trial), [None, None]);
        let second = trial.open_wait();
        trial.write(RunEvent::WaitAnswered {
            wait: second.wait,
            by: sam,
            from: ActedFrom::phone("Sam's phone"),
            answer: Answer::No,
            content: second.content,
        });
        // Two were asked, once each. Nothing was tried twice.
        assert_eq!(states(&trial)[0], row("1", StepState::SaidNo, 1));
        assert_eq!(
            whys(&trial)[0].as_deref(),
            Some(
                "Nobody answered at first, so it also asked \"Sam\". \"Sam\" said no, from \
                 \"Sam's phone\"."
            )
        );
    }

    /// Regression: a question nobody answered said only "Done", and one that was
    /// passed on said that it was tried twice.
    #[test]
    fn a_question_nobody_answered_at_first_says_what_happened_then() {
        use crate::workflows::definition::OnExpiry;

        let expires = |then: OnExpiry| {
            let mut definition = asked_first("notify.show");
            let Step::AskMeFirst(ask) = &mut definition.steps[0] else {
                panic!("expected the question first");
            };
            ask.on_expiry = then;
            let mut trial = Trial::new(definition);
            trial.open_wait();
            trial.now += 700_000;
            assert!(matches!(
                trial.act().as_slice(),
                [Effect::ExpireWait { .. }]
            ));
            trial
        };
        let carried_on = expires(OnExpiry::Skip);
        assert_eq!(states(&carried_on)[0], row("1", StepState::Done, 1));
        assert_eq!(
            whys(&carried_on)[0].as_deref(),
            Some("Nobody answered, so it carried on.")
        );

        let people = vec![
            Who::Me,
            Who::Person {
                name: "Sam".to_owned(),
            },
        ];
        let mut passed = expires(OnExpiry::AskSomeoneElse {
            who: people,
            expires_after_ms: 600_000,
        });
        let second = passed.open_wait();
        let said = "Nobody answered at first, so it also asked you or \"Sam\".";
        assert_eq!(states(&passed)[0], row("1", StepState::NeedsYou, 1));
        assert_eq!(whys(&passed)[0].as_deref(), Some(said));
        passed.write(RunEvent::WaitAnswered {
            wait: second.wait,
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer: Answer::Yes,
            content: second.content,
        });
        assert_eq!(states(&passed)[0], row("1", StepState::Done, 1));
        assert_eq!(whys(&passed)[0].as_deref(), Some(said));
    }

    #[test]
    fn why_a_step_did_not_work_is_one_bounded_line_whatever_was_answered() {
        let mut trial = Trial::new(one_step("notify.show"));
        let planned = trial.run_step();
        let long = format!("No.\nIt can change:\u{202E} {}", "é".repeat(2_000));
        trial.write(RunEvent::failed(&planned, long));
        let why = whys(&trial)[0].clone().expect("it says why");
        assert!(why.len() <= MAX_WHY_BYTES, "{}", why.len());
        assert!(why.starts_with("No. ↵ It can change:"), "{why}");
        assert!(why.ends_with('…'));
        assert_eq!(why.lines().count(), 1);

        // An action that gave no reason leaves nothing to say.
        let mut trial = Trial::new(one_step("notify.show"));
        let planned = trial.run_step();
        trial.write(RunEvent::failed(&planned, "  "));
        assert_eq!(whys(&trial), [None]);
    }
}
