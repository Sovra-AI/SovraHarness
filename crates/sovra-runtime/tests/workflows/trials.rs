//! Trial runs: the run behind **Try it**.
//!
//! A trial changes nothing and sends nothing. The runner in these tests
//! writes down, as a fault no test survives, every call of a trial run that
//! is anything but a read that stays on this computer (`Rig` fails the test
//! when it is dropped with one). So each test here also proves that.

use sovra_core::workflows::{
    ActedFrom, Answer, Asked, Definition, EffectClass, Outcome, Overlap, RunEnding, RunEvent,
    RunId, RunSummary, StepId, StepState, StopReason, TrialNoteKind, TrialResult, TryEnd, Who,
    WorkflowError, Would,
};
use sovra_runtime::workflows::{
    DriverError, NotRunWhy, StartOutcome, TrialStarted, WorkflowDriver,
};

use super::support::{
    CrashPoint, Life, MINUTE, Rig, act, all_waiting, ask, catalogue_reading_as, count, ended,
    kinds, let_run_again, pause, question, read, say, tell, tell_the_total, text, until,
    when_large, workflow,
};

/// Reads, tells, waits, asks, then does something that cannot be put back.
fn pay() -> Definition {
    workflow(
        "pay",
        vec![
            read(),
            tell_the_total("tell"),
            pause("pause", 600_000),
            ask("ask"),
            act("send", "test.send", [("text", text("Paid"))]),
        ],
    )
}

/// How a trial ends when it was shown to its end.
fn shown_to_its_end() -> Outcome {
    Outcome::Trial {
        end: Box::new(Outcome::Done),
        would_stop_at: 0,
    }
}

/// The steps a trial wrote down as what they would do, in order.
fn shown(rig: &Rig, run: &RunId) -> Vec<String> {
    rig.disk
        .events(run)
        .into_iter()
        .filter_map(|event| match event {
            RunEvent::Would(would) => Some(would.step.to_string()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_trial_really_reads_and_only_shows_what_would_change_send_or_wait() {
    let rig = Rig::with(pay());
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "pay", "press-1").await;

    // It reads for real, shows the change and the wait without doing
    // either, and asks its question for real.
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "finished-step",
            "would",
            "would",
            "asked"
        ]
    );
    assert_eq!(shown(&rig, &run), ["tell", "pause"]);
    let going = driver.run(&run).await.unwrap();
    assert!(going.trial);
    assert_eq!(going.trial_result, None);
    assert_eq!(going.trial_notes, []);
    assert_eq!(going.status_words(), "Waiting for an answer.");

    // A yes lets nothing through but the showing of the step it covers.
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, shown_to_its_end());
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started",
            "planned",
            "finished-step",
            "would",
            "would",
            "asked",
            "answered",
            "would",
            "ended"
        ]
    );
    assert_eq!(shown(&rig, &run), ["tell", "pause", "send"]);

    // The runner was handed the read, marked as a trial's, and nothing else.
    let calls = rig.world.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].action, "test.read");
    assert!(calls[0].trial);
    assert_eq!(rig.world.done("test.tell"), 0);
    assert_eq!(rig.world.done("test.send"), 0);
    assert_eq!(rig.world.asked(), []);

    // One read of the run gives everything a screen shows under "Simulated".
    let over = driver.run(&run).await.unwrap();
    assert!(over.trial);
    assert_eq!(over.status_words(), "Finished. Nothing was changed.");
    let view = over.view.as_ref().expect("the copy is still kept");
    assert!(view.trial);
    let states: Vec<(&str, StepState)> = view
        .steps
        .iter()
        .map(|step| (step.step.as_str(), step.state))
        .collect();
    assert_eq!(
        states,
        [
            ("read", StepState::Done),
            ("tell", StepState::WouldDo),
            ("pause", StepState::WouldDo),
            ("ask", StepState::Done),
            ("send", StepState::WouldDo),
        ]
    );
    let result = over
        .trial_result
        .as_ref()
        .expect("an ended trial says how it went");
    assert!(result.worked, "{:?}", result.problems);
    assert_eq!(result.problems, Vec::<String>::new());
    let noted: Vec<TrialNoteKind> = over.trial_notes.iter().map(|note| note.kind).collect();
    for kind in [
        TrialNoteKind::ReallyDone,
        TrialNoteKind::NotDone,
        TrialNoteKind::AnsweredForTheTry,
        TrialNoteKind::DidNotWait,
        TrialNoteKind::OutcomeNotChecked,
    ] {
        assert!(noted.contains(&kind), "{kind:?} is missing from {noted:?}");
    }
}

