use super::*;
use crate::code::inbox::Delivery;

fn call(id: &str, kind: CallKind, summary: &str, state: CallState) -> CodeCall {
    CodeCall {
        call_id: id.into(),
        kind,
        summary: summary.into(),
        state,
        note: None,
        output: String::new(),
        change: None,
        more_changes: Vec::new(),
        request: None,
    }
}

fn record(history: History) -> Unfinished {
    Unfinished::new(
        "a".repeat(64),
        2,
        "Ship it",
        None,
        history,
        RunId::new(&"b".repeat(64)).unwrap(),
    )
}

fn rows(transcript: &CodeTranscript) -> Vec<(&str, CallState, Option<&str>)> {
    transcript
        .entries
        .iter()
        .filter_map(|entry| match entry {
            CodeEntry::Call(call) => {
                Some((call.summary.as_str(), call.state, call.note.as_deref()))
            }
            _ => None,
        })
        .collect()
}

/// A conversation with one earlier request, then this turn's steps.
fn working(calls: &[CodeCall]) -> (CodeTranscript, usize) {
    let mut transcript = CodeTranscript::default();
    transcript.start("Earlier");
    transcript.call(&call("old", CallKind::Command, "Run make", CallState::Done));
    transcript.end(None, false);
    let since = transcript.cursor();
    transcript.start("Ship it");
    for call in calls {
        transcript.call(call);
    }
    (transcript, since)
}

#[test]
fn a_running_push_may_have_happened_and_a_waiting_one_did_not() {
    let (mut saved, since) = working(&[
        call(
            "push",
            CallKind::Command,
            "Run git push",
            CallState::Running,
        ),
        call(
            "rm",
            CallKind::Command,
            "Run rm -r build",
            CallState::Asking,
        ),
        call("read", CallKind::Look, "Read a.rs", CallState::Running),
    ]);
    let mut record = record(History::WithEngine);
    record.steps = steps(&saved, since, None);
    assert_eq!(
        record.steps.iter().map(|s| &*s.call_id).collect::<Vec<_>>(),
        ["push", "rm"],
        "reading is not recorded, nor is an earlier turn's finished step"
    );
    let Risk::MayHaveHappened(steps) = record.risk() else {
        panic!("a push was under way");
    };
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].summary, "Run git push");
    assert!(record.line().contains("git push"));
    assert_eq!(record.waiting().count(), 1);

    record.rejoin(2, &mut saved);
    assert!(!saved.running);
    assert_eq!(
        rows(&saved)[1..],
        [
            ("Run git push", CallState::Failed, Some(RUNNING_NOTE)),
            ("Run rm -r build", CallState::Failed, Some(NOT_ALLOWED_NOTE)),
            ("Read a.rs", CallState::Failed, Some(RUNNING_NOTE)),
        ]
    );
    assert!(!saved.entries.iter().any(|entry| matches!(
        entry,
        CodeEntry::Call(call) if call.request.is_some()
    )));
}

#[test]
fn a_conversation_saved_too_early_gets_the_request_and_the_later_steps() {
    let (now, since) = working(&[
        call("edit", CallKind::Change, "Edit a.rs", CallState::Done),
        call(
            "push",
            CallKind::Command,
            "Run git push",
            CallState::Running,
        ),
    ]);
    let mut record = record(History::BeforeTurn);
    record.steps = steps(&now, since, None);

    // Last saved before the turn began.
    let mut saved = CodeTranscript::default();
    saved.start("Earlier");
    saved.end(None, false);
    record.rejoin(1, &mut saved);
    assert!(saved.entries.contains(&CodeEntry::Prompt("Ship it".into())));
    assert_eq!(
        rows(&saved),
        [
            ("Edit a.rs", CallState::Done, Some(ENDED_NOTE)),
            ("Run git push", CallState::Failed, Some(RUNNING_NOTE)),
        ]
    );

    // Doing it again changes nothing.
    let once = saved.clone();
    record.rejoin(2, &mut saved);
    assert_eq!(saved, once);
}

