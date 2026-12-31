//! Workflows that start at a set time, through the runtime's `Client`, with
//! the real desk and a clock the tests move by hand.
//!
//! The desk writes down when a workflow was turned on by the computer's own
//! clock, so the test's clock is that one, moved on by as much as a test
//! says. No test waits for a time to come. That nothing started is shown by
//! something that comes later and does.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use sovra_core::artifacts::Artifact;
use sovra_core::workflow_desk::{DESK_RECORD, DeskRecord};
use sovra_core::workflow_runs::SetTimeRow;
use sovra_core::workflows::{
    NextStart, RunEvent, StartTime, TIMETABLE_RECORD, TriggerEventId, When, WhyNotStarted,
};
use sovra_core::{LocalZone, Timestamp};

use super::*;
use crate::workflows::support::CrashPoint;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
pub(super) const DAY: i64 = 24 * HOUR;

/// The computer's clock moved on by hand, and a time zone that can change.
#[derive(Clone)]
pub(super) struct Hands {
    on_by: Arc<AtomicI64>,
    zone: Arc<Mutex<LocalZone>>,
}

impl Hands {
    fn new() -> Self {
        Self {
            on_by: Arc::default(),
            zone: Arc::new(Mutex::new(LocalZone::fixed_offset(240))),
        }
    }

    fn clock(&self) -> WorkflowClock {
        let (now, zone) = (self.clone(), self.clone());
        WorkflowClock::new(
            move || now.now(),
            |at| Timestamp(at.0 - at.0.rem_euclid(DAY)),
        )
        .in_zone(move || zone.zone())
    }

    fn zone(&self) -> LocalZone {
        self.zone
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn now(&self) -> Timestamp {
        let since_1970 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the computer's clock is set");
        let own = i64::try_from(since_1970.as_millis()).expect("a time of this age");
        Timestamp(own + self.on_by.load(Ordering::SeqCst))
    }

    /// Sets the clock to `to`, as sleeping until then would.
    pub(super) fn set(&self, to: Timestamp) {
        self.on_by.fetch_add(to.0 - self.now().0, Ordering::SeqCst);
    }

    /// What a clock on the wall says at `at`.
    fn clock_says(&self, at: Timestamp) -> String {
        let words = NextStart::At(at).words(&self.zone(), self.now());
        let (_, time) = words.rsplit_once(" at ").expect("it names a time");
        time.trim_end_matches('.').to_owned()
    }

    fn travel(&self, to: LocalZone) {
        *self.zone.lock().unwrap_or_else(PoisonError::into_inner) = to;
    }
}

/// A computer whose workflows outlive a restart, and the hands of its clock.
pub(super) fn computer() -> (Computer, Hands) {
    let hands = Hands::new();
    let computer = Computer {
        clock: Some(hands.clock()),
        settings: DriverSettings {
            clock_settles: Duration::from_millis(10),
            between_starts: Duration::from_millis(1),
            ..settings()
        },
        ..Computer::that_keeps_workflows()
    };
    (computer, hands)
}

/// Every day at 8:00.
pub(super) const AT_8: StartTime = StartTime::Daily { hour: 8, minute: 0 };

impl Screen {
    /// A workflow with these steps that is on and starts at `start`. A day
    /// passes in a moment here, so a run that is just ending is waited for
    /// and does not have the next one skipped.
    pub(super) fn timed(
        &mut self,
        title: &str,
        start: StartTime,
        steps: Vec<Step>,
    ) -> Box<WorkflowView> {
        let limits = Limits {
            overlap: Overlap::Queue,
            ..Limits::starter()
        };
        self.timed_within(title, start, steps, limits)
    }

    fn timed_within(
        &mut self,
        title: &str,
        start: StartTime,
        steps: Vec<Step>,
        limits: Limits,
    ) -> Box<WorkflowView> {
        let made = self.build(title, steps);
        let when = When::AtATime { cadence: start };
        let timed = self.change(
            &made.id,
            vec![Edit::SetWhen { when }, Edit::SetLimits { limits }],
        );
        self.put_to_use(&timed)
    }

    /// Waits until the screen shows something about when `id` starts.
    fn row<T>(&mut self, id: &WorkflowId, look: impl Fn(SetTimeRow) -> Option<T>) -> T {
        self.until("when the workflow starts", |screen| {
            screen.runs.set_times.get(id).copied().and_then(&look)
        })
    }

