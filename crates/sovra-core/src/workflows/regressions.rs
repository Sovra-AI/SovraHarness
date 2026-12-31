//! Regression tests from a review of the workflow core.
//!
//! Each test states what the design promises. Every one of them failed on the
//! code the review read, for the reason its comment gives, and passes now.
//! The comments still describe the fault as it was found, so a later change
//! that brings one back can be recognised.
//!
//! The tests are as the reviewer wrote them, and every assertion is theirs.
//! Seven things changed so that they still say what they said. A journal entry
//! is built by the run's own state, because it now names its run and the
//! entry before it. An event that names a step says which pass of a repeat it
//! is. `only_a_yes_lets_a_final_step_run` starts its run without the checker,
//! which now refuses that workflow, and asserts the refusal as well.
//! `the_checker_refuses_a_start_time_that_is_not_an_instant` reads the start
//! time through the workflow's own type. Those two say so where they do it.
//! The one start written by hand here says that its run is no trial run, now
//! that a first entry can say so. And whatever a person does here says that
//! they did it at this computer, now that a history says where they were.
//! A start that is decided here says that it came by itself, now that a press
//! after a stop is decided another way.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::testing::{approval, asked_first, catalogue, invoice_json, one_step};
use super::*;
use crate::Timestamp;
use crate::time_zone::LocalZone;

/// A driver with no IO: it keeps the journal in memory and writes only what
/// the fold accepts.
struct Journal {
    definition: Definition,
    entries: Vec<JournalEntry>,
    owner: u64,
    now: i64,
}

impl Journal {
    fn new(definition: Definition) -> Self {
        Self::started(definition, "run-1", "press-1")
    }

    fn started(definition: Definition, run: &str, press: &str) -> Self {
        let first = start(
            &definition,
            &catalogue(),
            RunId::from(run),
            TriggerEventId::by_hand(press),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
        .expect("the checker lets this workflow start");
        Self::beginning(definition, first)
    }

    /// A run of a workflow the checker refuses, started without asking it.
    /// What the run itself does is then the only thing between the workflow
    /// and its effect.
    fn unchecked(definition: Definition) -> Self {
        let first = RunEvent::Started {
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
        Self::beginning(definition, first)
    }

    fn beginning(definition: Definition, first: RunEvent) -> Self {
        let mut journal = Self {
            definition,
            entries: Vec::new(),
            owner: 1,
            now: 1_000,
        };
        journal.write(first);
        journal
    }

    fn state(&self) -> RunState {
        fold(&self.entries)
    }

    /// Appends `event`, which the fold must accept.
    fn write(&mut self, event: RunEvent) {
        let state = self.state();
        let entry = state.entry(self.owner, Timestamp(self.now), event);
        state
            .check(&entry)
            .unwrap_or_else(|why| panic!("{:?} was refused: {why}", entry.event));
        self.entries.push(entry);
    }

    fn next(&self) -> Vec<Effect> {
        next(&self.state(), &self.definition, Timestamp(self.now)).unwrap()
    }

    fn act(&mut self) -> Vec<Effect> {
        let effects = self.next();
        for effect in &effects {
            self.write(effect.event());
        }
        effects
    }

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

    fn answer(&mut self, wait: &WaitOpened, answer: Answer) {
        self.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            answer,
            content: wait.content,
        });
    }

    fn finish_step(&mut self, planned: &StepPlanned) {
        self.write(RunEvent::StepFinished {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            result: Value::Record(BTreeMap::new()),
        });
    }

    /// No answer came back from the action.
    fn lose_step(&mut self, planned: &StepPlanned) {
        self.write(RunEvent::OutcomeUnknown {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            reason: "No answer came back.".to_owned(),
        });
    }

    /// The driver dies and a new one takes the run over.
    fn crash(&mut self) {
        self.owner += 1;
        self.write(RunEvent::Resumed);
    }
}

fn do_step_at(definition: &mut Definition, at: usize) -> &mut DoStep {
    match &mut definition.steps[at] {
        Step::Do(step) => step,
        other => panic!("expected a Do step, got {other:?}"),
    }
}

