use std::collections::BTreeSet;

use jiff::tz::TimeZone;

use super::*;
use crate::workflows::{ClockTime, StartDay};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn zone(rules: &str) -> LocalZone {
    LocalZone::new(TimeZone::posix(rules).expect("rules"))
}

fn dubai() -> LocalZone {
    zone("<+04>-4")
}

fn london() -> LocalZone {
    zone("GMT0BST,M3.5.0/1,M10.5.0")
}

fn new_york() -> LocalZone {
    zone("EST5EDT,M3.2.0,M11.1.0")
}

/// The moment a time on the clock of `zone` is.
fn at(zone: &LocalZone, clock: &str) -> Timestamp {
    let clock = ClockTime::parse(clock).and_then(ClockTime::local_time);
    zone.instant(clock.expect("a time on the clock"))
}

fn later(from: Timestamp, ms: i64) -> Timestamp {
    Timestamp(from.0 + ms)
}

const DAILY_AT_8: StartTime = StartTime::Daily { hour: 8, minute: 0 };
const WEEKDAYS_AT_8: StartTime = StartTime::Weekdays { hour: 8, minute: 0 };

/// What the loop does with one workflow, and a store that lets each time
/// start one run.
struct Living {
    zone: LocalZone,
    now: Timestamp,
    on: SetTime,
    table: Timetable,
    /// When it was open and had to wait.
    held: HeldTimes,
    /// The times that started a run, in the order they did.
    ran: Vec<Timestamp>,
}

impl Living {
    fn turned_on(start: StartTime, zone: LocalZone, clock: &str) -> Self {
        let now = at(&zone, clock);
        let mut living = Self {
            zone,
            now,
            on: SetTime { start, since: now },
            table: Timetable::default(),
            held: HeldTimes::default(),
            ran: Vec::new(),
        };
        living.follow();
        living
    }

    fn follow(&mut self) -> bool {
        self.table.follow(self.on, &self.zone, self.now, &self.held)
    }

    /// One look: whatever is due starts.
    fn look(&mut self) {
        self.follow();
        if let Some(due) = self.table.due(self.now) {
            if !self.ran.contains(&due) {
                self.ran.push(due);
            }
            self.table.dealt_with(due, TurnWent::Started, &self.zone);
        }
    }

    /// Goes to a time on the clock at once, as after a sleep, and looks.
    fn wake_at(&mut self, clock: &str) {
        self.now = at(&self.zone, clock);
        self.look();
    }

    /// Lives through the time until `clock`, awake: it looks whenever
    /// something comes due.
    fn live_until(&mut self, clock: &str) {
        let end = at(&self.zone, clock);
        loop {
            self.look();
            match self.table.next_start(self.now) {
                Some(NextStart::At(next)) if next <= end => self.now = next,
                Some(_) | None => break,
            }
        }
        self.now = end;
        self.look();
    }

    fn next(&self) -> Option<Timestamp> {
        match self.table.next_start(self.now)? {
            NextStart::At(at) => Some(at),
            NextStart::Due(_) | NextStart::Over | NextStart::Passed => None,
        }
    }

    fn times(&self, clocks: &[&str]) -> Vec<Timestamp> {
        clocks.iter().map(|clock| at(&self.zone, clock)).collect()
    }
}

#[test]
fn the_first_time_is_after_the_workflow_was_turned_on() {
    // A Friday, an hour after its time: it starts on Monday.
    let friday = Living::turned_on(WEEKDAYS_AT_8, dubai(), "2026-12-25T09:00");
    assert_eq!(friday.next(), Some(at(&dubai(), "2026-12-28T08:00")));
    assert_eq!(friday.table.due(friday.now), None);
    // At the very moment: that one was not turned on before it came.
    let exactly = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-25T08:00");
    assert_eq!(exactly.next(), Some(at(&dubai(), "2026-12-26T08:00")));
    let before = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-25T07:59");
    assert_eq!(before.next(), Some(at(&dubai(), "2026-12-25T08:00")));
    // One that repeats is counted from then.
    let every = StartTime::EveryMinutes { minutes: 10 };
    let every = Living::turned_on(every, dubai(), "2026-12-25T07:59");
    assert_eq!(every.next(), Some(at(&dubai(), "2026-12-25T08:09")));
}

#[test]
fn a_time_that_passed_before_the_loop_first_looked_is_not_one_before_it_was_turned_on() {
    // Turned on, closed at once and opened three days later. The times since
    // it was turned on were missed. The one before it was not.
    let zone = dubai();
    let on = SetTime {
        start: DAILY_AT_8,
        since: at(&zone, "2026-12-20T09:00"),
    };
    let mut table = Timetable::default();
    let now = at(&zone, "2026-12-23T07:00");
    assert!(table.follow(on, &zone, now, &HeldTimes::default()));
    assert_eq!(table.due(now), Some(at(&zone, "2026-12-22T08:00")));
    assert_eq!(
        table.not_started(),
        [NotStarted {
            due_at: at(&zone, "2026-12-21T08:00"),
            why: WhyNotStarted::Missed {
                since: at(&zone, "2026-12-21T08:00"),
                held: None,
            },
        }]
    );
}