    /// The next time `id` starts, once it is after `after`.
    pub(super) fn next_after(&mut self, id: &WorkflowId, after: Timestamp) -> Timestamp {
        self.row(id, |row| match row.next {
            NextStart::At(at) if at > after => Some(at),
            NextStart::At(_) | NextStart::Due(_) | NextStart::Over | NextStart::Passed => None,
        })
    }

    /// The first time `id` starts.
    pub(super) fn first(&mut self, id: &WorkflowId) -> Timestamp {
        self.next_after(id, Timestamp(0))
    }

    /// The starts of `id` that did not happen, as the list of its runs has
    /// them once there are `count`.
    pub(super) fn did_not_start(
        &mut self,
        id: &WorkflowId,
        count: usize,
    ) -> Vec<(Timestamp, String)> {
        self.send(WorkflowCommand::ListRuns {
            workflow: id.clone(),
        });
        self.until("the starts that did not happen", |screen| {
            screen
                .runs
                .listed
                .as_ref()
                .filter(|listed| listed.workflow == *id && listed.not_run.len() == count)
                .map(|listed| {
                    let rows = listed.not_run.iter();
                    rows.map(|row| (row.at, row.why.clone())).collect()
                })
        })
    }
}

/// The set times that started the runs of `id`, the earliest first. A run a
/// person started is not among them.
fn ran(computer: &Computer, id: &WorkflowId) -> Vec<Timestamp> {
    let mut ran: Vec<Timestamp> = computer
        .disk
        .listed(id)
        .into_iter()
        .filter_map(|run| match run.started_by {
            Some(StartedBy::AtATime { due_at, .. }) => {
                assert_eq!(run.trigger, TriggerEventId::at_a_time(due_at));
                Some(due_at)
            }
            Some(StartedBy::ByHand { .. }) | None => None,
        })
        .collect();
    ran.sort_unstable();
    ran
}

pub(super) fn wait_for_runs(computer: &Computer, id: &WorkflowId, due: &[Timestamp]) {
    wait_for("the runs of its times", || {
        ran(computer, id).len() >= due.len()
    });
    assert_eq!(ran(computer, id), due);
}

/// Says which files a computer keeps, whatever wrote them.
fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a place to wait")
        .block_on(work)
}

/// When a workflow starts next, as it is written down.
fn written_down(computer: &Computer, id: &WorkflowId) -> Option<String> {
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    block_on(saved.record(TIMETABLE_RECORD, id.as_str())).expect("the test's disk is read")
}

/// The same once something is written down: the screens are told first.
fn once_written_down(computer: &Computer, id: &WorkflowId) -> String {
    wait_for("its next time to be written down", || {
        written_down(computer, id).is_some()
    });
    written_down(computer, id).expect("it is written down")
}

// ---------------------------------------------------------------------------
// It starts by itself
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_starts_at_its_time_as_it_was_turned_on_and_moves_no_screen() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let other = screen.asking_workflow("What I am looking at");
    let on = screen.timed(
        "Morning note",
        AT_8,
        vec![say("first", "Hello"), ask("ask")],
    );
    let first = screen.first(&on.id);
    assert!(first > hands.now(), "never a time before it was turned on");
    assert!(first.0 - hands.now().0 <= DAY);
    assert_eq!(hands.clock_says(first), "8:00");

    // What is changed afterwards is not on, and is not what starts.
    screen.change(
        &on.id,
        vec![Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 1),
            step: say("later", "Not turned on"),
        }],
    );
    let watched = screen.started(&other, "press-1");
    screen.question(&watched);
    screen.send(WorkflowCommand::ListRuns {
        workflow: other.id.clone(),
    });

    hands.set(Timestamp(first.0 - 1_000));
    assert_eq!(ran(&computer, &on.id), []);
    hands.set(first);
    wait_for_runs(&computer, &on.id, &[first]);
    let run = computer
        .disk
        .listed(&on.id)
        .into_iter()
        .find(|run| !run.trial)
        .expect("it has its run");
    let question = screen.question(&run.run);
    assert_eq!(question.workflow, on.id);
    let ringing = "Your workflow \"Morning note\" needs you";
    screen.until("the bell to ring", |screen| {
        screen
            .bell
            .iter()
            .any(|item| item.title == ringing)
            .then_some(())
    });
    assert_eq!(computer.script.said(), ["Starting", "Hello"]);
    let started = computer.disk.events(&run.run);
    let Some(RunEvent::Started { definition, .. }) = started.first() else {
        panic!("a run starts with its start: {started:?}");
    };
    assert_eq!(*definition, on.hash);

    // The next one is the day after, and the screen still shows what the
    // person chose.
    assert_eq!(screen.next_after(&on.id, first).0, first.0 + DAY);
    let shown = screen.runs.watched.as_ref().expect("a run is watched");
    assert_eq!(shown.run, watched);
    let listed = screen.runs.listed.as_ref().expect("runs are listed");
    assert_eq!(listed.workflow, other.id);
    screen.close();
}

