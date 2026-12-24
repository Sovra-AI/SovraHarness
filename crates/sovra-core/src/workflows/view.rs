//! A run read back for a person: where each step stands, and the run in a
//! sentence.
//!
//! It is worked out from the journal and the workflow alone, so the list on a
//! phone, the picture on the desktop and a run opened again next week all say
//! the same thing.

use std::collections::BTreeMap;

use serde::Serialize;

use super::definition::{Definition, Step, StepId};
use super::run::{
    Answer, Asked, Attempt, AttemptOutcome, Choice, Outcome, RunState, RunStatus, UndoEnd, WaitEnd,
    WaitId, Walk, WhenExpired,
};
use crate::Timestamp;

/// Where one step of a run stands.
///
/// A trial run, which shows what a step *would* do without doing it, is a
/// later piece. It will add its own state here ("would do"); nothing below
/// stands in for it today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// The run has not come to it.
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
    /// A person said no, nobody answered in time, or it was not allowed.
    Refused,
    /// It sits in a branch the run did not take.
    Skipped,
}

impl StepState {
    /// The state in a word or two, for a label beside the step.
    pub fn words(self) -> &'static str {
        match self {
            Self::NotReached => "Not reached",
            Self::Waiting => "Waiting",
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Did not work",
            Self::NeedsYou => "Needs you",
            Self::PutBack => "Put back",
            Self::CannotTell => "Cannot tell",
            Self::Refused => "Refused",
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
    /// How many times it was tried: tries of an action, or rounds of a
    /// question. 0 for a step that has not started and for an **If**.
    pub tries: u32,
    /// When it first started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// When the journal last heard how it ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
}

/// A run, step by step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunView {
    /// Where the run stands, in a sentence.
    pub status: String,
    /// Every step of the workflow, in reading order.
    pub steps: Vec<StepView>,
}

/// The run in `state` set against `definition`, which must be the version the
/// run started with.
pub fn run_view(state: &RunState, definition: &Definition) -> RunView {
    let mut reader = Reader {
        state,
        walk: Walk::reading(state, definition),
        seen: BTreeMap::new(),
    };
    reader.sequence(&definition.steps, Reach::Reached);
    let steps = definition
        .outline()
        .into_iter()
        .map(|row| {
            let seen = reader.seen.get(row.step.id()).copied().unwrap_or(Seen {
                state: StepState::NotReached,
                tries: 0,
                started_at: None,
                ended_at: None,
            });
            StepView {
                step: row.step.id().clone(),
                number: row.number,
                depth: row.depth,
                state: seen.state,
                tries: seen.tries,
                started_at: seen.started_at,
                ended_at: seen.ended_at,
            }
        })
        .collect();
    RunView {
        status: status_words(state),
        steps,
    }
}

