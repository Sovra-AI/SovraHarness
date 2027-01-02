use super::*;

const OFF: WebLookups = WebLookups::Off;
const ON: WebLookups = WebLookups::On;
const NOTHING: [DueFire; 0] = [];

fn zone() -> LocalZone {
    LocalZone::utc()
}

/// A look-up task for one `WhatsApp` group, made at `Timestamp(0)`.
fn news(book: &mut ScheduleBook, cadence: &str) -> String {
    create_research_in_book(
        book,
        "Morning news",
        cadence,
        "Look up the news and send it",
        ResearchRequest {
            channel: ChannelKind::WhatsApp,
            recipient: "120363000000000001@g.us".into(),
            query: "city news".into(),
        },
        &PeopleBook::default(),
        &[],
        Timestamp(0),
        &zone(),
    )
    .expect("create")
    .id
}

fn item<'a>(book: &'a ScheduleBook, id: &str) -> &'a ScheduleItem {
    book.schedules.iter().find(|item| item.id == id).unwrap()
}

#[test]
fn a_look_up_task_waits_while_web_search_is_off_and_runs_once_when_it_is_back() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every 5 minutes");
    let made = item(&book, &id).next_run_at;
    // Ten of its times come and go with the switch off.
    for minute in 5..=55 {
        let effect = tick(&mut book, Timestamp(minute * MINUTE_MS), &zone(), OFF);
        assert!(effect.fire.is_empty(), "minute {minute}: {effect:?}");
    }
    assert!(book.runs.is_empty(), "waiting is not a run, and no failure");
    assert_eq!(item(&book, &id).next_run_at, made, "its time still stands");
    assert_eq!(
        item(&book, &id).waiting_label(OFF),
        Some("Waiting: web search is off")
    );

    let now = Timestamp(56 * MINUTE_MS);
    assert_eq!(tick(&mut book, now, &zone(), ON).fire.len(), 1);
    assert_eq!(item(&book, &id).waiting_label(ON), None);
    assert!(
        item(&book, &id).next_run_at.0 > now.0,
        "the missed times are not made up for"
    );
    assert_eq!(tick(&mut book, now, &zone(), ON).fire, NOTHING);
}

#[test]
fn a_time_more_than_an_hour_gone_is_left_out_once_and_is_no_failure() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every day at 9");
    // A month with the switch off, looked at every ten minutes.
    for step in 0..(30 * 24 * 6) {
        let effect = tick(&mut book, Timestamp(step * 10 * MINUTE_MS), &zone(), OFF);
        assert_eq!(effect.fire, NOTHING);
    }
    assert_eq!(
        book.runs.len(),
        1,
        "one line, not one a day: {:?}",
        book.runs
    );
    assert_eq!(book.runs[0].outcome, Some(RunOutcome::Skipped));
    let now = Timestamp(30 * DAY_MS);
    assert!(
        item(&book, &id)
            .last_result_label(&book.runs, now)
            .ends_with("Web search was off."),
        "{}",
        item(&book, &id).last_result_label(&book.runs, now)
    );
    let stats = compute_stats(&book, now, &zone());
    assert_eq!(stats.success_rate(), None, "nothing failed");
    let first_day = compute_stats(&book, book.runs[0].started_at, &zone());
    assert_eq!(first_day.runs_today, 0, "nothing ran either");
    // Switched on at midnight: the next run is the next morning, and only one.
    assert_eq!(tick(&mut book, now, &zone(), ON).fire, NOTHING);
    let nine = Timestamp(now.0 + 9 * HOUR_MS);
    assert_eq!(item(&book, &id).next_run_at, nine);
    assert_eq!(tick(&mut book, nine, &zone(), ON).fire.len(), 1);
}