#[test]
fn two_that_are_due_at_the_same_moment_both_start() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let one = screen.timed("One", AT_8, vec![say("say", "One")]);
    let two = screen.timed("Two", AT_8, vec![say("say", "Two")]);
    let first = screen.first(&one.id);
    assert_eq!(screen.first(&two.id), first);
    hands.set(first);
    wait_for_runs(&computer, &one.id, &[first]);
    wait_for_runs(&computer, &two.id, &[first]);
    screen.close();
}

#[test]
fn a_clock_that_is_set_back_over_a_time_starts_no_second_run() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    hands.set(Timestamp(first.0 + MINUTE));
    wait_for_runs(&computer, &on.id, &[first]);
    screen.next_after(&on.id, first);

    hands.set(Timestamp(first.0 - HOUR));
    // Another that was turned on meanwhile is planned by the new time, so
    // the loop has seen it.
    let witness = screen.timed("Another", AT_8, vec![say("say", "Me too")]);
    screen.first(&witness.id);
    hands.set(Timestamp(first.0 + 2 * MINUTE));
    screen.next_after(&witness.id, first);
    let second = Timestamp(first.0 + DAY);
    hands.set(second);
    wait_for_runs(&computer, &on.id, &[first, second]);
    screen.close();
}

#[test]
fn another_time_zone_moves_the_next_start_to_its_own_clock() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    hands.travel(LocalZone::fixed_offset(60));
    let there = screen.row(&on.id, |row| match row.next {
        NextStart::At(at) if at != first => Some(at),
        NextStart::At(_) | NextStart::Due(_) | NextStart::Over | NextStart::Passed => None,
    });
    assert_eq!(hands.clock_says(there), "8:00");
    hands.set(there);
    wait_for_runs(&computer, &on.id, &[there]);
    screen.close();
}

// ---------------------------------------------------------------------------
// What was missed, and a Sovra that is killed
// ---------------------------------------------------------------------------

#[test]
fn a_computer_that_slept_over_three_times_makes_up_for_them_once() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    let last = Timestamp(first.0 + 2 * DAY);
    hands.set(Timestamp(last.0 + 4 * HOUR));
    wait_for_runs(&computer, &on.id, &[last]);
    assert_eq!(screen.next_after(&on.id, last).0, last.0 + DAY);
    let missed = screen.did_not_start(&on.id, 1);
    let [(at, why)] = missed.as_slice() else {
        panic!("one row for what was missed: {missed:?}");
    };
    assert_eq!(at.0, first.0 + DAY);
    assert!(
        why.starts_with(
            "Most likely Sovra was closed or the computer was asleep, at this time and at every"
        ) && why.ends_with("Missed times are made up for by one run."),
        "{why}"
    );
    let listed = screen.runs.listed.as_ref().expect("its runs are listed");
    let late = listed.runs.first().expect("it ran");
    let words = late
        .started_by
        .as_ref()
        .zip(late.started_at)
        .map(|(by, at)| by.words_at(at, &hands.zone()))
        .expect("it says what started it");
    assert_eq!(
        words,
        "Started by itself at 12:00. It was due at 8:00. Most likely Sovra was closed or the \
         computer was asleep then."
    );
    screen.close();
}

/// The computer goes to sleep while a workflow is being started, and wakes a
/// day later. That run did not make up for the day it slept through.
#[test]
fn a_time_that_passes_while_the_one_before_is_being_started_has_its_own_run() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    computer.disk.hold_the_next_start();
    hands.set(first);
    wait_for("the start to be under way", || computer.disk.is_holding());
    let second = Timestamp(first.0 + DAY);
    hands.set(Timestamp(second.0 + HOUR));
    computer.disk.let_go();
    wait_for_runs(&computer, &on.id, &[first, second]);
    screen.next_after(&on.id, second);
    assert_eq!(screen.did_not_start(&on.id, 0), []);
    screen.close();
}

