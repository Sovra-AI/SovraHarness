use std::collections::BTreeSet;

use super::*;
use crate::workflows::definition::{FieldKind, FormField, Place, Shape, When};
use crate::workflows::effects::UndoSource;
use crate::workflows::testing::{
    approval, asked_first, catalogue, invoices, morning, one_step, only_step,
};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// A driver with no IO: it keeps the journal in memory and does what
/// [`next`] says.
struct Sim {
    definition: Definition,
    entries: Vec<JournalEntry>,
    owner: u64,
    now: i64,
}

impl Sim {
    fn new(definition: Definition) -> Self {
        Self::started(definition, "run-1", TriggerEventId::by_hand("press-1"))
    }

    fn started(definition: Definition, run: &str, trigger: TriggerEventId) -> Self {
        let started = start(
            &definition,
            &catalogue(),
            RunId::from(run),
            trigger,
            BTreeMap::new(),
            StartedBy::ByHand { by: Who::Me },
        )
        .unwrap();
        let mut sim = Self {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: 1_000,
        };
        sim.push(started).unwrap();
        sim
    }

    fn state(&self) -> RunState {
        fold(&self.entries)
    }

    /// `event` as the next line of the journal.
    fn entry(&self, event: RunEvent) -> JournalEntry {
        JournalEntry {
            seq: u64::try_from(self.entries.len()).unwrap(),
            owner: self.owner,
            at: Timestamp(self.now),
            event,
        }
    }

    /// Appends `event` whether or not it fits, and says whether it did.
    fn push(&mut self, event: RunEvent) -> Result<(), WorkflowError> {
        let entry = self.entry(event);
        let fits = self.state().check(&entry);
        self.entries.push(entry);
        fits
    }

    fn next(&self) -> Vec<Effect> {
        next(&self.state(), &self.definition, Timestamp(self.now)).unwrap()
    }

    /// Asks what to do and writes down the entry each effect starts with.
    fn act(&mut self) -> Vec<Effect> {
        let effects = self.next();
        for effect in &effects {
            self.push(effect.event()).unwrap();
        }
        effects
    }

    /// Acts, expecting one step to be started, and returns its plan.
    fn run_step(&mut self) -> StepPlanned {
        match self.act().as_slice() {
            [Effect::RunStep { planned }] => planned.clone(),
            other => panic!("expected one step to run, got {other:?}"),
        }
    }

    fn open_wait(&mut self) -> WaitOpened {
        match self.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected one question, got {other:?}"),
        }
    }

    fn finish_step(&mut self, planned: &StepPlanned, result: Value) {
        self.push(RunEvent::StepFinished {
            step: planned.step.clone(),
            attempt: planned.attempt,
            result,
        })
        .unwrap();
    }

    /// The action answered: nothing was done.
    fn fail_step(&mut self, planned: &StepPlanned) {
        self.push(RunEvent::StepFailed {
            step: planned.step.clone(),
            attempt: planned.attempt,
            reason: "The service said no.".to_owned(),
        })
        .unwrap();
    }

    /// No answer came back from the action.
    fn lose_step(&mut self, planned: &StepPlanned) {
        self.push(RunEvent::OutcomeUnknown {
            step: planned.step.clone(),
            attempt: planned.attempt,
            reason: "No answer came back.".to_owned(),
        })
        .unwrap();
    }

    fn answer(&mut self, wait: &WaitOpened, by: Who, answer: Answer) -> Result<(), WorkflowError> {
        self.push(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by,
            answer,
            content: wait.content,
        })
    }

    fn decide(&mut self, wait: &WaitOpened, choice: Choice) {
        self.answer(wait, Who::Me, Answer::Decision { choice })
            .unwrap();
    }

    /// The driver dies and a new one takes the run over.
    fn crash(&mut self) {
        self.owner += 1;
        self.push(RunEvent::Resumed).unwrap();
    }

    /// Acts until the run ends, and says how. A limit takes two entries: the
    /// limit that was reached, then the end.
    fn outcome(&mut self) -> Outcome {
        let mut effects = self.act();
        if let [Effect::ReachLimit { .. }] = effects.as_slice() {
            effects = self.act();
        }
        match effects.as_slice() {
            [Effect::Finish { outcome }] => outcome.clone(),
            other => panic!("expected the run to finish, got {other:?}"),
        }
    }
}

/// A run that has reached the one step built on `action`. A step that cannot
/// be put back is asked about first, as the checker demands, and the answer
/// is yes.
fn at_step(action: &str) -> Sim {
    let facts = catalogue().facts(&ActionName::from(action));
    if facts.class != EffectClass::Final {
        return Sim::new(one_step(action));
    }
    let mut sim = Sim::new(asked_first(action));
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    sim
}

fn invoice(total: i64) -> Value {
    Value::record([
        ("total", Value::number(total)),
        ("sender", Value::text("Acme")),
        ("subject", Value::text("Invoice 12")),
    ])
}

fn empty() -> Value {
    Value::Record(BTreeMap::new())
}

fn hit(limit: LimitHit) -> Outcome {
    Outcome::Stopped {
        why: StopReason::Limit { limit },
    }
}

#[test]
fn a_large_invoice_asks_first_and_then_files_it() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    assert_eq!(read.step, StepId::from("read"));
    assert_eq!(read.class, EffectClass::Reads);
    assert_eq!(read.inputs["label"], Value::text("Invoices"));
    assert_eq!(read.deadline, Timestamp(1_000 + 60_000));
    // The action is running: there is nothing else to do.
    assert_eq!(sim.next(), []);
    assert_eq!(sim.state().status(), RunStatus::Running);
    sim.finish_step(&read, invoice(800));

    let wait = sim.open_wait();
    assert_eq!(
        wait.asked,
        Asked::Question {
            text: "Pay Acme 800?".to_owned(),
            answer: AskKind::Approval,
        }
    );
    assert_eq!(wait.who, [Who::Me]);
    assert_eq!(wait.expires_at(), Some(Timestamp(1_000 + DAY)));
    assert_eq!(
        sim.state().status(),
        RunStatus::WaitingForAnswer {
            wait: wait.wait.clone()
        }
    );
    assert_eq!(sim.next(), []);
    // The question's own limit comes before the run's two days.
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(Timestamp(1_000 + DAY))
    );

    sim.now += 5_000;
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(
        sim.state().result_of(&StepId::from("approve")),
        Some(&Value::record([
            ("answered", Value::YesNo(true)),
            ("approved", Value::YesNo(true)),
        ]))
    );

    let file = sim.run_step();
    assert_eq!(file.step, StepId::from("file"));
    assert_eq!(file.inputs["subject"], Value::text("Invoice 12"));
    assert_eq!(file.class, EffectClass::CanBeUndone);
    // The way back is written down before the action is called.
    assert_eq!(
        file.undo.as_ref().map(|undo| undo.action.as_str()),
        Some("mail.move_back")
    );
    sim.finish_step(&file, Value::record([("moved", Value::YesNo(true))]));
    assert_eq!(sim.outcome(), Outcome::Done);
    assert_eq!(sim.next(), []);
    assert!(!sim.state().is_in_progress());
    assert_eq!(sim.state().rejected(), []);
    assert_eq!(sim.state().started_at(), Some(Timestamp(1_000)));
}

#[test]
fn a_small_invoice_takes_the_otherwise_branch() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(120));
    let tell = sim.run_step();
    assert_eq!(tell.step, StepId::from("tell"));
    assert_eq!(tell.path.to_string(), "large/tell");
    assert_eq!(
        tell.inputs["message"],
        Value::text("Small invoice from Acme: 120")
    );
    sim.finish_step(&tell, empty());
    assert_eq!(sim.run_step().step, StepId::from("file"));
}

#[test]
fn a_no_ends_the_run() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(800));
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::No).unwrap();
    assert_eq!(
        sim.outcome(),
        Outcome::Refused {
            step: StepId::from("approve"),
            by: Who::Me
        }
    );
    // A run that has ended waits for nobody.
    assert_eq!(sim.state().open_waits(), [] as [&WaitOpened; 0]);
}

#[test]
fn a_finished_step_is_never_asked_for_again() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(120));
    // However often the driver dies, the read is not repeated.
    for _ in 0..3 {
        sim.crash();
        let effects = sim.next();
        assert!(
            matches!(effects.as_slice(), [Effect::RunStep { planned }] if planned.step.as_str() == "tell"),
            "{effects:?}"
        );
    }
    // And the journal refuses a second try or a second result for it.
    let again = StepPlanned {
        attempt: 2,
        ..read.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(again)),
        Err(WorkflowError::AlreadyHasResult)
    );
    assert_eq!(
        sim.push(RunEvent::StepFinished {
            step: read.step.clone(),
            attempt: 1,
            result: invoice(1),
        }),
        Err(WorkflowError::AlreadyHasResult)
    );
    assert_eq!(
        sim.state().result_of(&StepId::from("read")),
        Some(&invoice(120))
    );
}

#[test]
fn a_reading_step_cut_off_by_a_crash_runs_again() {
    let mut sim = Sim::new(one_step("weather.today"));
    let first = sim.run_step();
    assert_eq!(first.class, EffectClass::Reads);
    sim.crash();
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_eq!(second.step, first.step);
    assert_eq!(sim.state().cannot_tell(), [] as [&StepId; 0]);
}

#[test]
fn a_repeat_safe_step_cut_off_by_a_crash_runs_again_with_the_same_key() {
    let mut sim = Sim::new(one_step("notify.show"));
    let first = sim.run_step();
    assert_eq!(first.class, EffectClass::RepeatSafe);
    sim.crash();
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_eq!(second.key, first.key);
    // Silence from the action is the same case: same key again.
    sim.lose_step(&second);
    let third = sim.run_step();
    assert_eq!(third.attempt, 3);
    assert_eq!(third.key, first.key);
}

#[test]
fn a_step_known_not_to_have_happened_is_a_new_action_with_a_new_key() {
    let mut sim = Sim::new(one_step("notify.show"));
    let first = sim.run_step();
    sim.fail_step(&first);
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_ne!(second.key, first.key);
    // A key that is not the one Sovra worked out is refused.
    sim.fail_step(&second);
    let forged = StepPlanned {
        attempt: 3,
        key: first.key,
        ..second.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(forged)),
        Err(WorkflowError::WrongKey)
    );
}