#[test]
fn a_time_the_clocks_skip_in_spring_runs_once_when_they_have_moved_on() {
    let start = StartTime::Daily {
        hour: 2,
        minute: 30,
    };
    let mut living = Living::turned_on(start, new_york(), "2027-03-12T12:00");
    living.live_until("2027-03-16T12:00");
    // On 14 March 2:30 does not exist: it runs at 3:00.
    assert_eq!(
        living.ran,
        living.times(&[
            "2027-03-13T02:30",
            "2027-03-14T03:00",
            "2027-03-15T02:30",
            "2027-03-16T02:30",
        ])
    );
}

#[test]
fn a_time_that_comes_twice_in_autumn_runs_once() {
    let start = StartTime::Daily {
        hour: 1,
        minute: 30,
    };
    let mut living = Living::turned_on(start, new_york(), "2026-10-31T12:00");
    let first = at(&new_york(), "2026-11-01T01:30");
    living.live_until("2026-11-03T12:00");
    assert_eq!(
        living.ran,
        living.times(&["2026-11-01T01:30", "2026-11-02T01:30", "2026-11-03T01:30"])
    );
    // Found late, between the two: the second is the same time.
    let mut late = Living::turned_on(start, new_york(), "2026-10-31T12:00");
    late.now = later(first, 45 * MINUTE);
    late.look();
    late.now = later(first, 61 * MINUTE);
    late.look();
    assert_eq!(late.ran, [first]);
    assert_eq!(late.next(), Some(at(&new_york(), "2026-11-02T01:30")));
}

#[test]
fn a_repeat_keeps_its_gap_whatever_the_clocks_do() {
    let start = StartTime::EveryHours { hours: 2 };
    let mut living = Living::turned_on(start, new_york(), "2026-10-31T22:00");
    let from = living.now;
    living.live_until("2026-11-01T12:00");
    let gaps: Vec<i64> = living.ran.iter().map(|ran| ran.0 - from.0).collect();
    assert_eq!(gaps, (1..=7).map(|n| n * 2 * HOUR).collect::<Vec<_>>());
}

#[test]
fn a_time_on_the_clock_stays_where_it_is_when_the_zone_changes() {
    // East: from London to Dubai on a Tuesday evening. Wednesday at 8 is
    // Wednesday at 8 there.
    let mut east = Living::turned_on(DAILY_AT_8, london(), "2026-12-21T12:00");
    east.live_until("2026-12-22T18:00");
    east.zone = dubai();
    assert!(east.follow());
    assert_eq!(east.next(), Some(at(&dubai(), "2026-12-23T08:00")));
    assert!(!east.follow(), "nothing is left to save");

    // West: it ran at 8 in Dubai, and it is 6 the same morning in London.
    // The day has had its run.
    let mut west = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T12:00");
    west.live_until("2026-12-22T10:00");
    west.zone = london();
    west.look();
    assert_eq!(west.next(), Some(at(&london(), "2026-12-23T08:00")));
    west.live_until("2026-12-24T12:00");
    let mut days = BTreeSet::new();
    assert!(
        west.ran
            .iter()
            .all(|ran| days.insert(ran.0.div_euclid(DAY))),
        "one run for each day: {:?}",
        west.ran
    );
}

#[test]
fn a_time_that_was_missed_stays_missed_when_the_zone_changed_meanwhile() {
    // Closed in Dubai at 7, opened in London at 6 the same morning. 8:00 in
    // Dubai has passed. It is made up for once, and 8:00 in London is the
    // same day's.
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    living.zone = london();
    living.wake_at("2026-12-21T06:00");
    assert_eq!(living.ran, [at(&dubai(), "2026-12-21T08:00")]);
    assert_eq!(living.next(), Some(at(&london(), "2026-12-22T08:00")));
}

#[test]
fn a_date_the_person_chose_is_that_date_wherever_they_are() {
    let clock = ClockTime::parse("2026-12-24T18:00").expect("a time");
    let mut living = Living::turned_on(
        StartTime::OnceAt { at: clock },
        london(),
        "2026-12-21T12:00",
    );
    living.zone = new_york();
    living.follow();
    assert_eq!(living.next(), Some(at(&new_york(), "2026-12-24T18:00")));
    living.live_until("2026-12-30T12:00");
    assert_eq!(living.ran, [at(&new_york(), "2026-12-24T18:00")]);
    // It ran once, and moving again does not bring it back.
    living.zone = zone("<-10>10");
    living.look();
    assert_eq!(living.ran.len(), 1);
    assert_eq!(living.table.next_start(living.now), Some(NextStart::Over));
}

#[test]
fn a_clock_set_back_over_a_time_does_not_bring_it_again() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T12:00");
    living.live_until("2026-12-22T09:00");
    assert_eq!(living.ran.len(), 1);
    living.now = at(&dubai(), "2026-12-22T07:00");
    assert!(!living.follow(), "the plan stands");
    assert_eq!(living.next(), Some(at(&dubai(), "2026-12-23T08:00")));
    living.live_until("2026-12-22T23:00");
    assert_eq!(living.ran.len(), 1);

    // The same for one that repeats, set back over one of its times.
    let every = StartTime::EveryMinutes { minutes: 10 };
    let mut every = Living::turned_on(every, dubai(), "2026-12-22T11:00");
    every.live_until("2026-12-22T12:01");
    assert_eq!(every.ran.len(), 6);
    every.now = later(every.now, -5 * MINUTE);
    assert!(!every.follow());
    assert_eq!(every.next(), Some(at(&dubai(), "2026-12-22T12:10")));
}