#[test]
fn a_step_allowed_after_the_last_save_is_never_said_not_to_have_run() {
    // The conversation still shows it waiting; the record saw it start.
    let (mut saved, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Asking,
    )]);
    let mut record = record(History::WithEngine);
    record.steps = steps(&saved, since, None);
    record.steps[0].state = CallState::Running;
    record.rejoin(2, &mut saved);
    assert_eq!(rows(&saved)[1].2, Some(RUNNING_NOTE));

    // And the other way round: the conversation is the newer one.
    let (mut saved, _) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Running,
    )]);
    record.steps[0].state = CallState::Asking;
    record.rejoin(2, &mut saved);
    assert_eq!(rows(&saved)[1].2, Some(RUNNING_NOTE));

    // With no record to go by, waiting is not proof either.
    let (mut saved, _) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Asking,
    )]);
    saved.recover();
    assert_ne!(rows(&saved)[1].2, Some(NOT_ALLOWED_NOTE));
}

#[test]
fn closing_sovra_settles_rows_but_the_record_still_says_how_they_stood() {
    let (mut saved, since) = working(&[
        call(
            "push",
            CallKind::Command,
            "Run git push",
            CallState::Running,
        ),
        call(
            "ask",
            CallKind::Look,
            "Ask which branch",
            CallState::Running,
        ),
    ]);
    let mut record = record(History::Complete);
    record.steps = steps(&saved, since, Some("ask"));
    record.ended = Ended::Closed;
    saved.end(Some("Stopped when Sovra closed."), false);
    record.rejoin(2, &mut saved);
    assert_eq!(rows(&saved)[1].2, Some(RUNNING_NOTE));
    assert_eq!(rows(&saved)[2].2, Some(NOT_ANSWERED_NOTE));
}

#[test]
fn a_finished_step_is_a_risk_only_when_the_agent_forgot_it() {
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Done,
    )]);
    for (history, risky) in [
        (History::BeforeTurn, true),
        (History::Complete, false),
        (History::WithEngine, false),
    ] {
        let mut record = record(history);
        record.steps = steps(&now, since, None);
        assert_eq!(record.risk() != Risk::NothingSeen, risky, "{history:?}");
        assert_eq!(record.may_have_happened(false).len(), 1);
    }
    assert!(
        !record(History::Complete).line().contains("othing happened"),
        "Sovra only ever says what it saw"
    );
}

#[test]
fn what_may_have_happened_is_carried_over_a_second_interruption() {
    let mut first = record(History::WithEngine);
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Running,
    )]);
    first.steps = steps(&now, since, None);
    let mut second = record(History::WithEngine);
    second.earlier = Interrupted::Known(Box::new(first)).carried();
    assert!(matches!(second.risk(), Risk::MayHaveHappened(steps) if steps.len() == 1));
    let mut third = record(History::WithEngine);
    third.earlier = Interrupted::Unreadable("It is damaged.".into()).carried();
    assert_ne!(third.risk(), Risk::NothingSeen);
}

#[test]
fn a_record_the_conversation_has_outlived_is_dropped() {
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Running,
    )]);
    let mut open = record(History::BeforeTurn);
    open.steps = steps(&now, since, None);
    assert!(
        open.clone().still_holds(3, false).is_none(),
        "a later request"
    );
    assert!(open.clone().still_holds(2, false).is_some());

    let mut finished = open.clone();
    finished.ended = Ended::Finished;
    assert!(
        finished.clone().still_holds(2, false).is_none(),
        "it was saved"
    );
    let unsaved = finished.clone().still_holds(2, true).unwrap();
    assert_eq!(
        unsaved.ended,
        Ended::Unknown,
        "stopped before the last save"
    );
    finished.queued = vec![QueuedMessage {
        id: 1,
        text: "And the docs".into(),
        delivery: Delivery::Queue,
    }];
    let waiting = finished.still_holds(2, false).unwrap();
    assert!(waiting.dismissed && waiting.risk() == Risk::NothingSeen);

    // Left as it is: no offer, but the doubt stays for the next turn.
    open.dismiss();
    assert!(open.steps.is_empty() && open.dismissed && open.matters());
    assert_ne!(open.risk(), Risk::NothingSeen);
}