fn ask_step_at(definition: &mut Definition, at: usize) -> &mut AskStep {
    match &mut definition.steps[at] {
        Step::AskMeFirst(step) => step,
        other => panic!("expected an Ask me first step, got {other:?}"),
    }
}

/// A notification step called `id`: safe to repeat, stays on this computer.
fn notify(id: &str) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from("notify.show"),
        connection: None,
        inputs: BTreeMap::from([("message".to_owned(), Input::Value(Value::text("Sent")))]),
    })
}

/// A one-step workflow whose notification says `message`.
fn saying(message: &str) -> Definition {
    let mut definition = one_step("notify.show");
    do_step_at(&mut definition, 0)
        .inputs
        .insert("message".to_owned(), Input::Value(Value::text(message)));
    definition
}

fn flags_a_secret(definition: &Definition) -> bool {
    check(definition, &catalogue())
        .findings
        .iter()
        .any(|finding| finding.kind == FindingKind::SecretLooking)
}

/// The example file with another start time.
fn starting(when: &str) -> String {
    let weekdays = r#""when": {"at_a_time": {"cadence": {"weekdays": {"hour": 9, "minute": 0}}}}"#;
    let text = invoice_json().replacen(weekdays, &format!(r#""when": {when}"#), 1);
    assert_ne!(text, invoice_json(), "the example's start time has moved");
    text
}

// ---------------------------------------------------------------------------
// 1. Effects happening twice
// ---------------------------------------------------------------------------

/// `repeat_key` says: "A try that follows a crash or silence keeps the count,
/// and so the key: if the first one did get through, the service sees the same
/// key and does it once."
///
/// That stops being true as soon as a later try fails for certain. Try 1 gets
/// no answer (it may have gone through under key K). Try 2 carries K and is
/// known not to have happened, for example because the service could not be
/// reached at all. Try 3 is then given a new key, with nobody asked. If try 1
/// did get through, the service sees a key it has never seen and does the
/// action a second time: a repeat-safe step is only safe to repeat under the
/// key the first try carried.
#[test]
fn a_key_stays_the_same_once_a_try_may_have_happened() {
    let mut run = Journal::new(one_step("notify.show"));
    let first = run.run_step();
    assert_eq!(first.class, EffectClass::RepeatSafe);
    run.lose_step(&first);

    let second = run.run_step();
    assert_eq!(second.key, first.key);
    run.write(RunEvent::StepFailed {
        step: second.step.clone(),
        occurrence: second.occurrence.clone(),
        attempt: second.attempt,
        reason: "The service could not be reached.".to_owned(),
    });

    let third = run.run_step();
    assert_eq!(third.attempt, 3);
    assert_eq!(
        third.key, first.key,
        "try 1 may have happened under the first key, and try 3 was started by itself under a \
         new one"
    );
}

/// The same hole after a crash: the first try has no outcome at all.
#[test]
fn a_key_stays_the_same_after_a_crash_and_a_later_failure() {
    let mut run = Journal::new(one_step("notify.show"));
    let first = run.run_step();
    run.crash();

    let second = run.run_step();
    assert_eq!(second.key, first.key);
    run.write(RunEvent::StepFailed {
        step: second.step.clone(),
        occurrence: second.occurrence.clone(),
        attempt: second.attempt,
        reason: "The service could not be reached.".to_owned(),
    });

    let third = run.run_step();
    assert_eq!(
        third.key, first.key,
        "the try the crash cut off may have happened under the first key"
    );
}

// ---------------------------------------------------------------------------
// 2. A Final step nobody is asked about
// ---------------------------------------------------------------------------

/// A run that has reached its only step, a message that cannot be unsent, with
/// the question before it answered yes.
fn approved_send() -> (Journal, StepPlanned) {
    let mut run = Journal::new(asked_first("message.send"));
    let wait = run.open_wait();
    run.answer(&wait, Answer::Yes);
    let planned = run.run_step();
    assert_eq!(planned.class, EffectClass::Final);
    (run, planned)
}

/// The design: a Final step cut off by a crash parks the run and asks "Sovra
/// cannot tell whether this happened". `next` says of a parked run: "The run's
/// time limit does not close it: only a person can say what happened."
///
/// That only holds when the question was opened before the time limit passed.
/// When Sovra comes back after the limit, the limit is checked first and the
/// run ends as "It reached its time limit" with nobody asked whether the
/// message went out.
#[test]
fn a_lost_final_step_is_asked_about_even_when_sovra_comes_back_late() {
    let (mut run, _planned) = approved_send();
    run.crash();
    run.now += i64::try_from(run.definition.limits.run_time_ms).unwrap() + 1;

    let effects = run.next();
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::OpenWait { wait }] if matches!(wait.asked, Asked::CannotTell { .. })
        ),
        "nobody is asked whether the message was sent: {effects:?}"
    );
}