#[test]
fn a_safe_step_that_keeps_failing_stops_and_asks() {
    let mut definition = one_step("weather.today");
    // Each try leaves this computer, and four of them are made below.
    definition.limits.budgets.sends_per_run = 10;
    let mut sim = Sim::new(definition);
    for attempt in 1..=3 {
        let planned = sim.run_step();
        assert_eq!(planned.attempt, attempt);
        sim.lose_step(&planned);
    }
    let wait = sim.open_wait();
    assert_eq!(
        wait.asked,
        Asked::Failed {
            action: ActionName::from("weather.today"),
            reason: "Sovra tried 3 times and no answer came back.".to_owned(),
            choices: vec![Choice::TryAgain, Choice::LeaveIt],
        }
    );
    assert_eq!(wait.expires_at(), None);
    assert_eq!(
        sim.state().status(),
        RunStatus::NeedsPerson {
            wait: wait.wait.clone(),
            cannot_tell: false
        }
    );
    sim.decide(&wait, Choice::TryAgain);
    assert_eq!(sim.run_step().attempt, 4);
}

/// Plans the one step of a workflow built on `action`, then loses the driver.
fn lost(action: &str) -> (Sim, StepPlanned) {
    let mut sim = at_step(action);
    let planned = sim.run_step();
    sim.crash();
    (sim, planned)
}

#[test]
fn a_step_that_can_be_undone_is_not_repeated_after_a_crash() {
    let (mut sim, planned) = lost("mail.move");
    assert_eq!(planned.class, EffectClass::CanBeUndone);
    assert_eq!(sim.state().cannot_tell(), [&planned.step]);
    // The journal itself refuses a second try that nobody decided on.
    let again = StepPlanned {
        attempt: 2,
        ..planned.clone()
    };
    assert_eq!(
        sim.state()
            .check(&sim.entry(RunEvent::StepPlanned(again.clone()))),
        Err(WorkflowError::NeedsPerson)
    );

    let wait = sim.open_wait();
    assert_eq!(
        wait.asked,
        Asked::CannotTell {
            action: ActionName::from("mail.move"),
            choices: vec![Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt],
        }
    );
    assert_eq!(
        wait.asked.words(),
        "Sovra cannot tell whether this happened. It was started, and no answer came back."
    );
    assert_eq!(wait.who, [Who::Me]);
    assert_eq!(
        sim.state().status(),
        RunStatus::NeedsPerson {
            wait: wait.wait.clone(),
            cannot_tell: true
        }
    );
    // Parked: nothing to do, however long it takes and whoever restarts.
    assert_eq!(sim.next(), []);
    sim.now += 90 * DAY;
    sim.crash();
    assert_eq!(sim.next(), []);
    assert_eq!(wake_at(&sim.state(), &sim.definition), None);
    assert_eq!(
        sim.state().check(&sim.entry(RunEvent::StepPlanned(again))),
        Err(WorkflowError::WaitingForPerson)
    );
    // A late result does not slip in beside the question.
    assert_eq!(
        sim.push(RunEvent::StepFinished {
            step: planned.step,
            attempt: 1,
            result: empty(),
        }),
        Err(WorkflowError::WaitingForPerson)
    );

    sim.decide(&wait, Choice::TryAgain);
    assert_eq!(sim.state().cannot_tell(), [] as [&StepId; 0]);
    // The run's time ran out while it was parked, and it says so now.
    assert_eq!(sim.outcome(), hit(LimitHit::RunTime));
}

#[test]
fn a_person_can_have_a_lost_step_tried_again_with_the_same_key() {
    let (mut sim, planned) = lost("mail.move");
    let wait = sim.open_wait();
    sim.decide(&wait, Choice::TryAgain);
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    // If the first one did get through, the service sees one key.
    assert_eq!(second.key, planned.key);
    assert!(second.undo.is_some());
}

#[test]
fn a_final_step_is_not_repeated_after_a_crash() {
    let (mut sim, planned) = lost("message.send");
    assert_eq!(planned.class, EffectClass::Final);
    assert!(planned.leaves_computer);
    // However often Sovra restarts, the message is never sent again by itself.
    for _ in 0..3 {
        let effects = sim.next();
        assert!(
            matches!(
                effects.as_slice(),
                [Effect::OpenWait { wait }] if matches!(wait.asked, Asked::CannotTell { .. })
            ),
            "{effects:?}"
        );
        sim.crash();
    }
    let wait = sim.open_wait();
    assert!(matches!(wait.asked, Asked::CannotTell { .. }));
    // The question is durable: it is asked once and found again after a restart.
    sim.crash();
    assert_eq!(sim.next(), []);
    assert_eq!(sim.state().open_waits(), [&wait]);
    sim.decide(&wait, Choice::LeaveIt);
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: planned.step,
            reason: "Sovra could not tell whether this step happened, and it was left as it is."
                .to_owned(),
        }
    );
}

#[test]
fn a_person_can_say_a_lost_final_step_did_happen() {
    let (mut sim, _) = lost("message.send");
    let wait = sim.open_wait();
    sim.decide(&wait, Choice::CarryOn);
    assert_eq!(sim.outcome(), Outcome::Done);
}

#[test]
fn carrying_on_is_not_offered_when_a_later_step_needs_the_result() {
    let mut definition = one_step("mail.move");
    definition.steps.push(Step::Stop(StopStep {
        id: StepId::from("end"),
        message: Template(vec![Part::From(Reference::new("only", ["moved"]))]),
    }));
    let mut sim = Sim::new(definition);
    sim.run_step();
    sim.crash();
    let wait = sim.open_wait();
    assert_eq!(
        wait.asked,
        Asked::CannotTell {
            action: ActionName::from("mail.move"),
            choices: vec![Choice::TryAgain, Choice::LeaveIt],
        }
    );
    // And an answer that was not offered does not fit.
    assert_eq!(
        sim.answer(
            &wait,
            Who::Me,
            Answer::Decision {
                choice: Choice::CarryOn
            }
        ),
        Err(WorkflowError::AnswerDoesNotFit)
    );
}

#[test]
fn an_action_nobody_declared_is_treated_as_final() {
    let (mut sim, planned) = lost("mystery.tool");
    assert_eq!(planned.class, EffectClass::Final);
    assert!(planned.leaves_computer);
    assert_eq!(planned.undo, None);
    assert!(matches!(sim.open_wait().asked, Asked::CannotTell { .. }));
}

#[test]
fn silence_from_a_final_step_also_parks_the_run() {
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.lose_step(&planned);
    assert_eq!(sim.state().cannot_tell(), [&planned.step]);
    assert!(matches!(sim.open_wait().asked, Asked::CannotTell { .. }));
}

#[test]
fn a_final_step_that_did_not_happen_asks_before_trying_again() {
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.fail_step(&planned);
    assert_eq!(sim.state().cannot_tell(), [] as [&StepId; 0]);
    let wait = sim.open_wait();
    assert_eq!(
        wait.asked,
        Asked::Failed {
            action: ActionName::from("message.send"),
            reason: "The service said no.".to_owned(),
            choices: vec![Choice::TryAgain, Choice::LeaveIt],
        }
    );
    sim.decide(&wait, Choice::LeaveIt);
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: planned.step,
            reason: "The service said no.".to_owned(),
        }
    );
}

#[test]
fn a_step_the_same_driver_is_still_running_is_left_alone() {
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.now += 10 * DAY;
    assert_eq!(sim.next(), []);
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(planned.deadline)
    );
    let again = StepPlanned {
        attempt: 2,
        ..planned
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(again)),
        Err(WorkflowError::StepStillRunning)
    );
    // The run does not end while its own action is running: how that action
    // ended belongs in the history.
    assert_eq!(
        sim.push(RunEvent::Finished {
            outcome: Outcome::Done
        }),
        Err(WorkflowError::StepStillRunning)
    );
}

fn ask(on_expiry: OnExpiry) -> Definition {
    let mut definition = asked_first("notify.show");
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected the question first");
    };
    step.on_expiry = on_expiry;
    definition
}

#[test]
fn a_question_nobody_answers_counts_as_no_by_default() {
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    let wait = sim.open_wait();
    let expires = wait.expires_at().unwrap();
    assert_eq!(wake_at(&sim.state(), &sim.definition), Some(expires));
    assert_eq!(
        sim.state().pending_timers(),
        [(
            TimerRef::Wait {
                wait: wait.wait.clone()
            },
            expires
        )]
    );
    // Saying the time has passed before it has is refused.
    let early = RunEvent::WaitExpired {
        wait: wait.wait.clone(),
    };
    assert_eq!(sim.push(early), Err(WorkflowError::TimerNotDue));
    sim.now = expires.0 - 1;
    assert_eq!(sim.next(), []);

    sim.now = expires.0;
    // An answer that comes too late is refused, even before the expiry is
    // written down.
    assert_eq!(
        sim.answer(&wait, Who::Me, Answer::Yes),
        Err(WorkflowError::QuestionExpired)
    );
    assert_eq!(
        sim.act(),
        [Effect::ExpireWait {
            wait: wait.wait.clone()
        }]
    );
    assert_eq!(
        sim.answer(&wait, Who::Me, Answer::Yes),
        Err(WorkflowError::QuestionExpired)
    );
    assert_eq!(
        sim.outcome(),
        Outcome::NobodyAnswered {
            step: StepId::from("ask")
        }
    );
}

#[test]
fn a_question_set_to_skip_carries_on_without_an_answer() {
    let mut sim = Sim::new(ask(OnExpiry::Skip));
    let wait = sim.open_wait();
    sim.now = wait.expires_at().unwrap().0 + 5;
    assert!(matches!(sim.act().as_slice(), [Effect::ExpireWait { .. }]));
    assert_eq!(
        sim.state().result_of(&StepId::from("ask")),
        Some(&Value::record([
            ("answered", Value::YesNo(false)),
            ("approved", Value::YesNo(false)),
        ]))
    );
    assert_eq!(sim.run_step().step, StepId::from("only"));
}