#[test]
fn the_record_is_bounded_and_keeps_every_open_step() {
    let mut calls = vec![call(
        "server",
        CallKind::Command,
        "Run npm run dev",
        CallState::Background,
    )];
    for n in 0..300 {
        calls.push(call(
            &format!("edit-{n}"),
            CallKind::Change,
            &"é".repeat(2000),
            CallState::Done,
        ));
    }
    let (now, since) = working(&calls);
    let steps = steps(&now, since, None);
    assert_eq!(steps.len(), MAX_STEPS);
    assert_eq!(steps[0].call_id, "server");
    assert_eq!(steps[MAX_STEPS - 1].call_id, "edit-299");
    assert!(steps[1].summary.chars().count() <= MAX_STEP_CHARS + 1);

    let long = "é".repeat(MAX_PROMPT_BYTES);
    let record = Unfinished::new(
        "a".repeat(64),
        1,
        &long,
        None,
        History::BeforeTurn,
        RunId::new(&"b".repeat(64)).unwrap(),
    )
    .with_notices(&vec![long.clone(); 50]);
    assert!(record.request.len() <= MAX_PROMPT_BYTES);
    assert_eq!(record.notices.len(), MAX_NOTICES);
    record.validate(&"a".repeat(64)).unwrap();
    assert!(record.validate(&"c".repeat(64)).is_err());
}

#[test]
fn a_record_survives_the_file_and_never_shows_its_words_in_a_log() {
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push secret",
        CallState::Running,
    )]);
    let mut record = record(History::BeforeTurn);
    record.steps = steps(&now, since, None);
    record.queued = vec![QueuedMessage {
        id: 1,
        text: "then the secret docs".into(),
        delivery: Delivery::Queue,
    }];
    let text = serde_json::to_string(&record).unwrap();
    assert_eq!(serde_json::from_str::<Unfinished>(&text).unwrap(), record);
    // As every earlier version wrote it, until the developer names a skill of theirs.
    assert!(!text.contains("\"named\""), "{text}");
    record.named = vec!["release".into()];
    let text = serde_json::to_string(&record).unwrap();
    assert_eq!(serde_json::from_str::<Unfinished>(&text).unwrap(), record);
    let logged = format!("{:?}", Interrupted::Known(Box::new(record)));
    assert!(
        !logged.contains("secret") && !logged.contains("Ship it"),
        "{logged}"
    );
    assert!(serde_json::from_str::<RunId>("\"../../etc\"").is_err());
}