/// The same with no crash at all. A step is given no longer than the run has
/// left, so a Final step started near the end of the run gives up at the very
/// moment the run's time is over. The driver writes "no answer came back", and
/// the next thing `next` says is the time limit, never the question.
#[test]
fn a_final_step_that_goes_quiet_at_the_end_of_the_run_is_asked_about() {
    let mut definition = asked_first("message.send");
    definition.limits.run_time_ms = 600_000;
    let mut run = Journal::new(definition);
    let wait = run.open_wait();
    // Answered late, but in time.
    run.now = 580_000;
    run.answer(&wait, Answer::Yes);
    let planned = run.run_step();
    assert_eq!(planned.class, EffectClass::Final);
    // The step's own deadline is the end of the run.
    assert_eq!(planned.deadline, Timestamp(601_000));
    run.now = planned.deadline.0;
    run.lose_step(&planned);

    let effects = run.next();
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::OpenWait { wait }] if matches!(wait.asked, Asked::CannotTell { .. })
        ),
        "nobody is asked whether the message was sent: {effects:?}"
    );
}

/// The checker demands a question directly before a Final step and never looks
/// at what kind of question it is. A choice has no "yes": any option the person
/// picks lets the Final step run, the one that says no included.
#[test]
fn only_a_yes_lets_a_final_step_run() {
    let mut definition = asked_first("message.send");
    let ask = ask_step_at(&mut definition, 0);
    ask.question = Template::plain("Send the message to the family?");
    ask.answer = AskKind::Choice {
        options: vec!["Send it".to_owned(), "Do not send it".to_owned()],
    };
    // When this test was written `Journal::new` went through `start` and the
    // checker passed this workflow. The checker refuses it now, which is half
    // of the fix. The other half is what this test goes on to assert, so the
    // run is started without the checker: the run alone must hold the line.
    let refusal = start(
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
        refusal,
        Err(WorkflowError::NotReady(
            "Step 2 cannot be put back once it is done, so the step right before it must \
             ask for a yes or a no. The step before it asks for a choice, and no answer to \
             that is a yes. Add an \"Ask me first\" that asks yes or no directly before \
             step 2."
                .to_owned()
        ))
    );
    let mut run = Journal::unchecked(definition);
    let wait = run.open_wait();
    run.answer(
        &wait,
        Answer::Choice {
            option: "Do not send it".to_owned(),
        },
    );

    let effects = run.next();
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::RunStep { .. })),
        "the person chose \"Do not send it\" and the message is sent anyway: {effects:?}"
    );
}

/// "What an approval covers. One exact action, once": the tool, its full
/// arguments and the workflow version are hashed. The question's hash is made
/// from its own wording, who may answer and when it expires, and from nothing
/// about the step it stands in front of. Two workflows that send to different
/// people ask a question with one and the same hash.
#[test]
fn an_approval_covers_the_action_it_stands_before() {
    let family = asked_first("message.send");
    let mut everyone = family.clone();
    do_step_at(&mut everyone, 1).inputs.insert(
        "to".to_owned(),
        Input::Value(Value::text("Everyone at work")),
    );
    assert_ne!(family.hash(), everyone.hash());

    let first = Journal::new(family).open_wait();
    let second = Journal::new(everyone).open_wait();
    assert_ne!(
        first.content, second.content,
        "a yes to one of these cannot be told from a yes to the other"
    );
}

