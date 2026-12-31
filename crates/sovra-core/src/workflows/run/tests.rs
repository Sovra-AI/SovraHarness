use std::cell::RefCell;
use std::collections::BTreeSet;

use super::*;
use crate::workflows::definition::{
    FieldKind, FormField, MAX_READ_DEPTH, MAX_RESULT_DEPTH, MAX_STEP_NAME_CHARS, MAX_STEPS, Shape,
    When,
};
use crate::workflows::effects::{InputSpec, UndoSource};
use crate::workflows::testing::{
    approval, asked_first, catalogue, invoices, morning_with_a_yes, one_step, only_step,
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
    /// How many entries have been taken in, and the state they add up to.
    /// The journal here only ever grows, so each entry is folded once, as a
    /// driver that keeps its state does. Folding from nothing is tested on
    /// its own below.
    folded: RefCell<(usize, RunState)>,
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
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
        .unwrap();
        let mut sim = Self {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: 1_000,
            folded: RefCell::default(),
        };
        sim.push(started).unwrap();
        sim
    }

    fn state(&self) -> RunState {
        let mut folded = self.folded.borrow_mut();
        let (taken_in, state) = &mut *folded;
        for entry in &self.entries[*taken_in..] {
            // A refused entry is recorded in the state, as in `fold`.
            let _refused = state.apply(entry);
        }
        *taken_in = self.entries.len();
        state.clone()
    }

    /// `event` as the next line of the journal.
    fn entry(&self, event: RunEvent) -> JournalEntry {
        self.state().entry(self.owner, Timestamp(self.now), event)
    }

    /// Appends `event` whether or not it fits, and says whether it did.
    fn push(&mut self, event: RunEvent) -> Result<(), WorkflowError> {
        let entry = self.entry(event);
        let fits = self.state().check(&entry);
        self.entries.push(entry);
        fits
    }

    /// What is next. Every test that asks this also says that asking with the
    /// version's identity worked out beforehand, as a driver does, gives the
    /// very same.
    fn next(&self) -> Vec<Effect> {
        let (state, now) = (self.state(), Timestamp(self.now));
        let effects = next(&state, &self.definition, now);
        let version = KnownVersion::of(Arc::new(self.definition.clone()));
        assert_eq!(next_in(&state, &version, now), effects);
        effects.unwrap()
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
            occurrence: Occurrence::default(),
            attempt: planned.attempt,
            result,
        })
        .unwrap();
    }

    /// The action answered: nothing was done.
    fn fail_step(&mut self, planned: &StepPlanned) {
        self.push(RunEvent::StepFailed {
            step: planned.step.clone(),
            occurrence: Occurrence::default(),
            attempt: planned.attempt,
            reason: "The service said no.".to_owned(),
        })
        .unwrap();
    }

    /// No answer came back from the action.
    fn lose_step(&mut self, planned: &StepPlanned) {
        self.push(RunEvent::OutcomeUnknown {
            step: planned.step.clone(),
            occurrence: Occurrence::default(),
            attempt: planned.attempt,
            reason: "No answer came back.".to_owned(),
        })
        .unwrap();
    }

    fn answer(&mut self, wait: &WaitOpened, by: Who, answer: Answer) -> Result<(), WorkflowError> {
        self.push(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by,
            from: ActedFrom::ThisComputer,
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

/// The key of a step that sits in no repeat.
fn step_key(
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    fresh_starts: u32,
) -> RepeatKey {
    repeat_key(
        workflow,
        trigger,
        path,
        &Occurrence::default(),
        fresh_starts,
    )
}

/// The undo key of a step that sits in no repeat.
fn back_key(workflow: &WorkflowId, trigger: &TriggerEventId, path: &StepPath) -> RepeatKey {
    undo_key(workflow, trigger, path, &Occurrence::default())
}

/// Where a store's own record would say this journal ends.
fn head(entries: &[JournalEntry]) -> JournalHead {
    JournalHead {
        count: u64::try_from(entries.len()).unwrap(),
        last: entries.last().map(JournalEntry::hash),
    }
}

/// A question as the run in `sim` would ask it.
fn opened(
    sim: &Sim,
    wait: WaitId,
    asked: Asked,
    who: Vec<Who>,
    expiry: Option<Expiry>,
    covers: Option<Covered>,
) -> WaitOpened {
    let state = sim.state();
    WaitOpened::new(
        state.run_id().unwrap(),
        state.definition_hash().unwrap(),
        wait,
        asked,
        who,
        expiry,
        covers,
    )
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
            by: Who::Me,
            from: ActedFrom::ThisComputer,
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
            occurrence: Occurrence::default(),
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
            reason: "Sovra tried 3 times. No answer came back.".to_owned(),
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
            why: Lost::CutOff,
            choices: vec![Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt],
        }
    );
    assert_eq!(
        wait.asked.words(),
        "Sovra cannot tell whether this happened. It was started, and Sovra stopped before \
         it heard back. Trying again may do it twice."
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
    // A second "nobody knows" adds nothing, and does not slip in beside the
    // question. (The truth, when a driver learns it, does: see
    // `a_driver_that_learns_a_step_did_happen_settles_the_question`.)
    assert_eq!(
        sim.push(RunEvent::unknown(&planned, "Still no word.")),
        Err(WorkflowError::WaitingForPerson)
    );

    sim.decide(&wait, Choice::TryAgain);
    assert_eq!(sim.state().cannot_tell(), [] as [&StepId; 0]);
    // The run's time ran out while it was parked, and it says so now.
    assert_eq!(sim.outcome(), hit(LimitHit::RunTime));
}

/// A person decides on the question, so why nobody knows stands there and not
/// only beside the step.
#[test]
fn a_question_about_a_lost_step_says_why_nobody_knows() {
    let not_the_file = "What is called \"film.bin\" in \"Invoice 17\" is not the file Sovra was \
                        copying";
    for (said, reads) in [
        (format!("{not_the_file}."), format!("{not_the_file}.")),
        // Whoever gave the reason did not end it.
        (format!(" {not_the_file} "), format!("{not_the_file}.")),
        // Nobody gave one.
        (
            "  ".to_owned(),
            "It was started, and no answer came back.".to_owned(),
        ),
    ] {
        let mut sim = at_step("mail.move");
        let planned = sim.run_step();
        sim.push(RunEvent::unknown(&planned, said)).unwrap();
        let wait = sim.open_wait();
        assert_eq!(
            wait.asked.words(),
            format!(
                "Sovra cannot tell whether this happened. {reads} Trying again may do it twice."
            )
        );
        // The same choices as ever.
        sim.decide(&wait, Choice::CarryOn);
        assert_eq!(sim.outcome(), Outcome::Done);
    }
}

/// A Sovra before this one wrote only that no answer came, or that it was
/// stopped. Its question is read, says what it said, and is answered.
#[test]
fn a_question_an_earlier_sovra_asked_without_the_reason_is_still_answered() {
    for (why, reads) in [
        ("no_answer", "It was started, and no answer came back."),
        (
            "cut_off",
            "It was started, and Sovra stopped before it heard back.",
        ),
    ] {
        let asked: Asked = serde_json::from_value(serde_json::json!({
            "cannot_tell": {
                "action": "mail.move",
                "why": why,
                "choices": ["try_again", "carry_on", "leave_it"],
            }
        }))
        .unwrap();
        assert_eq!(
            asked.words(),
            format!(
                "Sovra cannot tell whether this happened. {reads} Trying again may do it twice."
            )
        );
        let mut sim = at_step("mail.move");
        let planned = sim.run_step();
        if why == "no_answer" {
            sim.lose_step(&planned);
        } else {
            sim.crash();
        }
        let state = sim.state();
        let wait = WaitOpened::new(
            state.run_id().unwrap(),
            state.definition_hash().unwrap(),
            WaitId::trouble(&planned.step, planned.attempt),
            asked,
            vec![Who::Me],
            None,
            Some(Covered::of(&planned)),
        );
        sim.push(RunEvent::WaitOpened(wait.clone())).unwrap();
        sim.crash();
        assert_eq!(sim.next(), []);
        assert_eq!(sim.state().open_waits(), [&wait]);
        sim.decide(&wait, Choice::TryAgain);
        assert_eq!(sim.run_step().attempt, 2);
    }
}

#[test]
fn a_step_that_is_tried_only_once_is_not_said_to_be_tried_1_times() {
    let mut definition = one_step("weather.today");
    definition.limits.tries_per_step = 1;
    let mut sim = Sim::new(definition.clone());
    let planned = sim.run_step();
    sim.lose_step(&planned);
    assert_eq!(
        sim.open_wait().asked.words(),
        "This step did not work. Sovra tried once. No answer came back."
    );
    let mut sim = Sim::new(definition);
    sim.run_step();
    sim.crash();
    assert_eq!(
        sim.open_wait().asked.words(),
        "This step did not work. Sovra tried once and was stopped before it heard back."
    );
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
            why: Lost::CutOff,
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
    // Until its time is up there is nothing to do but wait for it.
    sim.now = planned.deadline.0 - 1;
    assert_eq!(sim.next(), []);
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(planned.deadline)
    );
    // After that the driver is told to stop waiting, however late it is, and
    // nothing else is started.
    sim.now += 10 * DAY;
    assert_eq!(
        sim.next(),
        [Effect::GiveUpWaiting {
            step: planned.step.clone(),
            occurrence: Occurrence::default(),
            attempt: 1,
        }]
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
        [
            (
                TimerRef::Wait {
                    wait: wait.wait.clone()
                },
                expires
            ),
            (TimerRef::RunTime, Timestamp(1_000 + HOUR)),
        ]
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
        folded: RefCell::default(),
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
    let other = opened(
        &sim,
        wait.wait.clone(),
        Asked::Question {
            text: "Send everything to everyone?".to_owned(),
            answer: AskKind::Approval,
        },
        wait.who.clone(),
        wait.expiry,
        wait.covers.clone(),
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
        run: sim.entries[0].run.clone(),
        prev: before.journal_head().last,
        seq: before.position(),
        owner: 1,
        at: Timestamp(sim.now),
        event: RunEvent::StepFinished {
            step: planned.step.clone(),
            occurrence: Occurrence::default(),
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
    // Neither is another version taken up when its identity was worked out
    // beforehand.
    let other = KnownVersion::of(Arc::new(edited.clone()));
    assert_eq!(
        next_in(&state, &other, Timestamp(sim.now)),
        next(&state, &edited, Timestamp(sim.now))
    );
    // A note is not another version: the run carries on.
    let mut noted = sim.definition.clone();
    noted
        .editor
        .notes
        .insert(StepId::from("read"), "Ask Sam".to_owned());
    assert_eq!(
        next(&state, &noted, Timestamp(sim.now)),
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
                held: None,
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
                why: StopReason::ByPerson {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer
                }
            }
        }),
        Err(WorkflowError::OutOfTurn)
    );
    let planned = sim.run_step();
    sim.finish_step(&planned, empty());
    assert_eq!(sim.outcome(), Outcome::Done);
    assert_eq!(
        sim.push(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer
        }),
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
        run: RunId::from("run-1"),
        prev: None,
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
    let mut sim = Sim::new(morning_with_a_yes());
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
                occurrence: Occurrence::default(),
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
        [
            (
                TimerRef::Step {
                    step: StepId::from("pause"),
                    occurrence: Occurrence::default(),
                },
                due
            ),
            (TimerRef::RunTime, Timestamp(1_000 + 6 * HOUR)),
        ]
    );
    assert_eq!(sim.next(), []);
    // Saying the time has come before it has is refused.
    assert_eq!(
        sim.push(RunEvent::TimerFired {
            step: StepId::from("pause"),
            occurrence: Occurrence::default(),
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
    let mut sim = Sim::new(morning_with_a_yes());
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
    // The choice says what to send. Sending it still takes a yes, and the
    // question shows the message as it will go.
    let go = sim.open_wait();
    let covers = go
        .covers
        .clone()
        .expect("the question stands before a step");
    assert_eq!(covers.step, StepId::from("send"));
    assert_eq!(covers.inputs["text"], Value::text("Stay in"));
    assert_eq!(covers.inputs["to"], Value::text("Family"));
    assert_eq!(covers.class, EffectClass::Final);
    sim.answer(&go, Who::Me, Answer::Yes).unwrap();
    let send = sim.run_step();
    assert_eq!(send.approved_by, Some(go.wait.clone()));
    assert_eq!(Covered::of(&send), covers);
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
                occurrence: Occurrence::default(),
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
    sim.now = 90_999;
    // Its action is still running, so the run waits to hear how it ended.
    assert_eq!(sim.next(), []);
    sim.now = 91_000;
    // Its time is up: the driver stops waiting and writes that down.
    assert_eq!(
        sim.act(),
        [Effect::GiveUpWaiting {
            step: second.step,
            occurrence: Occurrence::default(),
            attempt: 2,
        }]
    );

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

    // One thing may leave this computer, and a look-up on another computer
    // counts as much as a message does.
    let mut look = only_step("weather.today");
    let Step::Do(step) = &mut look else {
        panic!("expected a Do step");
    };
    step.id = StepId::from("look");
    let mut definition = asked_first("message.send");
    definition.steps.insert(0, look);
    definition.limits.budgets.sends_per_run = 1;
    let mut sim = Sim::new(definition.clone());
    let looked = sim.run_step();
    sim.finish_step(&looked, empty());
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(sim.outcome(), hit(LimitHit::Sends));
    assert_eq!(
        LimitHit::Sends.words(),
        "It reached its limit on how many times it may send something out or look something \
         up on another computer."
    );
    // With nothing allowed out, a workflow that sends never starts.
    definition.limits.budgets.sends_per_run = 0;
    assert!(!check(&definition, &catalogue()).is_ready());
}

#[test]
fn a_person_can_stop_a_run() {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    // While it waits for an answer.
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    sim.open_wait();
    sim.push(RunEvent::Stopped {
        by: sam.clone(),
        from: ActedFrom::ThisComputer,
    })
    .unwrap();
    let why = StopReason::ByPerson {
        by: sam,
        from: ActedFrom::ThisComputer,
    };
    assert_eq!(
        sim.state().status(),
        RunStatus::Stopping { why: why.clone() }
    );
    assert_eq!(why.words(), "It was stopped by \"Sam\".");
    assert_eq!(
        sim.push(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer
        }),
        Err(WorkflowError::AlreadyStopping)
    );
    assert_eq!(sim.outcome(), Outcome::Stopped { why });

    // While an action is running, the run waits to hear how it ended.
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.push(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    })
    .unwrap();
    assert_eq!(sim.next(), []);
    assert_eq!(
        wake_at(&sim.state(), &sim.definition),
        Some(planned.deadline)
    );
    sim.lose_step(&planned);
    assert_eq!(
        sim.outcome(),
        Outcome::Stopped {
            why: StopReason::ByPerson {
                by: Who::Me,
                from: ActedFrom::ThisComputer
            }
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
    let by_person = StopReason::ByPerson {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    };
    let by_limit = StopReason::Limit {
        limit: LimitHit::Steps,
    };
    for why in [by_person, by_limit] {
        let mut sim = Sim::new(ask(OnExpiry::Refuse));
        let wait = sim.open_wait();
        sim.push(match &why {
            StopReason::ByPerson { by, from } => RunEvent::Stopped {
                by: by.clone(),
                from: from.clone(),
            },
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
                from: ActedFrom::ThisComputer,
                answer: Answer::Yes,
                content: wait.content,
            },
            RunEvent::WaitExpired {
                wait: wait.wait.clone(),
            },
            RunEvent::TimerSet(TimerSet {
                step: StepId::from("hold"),
                occurrence: Occurrence::default(),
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
            RunEvent::Stopped {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
            },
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
        occurrence: Occurrence::default(),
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
    // Filling in a box is not a yes. The move may replace a file, so a yes or
    // no stands directly before it.
    definition.steps.insert(1, approval("go"));
    definition
}

/// The run in `sim`, with the question it is about to ask answered yes.
fn said_yes(mut sim: Sim) -> Sim {
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    sim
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
    let mut sim = said_yes(answered(definition.clone(), "replace", Value::YesNo(false)));
    let planned = sim.run_step();
    assert_eq!(planned.class, EffectClass::CanBeUndone);
    assert_eq!(
        planned.undo.as_ref().map(|undo| undo.action.as_str()),
        Some("files.move_back")
    );
    // The same step, moving onto a file that is already there, cannot.
    let mut sim = said_yes(answered(definition, "replace", Value::YesNo(true)));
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
    let mut sim = said_yes(answered(
        definition.clone(),
        "name",
        Value::text("report.pdf"),
    ));
    assert_eq!(sim.run_step().inputs["name"], Value::text("report.pdf"));

    // A name that climbs out of its folder stops the step. Nothing is planned.
    let mut sim = answered(definition, "name", Value::text("../../secrets.txt"));
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: StepId::from("only"),
            reason: "Step 3 could not use its \"name\": a file name may not be empty or name a \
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
        occurrence: Occurrence::default(),
        key: back_key(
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
        sim.push(RunEvent::UndoFinished {
            step: step.clone(),
            occurrence: Occurrence::default(),
        }),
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
    sim.push(RunEvent::UndoFinished {
        step: step.clone(),
        occurrence: Occurrence::default(),
    })
    .unwrap();
    assert_eq!(sim.state().put_back(), [&step]);
    assert_eq!(sim.state().needs_fixing_by_hand(), [] as [&StepId; 0]);
    assert_eq!(
        sim.push(RunEvent::UndoFailed {
            step,
            occurrence: Occurrence::default(),
            reason: "Too late.".to_owned()
        }),
        Err(WorkflowError::AlreadyPutBack)
    );
    // Nothing else is written to a run that has ended.
    assert_eq!(
        sim.push(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer
        }),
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
        occurrence: Occurrence::default(),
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
        occurrence: Occurrence::default(),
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
    assert_eq!(load(&whole, &head(&whole)).unwrap(), sim.state());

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
    assert_eq!(load(&holed, &head(&holed)), Err(gap.clone()));
    // Nothing after the gap is taken in, even an entry with the right number.
    let mut after = state.clone();
    assert_eq!(after.apply(&whole[2]), Err(gap.clone()));
    assert_eq!(after, state);

    // The same line twice, or out of order, is damage as well.
    let mut doubled = whole.clone();
    doubled.insert(1, whole[1].clone());
    assert_eq!(
        fold(&doubled).damage(),
        Some(&WorkflowError::JournalRepeat {
            expected: 2,
            found: 1
        })
    );

    // A log that was cut short has no gap in it. The store's own count of
    // the run is what shows it.
    assert!(fold(&whole[..3]).damage().is_none());
    assert_eq!(
        load(&whole[..3], &head(&whole)),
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
        started_by: StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
        started_at: Timestamp(0),
        deadline: Timestamp(1),
        actions: BTreeMap::new(),
        trial: None,
    };
    let walk = Walk {
        state: &state,
        head: &head,
        definition: &definition,
        numbers: OnceCell::new(),
        now: Timestamp(0),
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
    let key = step_key(&workflow, &trigger, &path(&["a", "b"]), 0);
    assert_eq!(key, step_key(&workflow, &trigger, &path(&["a", "b"]), 0));
    assert_ne!(
        key,
        step_key(
            &WorkflowId::from("receipts"),
            &trigger,
            &path(&["a", "b"]),
            0
        )
    );
    assert_ne!(
        key,
        step_key(
            &workflow,
            &TriggerEventId::new("mail:msg-78"),
            &path(&["a", "b"]),
            0
        )
    );
    assert_ne!(key, step_key(&workflow, &trigger, &path(&["a", "c"]), 0));
    assert_ne!(key, step_key(&workflow, &trigger, &path(&["ab"]), 0));
    assert_ne!(key, step_key(&workflow, &trigger, &path(&["a", "b"]), 1));
    // Where one name ends and the next begins is part of the key.
    assert_ne!(
        step_key(&workflow, &trigger, &path(&["ab", "c"]), 0),
        step_key(&workflow, &trigger, &path(&["a", "bc"]), 0)
    );
    assert_ne!(
        step_key(
            &WorkflowId::from("ab"),
            &TriggerEventId::new("c"),
            &path(&["x"]),
            0
        ),
        step_key(
            &WorkflowId::from("a"),
            &TriggerEventId::new("bc"),
            &path(&["x"]),
            0
        )
    );
    // Putting a step back is another action than doing it.
    assert_ne!(key, back_key(&workflow, &trigger, &path(&["a", "b"])));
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

/// Someone who presses **Stop** and then **Run** means both. The second press
/// was skipped for a run that was already on its way out.
#[test]
fn a_start_by_hand_waits_for_a_stopped_run_and_one_by_itself_keeps_to_the_setting() {
    let limits = |overlap: Overlap| Limits {
        overlap,
        queue_at_most: 1,
        runs_per_day: 5,
        ..Limits::starter()
    };
    let load = |in_progress: u32, queued: u32, stopped: u32| StartLoad {
        in_progress,
        queued,
        stopped,
        started_today: 1,
    };
    let by_hand = StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
        chat: None,
    };
    let by_itself = StartedBy::AtATime {
        due_at: Timestamp(0),
        held: None,
    };
    let (skip, queue) = (limits(Overlap::Skip), limits(Overlap::Queue));

    // The only run in the way was stopped, or every one of them was.
    for in_the_way in [load(1, 0, 1), load(1, 1, 2), load(0, 1, 1)] {
        assert_eq!(may_start(&skip, in_the_way, &by_hand), StartDecision::Queue);
        assert_eq!(
            may_start(&queue, in_the_way, &by_hand),
            StartDecision::Queue
        );
        assert_eq!(
            may_start(&skip, in_the_way, &by_itself),
            StartDecision::Skip
        );
    }
    // A second press while the first one waits finds a run that was not
    // stopped, and so does a press while nothing was stopped at all.
    for in_the_way in [load(1, 1, 1), load(1, 0, 0), load(0, 1, 0)] {
        assert_eq!(may_start(&skip, in_the_way, &by_hand), StartDecision::Skip);
    }
    // A workflow that queues still has room for no more than it says.
    let full = StartDecision::NotRun {
        why: NotRunReason::QueueFull,
    };
    assert_eq!(may_start(&queue, load(1, 1, 1), &by_hand), full);
    assert_eq!(may_start(&queue, load(1, 1, 2), &by_itself), full);
    // The day's limit still comes first.
    let used_up = StartLoad {
        started_today: 5,
        ..load(1, 0, 1)
    };
    assert_eq!(
        may_start(&skip, used_up, &by_hand),
        StartDecision::NotRun {
            why: NotRunReason::DailyLimit
        }
    );

    // A stopped run is counted as one until it is over.
    let mut sim = Sim::new(asked_first("notify.show"));
    sim.open_wait();
    let day_start = Timestamp(0);
    let going = StartLoad::default().counting(&sim.state(), false, day_start);
    assert_eq!((going.in_progress, going.stopped), (1, 0));
    sim.push(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    })
    .unwrap();
    let stopping = StartLoad::default().counting(&sim.state(), false, day_start);
    assert_eq!((stopping.in_progress, stopping.stopped), (1, 1));
    let end = sim.state().ending(Outcome::Stopped {
        why: StopReason::ByPerson {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        },
    });
    sim.push(end).unwrap();
    let over = StartLoad::default().counting(&sim.state(), false, day_start);
    assert_eq!((over.in_progress, over.stopped), (0, 0));
}

#[test]
fn a_second_run_skips_queues_or_is_kept_for_the_person() {
    // With no run stopped, who asked makes no difference.
    let may_start = |limits: &Limits, load: StartLoad| {
        let by_itself = may_start(
            limits,
            load,
            &StartedBy::AtATime {
                due_at: Timestamp(0),
                held: None,
            },
        );
        let by_hand = may_start(
            limits,
            load,
            &StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        );
        assert_eq!(by_itself, by_hand);
        by_itself
    };
    let limits = |overlap: Overlap| Limits {
        overlap,
        queue_at_most: 2,
        runs_per_day: 5,
        ..Limits::starter()
    };
    let load = |in_progress: u32, queued: u32, started_today: u32| StartLoad {
        in_progress,
        queued,
        stopped: 0,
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
                    occurrence: Occurrence::default(),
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
            after.last = before.last;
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
                    sim.push(RunEvent::Stopped {
                        by: Who::Me,
                        from: ActedFrom::ThisComputer,
                    })
                    .unwrap();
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
                        occurrence: Occurrence::default(),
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
    for definition in [invoices(), morning_with_a_yes(), mixed()] {
        for seed in 0..120 {
            let entries = random_run(&definition, seed);
            let whole = fold(&entries);
            // The same journal always adds up to the same state.
            assert_eq!(fold(&entries), whole);
            assert_eq!(whole.position(), u64::try_from(entries.len()).unwrap());
            assert!(whole.damage().is_none());
            assert_eq!(load(&entries, &whole.journal_head()).unwrap(), whole);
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
    for definition in [invoices(), morning_with_a_yes(), mixed()] {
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
    for definition in [invoices(), morning_with_a_yes(), mixed()] {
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
                    folded: RefCell::default(),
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

/// Whoever shows a run takes in only what its journal has gained. That adds
/// up to the same as reading the whole of it, wherever it was cut.
#[test]
fn a_journal_read_on_from_any_place_adds_up_to_the_same() {
    for seed in 0..20 {
        let entries = random_run(&mixed(), seed);
        let whole = fold(&entries);
        for cut in 0..=entries.len() {
            let (before, after) = entries.split_at(cut);
            let mut state = fold(before);
            state.read_on(after, &head(&entries)).unwrap();
            assert_eq!(state, whole, "seed {seed}, cut at {cut}");
            // Nothing new is no reason to doubt it.
            state.read_on(&[], &head(&entries)).unwrap();
            assert_eq!(state, whole);
        }
    }
}

#[test]
fn a_journal_that_does_not_carry_on_from_what_was_read_is_refused() {
    let mut sim = Sim::new(invoices());
    let read = sim.run_step();
    sim.finish_step(&read, invoice(800));
    sim.open_wait();
    let whole = sim.entries.clone();
    let read_on = |more: &[JournalEntry], ends: &JournalHead| fold(&whole[..2]).read_on(more, ends);
    assert_eq!(read_on(&whole[2..], &head(&whole)), Ok(()));
    // One is missing in between, or was read before.
    assert_eq!(
        read_on(&whole[3..], &head(&whole)),
        Err(WorkflowError::JournalGap {
            expected: 2,
            found: 3
        })
    );
    assert_eq!(
        read_on(&whole[1..], &head(&whole)),
        Err(WorkflowError::JournalRepeat {
            expected: 2,
            found: 1
        })
    );
    // The last is missing.
    assert_eq!(
        read_on(&whole[2..3], &head(&whole)),
        Err(WorkflowError::JournalCutShort {
            recorded: 4,
            found: 3
        })
    );
    // One that was read before has gone from the store since.
    assert_eq!(
        read_on(&[], &head(&whole[..1])),
        Err(WorkflowError::JournalCutShort {
            recorded: 1,
            found: 2
        })
    );
    // The last was changed, and the store's own record was not.
    let mut changed = whole[2..].to_vec();
    changed[1].at = Timestamp(changed[1].at.0 + 1);
    assert_eq!(
        read_on(&changed, &head(&whole)),
        Err(WorkflowError::JournalChanged { at: 3 })
    );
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
                occurrence: Occurrence::default(),
                attempt: 1,
                result: empty(),
            },
            "step_finished",
        ),
        (
            RunEvent::StepFailed {
                step: step.clone(),
                occurrence: Occurrence::default(),
                attempt: 1,
                reason: String::new(),
            },
            "step_failed",
        ),
        (
            RunEvent::OutcomeUnknown {
                step: step.clone(),
                occurrence: Occurrence::default(),
                attempt: 1,
                reason: String::new(),
            },
            "outcome_unknown",
        ),
        (
            RunEvent::RefusedByGate {
                step: step.clone(),
                occurrence: Occurrence::default(),
                attempt: 1,
                reason: String::new(),
            },
            "refused_by_gate",
        ),
        (
            RunEvent::WaitOpened(opened(
                &sim,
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
                None,
            )),
            "wait_opened",
        ),
        (
            RunEvent::WaitAnswered {
                wait: wait.clone(),
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                answer: Answer::Yes,
                content: ContentHash::of(b"shown"),
            },
            "wait_answered",
        ),
        (RunEvent::WaitExpired { wait }, "wait_expired"),
        (
            RunEvent::TimerSet(TimerSet {
                step: step.clone(),
                occurrence: Occurrence::default(),
                due_at: Timestamp(5),
                cut_short: false,
            }),
            "timer_set",
        ),
        (
            RunEvent::TimerFired {
                step: step.clone(),
                occurrence: Occurrence::default(),
            },
            "timer_fired",
        ),
        (
            RunEvent::UndoStarted(undo_of(&sim, &planned, "mail.move_back")),
            "undo_started",
        ),
        (
            RunEvent::UndoFinished {
                step: step.clone(),
                occurrence: Occurrence::default(),
            },
            "undo_finished",
        ),
        (
            RunEvent::UndoFailed {
                step,
                occurrence: Occurrence::default(),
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
        (
            RunEvent::Stopped {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
            },
            "stopped",
        ),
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
    let changed = opened(
        &sim,
        second.wait.clone(),
        second.asked.clone(),
        second.who.clone(),
        Some(Expiry {
            at: second.expires_at().unwrap(),
            then: WhenExpired::CarryOn,
        }),
        second.covers.clone(),
    );
    assert_ne!(changed.content, second.content);

    // A question about a step that went wrong never runs out of time.
    let (mut sim, _) = lost("mail.move");
    let Effect::OpenWait { wait } = sim.next().remove(0) else {
        panic!("expected a question");
    };
    assert_eq!(wait.expiry, None);
    let timed = opened(
        &sim,
        wait.wait,
        wait.asked,
        wait.who,
        Some(Expiry {
            at: Timestamp(sim.now + 5),
            then: WhenExpired::Refuse,
        }),
        None,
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
    let endless = opened(&sim, wait.wait, wait.asked, wait.who, None, wait.covers);
    assert_eq!(
        sim.push(RunEvent::WaitOpened(endless)),
        Err(WorkflowError::OutOfTurn)
    );
}

/// A run of a workflow the checker would refuse, started without asking it:
/// what the run itself does is then all that stands in the way.
fn unchecked(definition: Definition) -> Sim {
    let started = RunEvent::Started {
        run: RunId::from("run-1"),
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger: TriggerEventId::by_hand("press-1"),
        input: BTreeMap::new(),
        started_by: StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
        run_time_ms: definition.limits.run_time_ms,
        actions: definition
            .actions()
            .into_iter()
            .map(|name| (name.clone(), catalogue().facts(name)))
            .collect(),
        trial: None,
    };
    let mut sim = Sim {
        definition,
        entries: Vec::new(),
        owner: 1,
        now: 1_000,
        folded: RefCell::default(),
    };
    sim.push(started).unwrap();
    sim
}

/// A message that got no answer, with the person asked what to do about it.
fn silent_send() -> (Sim, StepPlanned, WaitOpened) {
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.lose_step(&planned);
    let wait = sim.open_wait();
    assert!(matches!(
        wait.asked,
        Asked::CannotTell {
            why: Lost::Unclear { .. },
            ..
        }
    ));
    (sim, planned, wait)
}

#[test]
fn a_driver_that_learns_a_step_did_happen_settles_the_question() {
    let (mut sim, planned, wait) = silent_send();
    // The service confirms the message went. Nobody has answered yet.
    sim.now += 5_000;
    sim.finish_step(&planned, empty());
    let state = sim.state();
    assert_eq!(state.open_waits(), [] as [&WaitOpened; 0]);
    assert_eq!(state.cannot_tell(), [] as [&StepId; 0]);
    assert_eq!(state.status(), RunStatus::Running);
    // How the question ended is kept: it was settled, and the step happened.
    let settled = state.wait(&wait.wait).unwrap();
    assert_eq!(settled.end, Some(WaitEnd::Settled { happened: true }));
    assert_eq!(settled.ended_at, Some(Timestamp(sim.now)));
    // The question no longer takes an answer, and the step is not run again.
    assert_eq!(
        sim.answer(
            &wait,
            Who::Me,
            Answer::Decision {
                choice: Choice::TryAgain
            }
        ),
        Err(WorkflowError::NoLongerAsked)
    );
    assert_eq!(sim.outcome(), Outcome::Done);
}

#[test]
fn a_driver_that_learns_a_step_did_not_happen_settles_the_question_and_asks_again() {
    let (mut sim, planned, wait) = silent_send();
    // The service says the message never arrived.
    sim.push(RunEvent::failed(&planned, "The service never got it."))
        .unwrap();
    let state = sim.state();
    assert_eq!(state.open_waits(), [] as [&WaitOpened; 0]);
    assert_eq!(
        state.wait(&wait.wait).unwrap().end,
        Some(WaitEnd::Settled { happened: false })
    );
    // Now it is a step that did not work, and the person is asked that: the
    // same question name, with what is known now.
    let again = sim.open_wait();
    assert_eq!(again.wait, wait.wait);
    assert_ne!(again.content, wait.content);
    assert_eq!(
        again.asked,
        Asked::Failed {
            action: ActionName::from("message.send"),
            reason: "The service never got it.".to_owned(),
            choices: vec![Choice::TryAgain, Choice::LeaveIt],
        }
    );
    // An answer to the old question is not an answer to this one.
    assert_eq!(
        sim.answer(
            &wait,
            Who::Me,
            Answer::Decision {
                choice: Choice::TryAgain
            }
        ),
        Err(WorkflowError::ContentChanged)
    );
    sim.decide(&again, Choice::TryAgain);
    // Nothing may have happened, so the next try is a new action.
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_ne!(second.key, planned.key);
}

#[test]
fn what_a_person_decided_is_not_overwritten_by_a_late_word() {
    let (mut sim, planned, wait) = silent_send();
    sim.decide(&wait, Choice::CarryOn);
    for late in [
        RunEvent::finished(&planned, empty()),
        RunEvent::failed(&planned, "The service never got it."),
    ] {
        assert_eq!(sim.push(late), Err(WorkflowError::PersonDecided));
    }
    assert_eq!(
        sim.state().decision_on(&planned.step, 1),
        Some(Choice::CarryOn)
    );
    assert_eq!(sim.outcome(), Outcome::Done);

    // With no question asked yet, the truth is simply written down.
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.lose_step(&planned);
    sim.finish_step(&planned, empty());
    assert_eq!(sim.outcome(), Outcome::Done);
    // A step gets one definite word. A second is refused, and so is "nobody
    // knows" after the truth is in.
    let mut sim = at_step("message.send");
    let planned = sim.run_step();
    sim.fail_step(&planned);
    assert_eq!(
        sim.push(RunEvent::finished(&planned, empty())),
        Err(WorkflowError::AlreadyHasResult)
    );
    assert_eq!(
        sim.push(RunEvent::unknown(&planned, "No word.")),
        Err(WorkflowError::AlreadyHasResult)
    );
}

#[test]
fn a_final_step_that_fails_after_a_lost_try_still_cannot_be_told() {
    let (mut sim, first, wait) = silent_send();
    sim.decide(&wait, Choice::TryAgain);
    let second = sim.run_step();
    assert_eq!(second.key, first.key);
    sim.fail_step(&second);
    // The second try did not happen for certain. The first still may have.
    assert_eq!(sim.state().cannot_tell(), [&second.step]);
    let asked = sim.open_wait();
    assert_eq!(
        asked.asked,
        Asked::CannotTell {
            action: ActionName::from("message.send"),
            why: Lost::EarlierTry {
                reason: "The service said no.".to_owned()
            },
            choices: vec![Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt],
        }
    );
    assert_eq!(
        asked.asked.words(),
        "Sovra cannot tell whether this happened. An earlier try may have gone through. \
         Trying again may do it twice. The last try did not work. The service said no."
    );
    assert_eq!(
        sim.state().status(),
        RunStatus::NeedsPerson {
            wait: asked.wait.clone(),
            cannot_tell: true
        }
    );
    // Trying again says what it risks; the other buttons read as always.
    assert_eq!(
        asked.asked.label_of(Choice::TryAgain),
        "Try again. If it did happen, it may happen twice"
    );
    assert_eq!(
        asked.asked.label_of(Choice::CarryOn),
        "It did happen: carry on"
    );
    assert_eq!(asked.asked.label_of(Choice::LeaveIt), "Leave it");
    let plain = Asked::Failed {
        action: ActionName::from("message.send"),
        reason: String::new(),
        choices: Vec::new(),
    };
    assert_eq!(plain.label_of(Choice::TryAgain), "Try again from here");
    // The person can say it did happen, and the run goes on.
    sim.decide(&asked, Choice::CarryOn);
    assert_eq!(sim.outcome(), Outcome::Done);
}

#[test]
fn a_stricter_class_a_driver_wrote_is_kept_by_later_tries() {
    let mut sim = Sim::new(one_step("mail.move"));
    let Effect::RunStep { planned } = sim.next().remove(0) else {
        panic!("expected a step");
    };
    assert_eq!(planned.class, EffectClass::CanBeUndone);
    // The driver learns this call cannot be put back, and writes it so.
    let stricter = StepPlanned {
        class: EffectClass::Final,
        undo: None,
        ..planned.clone()
    };
    sim.push(RunEvent::StepPlanned(stricter.clone())).unwrap();
    sim.lose_step(&stricter);
    let wait = sim.open_wait();
    sim.decide(&wait, Choice::TryAgain);
    // The next try is not written as milder than the driver found it to be.
    let milder = StepPlanned {
        attempt: 2,
        ..planned
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(milder)),
        Err(WorkflowError::ClassTooMild)
    );
    // And `next` does not ask for it as milder.
    let second = sim.run_step();
    assert_eq!(second.attempt, 2);
    assert_eq!(second.class, EffectClass::Final);
    assert_eq!(second.undo, None);
    assert_eq!(second.key, stricter.key);
}

#[test]
fn a_yes_covers_exactly_the_step_that_is_started() {
    let mut sim = Sim::new(asked_first("message.send"));
    let wait = sim.open_wait();
    // The question records the real thing, for a screen to show.
    let covers = wait.covers.clone().expect("it stands before a step");
    assert_eq!(covers.action, ActionName::from("message.send"));
    assert_eq!(covers.inputs["text"], Value::text("Hello"));
    assert_eq!(covers.inputs["to"], Value::text("Family"));
    assert_eq!(covers.class, EffectClass::Final);
    assert!(covers.leaves_computer);
    assert_eq!(covers.undo, None);

    // Nothing is started while the question is open.
    let planned = StepPlanned {
        step: covers.step.clone(),
        path: StepPath(vec![covers.step.clone()]),
        occurrence: Occurrence::default(),
        attempt: 1,
        key: step_key(
            &sim.definition.id,
            &TriggerEventId::by_hand("press-1"),
            &StepPath(vec![covers.step.clone()]),
            0,
        ),
        action: covers.action.clone(),
        connection: covers.connection,
        inputs: covers.inputs.clone(),
        class: covers.class,
        leaves_computer: covers.leaves_computer,
        undo: None,
        approved_by: Some(wait.wait.clone()),
        deadline: Timestamp(61_000),
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(planned.clone())),
        Err(WorkflowError::NotApproved)
    );
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(
        sim.next(),
        [Effect::RunStep {
            planned: planned.clone()
        }]
    );

    // The same step to someone else is not what was said yes to.
    let mut redirected = planned.clone();
    redirected
        .inputs
        .insert("to".to_owned(), Value::text("Everyone at work"));
    assert_eq!(
        sim.push(RunEvent::StepPlanned(redirected)),
        Err(WorkflowError::NotWhatWasApproved)
    );
    // Nor is the same step with nothing said about the yes it relies on, or
    // pointing at a question that is not there.
    let unnamed = StepPlanned {
        approved_by: None,
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(unnamed)),
        Err(WorkflowError::NotApproved)
    );
    let elsewhere = StepPlanned {
        approved_by: Some(WaitId::question(&StepId::from("other"), 1)),
        ..planned.clone()
    };
    assert_eq!(
        sim.push(RunEvent::StepPlanned(elsewhere)),
        Err(WorkflowError::NotApproved)
    );
    // Exactly what was approved is started, and the try says which yes.
    sim.push(RunEvent::StepPlanned(planned)).unwrap();
    assert_eq!(
        WorkflowError::NotWhatWasApproved.to_string(),
        "that step is not exactly what the person said yes to, so it does not start"
    );
}

#[test]
fn silence_lets_through_only_a_step_that_needed_no_yes() {
    // A step that is safe to repeat, behind a question that carries on.
    let mut sim = Sim::new(ask(OnExpiry::Skip));
    let wait = sim.open_wait();
    assert!(wait.covers.is_some());
    sim.now = wait.expires_at().unwrap().0;
    sim.act();
    let planned = sim.run_step();
    assert_eq!(planned.approved_by, None);
    assert_eq!(planned.class, EffectClass::RepeatSafe);

    // A step that cannot be put back, behind the same kind of question. The
    // checker refuses this workflow; the run does too.
    let mut definition = asked_first("message.send");
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected a question first");
    };
    step.on_expiry = OnExpiry::Skip;
    assert!(!check(&definition, &catalogue()).is_ready());
    let mut sim = unchecked(definition);
    let wait = sim.open_wait();
    sim.now = wait.expires_at().unwrap().0;
    sim.act();
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: StepId::from("only"),
            reason: "Step 2 cannot be put back once it is done, and nobody said yes to it, so \
                     Sovra did not start it."
                .to_owned(),
        }
    );
    assert_eq!(sim.state().attempts(&StepId::from("only")), []);
}

#[test]
fn a_question_only_covers_a_step_when_it_asks_yes_or_no() {
    // A choice before a step that changes something covers nothing: the step
    // may use what was chosen.
    let mut definition = asked_first("notify.show");
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected a question first");
    };
    step.answer = AskKind::Choice {
        options: vec!["Red".to_owned(), "Blue".to_owned()],
    };
    let Step::Do(step) = &mut definition.steps[1] else {
        panic!("expected a Do step");
    };
    step.inputs.insert(
        "message".to_owned(),
        Input::From(Reference::new("ask", ["choice"])),
    );
    let mut sim = Sim::new(definition);
    let wait = sim.open_wait();
    assert_eq!(wait.covers, None);
    sim.answer(
        &wait,
        Who::Me,
        Answer::Choice {
            option: "Blue".to_owned(),
        },
    )
    .unwrap();
    let planned = sim.run_step();
    assert_eq!(planned.inputs["message"], Value::text("Blue"));
    assert_eq!(planned.approved_by, None);

    // A yes or no before a step that only reads covers nothing either.
    let mut sim = Sim::new(asked_first("weather.today"));
    assert_eq!(sim.open_wait().covers, None);
    // A journal cannot claim that a choice covers a step.
    let mut sim = Sim::new(asked_first("message.send"));
    let Effect::OpenWait { wait } = sim.next().remove(0) else {
        panic!("expected a question");
    };
    let as_choice = opened(
        &sim,
        wait.wait.clone(),
        Asked::Question {
            text: "Go ahead?".to_owned(),
            answer: AskKind::Choice {
                options: vec!["Yes".to_owned(), "No".to_owned()],
            },
        },
        wait.who.clone(),
        wait.expiry,
        wait.covers,
    );
    assert_eq!(
        sim.push(RunEvent::WaitOpened(as_choice)),
        Err(WorkflowError::OutOfTurn)
    );
}

#[test]
fn an_entry_names_its_run_and_follows_the_entry_before_it() {
    let mut sim = Sim::new(asked_first("notify.show"));
    sim.open_wait();
    let state = sim.state();
    let good = sim.entry(RunEvent::Resumed);
    assert_eq!(good.run, RunId::from("run-1"));
    assert_eq!(good.seq, 2);
    assert_eq!(good.prev, Some(sim.entries[1].hash()));
    assert_eq!(sim.entries[0].prev, None);
    assert_eq!(state.journal_head(), head(&sim.entries));

    // An entry of another run does not belong in this journal.
    let foreign = JournalEntry {
        run: RunId::from("run-2"),
        ..good.clone()
    };
    let wrong_run = WorkflowError::JournalWrongRun { at: 2 };
    assert_eq!(state.check(&foreign), Err(wrong_run.clone()));
    // Nor does one that follows some other entry.
    let unchained = JournalEntry {
        prev: sim.entries[0].prev,
        ..good.clone()
    };
    let changed = WorkflowError::JournalChanged { at: 2 };
    assert_eq!(state.check(&unchained), Err(changed.clone()));
    // Either is damage: nothing after it is taken in, and nothing is done.
    for (bad, why) in [(foreign, wrong_run), (unchained, changed)] {
        let mut entries = sim.entries.clone();
        entries.push(bad);
        let state = fold(&entries);
        assert_eq!(state.damage(), Some(&why));
        assert_eq!(state.status(), RunStatus::Damaged);
        assert_eq!(next(&state, &sim.definition, Timestamp(sim.now)), Err(why));
    }
    // A start that names one run inside an entry that names another starts
    // nothing.
    let first = JournalEntry {
        run: RunId::from("run-2"),
        ..sim.entries[0].clone()
    };
    let state = fold(&[first]);
    assert_eq!(state.rejected()[0].why, WorkflowError::WrongRun);
    assert_eq!(state.status(), RunStatus::NotStarted);
    // The hash of an entry covers all of it.
    let mut later = good.clone();
    later.at = Timestamp(good.at.0 + 1);
    assert_ne!(later.hash(), good.hash());
    assert_eq!(good.clone().hash(), good.hash());
    assert_eq!(
        WorkflowError::JournalChanged { at: 2 }.to_string(),
        "this run's history does not hold together at entry 2: that entry or the one before \
         it was changed after it was written. Sovra does nothing more with this run"
    );
}

#[test]
fn a_result_that_is_too_large_or_too_deep_is_refused() {
    use crate::workflows::definition::{MAX_RESULT_BYTES, MAX_RESULT_DEPTH};
    let fits = Value::text("x".repeat(MAX_RESULT_BYTES - 8));
    assert_eq!(fits.check_size(), Ok(()));
    let too_large = Value::text("x".repeat(MAX_RESULT_BYTES - 7));
    assert_eq!(too_large.check_size(), Err(WorkflowError::ResultTooLarge));
    // Many small values add up, names included.
    let many = Value::List(vec![Value::YesNo(true); MAX_RESULT_BYTES / 8]);
    assert_eq!(many.check_size(), Err(WorkflowError::ResultTooLarge));
    let named = Value::Record(
        (0..3)
            .map(|index| {
                (
                    format!("{index}{}", "n".repeat(MAX_RESULT_BYTES / 3)),
                    empty(),
                )
            })
            .collect(),
    );
    assert_eq!(named.check_size(), Err(WorkflowError::ResultTooLarge));
    // Depth is counted from the value itself.
    let nested = |levels: usize| {
        let mut value = Value::YesNo(true);
        for _ in 1..levels {
            value = Value::List(vec![value]);
        }
        value
    };
    assert_eq!(nested(MAX_RESULT_DEPTH).check_size(), Ok(()));
    assert_eq!(
        nested(MAX_RESULT_DEPTH + 1).check_size(),
        Err(WorkflowError::ResultTooLarge)
    );

    // The journal refuses what a driver should not have written.
    let mut sim = Sim::new(one_step("weather.today"));
    let planned = sim.run_step();
    assert_eq!(
        sim.push(RunEvent::finished(&planned, too_large)),
        Err(WorkflowError::ResultTooLarge)
    );
    assert_eq!(sim.state().result_of(&planned.step), None);
    sim.finish_step(&planned, fits);
    assert_eq!(
        WorkflowError::ResultTooLarge.to_string(),
        "what that step gave back is too large for Sovra to keep"
    );
}

#[test]
fn an_entry_says_which_pass_of_a_repeat_it_is_and_none_repeats_yet() {
    let mut sim = Sim::new(one_step("weather.today"));
    let planned = sim.run_step();
    // An empty place is left out of the saved form, so today's history reads
    // the same once steps can repeat.
    let saved = serde_json::to_string(&sim.entries[1]).unwrap();
    assert!(!saved.contains("occurrence"), "{saved}");
    let finished = RunEvent::finished(&planned, empty());
    let saved = serde_json::to_string(&finished).unwrap();
    assert_eq!(
        saved,
        r#"{"step_finished":{"step":"only","attempt":1,"result":{"record":{}}}}"#
    );
    assert_eq!(serde_json::from_str::<RunEvent>(&saved).unwrap(), finished);
    // A place inside a repeat is saved and read back.
    let second_pass = Occurrence(vec![1, 0]);
    let inside = RunEvent::StepFinished {
        step: planned.step.clone(),
        occurrence: second_pass.clone(),
        attempt: 1,
        result: empty(),
    };
    let saved = serde_json::to_string(&inside).unwrap();
    assert_eq!(
        saved,
        r#"{"step_finished":{"step":"only","occurrence":[1,0],"attempt":1,"result":{"record":{}}}}"#
    );
    assert_eq!(serde_json::from_str::<RunEvent>(&saved).unwrap(), inside);
    // No step repeats yet, so the journal refuses it today.
    assert_eq!(sim.push(inside), Err(WorkflowError::NotInARepeat));
    let mut repeated = planned.clone();
    repeated.attempt = 2;
    repeated.occurrence = second_pass.clone();
    assert_eq!(
        sim.push(RunEvent::StepPlanned(repeated)),
        Err(WorkflowError::NotInARepeat)
    );
    // Each pass has its own keys, and its own line in a store.
    let workflow = WorkflowId::from("invoices");
    let trigger = TriggerEventId::new("mail:msg-77");
    let top = Occurrence::default();
    assert!(top.is_top() && !second_pass.is_top());
    assert_ne!(
        repeat_key(&workflow, &trigger, &planned.path, &top, 0),
        repeat_key(&workflow, &trigger, &planned.path, &second_pass, 0)
    );
    assert_ne!(
        repeat_key(&workflow, &trigger, &planned.path, &Occurrence(vec![1]), 0),
        repeat_key(
            &workflow,
            &trigger,
            &planned.path,
            &Occurrence(vec![0, 1]),
            0
        )
    );
    assert_ne!(
        undo_key(&workflow, &trigger, &planned.path, &top),
        undo_key(&workflow, &trigger, &planned.path, &second_pass)
    );
    let mut wait = WaitId::question(&planned.step, 1);
    assert_eq!(wait.key(), "only/ask/1");
    wait.occurrence = second_pass;
    assert_eq!(wait.key(), "only@1.0/ask/1");
}

#[test]
fn a_workflow_with_a_blank_never_starts_and_a_blank_is_never_handed_to_an_action() {
    let mut definition = one_step("files.move");
    let Step::Do(step) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    step.inputs.insert(
        "folder".to_owned(),
        Input::Blank {
            ask: "Which folder?".to_owned(),
        },
    );
    let refused = start(
        &definition,
        &catalogue(),
        RunId::from("run-1"),
        TriggerEventId::by_hand("press-1"),
        BTreeMap::new(),
        StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
    );
    assert_eq!(
        refused,
        Err(WorkflowError::NotReady(
            "Step 1 still has a blank: \"Which folder?\" Fill it in first.".to_owned()
        ))
    );
    // Even a journal that was started some other way plans nothing for it.
    let mut sim = unchecked(definition.clone());
    assert_eq!(
        sim.outcome(),
        Outcome::Failed {
            step: StepId::from("only"),
            reason: "This workflow still has a blank to fill in: \"Which folder?\"".to_owned(),
        }
    );
    // The blank is part of what the workflow is: filling it in is a change.
    let with_blank = definition.hash();
    let Step::Do(step) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    step.inputs.insert(
        "folder".to_owned(),
        Input::Blank {
            ask: "Where to?".to_owned(),
        },
    );
    assert_ne!(definition.hash(), with_blank);
    assert!(
        definition
            .canonical_json()
            .contains(r#""folder":{"blank":{"ask":"Where to?"}}"#)
    );
    let back = Definition::from_json(&definition.canonical_json()).unwrap();
    assert_eq!(back, definition);
}

#[test]
fn a_run_records_how_long_it_may_take() {
    let mut definition = one_step("weather.today");
    definition.limits.run_time_ms = 120_000;
    let sim = Sim::new(definition);
    let RunEvent::Started { run_time_ms, .. } = &sim.entries[0].event else {
        panic!("expected the start");
    };
    assert_eq!(*run_time_ms, 120_000);
    assert_eq!(sim.state().deadline(), Some(Timestamp(121_000)));
    assert_eq!(RunState::default().deadline(), None);
}

// ---------------------------------------------------------------------------
// Everything that goes into an entry is bounded
// ---------------------------------------------------------------------------

/// The most a store keeps for one entry (`MAX_ENTRY_BYTES` in
/// `sovra-store-surreal`).
const STORE_ENTRY_BYTES: usize = 4 * 1024 * 1024;

/// Text of `bytes` bytes that takes the most room once it is saved: every
/// letter of it is written as six.
fn worst_text(bytes: usize) -> String {
    "\u{1}".repeat(bytes)
}

/// The largest group of named values the journal takes, in the form that is
/// largest once saved: one name, and one text that uses up all the rest.
fn largest_values() -> BTreeMap<String, Value> {
    // The name is one letter and the value itself costs eight.
    let text = worst_text(MAX_RESULT_BYTES - 1 - 8);
    BTreeMap::from([("x".to_owned(), Value::text(text))])
}

/// A look at the weather called "look", then `step`.
fn after_a_look(step: Step) -> Definition {
    let mut definition = one_step("weather.today");
    let Step::Do(look) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    look.id = StepId::from("look");
    definition.steps.push(step);
    definition
}

/// What the weather gave back, with a summary of `summary`.
fn weather(summary: String) -> Value {
    Value::record([
        ("summary", Value::text(summary)),
        ("rain", Value::YesNo(false)),
        ("high", Value::number(30)),
    ])
}

fn summary() -> Reference {
    Reference::new("look", ["summary"])
}

/// Runs the look in `definition`, has it give back a summary of `summary`,
/// and says how the run ends.
fn ends_after_a_summary_of(definition: Definition, summary: String) -> (Sim, Outcome) {
    let mut sim = Sim::new(definition);
    let look = sim.run_step();
    sim.finish_step(&look, weather(summary));
    let outcome = sim.outcome();
    (sim, outcome)
}

#[test]
fn what_a_step_is_given_is_bounded_like_what_it_gives_back() {
    assert_eq!(Value::check_named(&largest_values()), Ok(()));
    assert_eq!(Value::check_named(&BTreeMap::new()), Ok(()));
    // One letter more, in the text or in a name, is too much.
    let mut longer = largest_values();
    longer.insert("y".to_owned(), Value::YesNo(true));
    assert_eq!(
        Value::check_named(&longer),
        Err(WorkflowError::InputTooLarge)
    );
    let long_name = BTreeMap::from([("n".repeat(MAX_RESULT_BYTES), Value::YesNo(true))]);
    assert_eq!(
        Value::check_named(&long_name),
        Err(WorkflowError::InputTooLarge)
    );
    // And no deeper than a result may be: a named value sits one deeper
    // than a value alone.
    let nested = |levels: usize| {
        let value = (0..levels).fold(Value::text("x"), |inner, _| Value::List(vec![inner]));
        BTreeMap::from([("deep".to_owned(), value)])
    };
    assert_eq!(Value::check_named(&nested(MAX_RESULT_DEPTH - 2)), Ok(()));
    assert_eq!(
        Value::check_named(&nested(MAX_RESULT_DEPTH - 1)),
        Err(WorkflowError::InputTooLarge)
    );
    assert_eq!(
        WorkflowError::InputTooLarge.to_string(),
        "what that step is given is too large for Sovra to keep"
    );
}

#[test]
fn a_step_given_too_much_ends_the_run_before_its_action() {
    // Two inputs that each take the whole of a large result: each alone is
    // within what a result may be, and together they are too much.
    let mut filing = only_step("mail.move");
    let Step::Do(step) = &mut filing else {
        panic!("expected a Do step");
    };
    step.id = StepId::from("file");
    for name in ["subject", "label"] {
        step.inputs.insert(name.to_owned(), Input::From(summary()));
    }
    let definition = after_a_look(filing);
    assert!(check(&definition, &catalogue()).is_ready());
    let (sim, outcome) = ends_after_a_summary_of(definition.clone(), "a".repeat(200_000));
    assert_eq!(
        outcome,
        Outcome::Failed {
            step: StepId::from("file"),
            reason: "Step 2 is given more than Sovra can keep in a run's history, so Sovra did \
                     not start it. Give it less, or use a smaller part of what an earlier step \
                     gave back."
                .to_owned(),
        }
    );
    // Nothing was planned for it, so its action was never called.
    assert_eq!(sim.state().attempts(&StepId::from("file")).len(), 0);
    // With less, the same workflow goes through.
    let mut sim = Sim::new(definition);
    let look = sim.run_step();
    sim.finish_step(&look, weather("a".repeat(100_000)));
    let planned = sim.run_step();
    assert_eq!(planned.step, StepId::from("file"));

    // A driver that writes such a plan by hand is refused by the journal.
    let mut too_much = planned;
    too_much.inputs = largest_values();
    too_much
        .inputs
        .insert("more".to_owned(), Value::text("and this"));
    let mut sim = Sim::new(one_step("mail.move"));
    assert_eq!(
        sim.push(RunEvent::StepPlanned(too_much)),
        Err(WorkflowError::InputTooLarge)
    );
}

#[test]
fn text_built_from_earlier_results_is_bounded_before_it_is_built() {
    // The same large result dropped into one text many times over.
    let many = Template(vec![Part::From(summary()); 1_000]);
    let mut telling = only_step("notify.show");
    let Step::Do(step) = &mut telling else {
        panic!("expected a Do step");
    };
    step.id = StepId::from("tell");
    step.inputs
        .insert("message".to_owned(), Input::Template(many));
    let (sim, outcome) = ends_after_a_summary_of(after_a_look(telling), "a".repeat(200_000));
    assert_eq!(
        outcome,
        Outcome::Failed {
            step: StepId::from("tell"),
            reason: "Sovra could not put that text together, because it came out too long. Put \
                     less of what earlier steps gave back into it."
                .to_owned(),
        }
    );
    assert_eq!(sim.state().attempts(&StepId::from("tell")).len(), 0);

    // A question a person could not read to its end is not asked at all.
    let asking = Step::AskMeFirst(AskStep {
        id: StepId::from("ask"),
        question: Template(vec![
            Part::Text("Send this? ".to_owned()),
            Part::From(summary()),
        ]),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    });
    let (sim, outcome) =
        ends_after_a_summary_of(after_a_look(asking.clone()), "a".repeat(MAX_SAID_BYTES));
    assert_eq!(
        outcome,
        Outcome::Failed {
            step: StepId::from("ask"),
            reason: "Step 2 asks a question that came out too long to show. Put less of what \
                     earlier steps gave back into it."
                .to_owned(),
        }
    );
    assert_eq!(sim.state().open_waits().len(), 0);
    // One that fits is asked in full.
    let mut sim = Sim::new(after_a_look(asking));
    let look = sim.run_step();
    sim.finish_step(&look, weather("a".repeat(MAX_SAID_BYTES - 11)));
    let Asked::Question { text, .. } = sim.open_wait().asked else {
        panic!("expected the question");
    };
    assert_eq!(text.len(), MAX_SAID_BYTES);

    // A Stop ends the run whatever it says, so a message that came out too
    // long is cut, on a whole letter, and the run still ends as it should.
    let stopping = Step::Stop(StopStep {
        id: StepId::from("end"),
        message: Template(vec![Part::From(summary())]),
    });
    let (_, outcome) =
        ends_after_a_summary_of(after_a_look(stopping), "\u{00E9}".repeat(MAX_SAID_BYTES));
    let Outcome::StoppedByStep { step, message } = outcome else {
        panic!("expected the stop, got {outcome:?}");
    };
    assert_eq!(step, StepId::from("end"));
    assert!(message.len() <= MAX_SAID_BYTES, "{}", message.len());
    assert!(message.len() > MAX_SAID_BYTES - 8, "{}", message.len());
    assert!(message.ends_with('…') && message.starts_with('\u{00E9}'));
}

#[test]
fn what_a_run_is_started_with_is_bounded() {
    let begin = |input: BTreeMap<String, Value>| {
        start(
            &one_step("notify.show"),
            &catalogue(),
            RunId::from("run-1"),
            TriggerEventId::by_hand("press-1"),
            input,
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
    };
    let started = begin(largest_values()).unwrap();
    let mut too_much = largest_values();
    too_much.insert("more".to_owned(), Value::text("and this"));
    assert_eq!(
        begin(too_much.clone()),
        Err(WorkflowError::RunInputTooLarge)
    );
    assert_eq!(
        WorkflowError::RunInputTooLarge.to_string(),
        "what this run was started with is too large for Sovra to keep"
    );
    // The journal refuses the same start written by hand, and the run has
    // then not started.
    let RunEvent::Started {
        run,
        workflow,
        definition,
        trigger,
        started_by,
        run_time_ms,
        actions,
        trial: _,
        input: _,
    } = started.clone()
    else {
        panic!("expected the start");
    };
    let by_hand = RunEvent::Started {
        run,
        workflow,
        definition,
        trigger,
        input: too_much,
        started_by,
        run_time_ms,
        actions,
        trial: None,
    };
    let empty = RunState::default();
    let entry = empty.entry(1, Timestamp(1_000), by_hand);
    assert_eq!(empty.check(&entry), Err(WorkflowError::RunInputTooLarge));
    assert_eq!(fold(&[entry]).status(), RunStatus::NotStarted);
    let entry = empty.entry(1, Timestamp(1_000), started);
    assert_eq!(empty.check(&entry), Ok(()));

    // A start that could not be written down as one entry is refused too:
    // here the catalogue describes an action with far too many inputs.
    let heavy = ActionName::from("heavy.tool");
    let mut spec = catalogue()
        .get(&ActionName::from("notify.show"))
        .unwrap()
        .clone();
    spec.name = heavy.clone();
    for index in 0..40_000 {
        spec.inputs.insert(
            format!("an-input-with-a-long-name-{index:060}"),
            InputSpec::optional(Shape::Text),
        );
    }
    let mut definition = one_step("notify.show");
    let Step::Do(step) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    step.action = heavy;
    assert_eq!(
        start(
            &definition,
            &ActionCatalogue::new([spec]),
            RunId::from("run-1"),
            TriggerEventId::by_hand("press-1"),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        ),
        Err(WorkflowError::EntryTooLarge)
    );
}

#[test]
fn a_reason_is_cut_to_a_stated_length_and_never_refused() {
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    let reason_of = |event: &RunEvent| match event {
        RunEvent::StepFailed { reason, .. }
        | RunEvent::OutcomeUnknown { reason, .. }
        | RunEvent::RefusedByGate { reason, .. }
        | RunEvent::UndoFailed { reason, .. } => reason.clone(),
        other => panic!("{other:?} has no reason"),
    };
    let undo = undo_of(&sim, &planned, "mail.move_back");
    let short = "The label is not there.";
    let exactly = "x".repeat(MAX_REASON_BYTES);
    let long = "x".repeat(MAX_REASON_BYTES + 1);
    // Letters of two bytes, so that the cut would fall inside one.
    let accented = "\u{00E9}".repeat(MAX_REASON_BYTES);
    let huge = worst_text(8 * 1024 * 1024);
    for make in [
        |planned: &StepPlanned, _: &UndoStarted, reason: &str| RunEvent::failed(planned, reason),
        |planned: &StepPlanned, _: &UndoStarted, reason: &str| RunEvent::unknown(planned, reason),
        |planned: &StepPlanned, _: &UndoStarted, reason: &str| {
            RunEvent::refused_by_gate(planned, reason)
        },
        |_: &StepPlanned, undo: &UndoStarted, reason: &str| RunEvent::undo_failed(undo, reason),
    ] {
        let said = |reason: &str| reason_of(&make(&planned, &undo, reason));
        assert_eq!(said(short), short);
        assert_eq!(said(&exactly), exactly);
        let cut = said(&long);
        assert_eq!(cut.len(), MAX_REASON_BYTES);
        assert!(cut.ends_with('…') && cut.starts_with("xxx"));
        let cut = said(&accented);
        assert!(cut.len() <= MAX_REASON_BYTES && cut.len() > MAX_REASON_BYTES - 8);
        assert!(cut.ends_with("\u{00E9}…"));
        assert_eq!(said(&huge).len(), MAX_REASON_BYTES);
    }
    // The journal takes a reason that was cut: how a try ended can always be
    // written down.
    sim.push(RunEvent::failed(&planned, huge)).unwrap();
    assert_eq!(MAX_REASON_BYTES, 2_000);
}

/// The name each kind of event is saved under. Exhaustive, so a new kind
/// cannot be added without the test below being told.
fn kind_of(event: &RunEvent) -> &'static str {
    match event {
        RunEvent::Started { .. } => "started",
        RunEvent::Resumed => "resumed",
        RunEvent::StepPlanned(_) => "step_planned",
        RunEvent::StepFinished { .. } => "step_finished",
        RunEvent::StepFailed { .. } => "step_failed",
        RunEvent::OutcomeUnknown { .. } => "outcome_unknown",
        RunEvent::RefusedByGate { .. } => "refused_by_gate",
        RunEvent::WaitOpened(_) => "wait_opened",
        RunEvent::WaitAnswered { .. } => "wait_answered",
        RunEvent::WaitExpired { .. } => "wait_expired",
        RunEvent::TimerSet(_) => "timer_set",
        RunEvent::TimerFired { .. } => "timer_fired",
        RunEvent::UndoStarted(_) => "undo_started",
        RunEvent::UndoFinished { .. } => "undo_finished",
        RunEvent::UndoFailed { .. } => "undo_failed",
        RunEvent::LimitReached { .. } => "limit_reached",
        RunEvent::Stopped { .. } => "stopped",
        RunEvent::Finished { .. } => "finished",
        RunEvent::Would(_) => "would",
        RunEvent::WaitCutShort { .. } => "wait_cut_short",
    }
}

/// One event of every kind, each as large as the engine's own bounds let it
/// be, and holding the text that is largest once saved.
fn the_largest_of_every_kind() -> Vec<RunEvent> {
    let sim = Sim::new(one_step("mail.move"));
    let state = sim.state();
    // A name as long as a step's may be, and as deep as a file is read.
    let step = StepId::new("s".repeat(MAX_STEP_NAME_CHARS));
    let path = StepPath(vec![step.clone(); MAX_READ_DEPTH + 1]);
    let action = ActionName::new("a".repeat(MAX_STEP_NAME_CHARS));
    let reason = worst_text(8 * 1024 * 1024);
    let people: Vec<Who> = (0..10)
        .map(|index| Who::Person {
            name: format!("{}{index}", worst_text(40)),
        })
        .collect();
    // A way back that takes ten things, each from deep inside a result.
    let undo = UndoDeclaration {
        action: action.clone(),
        inputs: (0..10)
            .map(|index| {
                let field = vec!["f".repeat(MAX_STEP_NAME_CHARS); MAX_RESULT_DEPTH];
                (format!("input-{index}"), UndoSource::Result(field))
            })
            .collect(),
    };
    let planned = StepPlanned {
        step: step.clone(),
        path: path.clone(),
        occurrence: Occurrence::default(),
        attempt: u32::MAX,
        key: step_key(
            state.workflow().unwrap(),
            state.trigger().unwrap(),
            &path,
            0,
        ),
        action: action.clone(),
        connection: Some(ConnectionKind(
            crate::connection_catalogue::CatalogueKind::CompatibleService,
        )),
        inputs: largest_values(),
        class: EffectClass::CanBeUndone,
        leaves_computer: true,
        undo: Some(undo),
        approved_by: Some(WaitId::question(&step, u32::MAX)),
        deadline: Timestamp(i64::MAX),
    };
    let started_undo = UndoStarted {
        step: step.clone(),
        occurrence: Occurrence::default(),
        key: back_key(state.workflow().unwrap(), state.trigger().unwrap(), &path),
        action: action.clone(),
        inputs: largest_values(),
    };
    // As many actions as a workflow has steps, each with its way back, and
    // each recorded with the richest facts the test catalogue holds.
    let facts = catalogue().facts(&ActionName::from("files.move"));
    let most_steps = usize::try_from(MAX_STEPS).unwrap();
    let actions: BTreeMap<ActionName, ActionFacts> = (0..2 * most_steps)
        .map(|index| {
            let name = format!("{index:0MAX_STEP_NAME_CHARS$}");
            (ActionName::new(name), facts.clone())
        })
        .collect();
    let question = WaitOpened::new(
        state.run_id().unwrap(),
        state.definition_hash().unwrap(),
        WaitId::question(&step, u32::MAX),
        Asked::Question {
            text: worst_text(MAX_SAID_BYTES),
            answer: AskKind::Form {
                fields: (0..10)
                    .map(|index| FormField {
                        name: format!("{}{index}", "n".repeat(MAX_STEP_NAME_CHARS - 1)),
                        label: worst_text(200),
                        kind: FieldKind::Text,
                    })
                    .collect(),
            },
        },
        people,
        Some(Expiry {
            at: Timestamp(i64::MAX),
            then: WhenExpired::AskSomeoneElse,
        }),
        Some(Covered::of(&planned)),
    );
    vec![
        RunEvent::Started {
            run: RunId::new("r".repeat(1024)),
            workflow: WorkflowId::new("w".repeat(64)),
            definition: state.definition_hash().unwrap(),
            trigger: TriggerEventId::new("t".repeat(1024)),
            input: largest_values(),
            started_by: StartedBy::AtATime {
                due_at: Timestamp(i64::MAX),
                held: None,
            },
            run_time_ms: u64::MAX,
            trial: None,
            actions,
        },
        RunEvent::Resumed,
        RunEvent::finished(&planned, Value::text(worst_text(MAX_RESULT_BYTES - 8))),
        RunEvent::failed(&planned, reason.clone()),
        RunEvent::unknown(&planned, reason.clone()),
        RunEvent::refused_by_gate(&planned, reason.clone()),
        RunEvent::WaitAnswered {
            wait: question.wait.clone(),
            by: Who::Person {
                name: worst_text(40),
            },
            from: ActedFrom::ThisComputer,
            answer: Answer::Form {
                values: largest_values(),
            },
            content: question.content,
        },
        RunEvent::WaitExpired {
            wait: question.wait.clone(),
        },
        RunEvent::WaitOpened(question),
        RunEvent::TimerSet(TimerSet {
            step: step.clone(),
            occurrence: Occurrence::default(),
            due_at: Timestamp(i64::MAX),
            cut_short: true,
        }),
        RunEvent::TimerFired {
            step: step.clone(),
            occurrence: Occurrence::default(),
        },
        RunEvent::undo_failed(&started_undo, reason),
        RunEvent::UndoFinished {
            step: step.clone(),
            occurrence: Occurrence::default(),
        },
        RunEvent::UndoStarted(started_undo),
        RunEvent::LimitReached {
            limit: LimitHit::CallsPerAction { action },
        },
        RunEvent::Stopped {
            by: Who::Person {
                name: worst_text(40),
            },
            from: ActedFrom::ThisComputer,
        },
        RunEvent::Finished {
            outcome: Outcome::StoppedByStep {
                step: step.clone(),
                message: worst_text(MAX_SAID_BYTES),
            },
        },
        RunEvent::Finished {
            outcome: Outcome::Failed {
                step,
                reason: worst_text(MAX_REASON_BYTES),
            },
        },
        RunEvent::StepPlanned(planned),
    ]
}

#[test]
fn the_largest_entry_of_every_kind_fits_in_a_store_with_room_to_spare() {
    // The bound itself leaves a quarter of what a store keeps unused.
    assert_eq!(MAX_ENTRY_BYTES, 3 * 1024 * 1024);
    const { assert!(MAX_ENTRY_BYTES + 1024 * 1024 <= STORE_ENTRY_BYTES) };

    let state = RunState::default();
    let mut kinds = BTreeSet::new();
    let mut largest = (0, "");
    for event in the_largest_of_every_kind() {
        let kind = kind_of(&event);
        kinds.insert(kind);
        // With the largest owner number and the latest time a journal holds.
        let mut entry = state.entry(u64::MAX, Timestamp(i64::MAX), event);
        entry.run = RunId::new("r".repeat(1024));
        entry.seq = u64::MAX;
        entry.prev = Some(ContentHash::of(b"the entry before"));
        let size = entry.saved_size();
        // The size is that of the text a store keeps.
        assert_eq!(size, serde_json::to_string(&entry).unwrap().len(), "{kind}");
        assert!(
            size <= MAX_ENTRY_BYTES,
            "{kind} takes {size} bytes, more than the journal takes in"
        );
        largest = largest.max((size, kind));
    }
    assert_eq!(kinds.len(), 18, "{kinds:?}");
    // The largest of all is well under what the journal takes in, which is
    // well under what a store keeps: no entry the engine writes is ever
    // refused for its size.
    let (size, kind) = largest;
    assert!(
        size <= STORE_ENTRY_BYTES / 2,
        "{kind} takes {size} bytes, more than half of what a store keeps"
    );
    // And it is the text that needs six letters for each of its own that
    // makes it so large: about six times what a result may hold.
    assert!(
        size > 5 * MAX_RESULT_BYTES,
        "{kind} takes only {size} bytes"
    );
}

#[test]
fn the_journal_refuses_an_entry_that_is_too_large_in_plain_words() {
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    // Written by hand, past the helper that cuts a reason.
    let oversize = RunEvent::StepFailed {
        step: planned.step.clone(),
        occurrence: Occurrence::default(),
        attempt: planned.attempt,
        reason: "x".repeat(MAX_ENTRY_BYTES),
    };
    let entry = sim.entry(oversize.clone());
    assert!(entry.saved_size() > MAX_ENTRY_BYTES);
    assert_eq!(sim.state().check(&entry), Err(WorkflowError::EntryTooLarge));
    assert_eq!(
        WorkflowError::EntryTooLarge.to_string(),
        "that is too much for Sovra to keep as one entry of a run's history"
    );
    // Should one reach a journal all the same, nothing in it is acted on:
    // the try is still open, and its real end can still be written.
    assert_eq!(sim.push(oversize), Err(WorkflowError::EntryTooLarge));
    let state = sim.state();
    assert_eq!(state.rejected().len(), 1);
    assert_eq!(state.attempts(&planned.step)[0].outcome, None);
    sim.push(RunEvent::failed(&planned, "x".repeat(MAX_ENTRY_BYTES)))
        .unwrap();
    // One byte under the bound is taken: the bound is exact.
    let mut sim = Sim::new(one_step("mail.move"));
    let planned = sim.run_step();
    let fitting = |reason_bytes: usize| RunEvent::StepFailed {
        step: planned.step.clone(),
        occurrence: Occurrence::default(),
        attempt: planned.attempt,
        reason: "x".repeat(reason_bytes),
    };
    let rest = sim.entry(fitting(0)).saved_size();
    let exact = sim.entry(fitting(MAX_ENTRY_BYTES - rest));
    assert_eq!(exact.saved_size(), MAX_ENTRY_BYTES);
    assert_eq!(sim.state().check(&exact), Ok(()));
    let over = sim.entry(fitting(MAX_ENTRY_BYTES - rest + 1));
    assert_eq!(sim.state().check(&over), Err(WorkflowError::EntryTooLarge));
}

// A trial run: the run behind **Try it**.
mod trial;

// Where a person was when they acted.
mod acted_from;

// A run whose workflow Sovra no longer has.
mod workflow_gone;

// What the question about a step that went wrong shows of that step.
mod trouble;

// What was in a step's file when a person was asked about it.
mod files_seen;

// What the person said themselves, of what a step is given.
mod said;

// Steps that look and change things in connected apps.
mod connected;

// ---------------------------------------------------------------------------
// What became of a question, in words
// ---------------------------------------------------------------------------

fn end_of(sim: &Sim, wait: &WaitOpened) -> Option<String> {
    sim.state().end_of_question(&wait.wait)
}

#[test]
fn an_answer_is_told_as_a_person_would_tell_it() {
    for (answer, from, says) in [
        (Answer::Yes, ActedFrom::ThisComputer, "You said yes."),
        (Answer::No, ActedFrom::ThisComputer, "You said no."),
    ] {
        let mut sim = Sim::new(ask(OnExpiry::Refuse));
        let wait = sim.open_wait();
        assert_eq!(end_of(&sim, &wait), None, "it is open");
        assert_eq!(
            sim.state()
                .end_of_question(&WaitId::question(&StepId::from("other"), 1)),
            None,
            "it was never asked"
        );
        sim.push(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from,
            answer,
            content: wait.content,
        })
        .unwrap();
        assert_eq!(end_of(&sim, &wait).as_deref(), Some(says));
    }

    // Somebody else, and from a phone, is said to be so.
    let sam = Who::Person { name: "Sam".into() };
    let mut definition = ask(OnExpiry::Refuse);
    let Step::AskMeFirst(step) = &mut definition.steps[0] else {
        panic!("expected the question first");
    };
    step.who = vec![sam.clone()];
    let mut sim = Sim::new(definition);
    let wait = sim.open_wait();
    let device = ActedFrom::phone("Sam's phone");
    let from = device.words().expect("a phone is named");
    sim.push(RunEvent::WaitAnswered {
        wait: wait.wait.clone(),
        by: sam,
        from: device,
        answer: Answer::Yes,
        content: wait.content,
    })
    .unwrap();
    assert_eq!(
        end_of(&sim, &wait),
        Some(format!("\"Sam\" said yes {from}."))
    );
}

#[test]
fn what_was_typed_is_told_beside_what_was_asked() {
    let field = |name: &str, label: &str, kind| FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    };
    let told = |fields: Vec<FormField>, values: Vec<(&str, Value)>| {
        let mut definition = ask(OnExpiry::Refuse);
        let Step::AskMeFirst(step) = &mut definition.steps[0] else {
            panic!("expected the question first");
        };
        step.answer = AskKind::Form { fields };
        let mut sim = Sim::new(definition);
        let wait = sim.open_wait();
        let values = values.into_iter();
        let values = values
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        sim.answer(&wait, Who::Me, Answer::Form { values }).unwrap();
        end_of(&sim, &wait).expect("it was answered")
    };
    let how = || vec![field("how", "How are you?", FieldKind::Text)];
    assert_eq!(
        told(how(), vec![("how", Value::text("Good"))]),
        "You said \"Good\"."
    );
    assert_eq!(
        told(how(), vec![("how", Value::text("Good.\nAnd you?"))]),
        "You said:\n\nGood.\nAnd you?"
    );
    assert_eq!(
        told(
            vec![
                field("amount", "Amount", FieldKind::Number),
                field("paid", "Is it paid?", FieldKind::YesNo),
            ],
            vec![("amount", Value::number(5)), ("paid", Value::YesNo(true))],
        ),
        "You answered:\n\nAmount: 5\n\nIs it paid? yes"
    );
}

/// What a chat shows as the person's own words is only what they said.
#[test]
fn an_answer_is_read_back_out_of_the_words_that_tell_it() {
    let field = |name: &str, label: &str, kind| FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    };
    let form = |fields: &[FormField], values: &[(&str, Value)]| {
        let values = values.iter();
        (
            AskKind::Form {
                fields: fields.to_vec(),
            },
            Answer::Form {
                values: values
                    .map(|(name, value)| ((*name).to_owned(), value.clone()))
                    .collect(),
            },
        )
    };
    let typed = |words: &str| {
        form(
            &[field("why", "Why?", FieldKind::Text)],
            &[("why", Value::text(words))],
        )
    };
    let choice = |option: &str| {
        (
            AskKind::Choice {
                options: vec![option.to_owned(), "Something else".to_owned()],
            },
            Answer::Choice {
                option: option.to_owned(),
            },
        )
    };
    let two = form(
        &[
            field("amount", "Amount", FieldKind::Number),
            field("paid", "Is it paid?", FieldKind::YesNo),
        ],
        &[("amount", Value::number(5)), ("paid", Value::YesNo(true))],
    );
    let phone = || ActedFrom::phone("Sam's phone");
    for ((kind, answer), words) in [
        ((AskKind::Approval, Answer::Yes), "Yes"),
        ((AskKind::Approval, Answer::No), "No"),
        (choice("Yes"), "Yes"),
        (choice("Due this week"), "Due this week"),
        (
            typed("Because the move is nearly done."),
            "Because the move is nearly done.",
        ),
        (typed("Good.\n\nAnd you?"), "Good.\n\nAnd you?"),
        (
            typed("He said \"no\" from \"Rome\""),
            "He said \"no\" from \"Rome\"",
        ),
        (typed("yes."), "yes."),
        (two, "Amount: 5\nIs it paid? yes"),
    ] {
        for from in [ActedFrom::ThisComputer, phone(), ActedFrom::phone("")] {
            let mut definition = ask(OnExpiry::Refuse);
            let Step::AskMeFirst(step) = &mut definition.steps[0] else {
                panic!("expected the question first");
            };
            step.answer = kind.clone();
            let mut sim = Sim::new(definition);
            let wait = sim.open_wait();
            sim.push(RunEvent::WaitAnswered {
                wait: wait.wait.clone(),
                by: Who::Me,
                from: from.clone(),
                answer: answer.clone(),
                content: wait.content,
            })
            .unwrap();
            let told = end_of(&sim, &wait).expect("it was answered");
            // As the chat keeps it, too.
            let kept = crate::workflow_chat::lines_stay_apart(&told);
            for told in [told, kept] {
                let own = own_answer(&told).unwrap_or_else(|| panic!("{told}"));
                assert_eq!(own.words, words, "{told}");
                assert_eq!(own.from, from.words(), "{told}");
            }
        }
    }
    // What became of it otherwise, and what somebody else said, is no answer
    // of the person's.
    for told in [
        "Nobody answered in time, and no answer counts as a no.",
        "The run ended before this was answered.",
        "\"Sam\" said yes.",
        "You answered.",
        "You said that this was done.",
        "You",
        "",
    ] {
        assert_eq!(own_answer(told), None, "{told}");
    }
}

#[test]
fn a_question_nobody_answered_says_what_that_meant() {
    let expired = |then: OnExpiry| {
        let mut sim = Sim::new(ask(then));
        let wait = sim.open_wait();
        sim.now = wait.expires_at().unwrap().0;
        sim.act();
        (sim, wait)
    };
    let (sim, wait) = expired(OnExpiry::Refuse);
    assert_eq!(
        end_of(&sim, &wait).as_deref(),
        Some("Nobody answered in time, and no answer counts as a no.")
    );
    let (sim, wait) = expired(OnExpiry::Skip);
    assert_eq!(
        end_of(&sim, &wait).as_deref(),
        Some("Nobody answered, so it carried on.")
    );
    let (mut sim, first) = expired(OnExpiry::AskSomeoneElse {
        who: vec![Who::Person { name: "Sam".into() }],
        expires_after_ms: 120_000,
    });
    let second = sim.open_wait();
    assert_eq!(
        end_of(&sim, &first).as_deref(),
        Some("Nobody answered at first, so it also asked \"Sam\".")
    );
    assert_eq!(end_of(&sim, &second), None, "that one is open");

    // The run was stopped while the question was open.
    let mut sim = Sim::new(ask(OnExpiry::Refuse));
    let wait = sim.open_wait();
    sim.push(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    })
    .unwrap();
    sim.outcome();
    assert_eq!(
        end_of(&sim, &wait).as_deref(),
        Some("The run ended before this was answered.")
    );
}

#[test]
fn a_choice_about_a_step_that_went_wrong_is_told_as_its_button_reads() {
    let (mut sim, _) = lost("mail.move");
    let wait = sim.open_wait();
    let label = wait.asked.label_of(Choice::TryAgain).to_owned();
    sim.decide(&wait, Choice::TryAgain);
    assert_eq!(end_of(&sim, &wait), Some(format!("You chose \"{label}\".")));
}