#[test]
fn three_missed_times_start_one_run_and_the_others_are_written_down() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    living.wake_at("2026-12-23T20:00");
    assert_eq!(living.ran, living.times(&["2026-12-23T08:00"]));
    assert_eq!(
        living.table.not_started(),
        [NotStarted {
            due_at: at(&dubai(), "2026-12-22T08:00"),
            why: WhyNotStarted::Missed {
                since: at(&dubai(), "2026-12-21T08:00"),
                held: None,
            },
        }]
    );
    assert_eq!(living.next(), Some(at(&dubai(), "2026-12-24T08:00")));
    living.live_until("2026-12-24T07:00");
    assert_eq!(living.ran.len(), 1);
}

#[test]
fn a_day_whose_time_is_still_to_come_keeps_it_when_an_earlier_one_was_missed() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T09:00");
    living.wake_at("2026-12-23T07:00");
    living.live_until("2026-12-23T12:00");
    assert_eq!(
        living.ran,
        living.times(&["2026-12-22T08:00", "2026-12-23T08:00"])
    );
}

#[test]
fn the_last_of_many_missed_times_is_found_without_counting_them_all() {
    for (start, clock, last, before) in [
        (
            DAILY_AT_8,
            "2036-12-24T07:00",
            "2036-12-23T08:00",
            "2036-12-22T08:00",
        ),
        (
            StartTime::Weekly {
                weekday: StartDay::Friday,
                hour: 8,
                minute: 0,
            },
            "2036-12-24T07:00",
            "2036-12-19T08:00",
            "2036-12-12T08:00",
        ),
        (
            StartTime::EveryMinutes { minutes: 1 },
            "2036-12-24T07:00",
            "2036-12-24T07:00",
            "2036-12-24T06:59",
        ),
    ] {
        let mut living = Living::turned_on(start, dubai(), "2026-12-21T07:00");
        living.wake_at(clock);
        assert_eq!(living.ran, living.times(&[last]), "{start:?}");
        let [missed] = living.table.not_started() else {
            panic!("one line for all of them: {start:?}");
        };
        assert_eq!(missed.due_at, at(&dubai(), before), "{start:?}");
    }
}

#[test]
fn what_comes_due_while_a_run_is_being_started_is_one_more_run() {
    let every = StartTime::EveryMinutes { minutes: 1 };
    let mut living = Living::turned_on(every, dubai(), "2026-12-21T07:00");
    living.now = at(&dubai(), "2026-12-21T07:01");
    living.follow();
    let due = living.table.due(living.now).expect("due");
    // The computer went to sleep as it was being started, and three more
    // times have come. That run began before any of them.
    living.now = at(&dubai(), "2026-12-21T07:04");
    living.table.dealt_with(due, TurnWent::Started, &dubai());
    living.follow();
    let last = at(&dubai(), "2026-12-21T07:04");
    assert_eq!(living.table.due(living.now), Some(last));
    assert_eq!(
        living.table.not_started(),
        [NotStarted {
            due_at: at(&dubai(), "2026-12-21T07:03"),
            why: WhyNotStarted::Missed {
                since: at(&dubai(), "2026-12-21T07:02"),
                held: None,
            },
        }]
    );
}

#[test]
fn a_repeat_for_an_hour_starts_six_times_ten_minutes_apart_and_then_is_over() {
    let start = StartTime::EveryFor {
        every_ms: 600_000,
        window_ms: 3_600_000,
    };
    let mut living = Living::turned_on(start, dubai(), "2026-12-21T07:00");
    let from = living.now;
    living.live_until("2026-12-21T12:00");
    let gaps: Vec<i64> = living.ran.iter().map(|ran| ran.0 - from.0).collect();
    assert_eq!(gaps, (1..=6).map(|n| n * 10 * MINUTE).collect::<Vec<_>>());
    assert_eq!(living.table.next_start(living.now), Some(NextStart::Over));

    // The shortest there is still starts once.
    let start = StartTime::EveryFor {
        every_ms: 600_000,
        window_ms: 600_000,
    };
    let mut once = Living::turned_on(start, dubai(), "2026-12-21T07:00");
    once.live_until("2026-12-21T12:00");
    assert_eq!(once.ran.len(), 1);
}

#[test]
fn a_repeat_whose_time_was_over_when_sovra_was_opened_is_not_made_up_for() {
    let start = StartTime::EveryFor {
        every_ms: 600_000,
        window_ms: 3_600_000,
    };
    let mut living = Living::turned_on(start, dubai(), "2026-12-21T07:00");
    living.wake_at("2026-12-22T07:00");
    assert_eq!(living.ran, []);
    assert_eq!(living.table.next_start(living.now), Some(NextStart::Over));
    assert_eq!(
        living.table.not_started(),
        [NotStarted {
            due_at: at(&dubai(), "2026-12-21T08:00"),
            why: WhyNotStarted::MissedAndOver {
                since: at(&dubai(), "2026-12-21T07:10"),
                held: None,
            },
        }]
    );
    // The last time in it may be a little late.
    let mut late = Living::turned_on(start, dubai(), "2026-12-21T07:00");
    late.wake_at("2026-12-21T08:02");
    assert_eq!(late.ran, late.times(&["2026-12-21T08:00"]));
}