/// Nothing had been saved of the run. The time was, so it is the same one
/// that starts after a restart, two hours later.
#[test]
fn killed_before_the_start_is_saved_it_starts_after_the_restart() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    computer.disk.break_starts(true);
    hands.set(first);
    screen.row(&on.id, |row| {
        (row.next == NextStart::Due(first)).then_some(())
    });
    screen.close();
    assert_eq!(ran(&computer, &on.id), []);

    computer.disk.break_starts(false);
    hands.set(Timestamp(first.0 + 2 * HOUR));
    let mut screen = computer.start();
    wait_for_runs(&computer, &on.id, &[first]);
    assert_eq!(screen.next_after(&on.id, first).0, first.0 + DAY);
    assert_eq!(screen.did_not_start(&on.id, 0), []);
    screen.close();
}

/// Killed at the very moment the run was saved: nobody heard that it was, and
/// the timetable still has its time to come.
#[test]
fn killed_as_the_start_is_saved_it_does_not_start_again() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    screen.close();

    let life = Life::until(CrashPoint::AfterWrite(1));
    let store: Arc<dyn WorkflowStore> = Arc::new(Store::on(&computer.disk, &life));
    let screen = computer.start_with(WorkflowStoreTaker::ready(store));
    hands.set(first);
    wait_for("the kill", || life.is_dead());
    assert_eq!(ran(&computer, &on.id), [first]);
    assert_eq!(computer.script.said(), [] as [String; 0]);
    screen.close();

    let mut screen = computer.start();
    assert_eq!(screen.next_after(&on.id, first).0, first.0 + DAY);
    let second = Timestamp(first.0 + DAY);
    hands.set(second);
    wait_for_runs(&computer, &on.id, &[first, second]);
    wait_for("both to say it", || computer.script.said().len() == 2);
    screen.close();
}

/// The run was over before Sovra was killed, and only the timetable's own
/// note of it was not saved. It counts against the limit of the day, which is
/// no reason to say that it did not start.
#[test]
fn a_run_that_is_not_noted_yet_is_not_said_to_be_missing() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let once_a_day = Limits {
        runs_per_day: 1,
        ..Limits::starter()
    };
    let steps = vec![say("say", "Hello")];
    let on = screen.timed_within("Morning note", AT_8, steps, once_a_day);
    let first = screen.first(&on.id);
    let before = once_written_down(&computer, &on.id);
    hands.set(first);
    wait_for_runs(&computer, &on.id, &[first]);
    screen.next_after(&on.id, first);
    screen.quiet();
    screen.close();

    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    let now = once_written_down(&computer, &on.id);
    let revision = |json: &str| {
        let read: serde_json::Value = serde_json::from_str(json).expect("it is JSON");
        read["revision"].as_u64().expect("it counts its saves")
    };
    let mut older: serde_json::Value = serde_json::from_str(&before).expect("it is JSON");
    older["revision"] = (revision(&now) + 1).into();
    block_on(saved.save_record(
        &sovra_core::records::RecordRow {
            kind: TIMETABLE_RECORD.to_owned(),
            id: on.id.as_str().to_owned(),
            revision: revision(&now) + 1,
            sort: String::new(),
            summary_json: String::new(),
            record_json: older.to_string(),
        },
        revision(&now),
    ))
    .expect("the test's disk is written");

    let mut screen = computer.start();
    screen.next_after(&on.id, first);
    assert_eq!(screen.did_not_start(&on.id, 0), []);
    assert_eq!(ran(&computer, &on.id), [first]);
    screen.close();
}

/// A computer without a battery for its clock starts in 1970, until it has
/// asked for the time.
#[test]
fn a_clock_that_is_not_set_uses_up_no_time() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    let before = once_written_down(&computer, &on.id);
    screen.close();

    hands.set(Timestamp(DAY));
    let mut screen = computer.start();
    // A person's own run does not go by the clock.
    let by_hand = screen.build("By hand", vec![say("say", "By hand")]);
    let by_hand = screen.put_to_use(&by_hand);
    let run = screen.started(&by_hand, "press-1");
    screen.ended(&run);
    assert_eq!(once_written_down(&computer, &on.id), before);
    assert_eq!(ran(&computer, &on.id), []);

    hands.set(Timestamp(first.0 + HOUR));
    wait_for_runs(&computer, &on.id, &[first]);
    screen.next_after(&on.id, first);
    screen.close();
}

