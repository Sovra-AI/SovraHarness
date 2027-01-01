use super::*;

/// The web search switch has tests of its own; here it is on.
fn tick(book: &mut ScheduleBook, now: Timestamp, zone: &LocalZone) -> TickEffect {
    super::tick(book, now, zone, WebLookups::On)
}

fn due_retries(book: &mut ScheduleBook, now: Timestamp) -> Vec<DueFire> {
    super::due_retries(book, now, WebLookups::On)
}

fn next_retry_at(book: &ScheduleBook) -> Option<Timestamp> {
    super::next_retry_at(book, WebLookups::On)
}

fn text_to_dad(text: &str) -> ScheduledSend {
    ScheduledSend {
        channel: ChannelKind::WhatsApp,
        recipient: "+447700900123".into(),
        text: text.into(),
        alternatives: Vec::new(),
        stop_after_last: false,
    }
}

fn one_shot(book: &mut ScheduleBook) -> DueFire {
    create_in_book(
        book,
        "Note to Dad",
        "in 10 minutes",
        "Send Dad a note",
        Some(text_to_dad("Hello Dad")),
        Timestamp(0),
        &LocalZone::fixed_offset(0),
    )
    .expect("create");
    tick(book, Timestamp(10 * MINUTE_MS), &LocalZone::utc())
        .fire
        .pop()
        .expect("due")
}

fn offline() -> AttemptOutcome {
    AttemptOutcome::Failed {
        reason: "WhatsApp is not connected.".into(),
        kind: FailureKind::Transient,
        wire_id: None,
    }
}

#[test]
fn every_few_minutes_is_its_own_cadence_and_never_a_daily_clock() {
    for (words, minutes) in [
        ("every 10 minutes", 10),
        ("every 10 mins", 10),
        ("every 10 min", 10),
        ("every minute", 1),
        ("every 1 minute", 1),
        ("every half hour", 30),
        ("every 90 minutes", 90),
    ] {
        assert_eq!(
            parse_cadence(words, Timestamp(0), &LocalZone::utc()).expect("cadence"),
            ScheduleCadence::EveryMinutes { minutes },
            "{words}"
        );
    }
    assert_eq!(
        next_run_after(
            ScheduleCadence::EveryMinutes { minutes: 10 },
            &LocalZone::fixed_offset(420),
            Timestamp(5)
        ),
        Timestamp(5 + 10 * MINUTE_MS)
    );
    assert_eq!(
        ScheduleCadence::EveryMinutes { minutes: 10 }.label(),
        "Every 10 minutes"
    );
    assert_eq!(
        ScheduleCadence::EveryMinutes { minutes: 1 }.label(),
        "Every minute"
    );
}

#[test]
fn a_send_that_fails_while_offline_waits_and_goes_out_again_with_the_same_words() {
    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    let failed_at = Timestamp(10 * MINUTE_MS + 100);
    let AttemptVerdict::Retry { at } =
        finish_attempt(&mut book, &fire.session_id, offline(), failed_at)
    else {
        panic!("an offline send must be tried again")
    };
    assert!(at.0 > failed_at.0 && at.0 <= failed_at.0 + 10_000, "{at:?}");
    let run = book.runs.last().expect("run");
    assert_eq!((run.outcome, run.finished_at), (None, None));
    assert_eq!(run.error.as_deref(), Some("WhatsApp is not connected."));
    assert_eq!(next_retry_at(&book), Some(at));
    assert_eq!(due_retries(&mut book, Timestamp(at.0 - 1)), Vec::new());

    // The book survives a restart while the retry waits.
    book = serde_json::from_str(&serde_json::to_string(&book).expect("save")).expect("reload");
    assert!(!recover_runs(&mut book, Timestamp(at.0 - 1)));
    let again = due_retries(&mut book, at);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].session_id, fire.session_id);
    assert_eq!(again[0].attempt, 2);
    assert_eq!(again[0].send.as_ref().expect("send").text, "Hello Dad");
    assert_eq!(
        due_retries(&mut book, at),
        Vec::new(),
        "one dispatch per wait"
    );
    assert_eq!(book.runs.len(), 1, "a retry is the same run, not a new one");

    assert_eq!(
        finish_attempt(
            &mut book,
            &fire.session_id,
            AttemptOutcome::Sent,
            Timestamp(at.0 + 50)
        ),
        AttemptVerdict::Finished
    );
    let run = book.runs.last().expect("run");
    assert_eq!(run.outcome, Some(RunOutcome::Succeeded));
    assert_eq!((run.error.as_deref(), run.pending.as_ref()), (None, None));
    assert_eq!(next_retry_at(&book), None);
}