#[test]
fn a_start_that_comes_once_comes_once_however_late() {
    let soon = StartTime::Once {
        delay_ms: 3_600_000,
    };
    let mut living = Living::turned_on(soon, dubai(), "2026-12-21T07:00");
    living.wake_at("2027-02-03T10:00");
    living.live_until("2027-03-03T10:00");
    assert_eq!(living.ran, living.times(&["2026-12-21T08:00"]));
    assert_eq!(living.table.next_start(living.now), Some(NextStart::Over));

    // "Now" is the moment it was turned on, and not one before it.
    let now = StartTime::Once { delay_ms: 0 };
    let now = Living::turned_on(now, dubai(), "2026-12-21T07:00");
    assert_eq!(now.table.due(now.now), Some(now.now));
}

#[test]
fn a_date_that_had_passed_when_it_was_turned_on_starts_nothing() {
    let clock = ClockTime::parse("2026-12-20T08:00").expect("a time");
    let mut living =
        Living::turned_on(StartTime::OnceAt { at: clock }, dubai(), "2026-12-21T07:00");
    living.live_until("2027-01-21T07:00");
    assert_eq!(living.ran, []);
    assert_eq!(living.table.next_start(living.now), Some(NextStart::Passed));
}

#[test]
fn what_is_saved_asks_for_the_same_time_again() {
    // Closed after the time was written down, and before or after its run
    // was: the same time is asked for, and the store knows which it was.
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    living.now = at(&dubai(), "2026-12-23T20:00");
    assert!(living.follow());
    let due = living.table.due(living.now);
    assert_eq!(due, Some(at(&dubai(), "2026-12-23T08:00")));
    let saved = serde_json::to_string(&living.table).expect("it can be written");

    let mut opened = Timetable::from_json(&saved);
    assert_eq!(opened, living.table);
    // Opened in another zone, where 8:00 of that day is another moment.
    let now = later(living.now, HOUR);
    opened.follow(living.on, &new_york(), now, &HeldTimes::default());
    assert_eq!(opened.due(now), due);
}

#[test]
fn turning_on_again_is_a_plan_of_its_own() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T09:00");
    living.live_until("2026-12-22T08:30");
    assert_eq!(living.ran.len(), 1);
    // Turned on again half an hour later as "every day at 9": today's 9:00
    // is after that, though 8:00 today has had its run.
    living.on = SetTime {
        start: StartTime::Daily { hour: 9, minute: 0 },
        since: living.now,
    };
    assert!(living.follow());
    assert_eq!(living.next(), Some(at(&dubai(), "2026-12-22T09:00")));

    // On again after three days off: those days were not missed.
    living.now = at(&dubai(), "2026-12-25T12:00");
    living.on = SetTime {
        start: DAILY_AT_8,
        since: living.now,
    };
    living.look();
    assert_eq!(living.ran.len(), 1);
    assert_eq!(living.next(), Some(at(&dubai(), "2026-12-26T08:00")));
    assert_eq!(living.table.not_started(), []);
}

#[test]
fn a_time_that_started_nothing_is_written_down_and_is_not_tried_again() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T09:00");
    living.now = at(&dubai(), "2026-12-22T08:00");
    living.follow();
    let due = living.table.due(living.now).expect("due");
    let went = TurnWent::NotStarted(WhyNotStarted::StillGoing);
    living.table.dealt_with(due, went, &dubai());
    assert_eq!(living.table.due(living.now), None);
    assert_eq!(
        living.table.not_started(),
        [NotStarted {
            due_at: due,
            why: WhyNotStarted::StillGoing,
        }]
    );
    // It is news until a later time has started its run.
    assert_eq!(
        living.table.not_started_last().map(|last| last.due_at),
        Some(due)
    );
    let mut later = living.table.clone();
    let now = at(&dubai(), "2026-12-23T08:00");
    later.follow(living.on, &dubai(), now, &HeldTimes::default());
    let next = later.due(now).expect("due");
    later.dealt_with(next, TurnWent::Started, &dubai());
    assert_eq!(later.not_started_last(), None);
    assert_eq!(later.not_started().len(), 1);
    // An answer for a time that is not the one that is due changes nothing.
    let before = living.table.clone();
    living.table.dealt_with(due, TurnWent::Started, &dubai());
    assert_eq!(living.table, before);
}

#[test]
fn the_list_of_starts_that_did_not_happen_does_not_grow() {
    let every = StartTime::EveryMinutes { minutes: 1 };
    let mut living = Living::turned_on(every, dubai(), "2026-12-21T07:00");
    for minute in 1..=200 {
        living.now = later(at(&dubai(), "2026-12-21T07:00"), minute * MINUTE);
        living.follow();
        let due = living.table.due(living.now).expect("due");
        let went = TurnWent::NotStarted(WhyNotStarted::EverythingStopped);
        living.table.dealt_with(due, went, &dubai());
    }
    let kept = living.table.not_started();
    assert_eq!(kept.len(), MAX_NOT_STARTED_KEPT);
    assert_eq!(kept.last().map(|last| last.due_at), Some(living.now));
    let row = living
        .table
        .row(&WorkflowId::from("one"))
        .expect("it can be written");
    assert!(row.record_json.len() < 8_192, "{}", row.record_json.len());
}