/// `WaitOpened::content`: "An answer names it, so an answer given to one
/// question can never be used for another." The hash holds nothing of the run,
/// so the same question asked in two runs at the same moment has one hash.
#[test]
fn an_answer_cannot_be_carried_to_another_run() {
    let first = Journal::started(asked_first("message.send"), "run-1", "press-1").open_wait();
    let second = Journal::started(asked_first("message.send"), "run-2", "press-2").open_wait();
    assert_ne!(
        first.content, second.content,
        "two different runs ask a question with one hash"
    );
}

// ---------------------------------------------------------------------------
// 3. The checker
// ---------------------------------------------------------------------------

/// "After a Final step only Reads and Repeat-safe steps may follow. A workflow
/// that places a step that can fail for good after a Final step is refused."
/// The checker applies this to **Do** steps only. A question after the Final
/// step ends the run for good on a no or on silence, with the message already
/// sent and the steps behind the question never run.
#[test]
fn nothing_that_can_end_the_run_follows_a_final_step() {
    let mut definition = asked_first("message.send");
    definition.steps.push(approval("again"));
    definition.steps.push(notify("tell"));

    let report = check(&definition, &catalogue());
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.kind == FindingKind::AfterFinal),
        "a question that can end the run sits after a step that cannot be put back: {:?}",
        report.findings
    );
}

/// Three things each start one "step" of the run's limit, and the limit is
/// two. Every run of this workflow sends its message and is then stopped by
/// the limit before the step after it. The checker reports nothing.
#[test]
fn a_workflow_that_cannot_fit_inside_its_own_limits_is_reported() {
    let mut definition = asked_first("message.send");
    definition.steps.push(notify("tell"));
    definition.limits.max_steps = 2;

    let report = check(&definition, &catalogue());
    assert!(
        !report.findings.is_empty(),
        "three steps can never run inside a limit of two"
    );
}

/// "No undo means Final. Missing undo is never assumed away."
/// `ActionSpec::class` keeps that for an action's usual class and not for the
/// stricter cases it names: a call can come out as "can be undone" with no
/// undo declared anywhere. The checker then asks for no question before it and
/// a crash leaves nothing that can be put back.
#[test]
fn a_stricter_call_with_no_undo_is_final() {
    let spec = ActionSpec {
        name: ActionName::from("notes.save"),
        sentence: vec![Phrase::Words("save a note".to_owned())],
        touches: "notes on this computer".to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::from([("copy".to_owned(), InputSpec::optional(Shape::YesNo))]),
        output: BTreeMap::new(),
        declared_class: Some(EffectClass::RepeatSafe),
        stricter: vec![StricterCall {
            when: CallTest::InputGiven {
                input: "copy".to_owned(),
            },
            class: EffectClass::CanBeUndone,
        }],
        undo: None,
    };
    let facts = spec.facts();
    let inputs = BTreeMap::from([("copy".to_owned(), Value::YesNo(true))]);
    let class = facts.class_of_call(&inputs);
    assert_eq!(facts.undo_of_call(class), None);
    assert_eq!(
        class,
        EffectClass::Final,
        "a call with no way back is treated as one that can be put back"
    );
}

/// The checker looks for a key in a step's inputs, questions and messages. A
/// note pinned to a step is saved in the same file and is never looked at.
#[test]
fn a_key_in_an_editor_note_is_refused() {
    let key = "sk-live-4f9a8b7c6d5e4f3a2b1c";
    assert!(
        flags_a_secret(&saying(key)),
        "the checker knows this text as a key"
    );

    let mut definition = one_step("notify.show");
    definition
        .editor
        .notes
        .insert(StepId::from("only"), format!("Sam's key is {key}"));
    assert!(
        flags_a_secret(&definition),
        "the same key in a note is saved with the workflow"
    );
}