#[test]
fn waits_grow_and_stop_at_the_deadline_with_the_last_reason_kept() {
    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    let mut now = Timestamp(10 * MINUTE_MS);
    let mut waits = Vec::new();
    let mut attempts = 0;
    loop {
        attempts += 1;
        assert!(attempts < 200, "retries must be bounded");
        match finish_attempt(&mut book, &fire.session_id, offline(), now) {
            AttemptVerdict::Retry { at } => {
                waits.push(at.0 - now.0);
                now = at;
                assert_eq!(due_retries(&mut book, now).len(), 1);
            }
            AttemptVerdict::Finished => break,
            AttemptVerdict::Unknown => panic!("the run exists"),
        }
    }
    assert!(waits[0] < waits[3] && waits[3] < waits[6], "{waits:?}");
    assert!(
        waits
            .iter()
            .all(|wait| *wait <= RETRY_CAP_MS + RETRY_CAP_MS / 5)
    );
    assert!(now.0 - 10 * MINUTE_MS <= RETRY_WINDOW_MS);
    let run = book.runs.last().expect("run");
    assert_eq!(run.outcome, Some(RunOutcome::Failed));
    assert_eq!(run.error.as_deref(), Some("WhatsApp is not connected."));
    assert_eq!(run.pending, None);
}

#[test]
fn a_lasting_failure_ends_at_once_and_an_unconfirmed_send_repeats_only_under_its_own_id() {
    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    let now = Timestamp(10 * MINUTE_MS);
    let unconfirmed = |wire_id: Option<&str>| AttemptOutcome::Failed {
        reason: "Sending could not be confirmed.".into(),
        kind: FailureKind::Unconfirmed,
        wire_id: wire_id.map(str::to_owned),
    };
    let AttemptVerdict::Retry { at } = finish_attempt(
        &mut book,
        &fire.session_id,
        unconfirmed(Some("3EB0AA")),
        now,
    ) else {
        panic!("a repeat under the same id cannot arrive twice")
    };
    let again = due_retries(&mut book, at);
    assert_eq!(again[0].wire_id.as_deref(), Some("3EB0AA"));
    // The id stays with the run, so a later passing failure reuses it too.
    let AttemptVerdict::Retry { at } = finish_attempt(&mut book, &fire.session_id, offline(), at)
    else {
        panic!("a link that dropped is tried again")
    };
    assert_eq!(
        due_retries(&mut book, at)[0].wire_id.as_deref(),
        Some("3EB0AA")
    );

    // An attempt with no id of its own may already be there. Never send it twice.
    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    assert_eq!(
        finish_attempt(&mut book, &fire.session_id, unconfirmed(None), now),
        AttemptVerdict::Finished
    );
    assert_eq!(
        book.runs.last().expect("run").outcome,
        Some(RunOutcome::Failed)
    );

    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    let refused = AttemptOutcome::Failed {
        reason: "That name matches two people.".into(),
        kind: FailureKind::Permanent,
        wire_id: None,
    };
    assert_eq!(
        finish_attempt(&mut book, &fire.session_id, refused, now),
        AttemptVerdict::Finished
    );
    assert_eq!(
        finish_attempt(&mut book, "no-such-run", offline(), now),
        AttemptVerdict::Unknown
    );
}

#[test]
fn restart_resumes_waiting_sends_and_never_repeats_one_caught_mid_send() {
    let mut book = ScheduleBook::default();
    let mid_send = one_shot(&mut book);
    create_in_book(
        &mut book,
        "Second note",
        "in 10 minutes",
        "Send Dad a note",
        Some(text_to_dad("Second")),
        Timestamp(1),
        &LocalZone::fixed_offset(0),
    )
    .expect("create");
    let waiting = tick(&mut book, Timestamp(10 * MINUTE_MS + 1), &LocalZone::utc())
        .fire
        .pop()
        .expect("due");
    let AttemptVerdict::Retry { at } = finish_attempt(
        &mut book,
        &waiting.session_id,
        offline(),
        Timestamp(10 * MINUTE_MS + 2),
    ) else {
        panic!("retry")
    };
    // The app closed. It reopens after the planned retry time.
    let reopened = Timestamp(at.0 + HOUR_MS);
    assert!(recover_runs(&mut book, reopened));
    let caught = book
        .runs
        .iter()
        .find(|run| run.session_id == mid_send.session_id)
        .expect("run");
    assert_eq!(caught.outcome, Some(RunOutcome::Failed));
    assert!(
        caught
            .error
            .as_deref()
            .is_some_and(|why| why.contains("closed"))
    );
    let resumed = due_retries(&mut book, reopened);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].send.as_ref().expect("send").text, "Second");
}