#[test]
fn a_record_that_cannot_be_read_starts_nothing_for_the_past() {
    let zone = dubai();
    let on = SetTime {
        start: DAILY_AT_8,
        since: at(&zone, "2026-12-01T09:00"),
    };
    let now = at(&zone, "2026-12-21T09:00");
    for (saved, revision) in [
        ("not a record", 1),
        (r#"{"revision":7,"plan":{"start":"when_it_rains"}}"#, 8),
    ] {
        let mut table = Timetable::from_json(saved);
        assert!(table.follow(on, &zone, now, &HeldTimes::default()));
        assert_eq!(table.due(now), None);
        assert_eq!(
            table.next_start(now),
            Some(NextStart::At(at(&zone, "2026-12-22T08:00")))
        );
        // It is written over what is there, where that said its revision.
        let row = table.row(&WorkflowId::from("one")).expect("a row");
        assert_eq!(row.revision, revision);
    }
    // A reason a later Sovra added is left out, and nothing else is.
    let table = Timetable::from_json(
        r#"{"revision":2,"not_started":[
            {"due_at":1,"why":"it_rained"},{"due_at":2,"why":"still_going"}]}"#,
    );
    assert_eq!(
        table.not_started(),
        [NotStarted {
            due_at: Timestamp(2),
            why: WhyNotStarted::StillGoing,
        }]
    );
}

#[test]
fn the_stored_form_stays_what_it_is() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    living.wake_at("2026-12-23T20:00");
    let row = living.table.row(&WorkflowId::from("one")).expect("a row");
    assert_eq!(row.kind, "workflow_times");
    assert_eq!(
        row.record_json,
        "{\"revision\":1,\"plan\":{\"start\":{\"daily\":{\"hour\":8,\"minute\":0}},\
         \"since\":1797822000000,\"from\":1797822000000,\"next\":{\"at\":1798084800000,\
         \"clock\":\"2026-12-24T08:00\"},\"ran\":1797998400000},\"not_started\":[{\"due_at\":\
         1797912000000,\"why\":{\"missed\":{\"since\":1797825600000}}}]}"
    );
}

// ---------------------------------------------------------------------------
// The clock
// ---------------------------------------------------------------------------

const S: Duration = Duration::from_secs(1);

#[test]
fn nothing_starts_until_the_clock_has_run_evenly_for_a_minute() {
    let start = at(&dubai(), "2026-12-21T07:00");
    let mut watch = ClockWatch::new(CLOCK_SETTLES);
    let look = |watch: &mut ClockWatch, wall_s: i64, ran_s: u32| {
        watch.look(later(start, wall_s * 1_000), S * ran_s)
    };
    // Sovra has just been opened.
    let settling = |left: u32| ClockIs::Settling {
        look_again: S * left,
    };
    assert_eq!(look(&mut watch, 0, 5), settling(60));
    assert_eq!(look(&mut watch, 30, 35), settling(30));
    assert_eq!(look(&mut watch, 60, 65), ClockIs::Even);
    // Set right by a few seconds: that is no change.
    assert_eq!(look(&mut watch, 130, 125), ClockIs::Even);
    // The computer slept for eight hours.
    assert_eq!(look(&mut watch, 8 * 3_600, 185), settling(60));
    assert_eq!(look(&mut watch, 8 * 3_600 + 60, 245), ClockIs::Even);
    // Set back by an hour.
    assert_eq!(look(&mut watch, 7 * 3_600, 305), settling(60));
}

#[test]
fn a_clock_that_is_put_right_by_a_little_again_and_again_still_settles() {
    let start = at(&dubai(), "2026-12-21T07:00");
    // By this much every thirty seconds, for a day, in either direction.
    for by in [1_000, -1_000, 29_000, -29_000] {
        let mut watch = ClockWatch::new(CLOCK_SETTLES);
        let mut even = 0;
        for look in 0..2_880_u32 {
            let wall = later(start, i64::from(look) * (30_000 + by));
            if watch.look(wall, S * 30 * look) == ClockIs::Even {
                even += 1;
            }
        }
        // All but the two looks in the first minute.
        assert_eq!(even, 2_878, "put right by {by} milliseconds");
    }
    // By half a minute at once it was set.
    let mut watch = ClockWatch::new(CLOCK_SETTLES);
    watch.look(start, S);
    watch.look(later(start, 60_000), S * 61);
    let set = later(start, 120_000 + 30_000);
    assert_ne!(watch.look(set, S * 121), ClockIs::Even);
}

#[test]
fn a_clock_that_begins_in_1970_or_a_year_ahead_starts_nothing_when_it_is_put_right() {
    let zone = dubai();
    let right = at(&zone, "2026-12-21T07:00");
    let mut living = Living::turned_on(DAILY_AT_8, zone.clone(), "2026-12-20T09:00");
    let kept = living.table.clone();
    for wrong in [Timestamp(20_000), later(right, 365 * DAY)] {
        let mut watch = ClockWatch::new(CLOCK_SETTLES);
        // Ten looks in the forty seconds before it asks for the time.
        for look in 0..10 {
            let ran = S * 4 * look;
            let now = later(wrong, i64::from(look) * 4_000);
            assert_ne!(watch.look(now, ran), ClockIs::Even);
        }
        let ClockIs::Settling { look_again } = watch.look(right, S * 41) else {
            panic!("a clock that was just put right settles first");
        };
        let now = later(right, 60_000);
        assert_eq!(watch.look(now, S * 41 + look_again), ClockIs::Even);
        living.now = now;
        assert!(!living.follow(), "the plan is what it was");
        assert_eq!(living.table, kept);
        assert_eq!(living.next(), Some(at(&zone, "2026-12-21T08:00")));
    }
}