#[test]
fn carry_on_tells_the_task_the_unfinished_steps_and_to_check_first() {
    let (now, since) = working(&[
        call("edit", CallKind::Change, "Edit a.rs", CallState::Done),
        call(
            "push",
            CallKind::Command,
            "Run git push",
            CallState::Running,
        ),
        call(
            "rm",
            CallKind::Command,
            "Run rm -r build",
            CallState::Asking,
        ),
    ]);
    let mut record = record(History::BeforeTurn);
    record.steps = steps(&now, since, None);
    let interrupted = Interrupted::Known(Box::new(record));

    // Sovra's own helper remembers nothing of the turn: it is told its task too.
    let told = interrupted.carry_on_prompt(false, true, &Leftovers::NoneFound);
    assert!(told.contains("> Ship it"), "{told}");
    assert!(told.contains("- Edit a.rs (it finished)"), "{told}");
    assert!(told.contains("Run git push (it had begun"), "{told}");
    assert!(told.contains("Check what each one did before you do it again"));
    assert!(told.contains("did not run, because the person had not allowed them yet"));
    assert!(told.contains("- Run rm -r build (not allowed)"));
    assert!(told.ends_with(CARRY_ON));
    assert!(!told.contains("othing happened"));

    // One that remembers is not told its request again, nor what it saw end.
    let told = interrupted.carry_on_prompt(true, true, &Leftovers::NoneFound);
    assert!(
        !told.contains("Ship it") && !told.contains("Edit a.rs"),
        "{told}"
    );
    assert!(told.contains("Run git push"));

    // Typed instead of Carry on: the same preface, then the person's words.
    let typed = interrupted.with_request(false, true, &Leftovers::CannotTell, "continue");
    assert!(typed.contains("> Ship it") && typed.ends_with("continue"));
    assert!(typed.contains("could still be going"));
    let found = Leftovers::Found(vec![EarlierProgram {
        pid: 41,
        started: 7,
        name: "npm run dev".into(),
    }]);
    assert!(
        interrupted
            .preface(true, true, &found)
            .contains("- npm run dev (process 41)")
    );
    assert_eq!(
        found.line().as_deref(),
        Some("npm run dev from the earlier run is still going.")
    );

    let unreadable = Interrupted::Unreadable("It is damaged.".into());
    assert!(
        unreadable
            .carry_on_prompt(false, true, &Leftovers::CannotTell)
            .contains("check the state of the project")
    );
    assert_ne!(unreadable.risk_for(true), Risk::NothingSeen);
}

#[test]
fn an_engine_that_cannot_reopen_also_has_to_check_what_finished() {
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Done,
    )]);
    let mut record = record(History::WithEngine);
    record.steps = steps(&now, since, None);
    let interrupted = Interrupted::Known(Box::new(record.clone()));
    assert_eq!(interrupted.risk_for(true), Risk::NothingSeen);
    assert_ne!(interrupted.risk_for(false), Risk::NothingSeen);
    // Left as it is, that is still known until it is clear whether it reopens.
    record.dismiss();
    assert!(record.matters() && record.risk() == Risk::NothingSeen);
    assert_eq!(record.may_have_happened(false).len(), 1);
    let told = record.preface(false, true, &Leftovers::NoneFound);
    assert!(told.contains("chose not to carry on") && told.contains("> Ship it"));
    assert!(
        !record
            .preface(true, true, &Leftovers::NoneFound)
            .contains("Ship it")
    );
    // Going back to before the turn keeps the doubt and drops the request.
    record.put_behind(1);
    assert_eq!(record.earlier.len(), 1);
    assert!(record.steps.is_empty() && record.history == History::Complete);
}

#[test]
fn the_next_turn_keeps_the_runs_and_the_request_an_interruption_left() {
    let (now, since) = working(&[call(
        "push",
        CallKind::Command,
        "Run git push",
        CallState::Running,
    )]);
    let mut first = record(History::BeforeTurn);
    first.steps = steps(&now, since, None);
    let mut next = Unfinished::new(
        "a".repeat(64),
        3,
        "continue",
        None,
        History::BeforeTurn,
        RunId::new(&"c".repeat(64)).unwrap(),
    );
    first.hand_on(&mut next);
    assert_eq!(next.first_request.as_deref(), Some("Ship it"));
    assert_eq!(next.earlier.len(), 1);
    assert_eq!(
        next.runs().map(RunId::as_str).collect::<Vec<_>>(),
        ["b".repeat(64), "c".repeat(64)]
    );
    let told = next.preface(false, true, &Leftovers::NoneFound);
    assert!(told.contains("> continue") && told.contains("Before that you were asked:\n> Ship it"));
    next.validate(&"a".repeat(64)).unwrap();
    assert_eq!(run_mark(&next.run, "s1"), format!("{}:s1", "c".repeat(64)));
}