#[test]
fn pausing_or_deleting_a_task_cancels_its_waiting_send() {
    for delete in [false, true] {
        let mut book = ScheduleBook::default();
        let item = create_in_book(
            &mut book,
            "Hourly",
            "every hour",
            "Send Dad a note",
            Some(text_to_dad("Hello")),
            Timestamp(0),
            &LocalZone::fixed_offset(0),
        )
        .expect("create");
        let fire = tick(&mut book, Timestamp(HOUR_MS), &LocalZone::utc())
            .fire
            .pop()
            .expect("due");
        let AttemptVerdict::Retry { at } = finish_attempt(
            &mut book,
            &fire.session_id,
            offline(),
            Timestamp(HOUR_MS + 1),
        ) else {
            panic!("retry")
        };
        if delete {
            assert!(delete_in_book(&mut book, &item.id));
        } else {
            pause_in_book(&mut book, &item.id).expect("pause");
        }
        assert_eq!(due_retries(&mut book, at), Vec::new());
        assert_eq!(
            book.runs.last().expect("run").outcome,
            Some(RunOutcome::Failed)
        );
        assert_eq!(next_retry_at(&book), None);
    }
}

#[test]
fn a_repeating_send_gives_up_before_its_next_turn() {
    let mut book = ScheduleBook::default();
    create_in_book(
        &mut book,
        "Minute",
        "every minute",
        "Send Dad a note",
        Some(text_to_dad("Hello")),
        Timestamp(0),
        &LocalZone::fixed_offset(0),
    )
    .expect("create");
    let fire = tick(&mut book, Timestamp(MINUTE_MS), &LocalZone::utc())
        .fire
        .pop()
        .expect("due");
    let mut now = Timestamp(MINUTE_MS);
    while let AttemptVerdict::Retry { at } =
        finish_attempt(&mut book, &fire.session_id, offline(), now)
    {
        assert!(at.0 < 2 * MINUTE_MS, "the next turn replaces a late one");
        now = at;
        assert_eq!(due_retries(&mut book, now).len(), 1);
    }
    let next = tick(&mut book, Timestamp(2 * MINUTE_MS), &LocalZone::utc());
    assert_eq!(next.fire.len(), 1);
    assert_eq!(next.skipped, Vec::<String>::new());
}

#[test]
fn a_series_sends_each_message_once_in_order_then_stops() {
    let mut book = ScheduleBook::default();
    let texts: Vec<String> = (1..=10).map(|n| format!("Message {n} of 10")).collect();
    let item = create_in_book(
        &mut book,
        "Ten notes to Dad",
        "every 10 minutes",
        "Send Dad ten notes",
        Some(ScheduledSend {
            channel: ChannelKind::WhatsApp,
            recipient: "+447700900123".into(),
            text: texts[0].clone(),
            alternatives: texts[1..].to_vec(),
            stop_after_last: true,
        }),
        Timestamp(0),
        &LocalZone::fixed_offset(0),
    )
    .expect("create");
    assert_eq!(item.send.as_ref().expect("send").remaining(), Some(10));
    assert_eq!(item.cadence_label(), "Every 10 minutes · 10 messages left");
    let step = 10 * MINUTE_MS;
    let mut sent = Vec::new();
    let mut now = Timestamp(0);
    for turn in 1..=40 {
        now = Timestamp(i64::from(turn) * step);
        let effect = tick(&mut book, now, &LocalZone::utc());
        assert_eq!(effect.skipped, Vec::<String>::new());
        for fire in effect.fire {
            sent.push(fire.send.as_ref().expect("send").text.clone());
            // Message 3 hits a dropped link for a while. Later messages wait
            // their turn behind it, so the order holds and none is lost.
            if sent.len() == 3 && turn == 3 {
                let verdict = finish_attempt(&mut book, &fire.session_id, offline(), now);
                assert!(matches!(verdict, AttemptVerdict::Retry { .. }));
                continue;
            }
            finish_attempt(&mut book, &fire.session_id, AttemptOutcome::Sent, now);
        }
        if turn == 5 {
            let retry = due_retries(&mut book, now).pop().expect("message 3 again");
            assert_eq!(retry.send.as_ref().expect("send").text, "Message 3 of 10");
            finish_attempt(&mut book, &retry.session_id, AttemptOutcome::Sent, now);
        }
    }
    assert_eq!(sent, texts, "each message exactly once, in order");
    let stored = &book.schedules[0];
    assert_eq!(
        stored.status,
        ScheduleStatus::Paused,
        "a finished series stops"
    );
    assert_eq!(stored.send.as_ref().expect("send").remaining(), Some(0));
    assert_eq!(stored.cadence_label(), "Every 10 minutes · all sent");
    assert_eq!(
        tick(&mut book, Timestamp(now.0 + DAY_MS), &LocalZone::utc()).fire,
        Vec::new()
    );
    let succeeded = book
        .runs
        .iter()
        .filter(|run| run.outcome == Some(RunOutcome::Succeeded))
        .count();
    assert_eq!(succeeded, 10);
}