#[test]
fn a_clock_that_stays_a_year_ahead_starts_one_run_and_no_year_is_lost_afterwards() {
    for (start, next) in [
        (DAILY_AT_8, "2026-12-22T08:00"),
        (StartTime::EveryMinutes { minutes: 10 }, "2026-12-21T09:10"),
    ] {
        let mut living = Living::turned_on(start, dubai(), "2026-12-21T09:00");
        // Nobody put it right for so long that it was believed.
        living.wake_at("2027-12-21T09:05");
        assert_eq!(living.ran.len(), 1, "one run, and not a year of them");
        let used = living.ran.clone();
        // Then it is right again. Its real times were not used up.
        living.wake_at("2026-12-21T09:05");
        assert_eq!(living.ran, used);
        assert_eq!(living.next(), Some(at(&dubai(), next)), "{start:?}");
        living.live_until("2026-12-22T08:00");
        assert!(living.ran.contains(&at(&dubai(), next)));
    }
}

#[test]
fn a_workflow_turned_on_while_the_clock_was_wrong_is_counted_from_now() {
    let zone = dubai();
    let now = at(&zone, "2026-12-21T09:05");
    for since in [Timestamp(20_000), later(now, 365 * DAY)] {
        for (start, next) in [
            (DAILY_AT_8, "2026-12-22T08:00"),
            (StartTime::EveryMinutes { minutes: 10 }, "2026-12-21T09:15"),
            (
                StartTime::Once {
                    delay_ms: 3_600_000,
                },
                "2026-12-21T10:05",
            ),
        ] {
            let mut table = Timetable::default();
            table.follow(SetTime { start, since }, &zone, now, &HeldTimes::default());
            assert_eq!(table.due(now), None);
            assert_eq!(
                table.next_start(now),
                Some(NextStart::At(at(&zone, next))),
                "{start:?}"
            );
        }
    }
    // Planned while it was ahead, and put right before the first time came.
    let start = StartTime::Once {
        delay_ms: 3_600_000,
    };
    let mut living = Living::turned_on(start, zone.clone(), "2027-12-21T09:05");
    living.now = now;
    assert!(living.follow());
    assert_eq!(living.next(), Some(at(&zone, "2026-12-21T10:05")));
}

// ---------------------------------------------------------------------------
// All of them
// ---------------------------------------------------------------------------

#[test]
fn what_was_due_first_comes_first_and_the_next_look_is_at_the_next_time() {
    let zone = dubai();
    let since = at(&zone, "2026-12-21T12:30");
    let on = |start| SetTime { start, since };
    let hour = |hour| StartTime::Daily { hour, minute: 0 };
    let mut tables: Vec<(WorkflowId, Timetable)> = [
        ("b", hour(8)),
        ("late", hour(12)),
        ("a", hour(8)),
        ("first", hour(7)),
        ("later", hour(11)),
    ]
    .into_iter()
    .map(|(id, start)| {
        let mut table = Timetable::default();
        table.follow(on(start), &zone, since, &HeldTimes::default());
        (WorkflowId::from(id), table)
    })
    .collect();
    let now = at(&zone, "2026-12-22T08:00");
    for (_, table) in &mut tables {
        let on = table.on().expect("it has a plan");
        table.follow(on, &zone, now, &HeldTimes::default());
    }
    tables.push((WorkflowId::from("off"), Timetable::default()));
    let look = look(tables.iter().map(|(id, table)| (id, table)), now);
    let due: Vec<&str> = look.due.iter().map(|(id, _)| id.as_str()).collect();
    // The two that are due at the same moment are both there.
    assert_eq!(due, ["first", "a", "b"]);
    assert_eq!(look.next, Some(at(&zone, "2026-12-22T11:00")));
}

#[test]
fn however_the_clock_jumps_a_time_is_never_due_twice_nor_two_at_once() {
    let starts = [
        DAILY_AT_8,
        WEEKDAYS_AT_8,
        StartTime::Weekly {
            weekday: StartDay::Sunday,
            hour: 2,
            minute: 30,
        },
        StartTime::EveryHours { hours: 5 },
        StartTime::EveryMinutes { minutes: 7 },
        StartTime::EveryFor {
            every_ms: 420_000,
            window_ms: 86_400_000,
        },
    ];
    let mut seed: u64 = 7;
    let mut random = |below: i64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i64::try_from(seed >> 33).expect("31 bits") % below
    };
    for start in starts {
        let mut living = Living::turned_on(start, new_york(), "2026-10-20T12:00");
        let since = living.now;
        for _ in 0..500 {
            // Mostly on, sometimes back a little.
            let by = if random(10) == 0 {
                -random(3 * HOUR)
            } else {
                random(40 * HOUR)
            };
            living.now = later(living.now, by).max(since);
            living.follow();
            if let Some(due) = living.table.due(living.now) {
                assert!(due > since && due <= living.now);
                assert!(!living.ran.contains(&due), "{start:?} twice for {due:?}");
                living.look();
                assert_eq!(living.table.due(living.now), None, "one at a time");
            }
        }
        assert_ne!(living.ran.len(), 0);
    }
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