/// When Sovra opens, the clock is watched for a minute before anything starts
/// by it. The workflow says so, and a person's **Run** does not wait.
#[test]
fn while_the_clock_settles_only_what_starts_by_itself_is_held_back() {
    let (mut computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    screen.close();

    computer.settings.clock_settles = Duration::from_secs(3_600);
    hands.set(Timestamp(first.0 + HOUR));
    let mut screen = computer.start();
    screen.row(&on.id, |row| {
        (row.next == NextStart::Due(first)).then_some(())
    });
    screen.run(&on.id, on.hash, "press-1", true);
    let StartAnswer::Started { run } = screen.start_answer() else {
        panic!("a person's run starts");
    };
    screen.ended(&run);
    assert_eq!(ran(&computer, &on.id), []);
    screen.close();

    computer.settings.clock_settles = Duration::from_millis(10);
    let screen = computer.start();
    wait_for_runs(&computer, &on.id, &[first]);
    screen.close();
}

// ---------------------------------------------------------------------------
// What stands in the way
// ---------------------------------------------------------------------------

#[test]
fn turned_off_a_moment_before_its_time_it_does_not_start() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let off = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let stays = screen.timed("Another", AT_8, vec![say("say", "Me too")]);
    let first = screen.first(&off.id);
    hands.set(Timestamp(first.0 - 500));
    screen.desk(DeskCommand::TurnOff {
        id: off.id.clone(),
        by: PersonAt::ThisComputer,
    });
    hands.set(first);
    wait_for_runs(&computer, &stays.id, &[first]);
    screen.until("it to leave the list", |screen| {
        (!screen.runs.set_times.contains_key(&off.id)).then_some(())
    });

    // Turned on again a day and an hour later, it starts from then on, and
    // makes up for nothing.
    let later = Timestamp(first.0 + DAY + HOUR);
    hands.set(later);
    wait_for_runs(&computer, &stays.id, &[first, Timestamp(first.0 + DAY)]);
    assert_eq!(ran(&computer, &off.id), []);
    screen.close();
}

/// Everything is stopped, over two times and a restart. Each is written down
/// with why, and once workflows may run again the next one starts.
#[test]
fn a_time_that_comes_while_everything_is_stopped_is_written_down_and_not_lost() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    screen.send(WorkflowCommand::StopEverything {
        by: PersonAt::ThisComputer,
    });
    screen.until("everything to be stopped", |screen| {
        screen.runs.standing.everything_stopped.as_ref().map(|_| ())
    });
    hands.set(first);
    let second = screen.next_after(&on.id, first);
    let row = screen.row(&on.id, |row| row.not_started);
    assert_eq!(
        (row.due_at, row.why),
        (first, WhyNotStarted::EverythingStopped)
    );
    screen.close();

    let mut screen = computer.start();
    hands.set(second);
    let third = screen.next_after(&on.id, second);
    let why = "Every workflow was stopped then.".to_owned();
    assert_eq!(
        screen.did_not_start(&on.id, 2),
        [(second, why.clone()), (first, why)]
    );
    screen.until("the stop to be shown", |screen| {
        screen.runs.standing.everything_stopped.as_ref().map(|_| ())
    });
    screen.let_run_again();
    screen.until("workflows to run again", |screen| {
        screen
            .runs
            .standing
            .everything_stopped
            .is_none()
            .then_some(())
    });
    hands.set(third);
    wait_for_runs(&computer, &on.id, &[third]);
    // The two are still on the list, and are no news any more.
    screen.next_after(&on.id, third);
    screen.row(&on.id, |row| row.not_started.is_none().then_some(()));
    assert_eq!(screen.did_not_start(&on.id, 2).len(), 2);
    screen.close();
}