#[test]
fn older_saved_books_still_load() {
    let book: ScheduleBook = serde_json::from_value(serde_json::json!({
        "schedules": [{
            "id": "sched-1", "name": "Old", "cadence": {"once": {"delay_ms": 600_000}},
            "prompt": "Send", "send": {"channel": "whats_app", "recipient": "+447700900123", "text": "Hi"},
            "status": "paused", "created_at": 1, "next_run_at": 2, "tz_offset_minutes": 420
        }],
        "runs": [{
            "id": "sched-run-2", "schedule_id": "sched-1", "session_id": "sched-1-at-2",
            "started_at": 2, "finished_at": 3, "outcome": "succeeded", "error": null
        }],
        "next_seq": 2
    }))
    .expect("a book saved before retries existed");
    assert_eq!(book.runs[0].attempt, 0);
    assert_eq!(book.runs[0].pending, None);
    assert!(
        !book.schedules[0]
            .send
            .as_ref()
            .expect("send")
            .stop_after_last
    );
}

#[test]
fn a_series_needs_a_gap_between_its_messages_and_a_finished_one_cannot_be_restarted() {
    let series = |texts: &[&str]| ScheduledSend {
        channel: ChannelKind::WhatsApp,
        recipient: "+447700900123".into(),
        text: texts[0].into(),
        alternatives: texts[1..].iter().map(|text| (*text).to_owned()).collect(),
        stop_after_last: true,
    };
    let mut book = ScheduleBook::default();
    let refused = create_in_book(
        &mut book,
        "Three notes",
        "in 10 minutes",
        "Send three notes",
        Some(series(&["one", "two", "three"])),
        Timestamp(0),
        &LocalZone::fixed_offset(0),
    )
    .expect_err("a one-off time cannot space three messages");
    assert!(refused.to_string().contains("how far apart"), "{refused}");
    assert_eq!(book.schedules, Vec::new());

    let item = create_in_book(
        &mut book,
        "Two notes",
        "every hour",
        "Send two notes",
        Some(series(&["one", "two"])),
        Timestamp(0),
        &LocalZone::fixed_offset(0),
    )
    .expect("create");
    for turn in 1..=2 {
        let now = Timestamp(turn * HOUR_MS);
        let fire = tick(&mut book, now, &LocalZone::utc())
            .fire
            .pop()
            .expect("due");
        finish_attempt(&mut book, &fire.session_id, AttemptOutcome::Sent, now);
    }
    assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
    let later = Timestamp(3 * HOUR_MS);
    assert!(resume_in_book(&mut book, &item.id, later, &LocalZone::utc()).is_err());
    assert!(run_now_in_book(&mut book, &item.id, None, later).is_err());
    assert_eq!(book.schedules[0].status, ScheduleStatus::Paused);
}

#[test]
fn a_message_the_service_never_answers_is_repeated_three_times_at_most() {
    let mut book = ScheduleBook::default();
    let fire = one_shot(&mut book);
    let mut now = Timestamp(10 * MINUTE_MS);
    let mut repeats = 0;
    loop {
        let unanswered = AttemptOutcome::Failed {
            reason: "Sending could not be confirmed.".into(),
            kind: FailureKind::Unconfirmed,
            wire_id: Some("3EB0AA".into()),
        };
        match finish_attempt(&mut book, &fire.session_id, unanswered, now) {
            AttemptVerdict::Retry { at } => {
                now = at;
                let again = due_retries(&mut book, now);
                assert_eq!(again[0].wire_id.as_deref(), Some("3EB0AA"));
                repeats += 1;
            }
            AttemptVerdict::Finished => break,
            AttemptVerdict::Unknown => panic!("the run exists"),
        }
    }
    assert_eq!(repeats, 3);
    assert_eq!(
        book.runs.last().expect("run").outcome,
        Some(RunOutcome::Failed)
    );
}