#[test]
fn a_question_can_pass_to_someone_else_once() {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    let mut sim = Sim::new(ask(OnExpiry::AskSomeoneElse {
        who: vec![sam.clone()],
        expires_after_ms: 120_000,
    }));
    let first = sim.open_wait();
    // Only the people named may answer.
    assert_eq!(
        sim.answer(&first, sam.clone(), Answer::Yes),
        Err(WorkflowError::NotAllowedToAnswer)
    );
    sim.now = first.expires_at().unwrap().0;
    assert!(matches!(sim.act().as_slice(), [Effect::ExpireWait { .. }]));

    let second = sim.open_wait();
    assert_eq!(second.wait, WaitId::question(&StepId::from("ask"), 2));
    assert_eq!(second.who, std::slice::from_ref(&sam));
    assert_eq!(second.expires_at(), Some(Timestamp(sim.now + 120_000)));
    assert_ne!(second.content, first.content);
    assert_eq!(
        sim.answer(&second, Who::Me, Answer::Yes),
        Err(WorkflowError::NotAllowedToAnswer)
    );
    // The first question is over; its answer cannot be used now.
    assert_eq!(
        sim.answer(&first, Who::Me, Answer::Yes),
        Err(WorkflowError::QuestionExpired)
    );

    let mut answered = Sim {
        definition: sim.definition.clone(),
        entries: sim.entries.clone(),
        owner: sim.owner,
        now: sim.now,
    };
    answered.answer(&second, sam, Answer::Yes).unwrap();
    assert_eq!(answered.run_step().step, StepId::from("only"));

    // If they do not answer either, the answer is no.
    sim.now = second.expires_at().unwrap().0;
    assert!(matches!(sim.act().as_slice(), [Effect::ExpireWait { .. }]));
    assert_eq!(
        sim.outcome(),
        Outcome::NobodyAnswered {
            step: StepId::from("ask")
        }
    );
}

#[test]
fn an_answer_is_bound_to_what_was_shown_and_is_used_once() {
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    let wait = sim.open_wait();
    // The same answer for a question that reads differently.
    let other = WaitOpened::new(
        wait.wait.clone(),
        Asked::Question {
            text: "Send everything to everyone?".to_owned(),
            answer: AskKind::Approval,
        },
        wait.who.clone(),
        wait.expiry,
    );
    assert_ne!(other.content, wait.content);
    assert_eq!(
        sim.answer(&other, Who::Me, Answer::Yes),
        Err(WorkflowError::ContentChanged)
    );
    assert_eq!(sim.next(), []);

    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(
        sim.answer(&wait, Who::Me, Answer::Yes),
        Err(WorkflowError::AlreadyAnswered)
    );
    assert_eq!(
        sim.answer(&wait, Who::Me, Answer::No),
        Err(WorkflowError::AlreadyAnswered)
    );
    // The yes still stands, and the step it guards runs once.
    let planned = sim.run_step();
    sim.finish_step(&planned, empty());
    assert_eq!(sim.outcome(), Outcome::Done);
    assert_eq!(sim.state().rejected().len(), 3);
}

#[test]
fn a_question_whose_text_was_changed_after_hashing_is_not_asked() {
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    let Effect::OpenWait { mut wait } = sim.next().remove(0) else {
        panic!("expected a question");
    };
    wait.asked = Asked::Question {
        text: "Something else".to_owned(),
        answer: AskKind::Approval,
    };
    assert_eq!(
        sim.push(RunEvent::WaitOpened(wait)),
        Err(WorkflowError::ContentChanged)
    );
    assert_eq!(sim.state().open_waits(), [] as [&WaitOpened; 0]);
}

#[test]
fn an_answer_must_fit_the_question() {
    let mut definition = ask(OnExpiry::Refuse);
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected the question first");
    };
    step.answer = AskKind::Form {
        fields: vec![
            FormField {
                name: "amount".to_owned(),
                label: "Amount".to_owned(),
                kind: FieldKind::Number,
            },
            FormField {
                name: "note".to_owned(),
                label: "Note".to_owned(),
                kind: FieldKind::Text,
            },
        ],
    };
    let mut sim = Sim::new(definition);
    let wait = sim.open_wait();
    let form = |values: Vec<(&str, Value)>| Answer::Form {
        values: values
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    };
    for wrong in [
        Answer::Yes,
        Answer::Choice {
            option: "Yes".to_owned(),
        },
        Answer::Decision {
            choice: Choice::TryAgain,
        },
        form(vec![("amount", Value::number(5))]),
        form(vec![
            ("amount", Value::text("five")),
            ("note", Value::text("")),
        ]),
        form(vec![
            ("amount", Value::number(5)),
            ("note", Value::text("")),
            ("extra", Value::text("")),
        ]),
    ] {
        assert_eq!(
            sim.answer(&wait, Who::Me, wrong.clone()),
            Err(WorkflowError::AnswerDoesNotFit),
            "{wrong:?}"
        );
    }
    sim.answer(
        &wait,
        Who::Me,
        form(vec![
            ("amount", Value::number(5)),
            ("note", Value::text("lunch")),
        ]),
    )
    .unwrap();
    assert_eq!(
        sim.state().result_of(&StepId::from("ask")),
        Some(&Value::record([
            ("amount", Value::number(5)),
            ("answered", Value::YesNo(true)),
            ("note", Value::text("lunch")),
        ]))
    );
}

#[test]
fn an_entry_from_a_driver_that_was_replaced_is_refused() {
    let mut sim = Sim::new(one_step("weather.today"));
    let planned = sim.run_step();
    sim.crash();
    let before = sim.state();
    // The old driver's action comes back and it tries to write the result.
    let stale = JournalEntry {
        seq: before.position(),
        owner: 1,
        at: Timestamp(sim.now),
        event: RunEvent::StepFinished {
            step: planned.step.clone(),
            attempt: 1,
            result: empty(),
        },
    };
    assert_eq!(before.check(&stale), Err(WorkflowError::StaleOwner));
    sim.entries.push(stale);
    let after = sim.state();
    assert_eq!(after.owner(), 2);
    assert_eq!(after.result_of(&planned.step), None);
    assert_eq!(
        after.rejected(),
        [Rejected {
            position: 3,
            why: WorkflowError::StaleOwner
        }]
    );
    assert_eq!(after.position(), before.position() + 1);
    // The new driver carries on as if it had never been written.
    assert_eq!(sim.run_step().attempt, 2);
    // Taking over needs a higher number than the one in charge.
    assert_eq!(sim.push(RunEvent::Resumed), Err(WorkflowError::StaleOwner));
}

#[test]
fn a_run_keeps_to_the_version_it_started_with() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(800));
    let state = sim.state();
    assert_eq!(state.definition_hash(), Some(sim.definition.hash()));

    let mut edited = sim.definition.clone();
    edited.steps.truncate(1);
    assert_eq!(
        next(&state, &edited, Timestamp(sim.now)),
        Err(WorkflowError::WrongDefinition {
            expected: sim.definition.hash(),
            got: edited.hash(),
        })
    );
    // Tidying the picture is not another version: the run carries on.
    let mut tidied = sim.definition.clone();
    tidied
        .editor
        .places
        .insert(StepId::from("read"), Place { x: 3, y: 1 });
    assert_eq!(
        next(&state, &tidied, Timestamp(sim.now)),
        next(&state, &sim.definition, Timestamp(sim.now))
    );
    // With its own version it still asks first, as that version says.
    assert!(matches!(sim.act().as_slice(), [Effect::OpenWait { .. }]));
}

#[test]
fn a_run_does_not_start_on_a_workflow_that_fails_its_checks() {
    let begin = |definition: &Definition| {
        start(
            definition,
            &catalogue(),
            RunId::from("run-1"),
            TriggerEventId::at_a_time(Timestamp(0)),
            BTreeMap::new(),
            StartedBy::AtATime {
                due_at: Timestamp(0),
            },
        )
    };
    let mut definition = invoices();
    definition.steps.clear();
    assert_eq!(
        begin(&definition),
        Err(WorkflowError::NotReady(
            "This workflow has no steps yet. Add at least one.".to_owned()
        ))
    );
    // A message with no question before it never starts.
    assert_eq!(
        begin(&one_step("message.send")),
        Err(WorkflowError::NotReady(
            "Step 1 cannot be put back once it is done, so the step right before it must be an \
             \"Ask me first\". Add one directly before step 1."
                .to_owned()
        ))
    );
    assert!(begin(&invoices()).is_ok());
}

#[test]
fn the_journal_must_begin_with_a_start_and_end_with_a_finish() {
    let mut sim = Sim::new(one_step("weather.today"));
    let started = sim.entries[0].event.clone();
    assert_eq!(sim.push(started), Err(WorkflowError::AlreadyStarted));
    // Only a stopped run ends as stopped.
    assert_eq!(
        sim.push(RunEvent::Finished {
            outcome: Outcome::Stopped {
                why: StopReason::ByPerson { by: Who::Me }
            }
        }),
        Err(WorkflowError::OutOfTurn)
    );
    let planned = sim.run_step();
    sim.finish_step(&planned, empty());
    assert_eq!(sim.outcome(), Outcome::Done);
    assert_eq!(
        sim.push(RunEvent::Stopped { by: Who::Me }),
        Err(WorkflowError::RunFinished)
    );
    assert_eq!(
        sim.push(RunEvent::StepPlanned(planned)),
        Err(WorkflowError::RunFinished)
    );
    assert_eq!(
        sim.state().status(),
        RunStatus::Finished {
            outcome: Outcome::Done
        }
    );

    let orphan = JournalEntry {
        seq: 0,
        owner: 1,
        at: Timestamp(0),
        event: RunEvent::Resumed,
    };
    let state = fold(&[orphan]);
    assert_eq!(state.status(), RunStatus::NotStarted);
    assert_eq!(state.rejected()[0].why, WorkflowError::NotStarted);
    assert_eq!(next(&state, &sim.definition, Timestamp(0)), Ok(Vec::new()));
}

#[test]
fn a_wait_sets_a_timer_and_goes_on_when_it_fires() {
    let mut sim = Sim::new(morning());
    let weather = sim.run_step();
    sim.finish_step(
        &weather,
        Value::record([
            ("summary", Value::text("Dry and warm")),
            ("rain", Value::YesNo(false)),
            ("high", Value::number(31)),
        ]),
    );
    // No rain: the question and the message are passed over.
    let effects = sim.act();
    let due = Timestamp(sim.now + 600_000);
    assert_eq!(
        effects,
        [Effect::SetTimer {
            timer: TimerSet {
                step: StepId::from("pause"),
                due_at: due,
                cut_short: false
            }
        }]
    );
    assert_eq!(
        sim.state().status(),
        RunStatus::WaitingForTime { until: due }
    );
    assert_eq!(wake_at(&sim.state(), &sim.definition), Some(due));
    assert_eq!(
        sim.state().pending_timers(),
        [(
            TimerRef::Step {
                step: StepId::from("pause")
            },
            due
        )]
    );
    assert_eq!(sim.next(), []);
    // Saying the time has come before it has is refused.
    assert_eq!(
        sim.push(RunEvent::TimerFired {
            step: StepId::from("pause")
        }),
        Err(WorkflowError::TimerNotDue)
    );
    sim.now = due.0;
    assert_eq!(
        sim.act(),
        [Effect::FireTimer {
            step: StepId::from("pause")
        }]
    );
    assert_eq!(
        sim.outcome(),
        Outcome::StoppedByStep {
            step: StepId::from("done"),
            message: "Morning summary finished: Dry and warm".to_owned(),
        }
    );
}