#[test]
fn a_program_is_named_by_what_it_runs() {
    let words = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        EarlierProgram::name_of(&words(&["/bin/sh", "-c", "npm run dev\n"])),
        "npm run dev"
    );
    assert_eq!(
        EarlierProgram::name_of(&words(&["node", "server.js", "--port", "3000"])),
        "node server.js --port 3000"
    );
    assert_eq!(EarlierProgram::name_of(&[]), "a program");
    assert!(
        EarlierProgram::name_of(&words(&[&"x".repeat(500)]))
            .chars()
            .count()
            <= 121
    );
    let program = EarlierProgram {
        pid: 9,
        started: 1,
        name: "deploy --token secret".into(),
    };
    assert!(!format!("{program:?}").contains("secret"));
}

#[test]
fn the_card_says_how_each_step_stood_and_never_that_nothing_happened() {
    let mut record = record(History::WithEngine);
    record.earlier = vec![Step::new(
        &call(
            "deploy",
            CallKind::Command,
            "Run deploy.sh",
            CallState::Running,
        ),
        false,
    )];
    record.steps = vec![
        Step::new(
            &call(
                "push",
                CallKind::Command,
                "Run git push",
                CallState::Running,
            ),
            false,
        ),
        Step::new(
            &call(
                "rm",
                CallKind::Command,
                "Run rm -r build",
                CallState::Asking,
            ),
            false,
        ),
        Step::new(
            &call("ask", CallKind::Look, "Which colour?", CallState::Asking),
            true,
        ),
        Step::new(
            &call("write", CallKind::Change, "Write a.rs", CallState::Done),
            false,
        ),
        Step::new(
            &call("no", CallKind::Command, "Run make", CallState::Declined),
            false,
        ),
    ];
    let interrupted = Interrupted::Known(Box::new(record));
    let (shown, more) = interrupted.shown_steps();
    assert_eq!(more, 0);
    assert_eq!(
        shown
            .iter()
            .map(|step| (step.summary.as_str(), step.how))
            .collect::<Vec<_>>(),
        [
            ("Run deploy.sh", EARLIER_NOTE),
            ("Run git push", RUNNING_NOTE),
            ("Run rm -r build", NOT_ALLOWED_NOTE),
            ("Which colour?", NOT_ANSWERED_NOTE),
            ("Write a.rs", FINISHED_NOTE),
        ],
        "a declined step is not news"
    );
    for step in &shown {
        assert!(!step.how.to_lowercase().contains("nothing"), "{}", step.how);
    }
    assert!(
        !interrupted.nothing_unfinished(),
        "a step was under way, so it is left for the person"
    );

    // Only the latest few are listed, and the rest are counted.
    let mut long = self::record(History::WithEngine);
    long.steps = (0..MAX_SHOWN_STEPS + 3)
        .map(|n| {
            Step::new(
                &call(
                    &n.to_string(),
                    CallKind::Command,
                    &format!("Run step {n}"),
                    CallState::Running,
                ),
                false,
            )
        })
        .collect();
    let (shown, more) = Interrupted::Known(Box::new(long)).shown_steps();
    assert_eq!(shown.len(), MAX_SHOWN_STEPS);
    assert_eq!(more, 3);
    assert_eq!(
        shown.last().map(|step| step.summary.as_str()),
        Some(&*format!("Run step {}", MAX_SHOWN_STEPS + 2))
    );
}