#[test]
fn a_short_repeat_does_not_make_up_for_every_missed_turn() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every 1 minute for 2 hours");
    assert!(matches!(
        item(&book, &id).cadence,
        ScheduleCadence::EveryFor { .. }
    ));
    // The computer slept through half an hour of it, with the switch off.
    let now = Timestamp(30 * MINUTE_MS + 1);
    tick(&mut book, now, &zone(), OFF);
    let fired: usize = (0..5)
        .map(|second| {
            let at = Timestamp(now.0 + second * 1_000);
            let effect = tick(&mut book, at, &zone(), ON);
            for fire in &effect.fire {
                complete_run(&mut book, &fire.session_id, true, None, at);
            }
            effect.fire.len()
        })
        .sum();
    assert_eq!(fired, 1);
}

#[test]
fn nothing_is_given_up_before_the_settings_have_been_read() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every day at 9");
    let noon = Timestamp(12 * HOUR_MS);
    let before = book.clone();
    let effect = tick(&mut book, noon, &zone(), WebLookups::default());
    assert!(!effect.changed());
    assert_eq!(book, before);
    assert_eq!(item(&book, &id).waiting_label(WebLookups::default()), None);
    assert_eq!(
        next_look_at(item(&book, &id), noon, WebLookups::default()),
        None,
        "the scheduler does not spin until they have"
    );
}

#[test]
fn a_waiting_task_is_looked_at_again_only_when_its_time_runs_out() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every day at 9");
    let due = 9 * HOUR_MS;
    let look = next_look_at(item(&book, &id), Timestamp(due + 1), OFF).expect("looked at");
    assert_eq!(look.0, due + MESSAGE_GRACE_MS + 1);
    assert_eq!(
        next_look_at(item(&book, &id), Timestamp(due + 1), ON),
        Some(Timestamp(due))
    );
    tick(&mut book, look, &zone(), OFF);
    assert_eq!(item(&book, &id).next_run_at.0, due + DAY_MS);
}

#[test]
fn other_tasks_do_not_mind_the_switch() {
    let mut book = ScheduleBook::default();
    create_in_book(
        &mut book,
        "Briefing",
        "every day at 9",
        "Say hello",
        None,
        Timestamp(0),
        &zone(),
    )
    .expect("create");
    assert_eq!(book.schedules[0].waiting_label(OFF), None);
    let nine = Timestamp(9 * HOUR_MS);
    assert_eq!(tick(&mut book, nine, &zone(), OFF).fire.len(), 1);
}

fn offline() -> AttemptOutcome {
    AttemptOutcome::Failed {
        reason: "WhatsApp is not connected.".into(),
        kind: FailureKind::Transient,
        wire_id: None,
    }
}

#[test]
fn a_run_waiting_for_another_try_waits_for_the_switch_too() {
    for words_found in [false, true] {
        let mut book = ScheduleBook::default();
        let id = news(&mut book, "every day at 9");
        let nine = Timestamp(9 * HOUR_MS);
        let fire = tick(&mut book, nine, &zone(), ON).fire.pop().expect("due");
        if words_found {
            pin_run_text(
                &mut book,
                &fire.session_id,
                ScheduledSend {
                    channel: ChannelKind::WhatsApp,
                    recipient: "120363000000000001@g.us".into(),
                    text: "The bridge is open again.".into(),
                    alternatives: Vec::new(),
                    stop_after_last: false,
                },
            );
        }
        finish_attempt(&mut book, &fire.session_id, offline(), nine);
        let later = Timestamp(nine.0 + MINUTE_MS);
        assert_eq!(due_retries(&mut book, later, OFF), NOTHING);
        assert_eq!(
            item(&book, &id).last_result_label(&book.runs, later),
            "Waiting for web search"
        );
        let wake = next_retry_at(&book, OFF).expect("looked at when it runs out");
        assert!(wake.0 > later.0 + HOUR_MS, "the scheduler does not spin");

        let mut back = book.clone();
        let fires = due_retries(&mut back, Timestamp(later.0 + 1), ON);
        assert_eq!(fires.len(), 1);
        assert_eq!(fires[0].session_id, fire.session_id);
        assert_eq!(fires[0].send.is_some(), words_found);

        // Never switched back: it is left out, not failed.
        assert_eq!(due_retries(&mut book, wake, OFF), NOTHING);
        assert_eq!(book.runs[0].outcome, Some(RunOutcome::Skipped));
        assert_eq!(compute_stats(&book, wake, &zone()).success_rate(), None);
    }
}