#[test]
fn a_choice_is_passed_on_to_the_step_that_uses_it() {
    let mut sim = Sim::new(morning());
    let weather = sim.run_step();
    assert!(weather.leaves_computer);
    sim.finish_step(
        &weather,
        Value::record([
            ("summary", Value::text("Rain all day")),
            ("rain", Value::YesNo(true)),
            ("high", Value::number(19)),
        ]),
    );
    let wait = sim.open_wait();
    assert_eq!(
        sim.answer(
            &wait,
            Who::Me,
            Answer::Choice {
                option: "Go anyway".to_owned()
            }
        ),
        Err(WorkflowError::AnswerDoesNotFit)
    );
    sim.answer(
        &wait,
        Who::Me,
        Answer::Choice {
            option: "Stay in".to_owned(),
        },
    )
    .unwrap();
    let send = sim.run_step();
    assert_eq!(send.inputs["text"], Value::text("Stay in"));
    assert_eq!(send.class, EffectClass::Final);
    assert_eq!(send.undo, None);
}

#[test]
fn a_wait_until_a_moment_past_its_limit_stops_the_run() {
    let mut definition = one_step("notify.show");
    definition.steps.insert(
        0,
        Step::Wait(WaitStep {
            id: StepId::from("hold"),
            wait: WaitFor::Until {
                at: Timestamp(50 * HOUR),
                at_most_ms: 60_000,
            },
        }),
    );
    let mut sim = Sim::new(definition.clone());
    assert_eq!(
        sim.act(),
        [Effect::SetTimer {
            timer: TimerSet {
                step: StepId::from("hold"),
                due_at: Timestamp(61_000),
                cut_short: true
            }
        }]
    );
    sim.now = 61_000;
    assert!(matches!(sim.act().as_slice(), [Effect::FireTimer { .. }]));
    assert_eq!(
        sim.outcome(),
        hit(LimitHit::Wait {
            step: StepId::from("hold")
        })
    );

    // A moment inside the limit is waited for and then passed.
    let Step::Wait(step) = &mut definition.steps[0] else {
        panic!("expected the wait first");
    };
    step.wait = WaitFor::Until {
        at: Timestamp(30_000),
        at_most_ms: 60_000,
    };
    let mut sim = Sim::new(definition);
    assert!(matches!(
        sim.act().as_slice(),
        [Effect::SetTimer { timer }] if timer.due_at == Timestamp(30_000) && !timer.cut_short
    ));
    sim.now = 30_000;
    sim.act();
    assert_eq!(sim.run_step().step, StepId::from("only"));
}

#[test]
fn a_run_that_reaches_its_time_limit_stops_and_says_so() {
    let mut definition = one_step("weather.today");
    definition.limits.step_time_ms = 60_000;
    definition.limits.run_time_ms = 90_000;
    let mut sim = Sim::new(definition);
    let first = sim.run_step();
    assert_eq!(first.deadline, Timestamp(61_000));
    sim.now = 61_000;
    sim.lose_step(&first);
    // The second try is given only what the run has left.
    let second = sim.run_step();
    assert_eq!(second.deadline, Timestamp(91_000));
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(Timestamp(91_000))
    );
    sim.now = 91_000;
    // Its action is still running, so the run waits to hear how it ended.
    assert_eq!(sim.next(), []);
    sim.lose_step(&second);

    assert_eq!(
        sim.act(),
        [Effect::ReachLimit {
            limit: LimitHit::RunTime
        }]
    );
    let why = StopReason::Limit {
        limit: LimitHit::RunTime,
    };
    assert_eq!(sim.state().stopped(), Some(&why));
    assert_eq!(
        sim.state().status(),
        RunStatus::Stopping { why: why.clone() }
    );
    assert_eq!(why.words(), "It reached its time limit.");
    assert_eq!(sim.outcome(), Outcome::Stopped { why });
    assert!(!sim.state().is_in_progress());
    assert_eq!(sim.state().open_waits(), [] as [&WaitOpened; 0]);
    assert_eq!(
        sim.state().pending_timers(),
        [] as [(TimerRef, Timestamp); 0]
    );
    assert_eq!(sim.next(), []);
}

#[test]
fn a_step_is_given_no_longer_than_the_run_has_left() {
    let mut definition = one_step("weather.today");
    definition.limits.step_time_ms = 60_000;
    definition.limits.run_time_ms = 90_000;
    let mut sim = Sim::new(definition);
    sim.now += 50_000;
    assert_eq!(sim.run_step().deadline, Timestamp(1_000 + 90_000));
}

#[test]
fn budgets_stop_a_run_and_name_the_limit() {
    // Two uses of one action where one is allowed.
    let mut definition = one_step("notify.show");
    let mut second = definition.steps[0].clone();
    let Step::Do(step) = &mut second else {
        panic!("expected a Do step");
    };
    step.id = StepId::from("again");
    definition.steps.push(second);
    definition.limits.budgets.calls_per_action = 1;
    let mut sim = Sim::new(definition.clone());
    let first = sim.run_step();
    sim.finish_step(&first, empty());
    assert_eq!(
        sim.outcome(),
        hit(LimitHit::CallsPerAction {
            action: ActionName::from("notify.show")
        })
    );

    // One step where none may start.
    definition.limits.budgets.calls_per_action = 5;
    definition.limits.max_steps = 2;
    let mut sim = Sim::new(definition);
    let first = sim.run_step();
    sim.fail_step(&first);
    let second = sim.run_step();
    sim.finish_step(&second, empty());
    assert_eq!(sim.outcome(), hit(LimitHit::Steps));

    // Nothing may leave this computer.
    let mut definition = asked_first("message.send");
    definition.limits.budgets.sends_per_run = 0;
    let mut sim = Sim::new(definition);
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(sim.outcome(), hit(LimitHit::Sends));
    assert_eq!(
        LimitHit::Sends.words(),
        "It reached its limit on how much it may send."
    );
    // A look-up on another computer counts as much as a message does.
    let mut definition = one_step("weather.today");
    definition.limits.budgets.sends_per_run = 0;
    assert_eq!(Sim::new(definition).outcome(), hit(LimitHit::Sends));
}

#[test]
fn a_person_can_stop_a_run() {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    // While it waits for an answer.
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    sim.open_wait();
    sim.push(RunEvent::Stopped { by: sam.clone() }).unwrap();
    let why = StopReason::ByPerson { by: sam };
    assert_eq!(
        sim.state().status(),
        RunStatus::Stopping { why: why.clone() }
    );
    assert_eq!(why.words(), "It was stopped by Sam.");
    assert_eq!(
        sim.push(RunEvent::Stopped { by: Who::Me }),
        Err(WorkflowError::AlreadyStopping)
    );
    assert_eq!(sim.outcome(), Outcome::Stopped { why });

    // While an action is running, the run waits to hear how it ended.
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.push(RunEvent::Stopped { by: Who::Me }).unwrap();
    assert_eq!(sim.next(), []);
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(planned.deadline)
    );
    sim.lose_step(&planned);
    assert_eq!(
        sim.outcome(),
        Outcome::Stopped {
            why: StopReason::ByPerson { by: Who::Me }
        }
    );
    // The history still says that nobody knows whether it was sent.
    assert_eq!(sim.state().cannot_tell(), [&planned.step]);
}

#[test]
fn a_limit_stops_a_run_exactly_as_a_person_does() {
    // One step that would run next, to offer to a run that has been stopped.
    let planned = {
        let mut sim = Sim::new(ask(OnExpiry::Refuse));
        let wait = sim.open_wait();
        sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
        sim.run_step()
    };
    let by_person = StopReason::ByPerson { by: Who::Me };
    let by_limit = StopReason::Limit {
        limit: LimitHit::Steps,
    };
    for why in [by_person, by_limit] {
        let mut sim = Sim::new(ask(OnExpiry::Refuse));
        let wait = sim.open_wait();
        sim.push(match &why {
            StopReason::ByPerson { by } => RunEvent::Stopped { by: by.clone() },
            StopReason::Limit { limit } => RunEvent::LimitReached {
                limit: limit.clone(),
            },
        })
        .unwrap();
        assert_eq!(sim.state().stopped(), Some(&why));

        // Nothing more is started, asked, answered or waited for.
        let refused = [
            RunEvent::StepPlanned(planned.clone()),
            RunEvent::WaitAnswered {
                wait: wait.wait.clone(),
                by: Who::Me,
                answer: Answer::Yes,
                content: wait.content,
            },
            RunEvent::WaitExpired {
                wait: wait.wait.clone(),
            },
            RunEvent::TimerSet(TimerSet {
                step: StepId::from("hold"),
                due_at: Timestamp(5_000),
                cut_short: false,
            }),
        ];
        for event in refused {
            assert_eq!(
                sim.push(event.clone()),
                Err(WorkflowError::Stopped),
                "{event:?}"
            );
        }
        for event in [
            RunEvent::Stopped { by: Who::Me },
            RunEvent::LimitReached {
                limit: LimitHit::RunTime,
            },
        ] {
            assert_eq!(sim.push(event), Err(WorkflowError::AlreadyStopping));
        }
        assert_eq!(
            sim.state().pending_timers(),
            [] as [(TimerRef, Timestamp); 0]
        );
        assert_eq!(wake_at(&sim.state(), &sim.definition), None);
        // Nothing is put back by itself, and it cannot end as anything but
        // stopped, for the reason it was stopped.
        assert_eq!(sim.state().put_back(), [] as [&StepId; 0]);
        assert_eq!(
            sim.push(RunEvent::Finished {
                outcome: Outcome::Done
            }),
            Err(WorkflowError::OutOfTurn)
        );
        assert_eq!(sim.outcome(), Outcome::Stopped { why: why.clone() });
        assert_eq!(sim.state().stopped(), Some(&why));
    }
}