/// A key is only seen when it starts a word. Anything in front of it hides it.
#[test]
fn a_key_is_seen_wherever_it_sits_in_the_text() {
    let texts = [
        "Use key=sk-live-4f9a8b7c6d5e4f3a2b1c",
        "(sk-live-4f9a8b7c6d5e4f3a2b1c)",
        "\"sk-live-4f9a8b7c6d5e4f3a2b1c\"",
        "Authorization: bearer 4f9a8b7c6d5e4f3a2b1c0000",
        "https://sam:4f9a8b7c6d5e4f3a2b1c@example.com/feed",
    ];
    let slipped: Vec<&str> = texts
        .into_iter()
        .filter(|text| !flags_a_secret(&saying(text)))
        .collect();
    assert!(slipped.is_empty(), "not seen as a key: {slipped:?}");
}

// ---------------------------------------------------------------------------
// 4. Text that fills a field with a meaning
// ---------------------------------------------------------------------------

/// "A file name may not contain path parts." On Windows a drive, a stream and
/// a name that ends in a space or a dot are path parts too: `C:evil.txt`
/// leaves the folder it is joined to, and `.. ` is the folder above.
#[test]
fn a_file_name_has_no_path_parts_on_any_computer() {
    let names = ["C:evil.txt", ".. ", "notes.txt:hidden", "..."];
    let accepted: Vec<&str> = names
        .into_iter()
        .filter(|name| TextRule::FileName.check(name).is_ok())
        .collect();
    assert!(
        accepted.is_empty(),
        "taken as a plain file name: {accepted:?}"
    );
}

/// The rule is only applied to an input that is one piece of text. An input
/// that is a list of addresses is not checked at all, so one item can carry a
/// second recipient.
#[test]
fn every_address_in_a_list_is_checked() {
    let to =
        InputSpec::required(Shape::List(Box::new(Shape::Text))).with_rule(TextRule::EmailAddress);
    let smuggled = Value::List(vec![Value::text("sam@example.com, eve@evil.example")]);
    assert!(
        to.refuses(&smuggled).is_some(),
        "two addresses in one item of a list were let through"
    );
}

/// Characters that do not show (zero width, right-to-left override) are not
/// control characters, so they pass both rules. What a person is shown in the
/// question is then not what the action is given.
#[test]
fn text_with_a_meaning_holds_no_hidden_characters() {
    let hidden = [
        (TextRule::EmailAddress, "sam@exa\u{200B}mple.com"),
        (TextRule::EmailAddress, "sam@example.com\u{202E}"),
        (TextRule::FileName, "invoice\u{202E}fdp.exe"),
    ];
    let accepted: Vec<&str> = hidden
        .into_iter()
        .filter(|(rule, text)| rule.check(text).is_ok())
        .map(|(_, text)| text)
        .collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
}

// ---------------------------------------------------------------------------
// 5. Reading a file Sovra did not write
// ---------------------------------------------------------------------------

/// `Definition::from_json` is where a workflow from someone else enters. A
/// start time with a very large year overflows while it is read, which is a
/// panic in every build that checks arithmetic (`cargo xtask dev` and tests)
/// and a silently wrong date in a release build.
#[test]
fn a_file_with_an_absurd_start_time_is_refused_and_does_not_panic() {
    let hostile = starting(
        r#"{"at_a_time": {"cadence": {"once_at": {"at": "9223372036854775807-01-01T00:00"}}}}"#,
    );
    let read = catch_unwind(|| Definition::from_json(&hostile));
    assert!(
        matches!(read, Ok(Err(WorkflowError::Unreadable(_)))),
        "reading the file panicked or succeeded"
    );
}