#[tokio::test]
async fn a_trial_of_steps_that_reach_another_computer_calls_no_runner_at_all() {
    let rig = Rig::with(workflow(
        "mails",
        vec![
            act("fetch", "web.fetch", [("address", text("example.org"))]),
            ask("ask"),
            act("send", "mail.send", [("text", text("Hello"))]),
        ],
    ));
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "mails", "press-1").await;
    let asked = question(&driver, &run).await;
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();

    assert_eq!(ended(&driver, &run).await, shown_to_its_end());
    assert_eq!(shown(&rig, &run), ["fetch", "send"]);
    // Not one call, and none refused: nothing was ever planned.
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "planned"), 0);
    assert_eq!(count(&events, "refused"), 0);
    assert_eq!(rig.world.calls(), []);
    let over = driver.run(&run).await.unwrap();
    let noted: Vec<TrialNoteKind> = over.trial_notes.iter().map(|note| note.kind).collect();
    assert!(noted.contains(&TrialNoteKind::NotSent), "{noted:?}");
    // In a real run the same workflow is refused at its first step, while
    // nothing in this version of Sovra may leave this computer.
    let real = rig.press(&driver, "mails", "press-1").await;
    assert!(matches!(
        ended(&driver, &real).await,
        Outcome::RefusedByGate { .. }
    ));
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn an_if_that_rests_on_a_stand_in_is_shown_both_ways_and_each_step_once() {
    // The total is looked up on another computer, so the trial has only a
    // stand-in for it and cannot say whether it is large.
    let rig = Rig::with(workflow(
        "sorts",
        vec![
            act("read", "web.total", []),
            when_large(vec![tell("big")], vec![tell("small")]),
            tell("after"),
        ],
    ));
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "sorts", "press-1").await;

    assert_eq!(ended(&driver, &run).await, shown_to_its_end());
    assert_eq!(
        shown(&rig, &run),
        ["read", "large", "big", "small", "after"]
    );
    let events = rig.disk.events(&run);
    assert_eq!(kinds(&events).len(), 7);
    let either_way = events.iter().any(|event| {
        matches!(
            event,
            RunEvent::Would(would)
                if would.step.as_str() == "large" && matches!(would.would, Would::EitherWay { .. })
        )
    });
    assert!(either_way);
    assert_eq!(rig.world.calls(), []);

    let over = driver.run(&run).await.unwrap();
    let noted: Vec<TrialNoteKind> = over.trial_notes.iter().map(|note| note.kind).collect();
    assert!(noted.contains(&TrialNoteKind::AssumedBothWays), "{noted:?}");
    let view = over.view.as_ref().unwrap();
    assert!(
        view.steps
            .iter()
            .all(|step| step.state == StepState::WouldDo)
    );
}

#[tokio::test]
async fn a_trial_that_is_stopped_ends_as_a_trial_and_says_nothing_was_changed() {
    let rig = Rig::with(pay());
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "pay", "press-1").await;
    question(&driver, &run).await;

    driver
        .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    let outcome = ended(&driver, &run).await;
    assert_eq!(
        outcome,
        Outcome::Trial {
            end: Box::new(Outcome::Stopped {
                why: StopReason::ByPerson {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer
                }
            }),
            would_stop_at: 0,
        }
    );
    let over = driver.run(&run).await.unwrap();
    assert_eq!(over.status_words(), "Stopped. Nothing was changed.");
    let result = over.trial_result.expect("an ended trial says how it went");
    assert!(!result.worked);
    assert_eq!(result.end(), TryEnd::Stopped);
    assert_eq!(rig.world.calls().len(), 1);
}

/// Sees a trial of "pay" through on whichever driver is alive: the same
/// press of **Try it**, and a yes when it asks.
async fn try_it_through(rig: &Rig, driver: &WorkflowDriver) -> RunId {
    let run = rig.try_it(driver, "pay", "press-1").await;
    until("the trial to end", async || {
        let snapshot = driver.run(&run).await.expect("the run can be read");
        if snapshot.state.outcome().is_some() {
            return Some(());
        }
        let open = driver
            .open_questions()
            .await
            .expect("questions can be read");
        let wait = open.into_iter().find(|open| open.run == run)?.wait;
        assert!(matches!(wait.asked, Asked::Question { .. }));
        say(driver, &run, &wait, Answer::Yes)
            .await
            .expect("the yes is taken");
        None
    })
    .await;
    run
}