#[test]
fn a_step_the_gate_refuses_ends_the_run() {
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.push(RunEvent::RefusedByGate {
        step: planned.step.clone(),
        attempt: 1,
        reason: "This workflow may not send to new people.".to_owned(),
    })
    .unwrap();
    assert_eq!(sim.state().cannot_tell(), [] as [&StepId; 0]);
    let again = StepPlanned {
        attempt: 2,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(again)),
        Err(WorkflowError::OutOfTurn)
    );
    assert_eq!(
        sim.outcome(),
        Outcome::RefusedByGate {
            step: planned.step,
            reason: "This workflow may not send to new people.".to_owned(),
        }
    );
}

#[test]
fn a_result_that_is_missing_stops_the_run_with_a_plain_reason() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    // The action gave back less than it declares.
    sim.finish_step(&read, Value::record([("sender", Value::text("Acme"))]));
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: StepId::from("large"),
            reason: "Sovra needed the total from step 1, and it was not there.".to_owned(),
        }
    );
}

/// A question with one box to fill in, then a file moved by what was filled in.
fn move_as_answered(box_name: &str, kind: FieldKind, input: &str) -> Definition {
    let mut definition = one_step("files.move");
    definition.steps.insert(
        0,
        Step::AskMeFirst(AskStep {
            id: StepId::from("ask"),
            question: Template::plain("Which file, and may it replace one that is there?"),
            answer: AskKind::Form {
                fields: vec![FormField {
                    name: box_name.to_owned(),
                    label: "Your answer".to_owned(),
                    kind,
                }],
            },
            who: vec![Who::Me],
            expires_after_ms: 600_000,
            on_expiry: OnExpiry::Refuse,
        }),
    );
    let Step::Do(step) = &mut definition.steps[1] else {
        panic!("expected a Do step");
    };
    step.inputs.insert(
        input.to_owned(),
        Input::From(Reference::new("ask", [box_name])),
    );
    definition
}

fn answered(definition: Definition, box_name: &str, value: Value) -> Sim {
    let mut sim = Sim::new(definition);
    let wait = sim.open_wait();
    sim.answer(
        &wait,
        Who::Me,
        Answer::Form {
            values: BTreeMap::from([(box_name.to_owned(), value)]),
        },
    )
    .unwrap();
    sim
}

#[test]
fn the_class_is_worked_out_for_each_call() {
    let definition = move_as_answered("replace", FieldKind::YesNo, "replace");
    // An ordinary move can be put back, and says how.
    let mut sim = answered(definition.clone(), "replace", Value::YesNo(false));
    let planned = sim.run_step();
    assert_eq!(planned.class, EffectClass::CanBeUndone);
    assert_eq!(
        planned.undo.as_ref().map(|undo| undo.action.as_str()),
        Some("files.move_back")
    );
    // The same step, moving onto a file that is already there, cannot.
    let mut sim = answered(definition, "replace", Value::YesNo(true));
    let planned = sim.run_step();
    assert_eq!(planned.class, EffectClass::Final);
    assert_eq!(planned.undo, None);
    // So after a crash it is never started again by itself.
    sim.crash();
    assert!(matches!(sim.open_wait().asked, Asked::CannotTell { .. }));
}

#[test]
fn a_value_is_checked_against_the_input_it_fills_before_the_step_acts() {
    let definition = move_as_answered("name", FieldKind::Text, "name");
    let mut sim = answered(definition.clone(), "name", Value::text("report.pdf"));
    assert_eq!(sim.run_step().inputs["name"], Value::text("report.pdf"));

    // A name that climbs out of its folder stops the step. Nothing is planned.
    let mut sim = answered(definition, "name", Value::text("../../secrets.txt"));
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: StepId::from("only"),
            reason: "Step 2 could not use its \"name\": a file name may not be empty or name a \
                     folder."
                .to_owned(),
        }
    );
    assert_eq!(sim.state().attempts(&StepId::from("only")), []);
}

#[test]
fn a_try_cannot_be_written_as_safer_than_its_action() {
    let mut sim = at_step("message.send");
    let Effect::RunStep { planned } = sim.next().remove(0) else {
        panic!("expected a step");
    };
    let milder = StepPlanned {
        class: EffectClass::RepeatSafe,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(milder)),
        Err(WorkflowError::ClassTooMild)
    );
    let stays_here = StepPlanned {
        leaves_computer: false,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(stays_here)),
        Err(WorkflowError::ClassTooMild)
    );
    // A way back is never made up for a step that has none.
    let invented = StepPlanned {
        undo: Some(UndoDeclaration {
            action: ActionName::from("message.unsend"),
            inputs: BTreeMap::from([("text".to_owned(), UndoSource::Input("text".to_owned()))]),
        }),
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(invented)),
        Err(WorkflowError::WrongUndo)
    );
    sim.push(RunEvent::StepPlanned(planned)).unwrap();

    // A driver that has learnt a call is stricter may say so, and then the
    // call has no way back.
    let mut sim = Sim::new(one_step("mail.move"));
    let Effect::RunStep { planned } = sim.next().remove(0) else {
        panic!("expected a step");
    };
    assert!(planned.undo.is_some());
    let dropped = StepPlanned {
        undo: None,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(dropped)),
        Err(WorkflowError::WrongUndo)
    );
    let still_undoable = StepPlanned {
        class: EffectClass::Final,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(still_undoable)),
        Err(WorkflowError::WrongUndo)
    );
    let stricter = StepPlanned {
        class: EffectClass::Final,
        undo: None,
        ..planned
    };
    sim.push(RunEvent::StepPlanned(stricter)).unwrap();
    assert_eq!(
        sim.state().attempts(&StepId::from("only"))[0].planned.class,
        EffectClass::Final
    );
}

/// The entry that starts putting back the one step of `sim`.
fn undo_of(sim: &Sim, planned: &StepPlanned, action: &str) -> UndoStarted {
    let state = sim.state();
    UndoStarted {
        step: planned.step.clone(),
        key: undo_key(
            state.workflow().unwrap(),
            state.trigger().unwrap(),
            &planned.path,
        ),
        action: ActionName::from(action),
        inputs: planned.inputs.clone(),
    }
}

#[test]
fn the_journal_takes_in_putting_a_step_back() {
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    let step = planned.step.clone();
    let good = undo_of(&sim, &planned, "mail.move_back");
    assert_ne!(good.key, planned.key);
    // Not while the step itself is still running.
    assert_eq!(
        sim.push(RunEvent::UndoStarted(good.clone())),
        Err(WorkflowError::StepStillRunning)
    );
    sim.finish_step(&planned, Value::record([("moved", Value::YesNo(true))]));
    // Only the undo the step's own entry declared, under the key worked out
    // for it.
    assert_eq!(
        sim.push(RunEvent::UndoStarted(undo_of(
            &sim,
            &planned,
            "mail.delete"
        ))),
        Err(WorkflowError::NothingToPutBack)
    );
    let wrong_key = UndoStarted {
        key: planned.key,
        ..good.clone()
    };
    assert_eq!(
        sim.push(RunEvent::UndoStarted(wrong_key)),
        Err(WorkflowError::WrongKey)
    );
    assert_eq!(
        sim.push(RunEvent::UndoFinished { step: step.clone() }),
        Err(WorkflowError::NothingToPutBack)
    );
    assert_eq!(sim.outcome(), Outcome::Done);

    // A run that has ended can still be put back.
    sim.push(RunEvent::UndoStarted(good.clone())).unwrap();
    assert_eq!(sim.state().undo_of(&step).unwrap().end, None);
    assert_eq!(sim.state().put_back(), [] as [&StepId; 0]);
    // It is tried once.
    assert_eq!(
        sim.push(RunEvent::UndoStarted(good)),
        Err(WorkflowError::AlreadyPutBack)
    );
    sim.push(RunEvent::UndoFinished { step: step.clone() })
        .unwrap();
    assert_eq!(sim.state().put_back(), [&step]);
    assert_eq!(sim.state().needs_fixing_by_hand(), [] as [&StepId; 0]);
    assert_eq!(
        sim.push(RunEvent::UndoFailed {
            step,
            reason: "Too late.".to_owned()
        }),
        Err(WorkflowError::AlreadyPutBack)
    );
    // Nothing else is written to a run that has ended.
    assert_eq!(
        sim.push(RunEvent::Stopped { by: Who::Me }),
        Err(WorkflowError::RunFinished)
    );
    // Putting back did not disturb how the run ended.
    assert_eq!(sim.state().outcome(), Some(&Outcome::Done));
}

#[test]
fn an_undo_that_fails_or_is_cut_off_needs_fixing_by_hand() {
    let finished = || {
        let mut sim = Sim::new(one_step("mail.move"));
        let planned = sim.run_step();
        sim.finish_step(&planned, Value::record([("moved", Value::YesNo(true))]));
        let undo = undo_of(&sim, &planned, "mail.move_back");
        sim.push(RunEvent::UndoStarted(undo)).unwrap();
        (sim, planned.step)
    };
    let (mut sim, step) = finished();
    sim.push(RunEvent::UndoFailed {
        step: step.clone(),
        reason: "The email is no longer there.".to_owned(),
    })
    .unwrap();
    assert_eq!(sim.state().needs_fixing_by_hand(), [&step]);
    assert_eq!(sim.state().put_back(), [] as [&StepId; 0]);
    assert_eq!(
        sim.state().undo_of(&step).unwrap().end,
        Some(UndoEnd::Failed {
            reason: "The email is no longer there.".to_owned()
        })
    );

    // The driver died in the middle of putting it back: nobody knows.
    let (mut sim, step) = finished();
    assert_eq!(sim.state().needs_fixing_by_hand(), [] as [&StepId; 0]);
    sim.crash();
    assert_eq!(sim.state().needs_fixing_by_hand(), [&step]);
    // And it is not tried a second time by itself.
    let planned = sim.state().attempts(&step)[0].planned.clone();
    assert_eq!(
        sim.push(RunEvent::UndoStarted(undo_of(
            &sim,
            &planned,
            "mail.move_back"
        ))),
        Err(WorkflowError::AlreadyPutBack)
    );
}