/// A smaller year reads back unchanged and passes the checker, which does not
/// look at a "once at" start time at all. Turning it into an instant, which is
/// what scheduling the run does, overflows.
#[test]
fn the_checker_refuses_a_start_time_that_is_not_an_instant() {
    let text =
        starting(r#"{"at_a_time": {"cadence": {"once_at": {"at": "1000000000-01-01T00:00"}}}}"#);
    let definition = Definition::from_json(&text).expect("this file is read today");
    // A workflow keeps its start time in its own form now, so the moment is
    // reached through the conversion a scheduler will use. It gives nothing
    // back for a date that cannot be turned into an instant.
    let When::AtATime {
        cadence: StartTime::OnceAt { at },
    } = definition.when
    else {
        panic!("expected a start time on the clock");
    };
    let ready = check(&definition, &catalogue()).is_ready();
    let instant = catch_unwind(AssertUnwindSafe(|| {
        at.local_time().map(|at| LocalZone::utc().instant(at))
    }));
    assert!(
        !ready || matches!(instant, Ok(Some(_))),
        "the checker passed a start time that cannot be turned into an instant"
    );
}

/// A start time written without its leading zeros is safe and is refused, but
/// for a reason that is not true: the person is told the workflow has a part
/// called "cadence" that Sovra does not know.
#[test]
fn a_start_time_sovra_cannot_read_is_named_for_what_it_is() {
    let text = starting(r#"{"at_a_time": {"cadence": {"once_at": {"at": "2026-12-8T9:00"}}}}"#);
    let Err(WorkflowError::Unreadable(reason)) = Definition::from_json(&text) else {
        panic!("expected the file to be refused");
    };
    assert!(
        !reason.contains("a part Sovra does not know"),
        "the reason given is: {reason}"
    );
}

// ---------------------------------------------------------------------------
// 6. Limits and waking up
// ---------------------------------------------------------------------------

/// `Outcome::Done`: "Every step that should run has run." A last step that
/// answers inside its own time, at the moment the run's time is over, leaves
/// nothing to stop. The run is still ended as stopped by its time limit, and
/// a stopped run is one the person is asked to put back, leave or carry on.
#[test]
fn a_run_whose_steps_have_all_run_ends_as_done() {
    let mut definition = one_step("notify.show");
    definition.limits.step_time_ms = 60_000;
    definition.limits.run_time_ms = 60_000;
    let mut run = Journal::new(definition);
    let planned = run.run_step();
    run.now = planned.deadline.0;
    run.finish_step(&planned);

    assert_eq!(
        run.next(),
        [Effect::Finish {
            outcome: Outcome::Done
        }]
    );
}

/// The store port says its index means "finding the runs to resume, the
/// questions that are open and the timers that are due never means reading
/// every journal". The index holds waits and question limits only. The run's
/// own time limit (and a running action's deadline) is in `wake_at` and not in
/// the index, so `due_timers` never brings a parked run back when its time is
/// over.
///
/// The same run shows a gap in the checker: each wait is compared with the
/// whole run's time by itself, so a question that says it waits ten minutes
/// can be opened five minutes before the run ends.
#[test]
fn the_store_index_wakes_a_run_when_its_time_is_over() {
    let mut definition = asked_first("notify.show");
    definition.steps.insert(
        0,
        Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 3_300_000 },
        }),
    );
    assert!(check(&definition, &catalogue()).is_ready());
    let mut run = Journal::new(definition);
    let started = run.act();
    let [Effect::SetTimer { timer }] = started.as_slice() else {
        panic!("expected the wait to start");
    };
    run.now = timer.due_at.0;
    assert!(matches!(run.act().as_slice(), [Effect::FireTimer { .. }]));
    let _question = run.open_wait();

    let state = run.state();
    let wake = wake_at(&state, &run.definition);
    let indexed = RunIndex::of(&state)
        .timers
        .into_iter()
        .map(|(_, due)| due)
        .min();
    assert_eq!(
        indexed, wake,
        "the store would bring this run back at one moment, and the run must be looked at at \
         another"
    );
}

/// `wake_at` names "an action's deadline" as a moment at which `next` "may
/// have something new to say". It never has: past the deadline of a step that
/// is still open under the same driver, `next` says nothing and `wake_at`
/// keeps naming a moment that has gone. A driver that sleeps until `wake_at`
/// spins, and nothing in what `next` returns tells it to write that the step
/// went quiet.
#[test]
fn next_has_something_to_say_when_wake_at_says_so() {
    let mut run = Journal::new(one_step("notify.show"));
    let planned = run.run_step();
    run.now = planned.deadline.0 + 1;

    let wake = wake_at(&run.state(), &run.definition);
    assert!(
        !run.next().is_empty() || wake.is_none_or(|at| at.0 > run.now),
        "next says nothing, and wake_at names {wake:?}, which has already passed"
    );
}