#[test]
fn only_an_agent_with_no_unfinished_step_goes_on_with_the_others() {
    let quiet = Interrupted::Known(Box::new(record(History::WithEngine)));
    assert!(quiet.nothing_unfinished());
    assert_eq!(quiet.shown_steps(), (Vec::new(), 0));

    let mut waiting = record(History::WithEngine);
    waiting.steps = vec![Step::new(
        &call(
            "rm",
            CallKind::Command,
            "Run rm -r build",
            CallState::Asking,
        ),
        false,
    )];
    assert!(
        !Interrupted::Known(Box::new(waiting)).nothing_unfinished(),
        "a step that waits is for the person to decide again"
    );

    // Its own helper forgot a finished change: news to it, so not with the others.
    let mut forgot = record(History::BeforeTurn);
    forgot.steps = vec![Step::new(
        &call("write", CallKind::Change, "Write a.rs", CallState::Done),
        false,
    )];
    assert!(!Interrupted::Known(Box::new(forgot)).nothing_unfinished());

    assert!(
        !Interrupted::Unreadable("The note is damaged.".into()).nothing_unfinished(),
        "without a note anything may have happened"
    );
}

/// The agent is told every change will ask only when it will: when a step may already
/// have happened. Otherwise the person's usual permissions apply, and it is not told so.
#[test]
fn the_agent_is_told_every_change_asks_only_when_it_does() {
    let (now, since) = working(&[call("edit", CallKind::Change, "Edit a.rs", CallState::Done)]);
    let mut record = record(History::Complete);
    record.steps = steps(&now, since, None);
    let interrupted = Interrupted::Known(Box::new(record));
    // It remembers the finished edit: nothing it doesn't know of may have happened.
    assert_eq!(interrupted.risk_for(true), Risk::NothingSeen);
    for told in [
        interrupted.carry_on_prompt(true, true, &Leftovers::NoneFound),
        interrupted.with_request(true, true, &Leftovers::NoneFound, "go on"),
    ] {
        assert!(!told.contains("asks the person first"), "{told}");
    }
    // Without its memory of the edit, it may have happened: every change asks.
    assert_ne!(interrupted.risk_for(false), Risk::NothingSeen);
    assert!(
        interrupted
            .carry_on_prompt(false, true, &Leftovers::NoneFound)
            .contains("every step that changes something asks the person first")
    );
    assert!(
        Interrupted::Unreadable("It is damaged.".into())
            .carry_on_prompt(true, true, &Leftovers::CannotTell)
            .contains("asks the person first")
    );
    // In Auto nothing asks, careful turn or not, so the agent is not told it will.
    for told in [
        interrupted.carry_on_prompt(false, false, &Leftovers::NoneFound),
        interrupted.with_request(false, false, &Leftovers::NoneFound, "go on"),
        Interrupted::Unreadable("It is damaged.".into()).carry_on_prompt(
            true,
            false,
            &Leftovers::CannotTell,
        ),
    ] {
        assert!(!told.contains("asks the person first"), "{told}");
        assert!(!told.contains("wait for their OK"), "{told}");
    }
}

/// When Sovra could not look for programs an earlier run left, it says only what is
/// true: after an orderly quit they were stopped; on a computer where it can look,
/// a note it cannot read is the reason, not the computer.
#[test]
fn leftovers_that_could_not_be_looked_for_are_told_truly() {
    let mut closed = record(History::Complete);
    closed.ended = Ended::Closed;
    let closed = Interrupted::Known(Box::new(closed));
    let crashed = Interrupted::Known(Box::new(record(History::BeforeTurn)));
    let unreadable = Interrupted::Unreadable("It is damaged.".into());
    assert_eq!(
        Leftovers::without_looking(&closed, false),
        Leftovers::NoneFound
    );
    assert_eq!(
        Leftovers::without_looking(&crashed, false),
        Leftovers::CannotTell
    );
    assert_eq!(
        Leftovers::without_looking(&unreadable, false),
        Leftovers::CannotTell
    );
    let no_note = Leftovers::without_looking(&unreadable, true);
    assert_eq!(no_note, Leftovers::NoNote);
    let line = no_note.line().unwrap();
    assert!(
        line.contains("note") && !line.contains("this computer"),
        "{line}"
    );
    assert!(
        Leftovers::CannotTell
            .line()
            .is_some_and(|line| line.contains("this computer"))
    );
}