#[test]
fn only_what_may_have_happened_and_has_a_way_back_is_put_back() {
    // Known not to have happened: there is nothing to put back.
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    sim.fail_step(&planned);
    assert_eq!(
        sim.push(RunEvent::UndoStarted(undo_of(
            &sim,
            &planned,
            "mail.move_back"
        ))),
        Err(WorkflowError::NothingToPutBack)
    );
    // Nobody knows whether it happened: putting it back may be tried.
    let (mut sim, planned) = lost("mail.move");
    sim.push(RunEvent::UndoStarted(undo_of(
        &sim,
        &planned,
        "mail.move_back",
    )))
    .unwrap();
    // A sent message has no way back.
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.finish_step(&planned, empty());
    assert_eq!(
        sim.push(RunEvent::UndoStarted(undo_of(
            &sim,
            &planned,
            "message.unsend"
        ))),
        Err(WorkflowError::NothingToPutBack)
    );
    // A step that never ran has none either.
    let ghost = UndoStarted {
        step: StepId::from("ghost"),
        ..undo_of(&sim, &planned, "mail.move_back")
    };
    assert_eq!(
        sim.push(RunEvent::UndoStarted(ghost)),
        Err(WorkflowError::UnknownStep)
    );
}

#[test]
fn a_journal_with_a_gap_is_never_acted_on() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(800));
    sim.open_wait();
    let whole = sim.entries.clone();
    assert_eq!(load(&whole, 4).unwrap(), sim.state());

    // The entry that says the read finished has gone missing.
    let mut holed = whole.clone();
    holed.remove(2);
    let gap = WorkflowError::JournalGap {
        expected: 2,
        found: 3,
    };
    let state = fold(&holed);
    assert_eq!(state.damage(), Some(&gap));
    assert_eq!(state.position(), 2);
    assert_eq!(state.status(), RunStatus::Damaged);
    assert_eq!(
        next(&state, &sim.definition, Timestamp(sim.now)),
        Err(gap.clone())
    );
    assert_eq!(wake_at(&state, &sim.definition), None);
    assert_eq!(load(&holed, 3), Err(gap.clone()));
    // Nothing after the gap is taken in, even an entry with the right number.
    let mut after = state.clone();
    assert_eq!(after.apply(&whole[2]), Err(gap.clone()));
    assert_eq!(after, state);

    // The same line twice, or out of order, is damage as well.
    let mut doubled = whole.clone();
    doubled.insert(1, whole[1].clone());
    assert_eq!(
        fold(&doubled).damage(),
        Some(&WorkflowError::JournalGap {
            expected: 2,
            found: 1
        })
    );

    // A log that was cut short has no gap in it. The store's own count of
    // the run is what shows it.
    assert!(fold(&whole[..3]).damage().is_none());
    assert_eq!(
        load(&whole[..3], 4),
        Err(WorkflowError::JournalCutShort {
            recorded: 4,
            found: 3
        })
    );
    assert_eq!(
        gap.to_string(),
        "part of this run's history is missing: entry 2 should come next, and entry 3 was \
         found. Sovra does nothing more with this run"
    );
}

fn compare(left: Value, test: Comparison) -> Result<bool, String> {
    let mut definition = one_step("notify.show");
    definition.steps = vec![Step::If(IfStep {
        id: StepId::from("check"),
        left: Reference::new("earlier", ["it"]),
        test,
        then: Vec::new(),
        otherwise: Vec::new(),
    })];
    let mut state = RunState::default();
    state
        .results
        .insert(StepId::from("earlier"), Value::record([("it", left)]));
    let head = RunHead {
        run: RunId::from("run-1"),
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger: TriggerEventId::by_hand("press-1"),
        input: BTreeMap::new(),
        started_by: StartedBy::ByHand { by: Who::Me },
        started_at: Timestamp(0),
        actions: BTreeMap::new(),
    };
    let walk = Walk {
        state: &state,
        head: &head,
        definition: &definition,
        numbers: BTreeMap::new(),
        now: Timestamp(0),
        deadline: Timestamp(1),
    };
    let Step::If(step) = &definition.steps[0] else {
        panic!("expected an If");
    };
    walk.holds(step)
}

#[test]
fn the_fixed_comparisons_mean_what_they_say() {
    let fixed = |value: Value| Input::Value(value);
    let texts = |items: &[&str]| Value::List(items.iter().map(|item| Value::text(*item)).collect());
    let cases = [
        (
            Value::number(5),
            Comparison::Equals {
                value: fixed(Value::number(5)),
            },
            true,
        ),
        (
            Value::number(5),
            Comparison::Equals {
                value: fixed(Value::number(6)),
            },
            false,
        ),
        (
            Value::text("Paid"),
            Comparison::Equals {
                value: fixed(Value::text("paid")),
            },
            false,
        ),
        (
            Value::text("An Invoice"),
            Comparison::Contains {
                value: fixed(Value::text("invoice")),
            },
            true,
        ),
        (
            Value::text("A receipt"),
            Comparison::Contains {
                value: fixed(Value::text("invoice")),
            },
            false,
        ),
        (
            texts(&["a", "b"]),
            Comparison::Contains {
                value: fixed(Value::text("b")),
            },
            true,
        ),
        (
            texts(&["a", "b"]),
            Comparison::Contains {
                value: fixed(Value::text("B")),
            },
            false,
        ),
        (
            Value::number(501),
            Comparison::IsMoreThan {
                value: fixed(Value::number(500)),
            },
            true,
        ),
        (
            Value::number(500),
            Comparison::IsMoreThan {
                value: fixed(Value::number(500)),
            },
            false,
        ),
        (Value::text("  "), Comparison::IsEmpty, true),
        (Value::text("x"), Comparison::IsEmpty, false),
        (texts(&[]), Comparison::IsEmpty, true),
        (Value::number(0), Comparison::IsEmpty, false),
        (
            Value::text("b"),
            Comparison::IsOneOf {
                values: vec![Value::text("a"), Value::text("b")],
            },
            true,
        ),
        (
            Value::text("c"),
            Comparison::IsOneOf {
                values: vec![Value::text("a"), Value::text("b")],
            },
            false,
        ),
    ];
    for (left, test, expected) in cases {
        assert_eq!(
            compare(left.clone(), test.clone()),
            Ok(expected),
            "{left:?} {test:?}"
        );
    }
    assert_eq!(
        compare(
            Value::text("12"),
            Comparison::IsMoreThan {
                value: fixed(Value::number(5))
            }
        ),
        Err("This \"If\" compares two different kinds of thing.".to_owned())
    );
}

#[test]
fn a_step_key_comes_from_the_event_the_workflow_and_the_step() {
    let path = |ids: &[&str]| StepPath(ids.iter().map(|id| StepId::from(*id)).collect());
    let workflow = WorkflowId::from("invoices");
    let trigger = TriggerEventId::new("mail:msg-77");
    let key = repeat_key(&workflow, &trigger, &path(&["a", "b"]), 0);
    assert_eq!(key, repeat_key(&workflow, &trigger, &path(&["a", "b"]), 0));
    assert_ne!(
        key,
        repeat_key(
            &WorkflowId::from("receipts"),
            &trigger,
            &path(&["a", "b"]),
            0
        )
    );
    assert_ne!(
        key,
        repeat_key(
            &workflow,
            &TriggerEventId::new("mail:msg-78"),
            &path(&["a", "b"]),
            0
        )
    );
    assert_ne!(key, repeat_key(&workflow, &trigger, &path(&["a", "c"]), 0));
    assert_ne!(key, repeat_key(&workflow, &trigger, &path(&["ab"]), 0));
    assert_ne!(key, repeat_key(&workflow, &trigger, &path(&["a", "b"]), 1));
    // Where one name ends and the next begins is part of the key.
    assert_ne!(
        repeat_key(&workflow, &trigger, &path(&["ab", "c"]), 0),
        repeat_key(&workflow, &trigger, &path(&["a", "bc"]), 0)
    );
    assert_ne!(
        repeat_key(
            &WorkflowId::from("ab"),
            &TriggerEventId::new("c"),
            &path(&["x"]),
            0
        ),
        repeat_key(
            &WorkflowId::from("a"),
            &TriggerEventId::new("bc"),
            &path(&["x"]),
            0
        )
    );
    // Putting a step back is another action than doing it.
    assert_ne!(key, undo_key(&workflow, &trigger, &path(&["a", "b"])));
    assert_eq!(key.to_string().len(), 64);
    assert_eq!(TriggerEventId::by_hand("p1").as_str(), "hand:p1");
    assert_eq!(
        TriggerEventId::at_a_time(Timestamp(1_800_000)).as_str(),
        "slot:1800000"
    );
}

#[test]
fn the_same_event_delivered_twice_carries_the_same_keys() {
    let keys = |run: &str, trigger: &str| {
        let mut sim = Sim::started(invoices(), run, TriggerEventId::new(trigger));
        assert_eq!(
            sim.state().trigger(),
            Some(&TriggerEventId::new(trigger)),
            "the run records the event that started it"
        );
        let read = sim.run_step();
        sim.finish_step(&read, invoice(120));
        let tell = sim.run_step();
        sim.finish_step(&tell, empty());
        let file = sim.run_step();
        [read.key, tell.key, file.key]
    };
    // Two runs that should never both exist still act once at a service
    // that honours keys.
    assert_eq!(keys("run-a", "mail:msg-77"), keys("run-b", "mail:msg-77"));
    // Another event is another set of actions.
    let other = keys("run-a", "mail:msg-78");
    for (first, second) in keys("run-a", "mail:msg-77").iter().zip(&other) {
        assert_ne!(first, second);
    }
    // Every step of one run has its own key.
    assert_eq!(other.iter().collect::<BTreeSet<_>>().len(), 3);
}