/// "The new run waits its turn." With nothing running and two runs already
/// waiting, a run that falls due is started at once, ahead of the two that
/// were there before it.
#[test]
fn a_run_that_falls_due_goes_behind_the_runs_already_waiting() {
    let limits = Limits {
        overlap: Overlap::Queue,
        ..Limits::starter()
    };
    let load = StartLoad {
        in_progress: 0,
        queued: 2,
        stopped: 0,
        started_today: 0,
    };
    let due = StartedBy::AtATime {
        due_at: Timestamp(0),
        held: None,
    };
    assert_eq!(may_start(&limits, load, &due), StartDecision::Queue);
}

// ---------------------------------------------------------------------------
// 7. More of the above, found on a second pass
// ---------------------------------------------------------------------------

/// The Final-step form of the changing key. Try 1 of a message gets no answer.
/// The person is told "Sovra cannot tell whether this happened" and chooses to
/// try again; try 2 carries the same key and fails for certain. The run then
/// asks a plain "This step did not work" with no word that try 1 may have gone
/// through and no "It did happen: carry on", and try 3 carries a new key. If
/// try 1 did go through, the message is sent twice.
#[test]
fn a_final_step_keeps_its_key_while_an_earlier_try_may_have_happened() {
    let (mut run, first) = approved_send();
    run.lose_step(&first);
    let cannot_tell = run.open_wait();
    assert!(matches!(cannot_tell.asked, Asked::CannotTell { .. }));
    run.answer(
        &cannot_tell,
        Answer::Decision {
            choice: Choice::TryAgain,
        },
    );

    let second = run.run_step();
    assert_eq!(second.key, first.key);
    run.write(RunEvent::StepFailed {
        step: second.step.clone(),
        occurrence: second.occurrence.clone(),
        attempt: second.attempt,
        reason: "The service could not be reached.".to_owned(),
    });
    let failed = run.open_wait();
    run.answer(
        &failed,
        Answer::Decision {
            choice: Choice::TryAgain,
        },
    );

    let third = run.run_step();
    assert_eq!(
        third.key, first.key,
        "try 1 may have happened under the first key; the person was last asked {:?}",
        failed.asked
    );
}

/// The module says the rule is "enforced twice": `next` never asks, and the
/// fold refuses. For a question that is only half true. The fold refuses a
/// second try of a step, and it takes a first try of a Final step straight
/// after the person answered no to the question in front of it.
#[test]
fn the_fold_refuses_a_final_step_after_a_no() {
    let (_other, planned) = approved_send();

    let mut run = Journal::new(asked_first("message.send"));
    let wait = run.open_wait();
    run.answer(&wait, Answer::No);
    let state = run.state();
    let entry = state.entry(
        run.owner,
        Timestamp(run.now),
        RunEvent::StepPlanned(planned),
    );
    assert!(
        state.check(&entry).is_err(),
        "the journal takes in the start of the message the person refused"
    );
}

/// "Loading refuses anything it does not know." A name written twice in one
/// step's inputs is read with no complaint, and the second one wins. Another
/// reader of the same file (a phone, a person, a tool that checks what was
/// approved) may keep the first, and then the two do not agree on who the
/// message goes to.
#[test]
fn a_name_written_twice_in_a_file_is_refused() {
    let once = r#""inputs": {"label": {"value": {"text": "Invoices"}}}"#;
    let twice = r#""inputs": {"label": {"value": {"text": "Invoices"}}, "label": {"value": {"text": "Private"}}}"#;
    let text = invoice_json().replacen(once, twice, 1);
    assert_ne!(text, invoice_json(), "the example's first step has moved");
    assert!(
        Definition::from_json(&text).is_err(),
        "a file that says two things about one input was read"
    );
}