#[test]
fn a_run_that_is_still_going_and_the_limit_of_the_day_are_said_as_the_reason() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    // Its question is open for ten minutes.
    let often = StartTime::EveryMinutes { minutes: 5 };
    let going = screen.timed_within("Asks", often, vec![ask("ask")], Limits::starter());
    let once_a_day = Limits {
        runs_per_day: 1,
        ..Limits::starter()
    };
    let steps = vec![say("say", "Hello")];
    let limited = screen.timed_within("Once a day", often, steps, once_a_day);

    let first = screen.first(&going.id);
    let other = screen.first(&limited.id);
    hands.set(other);
    wait_for_runs(&computer, &going.id, &[first]);
    wait_for_runs(&computer, &limited.id, &[other]);
    let second = screen.next_after(&going.id, first);
    let next = screen.next_after(&limited.id, other);
    // The day the limit counts is a day in UTC on this clock.
    let same_day = next.0.div_euclid(DAY) == other.0.div_euclid(DAY);
    hands.set(next);
    screen.next_after(&going.id, second);
    assert_eq!(
        screen.did_not_start(&going.id, 1),
        [(
            second,
            "The run before it was still going, so this one was skipped.".to_owned()
        )]
    );
    screen.next_after(&limited.id, next);
    if same_day {
        assert_eq!(
            screen.did_not_start(&limited.id, 1),
            [(
                next,
                "The workflow had reached its limit on runs for that day.".to_owned()
            )]
        );
    }
    screen.close();
}

/// While nothing can be written down nothing starts by the clock either: a
/// start that is not written down first could start twice.
#[test]
fn a_time_that_cannot_be_written_down_starts_once_it_can() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    once_written_down(&computer, &on.id);
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    let saved = Arc::clone(saved);
    // Three times pass while the computer sleeps, so there is something to
    // write down before the last of them starts.
    let last = Timestamp(first.0 + 2 * DAY);
    saved.break_writes(true);
    hands.set(last);
    screen.row(&on.id, |row| {
        (row.next == NextStart::Due(last)).then_some(())
    });
    let by_hand = screen.build_unsaved();
    assert!(!by_hand, "nothing can be written down");
    // The second try to write it down comes after all that the first led to.
    wait_for("two tries to write it down", || {
        saved.refused(TIMETABLE_RECORD) >= 2
    });
    assert_eq!(ran(&computer, &on.id), []);
    saved.break_writes(false);
    wait_for_runs(&computer, &on.id, &[last]);
    screen.next_after(&on.id, last);
    screen.close();
}