#[test]
fn a_second_run_skips_queues_or_is_kept_for_the_person() {
    let limits = |overlap: Overlap| Limits {
        overlap,
        queue_at_most: 2,
        runs_per_day: 5,
        ..Limits::starter()
    };
    let load = |in_progress: u32, queued: u32, started_today: u32| StartLoad {
        in_progress,
        queued,
        started_today,
    };
    for overlap in [Overlap::Skip, Overlap::Queue] {
        assert_eq!(
            may_start(&limits(overlap), StartLoad::default()),
            StartDecision::Start
        );
        assert_eq!(
            may_start(&limits(overlap), load(0, 0, 4)),
            StartDecision::Start
        );
        // The day's limit comes first, whatever else is true.
        assert_eq!(
            may_start(&limits(overlap), load(0, 0, 5)),
            StartDecision::NotRun {
                why: NotRunReason::DailyLimit
            }
        );
    }
    assert_eq!(
        may_start(&limits(Overlap::Skip), load(1, 0, 1)),
        StartDecision::Skip
    );
    assert_eq!(
        may_start(&limits(Overlap::Queue), load(1, 1, 1)),
        StartDecision::Queue
    );
    // A full queue never drops a run silently.
    assert_eq!(
        may_start(&limits(Overlap::Queue), load(3, 2, 1)),
        StartDecision::NotRun {
            why: NotRunReason::QueueFull
        }
    );
    assert_eq!(
        NotRunReason::DailyLimit.words(),
        "This workflow has reached its limit on runs for today."
    );
    assert_eq!(
        NotRunReason::QueueFull.words(),
        "Too many runs of this workflow are already waiting their turn."
    );
}

#[test]
fn a_question_has_one_line_for_a_store_to_keep_it_under() {
    let step = StepId::from("ask");
    assert_eq!(WaitId::question(&step, 2).key(), "ask/ask/2");
    assert_eq!(WaitId::trouble(&step, 1).key(), "ask/trouble/1");
    assert_eq!(Choice::TryAgain.label(), "Try again from here");
    assert_eq!(Choice::CarryOn.label(), "It did happen: carry on");
    assert_eq!(Choice::LeaveIt.label(), "Leave it");
}

/// A small fixed-sequence generator, so a failing case can be run again.
struct Dice(u64);

impl Dice {
    fn seeded(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    /// A place in a list of `len` items.
    fn pick(&mut self, len: usize) -> usize {
        usize::try_from(self.roll(u64::try_from(len).unwrap())).unwrap()
    }
}

fn sample(shape: &Shape, dice: &mut Dice) -> Value {
    match shape {
        Shape::Text => Value::text(["Acme", "invoice", ""][dice.pick(3)]),
        Shape::Number => Value::number(i64::try_from(dice.roll(1_000)).unwrap()),
        Shape::YesNo => Value::YesNo(dice.roll(2) == 0),
        Shape::List(of) => Value::List((0..dice.roll(3)).map(|_| sample(of, dice)).collect()),
        Shape::Record(fields) => Value::Record(
            fields
                .iter()
                .map(|(name, shape)| (name.clone(), sample(shape, dice)))
                .collect(),
        ),
    }
}

/// What the action of `planned` might give back.
fn output(planned: &StepPlanned, dice: &mut Dice) -> Value {
    catalogue()
        .get(&planned.action)
        .map_or_else(empty, |spec| sample(&spec.output_shape(), dice))
}

fn any_answer(wait: &WaitOpened, dice: &mut Dice) -> Answer {
    match &wait.asked {
        Asked::Question { answer, .. } => match (answer, dice.roll(4)) {
            (_, 0) => Answer::No,
            (AskKind::Approval, _) => Answer::Yes,
            (AskKind::Choice { options }, _) => Answer::Choice {
                option: options[dice.pick(options.len())].clone(),
            },
            (AskKind::Form { fields }, _) => Answer::Form {
                values: fields
                    .iter()
                    .map(|field| (field.name.clone(), sample(&field.kind.shape(), dice)))
                    .collect(),
            },
        },
        Asked::CannotTell { choices, .. } | Asked::Failed { choices, .. } => Answer::Decision {
            choice: choices[dice.pick(choices.len())],
        },
    }
}

/// An answer that lets the run go on: yes, the first choice, try again.
fn helpful_answer(wait: &WaitOpened, dice: &mut Dice) -> Answer {
    match &wait.asked {
        Asked::Question { answer, .. } => match answer {
            AskKind::Approval => Answer::Yes,
            AskKind::Choice { options } => Answer::Choice {
                option: options[0].clone(),
            },
            AskKind::Form { fields } => Answer::Form {
                values: fields
                    .iter()
                    .map(|field| (field.name.clone(), sample(&field.kind.shape(), dice)))
                    .collect(),
            },
        },
        Asked::CannotTell { choices, .. } | Asked::Failed { choices, .. } => {
            Answer::Decision { choice: choices[0] }
        }
    }
}

/// What every step [`next`] asks for must be true of, whoever is driving:
/// a step that has its result is never started again, and a step that is not
/// safe to repeat is never started again unless a person said so.
fn assert_may_run(state: &RunState, planned: &StepPlanned, context: &str) {
    let earlier = state.attempts(&planned.step);
    assert!(
        earlier
            .iter()
            .all(|attempt| !matches!(attempt.outcome, Some(AttemptOutcome::Finished { .. }))),
        "{context}: a finished step was asked for again"
    );
    if let Some(last) = earlier.last()
        && !last.planned.class.may_repeat()
    {
        assert_eq!(
            state.decision_on(&planned.step, last.planned.attempt),
            Some(Choice::TryAgain),
            "{context}: a step that is not safe to repeat ran again unasked"
        );
    }
}

/// Runs `definition` to its end with a driver that crashes, loses answers,
/// writes nonsense and lets time pass, as the dice say. Every effect
/// [`next`] asks for must be one the fold accepts.
fn random_run(definition: &Definition, seed: u64) -> Vec<JournalEntry> {
    let mut dice = Dice::seeded(seed);
    let mut sim = Sim::new(definition.clone());
    for round in 0..400 {
        let state = sim.state();
        if !state.is_in_progress() {
            break;
        }
        // Past a point, stop being difficult so every run ends.
        let calm = round > 250;
        // Nonsense a real journal could pick up: none of it may count.
        if !calm && dice.roll(6) == 0 {
            let copy = sim.entries[dice.pick(sim.entries.len())].clone();
            let junk = match dice.roll(3) {
                0 => JournalEntry {
                    owner: sim.owner - 1,
                    ..sim.entry(copy.event)
                },
                1 => sim.entry(copy.event),
                _ => sim.entry(RunEvent::TimerFired {
                    step: StepId::from("nowhere"),
                }),
            };
            let before = fold(&sim.entries);
            sim.entries.push(junk);
            let mut after = fold(&sim.entries);
            // A replayed entry can only ever be refused.
            assert_eq!(
                after.rejected.len(),
                before.rejected.len() + 1,
                "seed {seed}"
            );
            after.rejected.pop();
            after.position -= 1;
            assert_eq!(after, before, "seed {seed}");
            continue;
        }
        let effects = sim.next();
        if effects.is_empty() {
            let waits: Vec<WaitOpened> = state.open_waits().into_iter().cloned().collect();
            match (waits.first(), dice.roll(if calm { 2 } else { 5 })) {
                (Some(wait), 0 | 1) => {
                    let answer = any_answer(wait, &mut dice);
                    let by = wait.who[0].clone();
                    sim.answer(wait, by, answer).unwrap();
                }
                (_, 2) => sim.crash(),
                (_, 3) => {
                    sim.push(RunEvent::Stopped { by: Who::Me }).unwrap();
                }
                _ => {
                    // Sleep until something is due, as a driver would.
                    let wake = wake_at(&state, definition);
                    sim.now = wake.map_or(sim.now + HOUR, |at| at.0.max(sim.now + 1));
                }
            }
            continue;
        }
        for effect in effects {
            // What `next` asks for always fits the journal.
            sim.push(effect.event())
                .unwrap_or_else(|why| panic!("seed {seed}: {effect:?} refused: {why}"));
            let Effect::RunStep { planned } = effect else {
                continue;
            };
            assert_may_run(&state, &planned, &format!("seed {seed}"));
            match dice.roll(if calm { 1 } else { 8 }) {
                0..=3 => {
                    let result = output(&planned, &mut dice);
                    sim.finish_step(&planned, result);
                }
                4 => sim.fail_step(&planned),
                5 => sim.lose_step(&planned),
                6 => sim.crash(),
                _ => sim
                    .push(RunEvent::RefusedByGate {
                        step: planned.step.clone(),
                        attempt: planned.attempt,
                        reason: "Not allowed.".to_owned(),
                    })
                    .unwrap(),
            }
        }
    }
    assert!(
        !sim.state().is_in_progress(),
        "seed {seed}: the run never ended"
    );
    sim.entries
}

/// A driver that never fails: it does what [`next`] says, answers every
/// question helpfully and lets time pass, until the run ends. `seen` is told
/// of every step it is asked to start.
fn carry_on(sim: &mut Sim, dice: &mut Dice, mut seen: impl FnMut(&RunState, &StepPlanned)) {
    for _ in 0..300 {
        let state = sim.state();
        if !state.is_in_progress() {
            return;
        }
        let effects = sim.next();
        if effects.is_empty() {
            let open = state.open_waits().first().map(|wait| (*wait).clone());
            if let Some(wait) = open {
                let answer = helpful_answer(&wait, dice);
                let by = wait.who[0].clone();
                sim.answer(&wait, by, answer).unwrap();
            } else {
                let wake = wake_at(&state, &sim.definition);
                sim.now = wake.map_or(sim.now + HOUR, |at| at.0.max(sim.now + 1));
            }
            continue;
        }
        for effect in effects {
            sim.push(effect.event())
                .unwrap_or_else(|why| panic!("{effect:?} refused: {why}"));
            if let Effect::RunStep { planned } = effect {
                seen(&state, &planned);
                let result = output(&planned, dice);
                sim.finish_step(&planned, result);
            }
        }
    }
    panic!("the run never ended");
}

/// The invoice workflow, started by hand, with a message or an undeclared
/// action behind a question, and a look-up after it: every class in one run.
fn mixed() -> Definition {
    let mut definition = invoices();
    definition.when = When::ByHand;
    definition.limits = Limits {
        max_steps: 60,
        ..definition.limits
    };
    definition.limits.budgets.sends_per_run = 30;
    let named = |mut step: Step, id: &str| {
        match &mut step {
            Step::Do(inner) => inner.id = StepId::from(id),
            Step::AskMeFirst(inner) => inner.id = StepId::from(id),
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => panic!("not a step to rename"),
        }
        step
    };
    definition.steps.push(Step::If(IfStep {
        id: StepId::from("pick"),
        left: Reference::new("read", ["total"]),
        test: Comparison::IsMoreThan {
            value: Input::Value(Value::number(100)),
        },
        then: vec![approval("go1"), named(only_step("message.send"), "send")],
        otherwise: vec![approval("go2"), named(only_step("mystery.tool"), "odd")],
    }));
    definition
        .steps
        .push(named(only_step("weather.today"), "look"));
    definition
}

#[test]
fn folding_is_deterministic_and_any_prefix_can_be_carried_on() {
    let mut outcomes = std::collections::HashSet::new();
    for definition in [invoices(), morning(), mixed()] {
        for seed in 0..120 {
            let entries = random_run(&definition, seed);
            let whole = fold(&entries);
            // The same journal always adds up to the same state.
            assert_eq!(fold(&entries), whole);
            assert_eq!(whole.position(), u64::try_from(entries.len()).unwrap());
            assert!(whole.damage().is_none());
            assert_eq!(load(&entries, whole.position()).unwrap(), whole);
            // Stopping anywhere and carrying on gives that state too.
            for cut in 0..=entries.len() {
                let mut state = fold(&entries[..cut]);
                for entry in &entries[cut..] {
                    let _refused = state.apply(entry);
                }
                assert_eq!(state, whole, "seed {seed}, cut {cut}");
            }
            // A finished run asks for nothing more, whenever it is asked.
            assert_eq!(
                next(&whole, &definition, Timestamp(i64::MAX)),
                Ok(Vec::new())
            );
            assert_eq!(wake_at(&whole, &definition), None);
            outcomes.insert(std::mem::discriminant(whole.outcome().unwrap()));
        }
    }
    // The dice really did reach many different endings.
    assert!(
        outcomes.len() >= 6,
        "only {} kinds of ending",
        outcomes.len()
    );
}

#[test]
fn replaying_a_journal_never_asks_for_a_finished_step_again() {
    for definition in [invoices(), morning(), mixed()] {
        for seed in 0..40 {
            let entries = random_run(&definition, seed);
            // Read the journal back one entry at a time, as a restart at any
            // moment would, and ask what to do.
            let mut state = RunState::default();
            for (read, entry) in entries.iter().enumerate() {
                let _refused = state.apply(entry);
                let effects = next(&state, &definition, entry.at).unwrap();
                for effect in &effects {
                    let Effect::RunStep { planned } = effect else {
                        continue;
                    };
                    assert_may_run(&state, planned, &format!("seed {seed}, read {read}"));
                    assert_eq!(state.result_of(&planned.step), None);
                }
                // Asking twice changes nothing: `next` only reads.
                assert_eq!(next(&state, &definition, entry.at).unwrap(), effects);
            }
        }
    }
}

#[test]
fn a_run_recovers_from_a_crash_at_every_journal_position() {
    let mut recovered = 0;
    for definition in [invoices(), morning(), mixed()] {
        for seed in 0..40 {
            let entries = random_run(&definition, seed);
            for cut in 1..=entries.len() {
                let before = fold(&entries[..cut]);
                let finished: BTreeSet<StepId> = before
                    .steps
                    .iter()
                    .filter(|(_, attempts)| {
                        attempts.iter().any(|attempt| {
                            matches!(attempt.outcome, Some(AttemptOutcome::Finished { .. }))
                        })
                    })
                    .map(|(step, _)| step.clone())
                    .collect();
                // Sovra dies right after this entry reached the disk, and a
                // new driver takes the run over from its journal alone.
                let mut sim = Sim {
                    definition: definition.clone(),
                    entries: entries[..cut].to_vec(),
                    owner: before.owner(),
                    now: entries[..cut].iter().map(|entry| entry.at.0).max().unwrap(),
                };
                sim.crash();
                let context = format!("seed {seed}, cut {cut}");
                let mut dice = Dice::seeded(seed + 1_000);
                carry_on(&mut sim, &mut dice, |state, planned| {
                    assert!(
                        !finished.contains(&planned.step),
                        "{context}: {} ran again after it had finished",
                        planned.step
                    );
                    assert_may_run(state, planned, &context);
                });
                let after = sim.state();
                assert!(!after.is_in_progress(), "{context}");
                assert!(after.damage().is_none(), "{context}");
                // The new driver never wrote an entry the journal refused.
                assert_eq!(after.rejected().len(), before.rejected().len(), "{context}");
                // What had finished before the crash kept its result.
                for step in &finished {
                    assert_eq!(after.result_of(step), before.result_of(step), "{context}");
                }
                recovered += 1;
            }
        }
    }
    assert!(recovered > 1_000, "only {recovered} recoveries tried");
}

#[test]
fn a_journal_survives_being_saved_and_read_back() {
    for seed in 0..40 {
        let entries = random_run(&mixed(), seed);
        let text = serde_json::to_string(&entries).unwrap();
        let back: Vec<JournalEntry> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, entries);
        assert_eq!(fold(&back), fold(&entries));
    }
}