#[test]
fn a_run_held_back_mid_way_goes_on_when_the_switch_is_back() {
    let mut book = ScheduleBook::default();
    news(&mut book, "every day at 9");
    let nine = Timestamp(9 * HOUR_MS);
    let fire = tick(&mut book, nine, &zone(), ON).fire.pop().expect("due");
    assert!(hold_for_web_search(&mut book, &fire.session_id, nine));
    assert!(
        !hold_for_web_search(&mut book, &fire.session_id, nine),
        "it already waits"
    );
    assert_eq!(due_retries(&mut book, nine, OFF), NOTHING);
    let again = due_retries(&mut book, nine, ON);
    assert_eq!(again.len(), 1);
    assert!(again[0].research.is_some(), "nothing was looked up yet");
    assert_eq!(due_retries(&mut book, nine, ON), NOTHING);
}

#[test]
fn run_now_is_refused_for_a_look_up_task_only() {
    let mut book = ScheduleBook::default();
    let id = news(&mut book, "every day at 9");
    let refused = check_may_look_up(&book, &id, OFF).expect_err("off");
    assert!(refused.0.contains("Web search is off"), "{refused}");
    assert!(check_may_look_up(&book, &id, WebLookups::NotKnownYet).is_err());
    assert!(check_may_look_up(&book, &id, ON).is_ok());
    assert!(check_may_look_up(&book, "another", OFF).is_ok());
}

/// Going by its words, because nobody is there to ask. A task that works without the
/// internet must not stop working.
#[test]
fn a_task_that_cannot_do_without_the_internet_is_told_from_one_that_may() {
    use TaskNeedsWeb::{No, Perhaps, Yes};
    for (words, needs) in [
        ("Search the web for cat shows near me", Yes),
        ("Open bbc.co.uk and tell me the headlines", Yes),
        (
            "Please go to https://example.com/prices and read me the first",
            Yes,
        ),
        ("What is the weather in Dubai today?", Perhaps),
        (
            "Check my sales forecast and tell me if it went down",
            Perhaps,
        ),
        (
            "Check my email for messages from amazon.com and list them",
            Perhaps,
        ),
        ("Write a post that asks people to visit myshop.com", Perhaps),
        ("In the browser, look through the library website", Perhaps),
        ("Tell me a joke about cats", No),
        ("What is on my calendar today?", No),
        ("Do not search the web. Tell me a joke", No),
        ("Remind me to check the weather before my walk", No),
        ("Remind me to google it", Perhaps),
    ] {
        assert_eq!(TaskNeedsWeb::of(words, None), needs, "{words}");
        // As the scheduler sends it.
        let sent = fire_prompt("Search the web for news", words);
        assert_eq!(TaskNeedsWeb::of(&sent, None), needs, "{sent}");
    }
    let skills = crate::skills::SkillCatalog::default();
    for (shortcut, needs) in [
        ("web-search", Yes),
        ("deep-research", Yes),
        ("stock-market", Perhaps),
        ("read-files", No),
    ] {
        let skill = skills.find(shortcut).expect(shortcut);
        assert_eq!(
            TaskNeedsWeb::of("about cats", Some(skill)),
            needs,
            "/{shortcut}"
        );
    }
    for said in [TASK_NEEDS_WEB_SEARCH, ANSWERED_WITHOUT_WEB_SEARCH] {
        assert!(said.starts_with("Web search is off"), "{said}");
        assert!(said.contains("Settings under Memory & tools"), "{said}");
    }
}
