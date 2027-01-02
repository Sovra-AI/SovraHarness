use super::*;

/// The web search switch has tests of its own; here it is on.
fn tick(book: &mut ScheduleBook, now: Timestamp, zone: &LocalZone) -> TickEffect {
    super::tick(book, now, zone, WebLookups::On)
}

fn rotating_send() -> ScheduledSend {
    serde_json::from_value(serde_json::json!({
        "channel": "whats_app",
        "recipient": "+447700900123",
        "text": "รักเธอนะ",
        "alternatives": ["รักเธอที่สุด", "เธอคือคนพิเศษของฉัน"]
    }))
    .expect("saved rotating message")
}

#[test]
fn hourly_words_never_fall_back_to_daily() {
    for words in ["hourly", "every hour", "every 1 hour", "every one hour"] {
        assert_eq!(
            parse_cadence(words, Timestamp(0), &LocalZone::utc()).expect("cadence"),
            ScheduleCadence::EveryHours { hours: 1 }
        );
    }
}

#[test]
fn rotating_messages_survive_reload_and_skips_without_using_run_history() {
    let mut book = ScheduleBook::default();
    let item = create_in_book(
        &mut book,
        "Love notes",
        "every hour",
        "Send a Thai love note",
        Some(rotating_send()),
        Timestamp(0),
        &LocalZone::fixed_offset(420),
    )
    .expect("create");
    let first = tick(&mut book, Timestamp(HOUR_MS), &LocalZone::utc());
    assert_eq!(first.fire[0].send.as_ref().expect("send").text, "รักเธอนะ");
    let skipped = tick(&mut book, Timestamp(2 * HOUR_MS), &LocalZone::utc());
    assert_eq!(skipped.fire, Vec::<DueFire>::new());
    assert_eq!(skipped.skipped.as_slice(), std::slice::from_ref(&item.id));
    complete_run(
        &mut book,
        &first.fire[0].session_id,
        true,
        None,
        Timestamp(2 * HOUR_MS),
    );
    book = serde_json::from_str(&serde_json::to_string(&book).expect("save")).expect("reload");
    book.runs.clear();
    let second = tick(&mut book, Timestamp(3 * HOUR_MS), &LocalZone::utc());
    assert_eq!(second.fire[0].send.as_ref().expect("send").text, "รักเธอที่สุด");
    complete_run(
        &mut book,
        &second.fire[0].session_id,
        false,
        Some("offline".into()),
        Timestamp(3 * HOUR_MS),
    );
    let third = run_now_in_book(&mut book, &item.id, None, Timestamp(3 * HOUR_MS + 1))
        .expect("run")
        .expect("fire");
    assert_eq!(third.send.as_ref().expect("send").text, "เธอคือคนพิเศษของฉัน");
    complete_run(
        &mut book,
        &third.session_id,
        true,
        None,
        Timestamp(3 * HOUR_MS + 2),
    );
    let wrapped = tick(&mut book, Timestamp(4 * HOUR_MS), &LocalZone::utc());
    assert_eq!(wrapped.fire[0].send.as_ref().expect("send").text, "รักเธอนะ");
}

#[test]
fn every_alternative_must_be_sendable_before_saving() {
    let mut send = serde_json::to_value(rotating_send()).expect("send");
    send["alternatives"] = serde_json::json!(["   "]);
    let mut book = ScheduleBook::default();
    assert!(
        create_in_book(
            &mut book,
            "Love notes",
            "every hour",
            "Send a Thai love note",
            Some(serde_json::from_value(send).expect("send")),
            Timestamp(0),
            &LocalZone::fixed_offset(420),
        )
        .is_err()
    );
    assert_eq!(book.schedules, Vec::<ScheduleItem>::new());
}

#[test]
fn old_fixed_messages_still_load_and_rotations_are_bounded() {
    let old: ScheduledSend = serde_json::from_value(serde_json::json!({
        "channel": "whats_app", "recipient": "+447700900123", "text": "hello"
    }))
    .expect("legacy fixed text");
    assert_eq!(old.alternatives, Vec::<String>::new());
    let mut send = rotating_send();
    send.alternatives = vec!["รักเธอนะ".into(); 100];
    assert!(
        create_in_book(
            &mut ScheduleBook::default(),
            "Too many",
            "hourly",
            "Send a love note",
            Some(send),
            Timestamp(0),
            &LocalZone::fixed_offset(0),
        )
        .is_err()
    );
}