#[test]
fn every_kind_of_entry_has_a_name_in_the_saved_journal() {
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    let step = planned.step.clone();
    let wait = WaitId::question(&step, 1);
    let events = [
        (sim.entries[0].event.clone(), "started"),
        (RunEvent::Resumed, "resumed"),
        (RunEvent::StepPlanned(planned.clone()), "step_planned"),
        (
            RunEvent::StepFinished {
                step: step.clone(),
                attempt: 1,
                result: empty(),
            },
            "step_finished",
        ),
        (
            RunEvent::StepFailed {
                step: step.clone(),
                attempt: 1,
                reason: String::new(),
            },
            "step_failed",
        ),
        (
            RunEvent::OutcomeUnknown {
                step: step.clone(),
                attempt: 1,
                reason: String::new(),
            },
            "outcome_unknown",
        ),
        (
            RunEvent::RefusedByGate {
                step: step.clone(),
                attempt: 1,
                reason: String::new(),
            },
            "refused_by_gate",
        ),
        (
            RunEvent::WaitOpened(WaitOpened::new(
                wait.clone(),
                Asked::Question {
                    text: "Go ahead?".to_owned(),
                    answer: AskKind::Approval,
                },
                vec![Who::Me],
                Some(Expiry {
                    at: Timestamp(5),
                    then: WhenExpired::Refuse,
                }),
            )),
            "wait_opened",
        ),
        (
            RunEvent::WaitAnswered {
                wait: wait.clone(),
                by: Who::Me,
                answer: Answer::Yes,
                content: ContentHash::of(b"shown"),
            },
            "wait_answered",
        ),
        (RunEvent::WaitExpired { wait }, "wait_expired"),
        (
            RunEvent::TimerSet(TimerSet {
                step: step.clone(),
                due_at: Timestamp(5),
                cut_short: false,
            }),
            "timer_set",
        ),
        (RunEvent::TimerFired { step: step.clone() }, "timer_fired"),
        (
            RunEvent::UndoStarted(undo_of(&sim, &planned, "mail.move_back")),
            "undo_started",
        ),
        (
            RunEvent::UndoFinished { step: step.clone() },
            "undo_finished",
        ),
        (
            RunEvent::UndoFailed {
                step,
                reason: String::new(),
            },
            "undo_failed",
        ),
        (
            RunEvent::LimitReached {
                limit: LimitHit::Steps,
            },
            "limit_reached",
        ),
        (RunEvent::Stopped { by: Who::Me }, "stopped"),
        (
            RunEvent::Finished {
                outcome: Outcome::Done,
            },
            "finished",
        ),
    ];
    let mut names = BTreeSet::new();
    for (event, name) in events {
        let saved = serde_json::to_value(&event).unwrap();
        let written = match &saved {
            serde_json::Value::String(only) => only.clone(),
            other => other.as_object().unwrap().keys().next().unwrap().clone(),
        };
        assert_eq!(written, name);
        assert_eq!(serde_json::from_value::<RunEvent>(saved).unwrap(), event);
        names.insert(written);
    }
    assert_eq!(names.len(), 18);
    // The plan of a step is written with what it will do, its way back and
    // its key, before the action is called.
    let saved = serde_json::to_value(RunEvent::StepPlanned(planned)).unwrap();
    for part in [
        "action",
        "inputs",
        "class",
        "undo",
        "key",
        "leaves_computer",
    ] {
        assert!(saved["step_planned"].get(part).is_some(), "{part}");
    }
}

#[test]
fn a_question_records_what_happens_when_nobody_answers() {
    let then = |on_expiry: OnExpiry| {
        let mut sim = Sim::new(ask(on_expiry));
        sim.open_wait().expiry.unwrap().then
    };
    assert_eq!(then(OnExpiry::Refuse), WhenExpired::Refuse);
    assert_eq!(then(OnExpiry::Skip), WhenExpired::CarryOn);

    let mut sim = Sim::new(ask(OnExpiry::AskSomeoneElse {
        who: vec![Who::Person {
            name: "Sam".to_owned(),
        }],
        expires_after_ms: 120_000,
    }));
    let first = sim.open_wait();
    assert_eq!(first.expiry.unwrap().then, WhenExpired::AskSomeoneElse);
    sim.now = first.expires_at().unwrap().0;
    sim.act();
    // The question passed on is the last one: after it, silence is a no.
    let second = sim.open_wait();
    assert_eq!(second.expiry.unwrap().then, WhenExpired::Refuse);
    // What happens then is part of what an answer is bound to.
    let changed = WaitOpened::new(
        second.wait.clone(),
        second.asked.clone(),
        second.who.clone(),
        Some(Expiry {
            at: second.expires_at().unwrap(),
            then: WhenExpired::CarryOn,
        }),
    );
    assert_ne!(changed.content, second.content);

    // A question about a step that went wrong never runs out of time.
    let (mut sim, _) = lost("mail.move");
    let Effect::OpenWait { wait } = sim.next().remove(0) else {
        panic!("expected a question");
    };
    assert_eq!(wait.expiry, None);
    let timed = WaitOpened::new(
        wait.wait,
        wait.asked,
        wait.who,
        Some(Expiry {
            at: Timestamp(sim.now + 5),
            then: WhenExpired::Refuse,
        }),
    );
    assert_eq!(
        sim.push(RunEvent::WaitOpened(timed)),
        Err(WorkflowError::OutOfTurn)
    );
    // And a question a workflow asks always does.
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    let Effect::OpenWait { wait } = sim.next().remove(0) else {
        panic!("expected a question");
    };
    let endless = WaitOpened::new(wait.wait, wait.asked, wait.who, None);
    assert_eq!(
        sim.push(RunEvent::WaitOpened(endless)),
        Err(WorkflowError::OutOfTurn)
    );
}