#[tokio::test]
async fn a_trial_killed_at_every_point_is_picked_up_and_still_changes_nothing() {
    // What a trial of "pay" writes and calls when nothing goes wrong.
    let rig = Rig::with(pay());
    let life = Life::long();
    let driver = rig.driver_for(&life).await;
    let run = try_it_through(&rig, &driver).await;
    assert_eq!(ended(&driver, &run).await, shown_to_its_end());
    let (entries, calls) = (life.writes(), life.calls());
    assert_eq!((entries, calls), (9, 1));
    drop(driver);

    let points = (1..=entries)
        .map(CrashPoint::AfterWrite)
        .chain((1..=calls).map(CrashPoint::BeforeCall))
        .chain((1..=calls).map(CrashPoint::AfterCall));
    for point in points {
        let rig = Rig::with(pay());
        let life = Life::until(point);
        {
            let driver = rig.driver_for(&life).await;
            tokio::select! {
                () = life.died() => {}
                _ = try_it_through(&rig, &driver) => {
                    panic!("the trial ended before the driver was stopped at {point:?}")
                }
            }
        }
        // The copy tried is a kept version here, so the next driver finds it.
        let driver = rig.driver().await;
        let run = try_it_through(&rig, &driver).await;
        assert_eq!(ended(&driver, &run).await, shown_to_its_end(), "{point:?}");

        // One press, one trial. Each step was shown once, in order. The
        // read was the only thing ever called, under one key.
        assert_eq!(rig.disk.runs(), std::slice::from_ref(&run), "{point:?}");
        assert_eq!(shown(&rig, &run), ["tell", "pause", "send"], "{point:?}");
        let calls = rig.world.calls();
        assert!((1..=2).contains(&calls.len()), "{point:?}");
        assert!(
            calls
                .iter()
                .all(|call| call.action == "test.read" && call.trial && call.key == calls[0].key),
            "{point:?}"
        );
        assert_eq!(rig.world.fatal(), Vec::<String>::new(), "{point:?}");
        let state = rig.disk.stored(&run).state().expect("the journal is whole");
        assert_eq!(state.rejected(), [], "{point:?}");
        assert!(state.is_trial(), "{point:?}");
        let over = driver.run(&run).await.unwrap();
        assert!(
            over.trial_result.is_some_and(|result| result.worked),
            "{point:?}"
        );
    }
}

#[tokio::test]
async fn a_trials_question_left_alone_runs_out_and_one_cut_short_does_at_once() {
    let nobody = Outcome::Trial {
        end: Box::new(Outcome::NobodyAnswered {
            step: StepId::from("ask"),
        }),
        would_stop_at: 0,
    };

    // Left to run out: ten minutes later the trial ends as silence ends it.
    let rig = Rig::with(pay());
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "pay", "press-1").await;
    question(&driver, &run).await;
    all_waiting(&driver).await;
    rig.advance(10 * MINUTE);
    driver.look_at_timers().await.unwrap();
    assert_eq!(ended(&driver, &run).await, nobody);
    assert_eq!(count(&rig.disk.events(&run), "expired"), 1);
    assert_eq!(shown(&rig, &run), ["tell", "pause"]);

    // Cut short: the same ending, now, with the clock where it was.
    let rig = Rig::with(pay());
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "pay", "press-1").await;
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;
    driver
        .finish_wait_now(&run, asked.wait.clone())
        .await
        .unwrap();
    assert_eq!(ended(&driver, &run).await, nobody);
    let events = rig.disk.events(&run);
    assert_eq!(count(&events, "cut-short"), 1);
    assert_eq!(count(&events, "expired"), 0);
    let over = driver.run(&run).await.unwrap();
    assert!(over.state.was_cut_short(&asked.wait));
    assert_eq!(over.status_words(), "Ended early. Nothing was changed.");
    assert_eq!(
        over.trial_result.as_ref().map(TrialResult::end),
        Some(TryEnd::NobodyAnswered)
    );
    let noted: Vec<TrialNoteKind> = over.trial_notes.iter().map(|note| note.kind).collect();
    assert!(noted.contains(&TrialNoteKind::NotWaitedFor), "{noted:?}");
    // It is used once, and the send was never even shown.
    assert_eq!(
        driver.finish_wait_now(&run, asked.wait.clone()).await,
        Err(DriverError::Workflow(WorkflowError::RunFinished))
    );
    assert_eq!(shown(&rig, &run), ["tell", "pause"]);
    assert_eq!(rig.world.calls().len(), 1);
}