fn status_words(state: &RunState) -> String {
    match state.status() {
        RunStatus::NotStarted => "Not started yet.".to_owned(),
        RunStatus::Running => "Running.".to_owned(),
        RunStatus::WaitingForAnswer { .. } => "Waiting for an answer.".to_owned(),
        RunStatus::WaitingForTime { .. } => "Waiting for its time.".to_owned(),
        RunStatus::NeedsPerson {
            cannot_tell: true, ..
        } => "Needs you: Sovra cannot tell whether a step happened.".to_owned(),
        RunStatus::NeedsPerson {
            cannot_tell: false, ..
        } => "Needs you: a step did not work.".to_owned(),
        RunStatus::Stopping { why } => format!("Stopping. {}", why.words()),
        RunStatus::Finished { outcome } => outcome.words(),
        RunStatus::Damaged => "Part of this run's history is missing or was changed. Sovra does \
                               nothing more with it."
            .to_owned(),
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

impl Seen {
    fn untouched(reach: Reach) -> Self {
        Self {
            state: match reach {
                Reach::Reached | Reach::NotReached => StepState::NotReached,
                Reach::Skipped => StepState::Skipped,
            },
            tries: 0,
            started_at: None,
            ended_at: None,
        }
    }
}

struct Reader<'a> {
    state: &'a RunState,
    /// `None` for a run that has not started.
    walk: Option<Walk<'a>>,
    seen: BTreeMap<&'a StepId, Seen>,
}

impl<'a> Reader<'a> {
    /// Reads one list of steps, and says whether the run got past its end.
    fn sequence(&mut self, steps: &'a [Step], mut reach: Reach) -> Reach {
        for step in steps {
            let (mut seen, goes_on) = match step {
                Step::Do(inner) => self.done(&inner.id, reach),
                Step::AskMeFirst(inner) => self.asked(&inner.id, reach),
                Step::Wait(inner) => self.waited(&inner.id, reach),
                Step::Stop(inner) => {
                    let ended_here = matches!(
                        self.state.outcome(),
                        Some(Outcome::StoppedByStep { step, .. }) if *step == inner.id
                    );
                    let mut seen = Seen::untouched(reach);
                    if ended_here {
                        seen.state = StepState::Done;
                    }
                    // Nothing after a Stop is ever reached.
                    (seen, false)
                }
                Step::If(inner) => {
                    let holds = match (reach, &self.walk) {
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
                    let mut seen = Seen::untouched(reach);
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
                self.state.outcome(),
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

    /// A **Do** step, and whether the run went on past it.
    fn done(&self, id: &StepId, reach: Reach) -> (Seen, bool) {
        let attempts = self.state.attempts(id);
        let (Some(first), Some(last)) = (attempts.first(), attempts.last()) else {
            return (Seen::untouched(reach), false);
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
                let running = last.outcome.is_none() && last.owner == self.state.owner();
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
    /// A run that has ended leaves it as it is.
    fn unasked(&self, last: &Attempt, stuck: StepState) -> StepState {
        if last.planned.class.may_repeat() && self.state.is_in_progress() {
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
            return (Seen::untouched(reach), false);
        };
        let (state, goes_on) = match &latest.end {
            None if self.state.is_in_progress() => (StepState::NeedsYou, false),
            // The run ended with the question still open.
            None => (StepState::NotReached, false),
            Some(WaitEnd::Answered { answer, .. }) => match answer {
                Answer::No => (StepState::Refused, false),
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
                Some(WhenExpired::AskSomeoneElse) if self.state.is_in_progress() => {
                    (StepState::Waiting, false)
                }
                Some(WhenExpired::Refuse | WhenExpired::AskSomeoneElse) | None => {
                    (StepState::Refused, false)
                }
            },
        };
        let seen = Seen {
            state,
            tries: u32::try_from(rounds.len()).unwrap_or(u32::MAX),
            started_at: Some(first.at),
            ended_at: latest.ended_at,
        };
        (seen, goes_on)
    }

    /// A **Wait** step, and whether the run went on past it.
    fn waited(&self, id: &StepId, reach: Reach) -> (Seen, bool) {
        let Some(timer) = self.state.timer(id) else {
            return (Seen::untouched(reach), false);
        };
        let (state, goes_on) = match timer.fired_at {
            None => (StepState::Waiting, false),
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
    use crate::workflows::definition::Value;
    use crate::workflows::run::{Effect, RunEvent};
    use crate::workflows::testing::{Trial, asked_first, invoices, morning_with_a_yes, one_step};

    fn states(trial: &Trial) -> Vec<(String, StepState, u32)> {
        run_view(&trial.state(), &trial.definition)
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
        use StepState::{Done, NeedsYou, NotReached, Running, Skipped};
        let mut trial = Trial::new(invoices());
        let view = run_view(&trial.state(), &trial.definition);
        assert_eq!(view.status, "Running.");
        assert!(view.steps.iter().all(|step| step.state == NotReached));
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
                row("2.1", NotReached, 0),
                row("2.2", Skipped, 0),
                row("3", NotReached, 0),
            ]
        );
        let first = &run_view(&trial.state(), &trial.definition).steps[0];
        assert_eq!(first.started_at, Some(Timestamp(1_000)));
        assert_eq!(first.ended_at, Some(Timestamp(3_000)));

        let wait = trial.open_wait();
        assert_eq!(states(&trial)[2], row("2.1", NeedsYou, 1));
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "Waiting for an answer."
        );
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
            run_view(&trial.state(), &trial.definition).status,
            "It finished. Every step that should run has run."
        );
    }

    #[test]
    fn a_no_shows_as_refused_and_the_rest_as_not_reached() {
        let mut trial = Trial::new(asked_first("message.send"));
        let wait = trial.open_wait();
        trial.answer(&wait, Answer::No);
        trial.act();
        assert_eq!(
            states(&trial),
            [
                row("1", StepState::Refused, 1),
                row("2", StepState::NotReached, 0)
            ]
        );
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "It ended because you said no."
        );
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
            run_view(&trial.state(), &trial.definition).status,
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
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "Needs you: a step did not work."
        );
        trial.answer(
            &question,
            Answer::Decision {
                choice: Choice::LeaveIt,
            },
        );
        trial.act();
        assert_eq!(states(&trial), [row("1", StepState::Failed, 2)]);
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "It ended because a step could not be done. The service said no."
        );
    }

    #[test]
    fn waits_branches_and_a_stop_read_back() {
        use StepState::{Done, NotReached, Skipped, Waiting};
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
        assert_eq!(rows[6], row("4", NotReached, 0));
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "Waiting for its time."
        );
        trial.now += 600_000;
        assert!(matches!(trial.act().as_slice(), [Effect::FireTimer { .. }]));
        assert!(matches!(trial.act().as_slice(), [Effect::Finish { .. }]));
        let rows = states(&trial);
        assert_eq!(rows[5], row("3", Done, 1));
        assert_eq!(rows[6], row("4", Done, 0));
        assert_eq!(
            run_view(&trial.state(), &trial.definition).status,
            "It finished and said: Morning summary finished: Dry"
        );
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
        let view = run_view(&RunState::default(), &definition);
        assert_eq!(view.status, "Not started yet.");
        assert_eq!(view.steps[0].state, StepState::NotReached);
        let words: Vec<&str> = [
            StepState::NotReached,
            StepState::Waiting,
            StepState::Running,
            StepState::Done,
            StepState::Failed,
            StepState::NeedsYou,
            StepState::PutBack,
            StepState::CannotTell,
            StepState::Refused,
            StepState::Skipped,
        ]
        .into_iter()
        .map(StepState::words)
        .collect();
        assert_eq!(
            words,
            [
                "Not reached",
                "Waiting",
                "Running",
                "Done",
                "Did not work",
                "Needs you",
                "Put back",
                "Cannot tell",
                "Refused",
                "Skipped"
            ]
        );
    }
}