#[test]
fn the_next_start_is_said_with_its_day() {
    let zone = dubai();
    let now = at(&zone, "2026-12-26T09:00");
    let next = |clock| NextStart::At(at(&zone, clock)).words(&zone, now);
    assert_eq!(
        next("2026-12-28T08:00"),
        "Next: Monday 28 December at 8:00."
    );
    assert_eq!(
        next("2027-01-01T18:05"),
        "Next: Friday 1 January 2027 at 18:05."
    );
    let due = |clock| NextStart::Due(at(&zone, clock)).words(&zone, now);
    assert_eq!(due("2026-12-26T08:00"), "Due at 8:00. Starts in a moment.");
    assert_eq!(
        due("2026-12-25T08:00"),
        "Due on Friday 25 December at 8:00. Starts in a moment."
    );
    assert_eq!(
        NextStart::Over.words(&zone, now),
        "Its last time has passed. To have it start again, choose another time."
    );
    assert_eq!(
        NextStart::Passed.words(&zone, now),
        "The date it was to start on had already passed. Choose another one."
    );
}

#[test]
fn a_run_says_when_it_started_and_when_it_was_due() {
    let zone = dubai();
    let words =
        |due, started: Timestamp| started_by_itself_words(at(&zone, due), None, started, &zone);
    let due = "2026-12-28T08:00";
    // The same minute on the clock needs no second time, a few seconds later too.
    let on_time = at(&zone, due);
    for late_by in [0, 1, 59_999] {
        let started = Timestamp(on_time.0 + late_by);
        assert_eq!(
            words(due, started),
            "Started by itself at 8:00.",
            "{late_by}"
        );
    }
    // Any later, and it says when it was. For a few minutes Sovra knows no reason.
    assert_eq!(
        words(due, Timestamp(on_time.0 + 60_000)),
        "Started by itself at 8:01. It was due at 8:00."
    );
    assert_eq!(
        words("2026-12-28T05:48", at(&zone, "2026-12-28T05:50")),
        "Started by itself at 5:50. It was due at 5:48."
    );
    assert_eq!(
        words(due, at(&zone, "2026-12-28T08:05")),
        "Started by itself at 8:05. It was due at 8:00."
    );
    // Later than that there is a likely reason, and it is said as no more than that.
    assert_eq!(
        words(due, at(&zone, "2026-12-28T08:06")),
        "Started by itself at 8:06. It was due at 8:00. Most likely Sovra was closed or the \
         computer was asleep then."
    );
    assert_eq!(
        words(due, at(&zone, "2026-12-28T20:00")),
        "Started by itself at 20:00. It was due at 8:00. Most likely Sovra was closed or the \
         computer was asleep then."
    );
    // The clock was set back meanwhile: it says what the clock said.
    assert_eq!(
        words(due, at(&zone, "2026-12-28T07:59")),
        "Started by itself at 7:59. It was due at 8:00."
    );
}

#[test]
fn a_run_names_the_day_it_was_due_when_that_was_another() {
    let zone = dubai();
    let words =
        |due, started| started_by_itself_words(at(&zone, due), None, at(&zone, started), &zone);
    assert_eq!(
        words("2026-12-28T23:59", "2026-12-29T00:01"),
        "Started by itself at 0:01. It was due on Monday 28 December at 23:59."
    );
    assert_eq!(
        words("2026-12-31T23:58", "2027-01-01T00:02"),
        "Started by itself at 0:02. It was due on Thursday 31 December 2026 at 23:58."
    );
    assert_eq!(
        words("2026-12-28T08:00", "2027-01-02T10:12"),
        "Started by itself at 10:12. It was due on Monday 28 December 2026 at 8:00. Most likely \
         Sovra was closed or the computer was asleep then."
    );
    // The same time on another day is not the same minute.
    assert_eq!(
        words("2026-12-28T08:00", "2026-12-29T08:00"),
        "Started by itself at 8:00. It was due on Monday 28 December at 8:00. Most likely Sovra \
         was closed or the computer was asleep then."
    );
}