#[tokio::test]
async fn a_real_runs_question_is_never_cut_short() {
    let rig = Rig::with(workflow("asks", vec![ask("ask"), tell("tell")]));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "asks", "press-1").await;
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;

    assert_eq!(
        driver.finish_wait_now(&run, asked.wait.clone()).await,
        Err(DriverError::Workflow(WorkflowError::OnlyInATrial))
    );
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "asked"]);
    assert_eq!(rig.world.calls(), []);
    // The question is still open, and still takes its answer.
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
}

#[tokio::test]
async fn a_yes_given_to_a_trial_is_refused_by_a_real_run_and_the_other_way_round() {
    let rig = Rig::with(workflow(
        "pays",
        vec![
            ask("ask"),
            act("send", "test.send", [("text", text("Paid"))]),
        ],
    ));
    let driver = rig.driver().await;
    // The same workflow, asked the same thing at the same moment: once for
    // real and once as a try.
    let real = rig.press(&driver, "pays", "press-1").await;
    let tried = rig.try_it(&driver, "pays", "press-1").await;
    let real_asked = question(&driver, &real).await;
    let tried_asked = question(&driver, &tried).await;
    assert_eq!(real_asked.wait, tried_asked.wait);
    assert_ne!(real_asked.content, tried_asked.content);
    all_waiting(&driver).await;

    let changed = Err(DriverError::Workflow(WorkflowError::ContentChanged));
    assert_eq!(
        say(&driver, &real, &tried_asked, Answer::Yes).await,
        changed
    );
    assert_eq!(
        say(&driver, &tried, &real_asked, Answer::Yes).await,
        changed
    );
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&real)), ["started", "asked"]);
    assert_eq!(kinds(&rig.disk.events(&tried)), ["started", "asked"]);
    assert_eq!(rig.world.calls(), []);

    // Each takes its own yes. Only the real run sends.
    say(&driver, &tried, &tried_asked, Answer::Yes)
        .await
        .unwrap();
    assert_eq!(ended(&driver, &tried).await, shown_to_its_end());
    assert_eq!(rig.world.calls(), []);
    say(&driver, &real, &real_asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &real).await, Outcome::Done);
    let calls = rig.world.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].run, real);
    assert!(!calls[0].trial);
}

#[tokio::test]
async fn a_trial_and_a_real_run_from_one_press_are_two_claims() {
    let rig = Rig::with(workflow("asks", vec![ask("ask"), tell("tell")]));
    let driver = rig.driver().await;

    let real = rig.press(&driver, "asks", "press-1").await;
    let tried = driver
        .start_trial(rig.trial("asks", "press-1"))
        .await
        .unwrap();
    let TrialStarted::Started { run: tried } = tried else {
        panic!("the trial was to start beside the real run: {tried:?}");
    };
    assert_ne!(real, tried);
    // Each press again is the run it already started, and no other.
    assert_eq!(
        driver.start_trial(rig.trial("asks", "press-1")).await,
        Ok(TrialStarted::AlreadyStarted { run: tried.clone() })
    );
    assert_eq!(
        driver.start_run(rig.request("asks", "press-1")).await,
        Ok(StartOutcome::AlreadyStarted { run: real.clone() })
    );
    let mut runs = rig.disk.runs();
    runs.sort();
    let mut both = vec![real.clone(), tried.clone()];
    both.sort();
    assert_eq!(runs, both);
    // The store lists both, and marks the trial.
    let listed = rig.disk.listed(&workflow("asks", Vec::new()).id);
    let trials: Vec<&RunId> = listed
        .iter()
        .filter(|run| run.trial)
        .map(|run| &run.run)
        .collect();
    assert_eq!(trials, [&tried]);
}

/// Asks, then tells: a run or a trial of it waits on its question.
fn asks(id: &str) -> Definition {
    workflow(id, vec![ask("ask"), tell("tell")])
}