impl Screen {
    /// Tries to make a workflow, and says whether that was saved.
    fn build_unsaved(&mut self) -> bool {
        let made = self.desk(DeskCommand::CreateDraft {
            request_id: 2,
            title: "One more".into(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        });
        matches!(made, DeskEvent::Created { .. })
    }
}

/// A person deletes the workflow. Its times go with it.
#[test]
fn nothing_is_kept_of_the_times_of_a_workflow_that_was_deleted() {
    let (computer, _) = computer();
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    screen.first(&on.id);
    assert!(once_written_down(&computer, &on.id).contains("plan"));
    let by = PersonAt::ThisComputer;
    screen.desk(DeskCommand::TurnOff {
        id: on.id.clone(),
        by: by.clone(),
    });
    screen.until("it to leave the list", |screen| {
        (!screen.runs.set_times.contains_key(&on.id)).then_some(())
    });
    assert!(written_down(&computer, &on.id).is_some_and(|json| json.contains("plan")));
    screen.desk(DeskCommand::Delete {
        id: on.id.clone(),
        by,
    });
    wait_for("its times to go", || {
        written_down(&computer, &on.id).is_some_and(|json| !json.contains("plan"))
    });
    screen.close();
}

// ---------------------------------------------------------------------------
// Many at once
// ---------------------------------------------------------------------------

/// Makes `more` copies of a workflow that is on, as if each had been made,
/// tried and turned on the same way, and gives back their names.
fn copies(computer: &Computer, of: &WorkflowId, more: usize) -> Vec<WorkflowId> {
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    block_on(async {
        let artifacts = saved.list_artifacts().await.expect("the test's disk");
        let mut original = None;
        for artifact in artifacts {
            if artifact.id == of.as_str() {
                original = Some(serde_json::to_string(&artifact).expect("it is JSON"));
            }
        }
        let original = original.expect("the workflow is saved");
        let record = saved.record(DESK_RECORD, of.as_str()).await;
        let record = record.expect("the test's disk").expect("it has a record");
        let mut made = Vec::with_capacity(more);
        for number in 0..more {
            let id = WorkflowId::from(format!("{of}-copy-{number:04}").as_str());
            let artifact: Artifact =
                serde_json::from_str(&original.replace(of.as_str(), id.as_str()))
                    .expect("the copy is an artifact");
            let definition: Definition =
                serde_json::from_str(&artifact.content).expect("the copy is a workflow");
            let mut desk = DeskRecord::from_json(&record).expect("the record is read");
            let in_use = desk.in_use.as_mut().expect("the original is on");
            in_use.hash = definition.hash();
            desk.tried = None;
            desk.revision = 1;
            saved.save_artifact(&artifact).await.expect("it is saved");
            let row = desk.row(&id).expect("the record is written");
            saved.save_record(&row, 0).await.expect("it is saved");
            made.push(id);
        }
        made
    })
}

/// How opening Sovra went with many workflows due.
struct Opened {
    /// From the start of the runtime to the list of workflows on the screen.
    first_screen: Duration,
    /// From the start of the runtime to the last of them having its run.
    last_started: Duration,
}

/// Opens Sovra two weeks after `on` and its copies were last looked at, and
/// waits until each has its one run.
fn open_after_two_weeks(computer: &Computer, all: &[WorkflowId], due: &[Timestamp]) -> Opened {
    let from = Instant::now();
    let mut screen = computer.start_with(WorkflowStoreTaker::ready(computer.store()));
    let DeskEvent::Listed { workflows, .. } = screen.desk(DeskCommand::List) else {
        panic!("the workflows are listed");
    };
    let first_screen = from.elapsed();
    assert_eq!(workflows.len(), all.len());
    screen.until("the last to be dealt with", |screen| {
        let rows = &screen.runs.set_times;
        let to_come = rows
            .values()
            .filter(|row| matches!(row.next, NextStart::At(_)))
            .count();
        (to_come == all.len()).then_some(())
    });
    let last_started = from.elapsed();
    for id in all {
        assert_eq!(ran(computer, id), due, "{id}");
    }
    screen.close();
    Opened {
        first_screen,
        last_started,
    }
}

fn many(computer: &Computer, hands: &Hands, count: usize) -> (Vec<WorkflowId>, Timestamp) {
    let mut screen = computer.start();
    let on = screen.timed("Morning note", AT_8, vec![say("say", "Hello")]);
    let first = screen.first(&on.id);
    screen.close();
    let mut all = copies(computer, &on.id, count - 1);
    all.push(on.id);
    hands.set(Timestamp(first.0 + 14 * DAY + HOUR));
    (all, Timestamp(first.0 + 14 * DAY))
}

/// Two weeks closed, and 500 are due. They start a few at a time, each once.
#[test]
fn five_hundred_that_are_due_when_sovra_opens_start_a_few_at_a_time() {
    let (computer, hands) = computer();
    let (all, last) = many(&computer, &hands, 500);
    let opened = open_after_two_weeks(&computer, &all, &[last]);
    // It pauses after every four.
    let pauses =
        u32::try_from(all.len() / computer.settings.starts_at_once - 1).expect("a small number");
    assert!(opened.last_started >= computer.settings.between_starts * pauses);
    let started: Vec<Timestamp> = all
        .iter()
        .flat_map(|id| computer.disk.listed(id))
        .filter(|run| !run.trial)
        .map(|run| run.started_at)
        .collect();
    assert_eq!(started.len(), 500);
}

/// The same with the pauses of a running Sovra, for the numbers in
/// `docs/workflow-internals.md`. The minute in which the clock settles is not
/// in them.
#[test]
#[ignore = "a measurement of some minutes: run it by name"]
fn opening_sovra_with_many_due_is_measured() {
    let (mut computer, hands) = computer();
    let (all, last) = many(&computer, &hands, 500);
    computer.settings = DriverSettings {
        clock_settles: computer.settings.clock_settles,
        ..DriverSettings::default()
    };
    let opened = open_after_two_weeks(&computer, &all, &[last]);
    println!(
        "500 due: the first screen after {:?}, the last started after {:?}",
        opened.first_screen, opened.last_started
    );
    let from = Instant::now();
    let mut screen = computer.start_with(WorkflowStoreTaker::ready(computer.store()));
    screen.desk(DeskCommand::List);
    println!("none due: the first screen after {:?}", from.elapsed());
    screen.close();
}