#[test]
fn every_reason_for_no_start_is_a_plain_sentence() {
    let zone = dubai();
    let now = at(&zone, "2026-12-29T09:00");
    let due_at = at(&zone, "2026-12-28T08:00");
    let since = at(&zone, "2026-12-21T08:00");
    let words = |why| NotStarted { due_at, why }.words(&zone, now);
    assert_eq!(
        words(WhyNotStarted::StillGoing),
        "Did not start on Monday 28 December at 8:00. The run before it was still going, so \
         this one was skipped."
    );
    assert_eq!(
        words(WhyNotStarted::Missed {
            since: due_at,
            held: None
        }),
        "Did not start on Monday 28 December at 8:00. Most likely Sovra was closed or the \
         computer was asleep then. Missed times are made up for by one run."
    );
    assert_eq!(
        words(WhyNotStarted::Missed { since, held: None }),
        "Did not start on Monday 28 December at 8:00. Most likely Sovra was closed or the \
         computer was asleep, at this time and at every one since Monday 21 December at 8:00. \
         Missed times are made up for by one run."
    );
    assert_eq!(
        words(WhyNotStarted::MissedAndOver {
            since: due_at,
            held: None
        }),
        "Did not start on Monday 28 December at 8:00. Most likely Sovra was closed or the \
         computer was asleep then. The time it was to repeat for is over, so nothing makes up \
         for it."
    );
    for (why, said) in [
        (
            WhyNotStarted::EverythingStopped,
            "Every workflow was stopped then.",
        ),
        (
            WhyNotStarted::DailyLimit,
            "The workflow had reached its limit on runs for that day.",
        ),
        (
            WhyNotStarted::QueueFull,
            "Too many runs of the workflow were already waiting their turn.",
        ),
        (
            WhyNotStarted::TurnedOff,
            "The workflow was switched off just before.",
        ),
        (
            WhyNotStarted::CouldNot,
            "Sovra could not start it. Run it by hand to see why.",
        ),
        (
            WhyNotStarted::NoVersion,
            "Sovra could not find the version of the workflow that was switched on. \
             Switch it on again.",
        ),
    ] {
        assert_eq!(NotStarted { due_at, why }.why_words(&zone, now), said);
    }
}

#[test]
fn a_time_that_came_while_sovra_was_locked_or_nobody_was_signed_in_says_so() {
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    let zone = dubai();
    let held = |from: &str, until: &str, why| {
        let mut held = HeldTimes::default();
        held.note(at(&zone, from), at(&zone, until), why);
        held
    };
    living.held = held("2026-12-20T20:00", "2026-12-23T19:59", WhyWaiting::Locked);
    let last = at(&zone, "2026-12-23T08:00");
    let started = at(&zone, "2026-12-23T20:00");
    let words =
        |held: &HeldTimes| started_by_itself_words(last, held.at_time(last), started, &zone);
    assert_eq!(
        words(&living.held),
        "Started by itself at 20:00. It was due at 8:00. Sovra was locked then."
    );
    let nobody = held(
        "2026-12-23T07:00",
        "2026-12-23T19:59",
        WhyWaiting::SignedOut,
    );
    assert_eq!(
        words(&nobody),
        "Started by itself at 20:00. It was due at 8:00. Nobody was signed in to Sovra then."
    );
    // It was opened after the time had passed, and was locked from then on.
    let opened_later = held("2026-12-23T09:00", "2026-12-23T19:59", WhyWaiting::Locked);
    assert_eq!(
        words(&opened_later),
        "Started by itself at 20:00. It was due at 8:00. Most likely Sovra was closed or the \
         computer was asleep then."
    );
    // While it starts and moves its data nothing is kept waiting for long.
    let moving = held(
        "2026-12-23T07:00",
        "2026-12-23T19:59",
        WhyWaiting::MovingData,
    );
    assert_eq!(moving.at_time(last), None);

    living.wake_at("2026-12-23T20:00");
    let missed = living.table.not_started()[0];
    assert_eq!(
        missed.why_words(&zone, started),
        "Sovra was locked, at this time and at every one since Monday 21 December at 8:00. \
         Missed times are made up for by one run."
    );
    // It is saved with the time, and read again.
    let row = living.table.row(&WorkflowId::from("w1")).expect("a row");
    assert_eq!(
        Timetable::from_json(&row.record_json).not_started(),
        [missed]
    );
}

#[test]
fn of_several_missed_times_only_what_was_so_at_each_is_said_for_certain() {
    let zone = dubai();
    let mut living = Living::turned_on(DAILY_AT_8, dubai(), "2026-12-21T07:00");
    living.held.note(
        at(&zone, "2026-12-22T07:00"),
        at(&zone, "2026-12-23T19:59"),
        WhyWaiting::Locked,
    );
    living.wake_at("2026-12-23T20:00");
    assert_eq!(
        living.table.not_started()[0].why_words(&zone, living.now),
        "Most likely Sovra was closed or locked, nobody was signed in, or the computer was \
         asleep, at this time and at every one since Monday 21 December at 8:00. Missed times \
         are made up for by one run."
    );
}

#[test]
fn only_so_many_times_it_had_to_wait_are_remembered() {
    let mut held = HeldTimes::default();
    for n in 0..1_000 {
        held.note(Timestamp(n * 10), Timestamp(n * 10 + 5), WhyWaiting::Locked);
    }
    assert_eq!(held.at_time(Timestamp(3)), None);
    assert_eq!(held.at_time(Timestamp(9_993)), Some(HeldUp::Locked));
    assert_eq!(held.0.len(), MAX_HELD_TIMES);
}

#[test]
fn what_an_older_sovra_saved_of_a_missed_time_is_read() {
    let old = r#"{"revision":3,"not_started":[{"due_at":5,"why":{"missed":{"since":5}}}]}"#;
    let table = Timetable::from_json(old);
    let why = WhyNotStarted::Missed {
        since: Timestamp(5),
        held: None,
    };
    let due_at = Timestamp(5);
    assert_eq!(table.not_started(), [NotStarted { due_at, why }]);
}