#[tokio::test]
async fn a_trial_is_never_counted_as_a_run_of_its_workflow() {
    // A workflow that skips a second run, and may run twice a day.
    let mut once = asks("once");
    once.limits.runs_per_day = 2;
    // A workflow whose runs wait their turn, one at most.
    let mut line = asks("line");
    line.limits.overlap = Overlap::Queue;
    line.limits.queue_at_most = 1;
    let rig = Rig::with(once);
    rig.keep(line);
    let driver = rig.driver().await;

    // Three trials going at once: no overlap rule holds one back.
    let trials = [
        rig.try_it(&driver, "once", "try-1").await,
        rig.try_it(&driver, "once", "try-2").await,
        rig.try_it(&driver, "once", "try-3").await,
    ];
    for tried in &trials {
        question(&driver, tried).await;
    }
    // The real run starts as if they were not there: not skipped, and not
    // over the limit of two a day.
    let real = driver.start_run(rig.request("once", "press-1")).await;
    let Ok(StartOutcome::Started { run: real }) = real else {
        panic!("three trials must not hold up or use up a real run: {real:?}");
    };
    question(&driver, &real).await;
    // A second real run is skipped for the real one that is going.
    assert_eq!(
        driver.start_run(rig.request("once", "press-2")).await,
        Ok(StartOutcome::Skipped)
    );
    // And a trial still starts while the real run is going.
    let beside = rig.try_it(&driver, "once", "try-4").await;
    question(&driver, &beside).await;

    // The real run ends, and a second real run of the day starts and ends.
    // Four trials have started by now, and they used up none of the two.
    let asked = question(&driver, &real).await;
    say(&driver, &real, &asked, Answer::No).await.unwrap();
    ended(&driver, &real).await;
    let second = rig.press(&driver, "once", "press-3").await;
    assert_ne!(second, real);
    let asked = question(&driver, &second).await;
    say(&driver, &second, &asked, Answer::No).await.unwrap();
    ended(&driver, &second).await;
    // The third real run is over the limit, by the two real runs alone.
    let limit = NotRunWhy::Limit(sovra_core::workflows::NotRunReason::DailyLimit);
    assert_eq!(
        driver.start_run(rig.request("once", "press-4")).await,
        Ok(StartOutcome::NotRun { why: limit })
    );
    // A trial is still not turned away by the limit, or put on that list.
    let after = rig.try_it(&driver, "once", "try-5").await;
    question(&driver, &after).await;
    let listed = driver.report().await.unwrap().not_run;
    let why: Vec<_> = listed.iter().map(|one| one.why).collect();
    assert_eq!(why, [NotRunWhy::StillGoing, limit], "the two real presses");

    // The queue: a trial takes no place in it and never waits its turn.
    let going = rig.press(&driver, "line", "press-1").await;
    question(&driver, &going).await;
    let tried = rig.try_it(&driver, "line", "try-1").await;
    question(&driver, &tried).await;
    let queued = driver.start_run(rig.request("line", "press-2")).await;
    let Ok(StartOutcome::Queued { run: queued }) = queued else {
        panic!("the one place in the queue was to be free: {queued:?}");
    };
    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.queued, std::slice::from_ref(&queued));
    assert!(!driver.run(&tried).await.unwrap().waiting_its_turn);
    // When the run that is going ends, the turn goes to the real run that
    // waited, whatever trials are about.
    let asked = question(&driver, &going).await;
    say(&driver, &going, &asked, Answer::No).await.unwrap();
    ended(&driver, &going).await;
    question(&driver, &queued).await;
    assert_eq!(driver.report().await.unwrap().queued, []);
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn nothing_is_tried_while_everything_is_stopped_and_a_trial_going_is_stopped_too() {
    let rig = Rig::with(asks("hello"));
    let driver = rig.driver().await;
    let going = rig.try_it(&driver, "hello", "try-1").await;
    question(&driver, &going).await;

    let stopped = driver
        .stop_everything(Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    assert_eq!(stopped.runs, [(going.clone(), Ok(()))]);
    assert!(matches!(
        ended(&driver, &going).await,
        Outcome::Trial { end, .. } if matches!(*end, Outcome::Stopped { .. })
    ));

    // A try is refused in words, and nothing is written for it.
    let refused = driver.start_trial(rig.trial("hello", "try-2")).await;
    assert_eq!(refused, Err(DriverError::EverythingStopped));
    assert_eq!(
        DriverError::EverythingStopped.to_string(),
        "every workflow is stopped until you let them run again, so Sovra did not try this one"
    );
    assert_eq!(rig.disk.runs(), std::slice::from_ref(&going));
    assert_eq!(driver.report().await.unwrap().not_run, []);

    // Once workflows may run again, the same press is tried.
    let_run_again(&driver).await;
    let tried = rig.try_it(&driver, "hello", "try-2").await;
    question(&driver, &tried).await;
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_trial_of_a_copy_that_was_not_kept_is_ended_in_plain_words_after_a_restart() {
    let rig = Rig::new();
    // The person has this workflow open, and it is no kept version.
    rig.open_a_copy(pay());
    let run = {
        let driver = rig.driver().await;
        let run = rig.try_it(&driver, "pay", "press-1").await;
        question(&driver, &run).await;
        all_waiting(&driver).await;
        // While this Sovra lives, the copy is there to read the trial by.
        let going = driver.run(&run).await.unwrap();
        assert!(going.view.is_some());
        assert_eq!(going.status_words(), "Waiting for an answer.");
        run
    };

    // The next Sovra has no such copy. It ends the trial, and does not set
    // it aside as a run that is damaged or stuck.
    let driver = rig.driver().await;
    let outcome = ended(&driver, &run).await;
    assert_eq!(
        outcome,
        Outcome::Trial {
            end: Box::new(Outcome::WorkflowGone),
            would_stop_at: 0,
        }
    );
    all_waiting(&driver).await;
    let report = driver.report().await.unwrap();
    assert_eq!(report.set_aside, []);
    assert_eq!(report.runs_known, 0);
    assert_eq!(driver.open_questions().await.unwrap(), []);
    let over = driver.run(&run).await.unwrap();
    assert!(over.trial);
    assert_eq!(over.view, None);
    assert_eq!(over.set_aside, None);
    // The sentence blames no step: none was at fault. A list of runs shows
    // the same one, under a word of its own.
    let words = "Ended before it was finished. Sovra was closed while this was being tried, and \
                 the copy of the workflow it was trying was not kept. Try it again. Nothing was \
                 changed.";
    assert_eq!(over.status_words(), words);
    let listed = rig.disk.listed(&pay().id);
    let ended_as = listed.iter().find(|listing| listing.run == run).unwrap();
    assert_eq!(
        ended_as.summary,
        RunSummary::Ended {
            outcome: RunEnding::WorkflowGone,
            words: words.to_owned(),
        }
    );
    assert_eq!(
        kinds(&rig.disk.events(&run))[5..],
        ["asked", "resumed", "ended"]
    );
    // It can be tried again: a new press is a new trial.
    let again = rig.try_it(&driver, "pay", "press-2").await;
    assert_ne!(again, run);
    question(&driver, &again).await;
    assert_eq!(rig.world.calls().len(), 2);
}

/// A trial records what its actions were when it started. If Sovra later
/// learns that one of them changes things, the read it was about to make is
/// refused by what Sovra knows now, and no runner is called.
#[tokio::test]
async fn a_trial_is_held_to_what_sovra_knows_of_an_action_today() {
    let rig = Rig::with(workflow("late", vec![ask("ask"), read(), tell("tell")]));
    let (run, asked) = {
        let driver = rig.driver().await;
        let run = rig.try_it(&driver, "late", "press-1").await;
        let asked = question(&driver, &run).await;
        (run, asked)
    };

    // Sovra is restarted, and "test.read" is now known to change something.
    rig.learn(catalogue_reading_as(EffectClass::RepeatSafe));
    let driver = rig.driver().await;
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();

    let outcome = ended(&driver, &run).await;
    assert!(
        matches!(
            &outcome,
            Outcome::Trial { end, .. } if matches!(&**end, Outcome::RefusedByGate { step, .. } if step.as_str() == "read")
        ),
        "{outcome:?}"
    );
    // Written down as planned, by the trial's own record, and then refused.
    assert_eq!(
        kinds(&rig.disk.events(&run))[2..],
        ["resumed", "answered", "planned", "refused", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
    assert_eq!(rig.world.fatal(), Vec::<String>::new());
    let over = driver.run(&run).await.unwrap();
    assert!(over.trial_result.is_some_and(|result| !result.worked));
}
