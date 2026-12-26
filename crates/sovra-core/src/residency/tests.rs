use super::*;
use crate::code::console::ConsoleScreen;
use crate::code::goal::GoalState;
use crate::code::{CallKind, CodeCall, CodeSessionSummary};
use crate::group::DeviceId;
use crate::remote_control::RemoteState;
use crate::training::TrainingEvent;
use crate::training::tune::{DownloadStatus, ModelDownload, ModelKey, TuneRunState};
use crate::workflow_runs::{EverythingStopped, RunsStanding, SetTimeRow};
use crate::workflows::{NextStart, RunId, Who, WorkflowId};

fn session(id: &str) -> CodeSessionSummary {
    serde_json::from_value(serde_json::json!({
        "id": id, "title": "Session", "folder": "/tmp/app", "mode": "Manual", "archived": false,
    }))
    .unwrap()
}

fn loaded(ids: &[&str]) -> Tracker {
    let mut tracker = Tracker::default();
    assert_eq!(
        tracker.observe(&Event::Code(CodeEvent::Loaded {
            sessions: ids.iter().map(|id| session(id)).collect(),
            sandboxed: true,
        })),
        None,
        "saved sessions that do nothing are no reason to stay"
    );
    tracker
}

fn code(tracker: &mut Tracker, event: CodeEvent) -> Residency {
    tracker.observe(&Event::Code(event));
    tracker.now()
}

fn started(id: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: "Fix it".into(),
    }
}

fn ended(id: &str) -> CodeEvent {
    CodeEvent::TurnEnded {
        session_id: id.into(),
        error: None,
        undoable: false,
    }
}

fn call(id: &str, call_id: &str, state: CallState) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: CodeCall {
            call_id: call_id.into(),
            kind: CallKind::Command,
            summary: "npm run dev".into(),
            request: None,
            state,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    }
}

fn goal(id: &str, status: Option<GoalStatus>) -> CodeEvent {
    CodeEvent::GoalChanged {
        session_id: id.into(),
        goal: status.map(|status| GoalState {
            id: 1,
            revision: 1,
            objective: "Ship".into(),
            status,
            reason: None,
            rounds: 0,
            max_rounds: 5,
            stalls: 0,
        }),
    }
}

#[test]
fn each_reason_alone_keeps_sovra_and_none_lets_it_quit() {
    let none = Residency::default();
    assert!(!none.stays());
    assert_eq!(none.sentence(), "Nothing is running.");
    assert_eq!(none.will_stop(), Vec::<String>::new());
    let one = |change: fn(&mut Residency)| {
        let mut residency = none;
        change(&mut residency);
        residency
    };
    for (residency, sentence, stops, agents) in [
        (
            one(|r| r.working = 1),
            "1 session is working.",
            "1 session that is working",
            true,
        ),
        (
            one(|r| r.waiting = 2),
            "2 sessions need you.",
            "2 sessions that are waiting for you",
            true,
        ),
        (
            one(|r| r.goals = 1),
            "1 goal is active.",
            "1 active goal",
            true,
        ),
        (
            one(|r| r.commands = 1),
            "1 background command is running.",
            "1 background command",
            true,
        ),
        (
            one(|r| r.terminals = 2),
            "2 terminals are open.",
            "2 open terminals",
            false,
        ),
        (
            one(|r| r.replies = 1),
            "1 reply is being written.",
            "1 reply that is being written",
            false,
        ),
        (
            one(|r| r.training = true),
            "Training is running.",
            "Training",
            false,
        ),
    ] {
        assert!(residency.stays(), "{residency:?}");
        assert_eq!(residency.sentence(), sentence);
        assert_eq!(residency.will_stop(), [stops]);
        assert_eq!(residency.will_go_on(), [] as [String; 0]);
        assert_eq!(residency.interrupts_agents(), agents);
    }
    let several = Residency {
        working: 3,
        waiting: 1,
        phone_access: true,
        ..none
    };
    assert_eq!(
        several.sentence(),
        "3 sessions are working, 1 session needs you and phone access is on."
    );
    assert_eq!(several.keep_question().0, "Keep your sessions working?");
    assert_eq!(
        one(|r| r.terminals = 1).keep_question(),
        (
            "Keep Sovra running?",
            "1 terminal is open. This can carry on with the window closed. To see it again, open Sovra."
                .to_owned()
        )
    );
}

#[test]
fn an_agent_counts_while_it_works_or_waits_and_not_once_it_finished() {
    let mut tracker = loaded(&["a", "b"]);
    assert_eq!(code(&mut tracker, started("a")).working, 1);
    let asking = code(&mut tracker, call("a", "1", CallState::Asking));
    assert_eq!((asking.working, asking.waiting), (0, 1));
    assert_eq!(
        code(&mut tracker, call("a", "1", CallState::Done)).working,
        1
    );
    assert_eq!(
        tracker.observe(&Event::Code(CodeEvent::Delta {
            session_id: "a".into(),
            thinking: false,
            text: "words".into(),
        })),
        None
    );
    assert!(!code(&mut tracker, ended("a")).stays());
}

#[test]
fn a_goal_between_turns_counts_once() {
    let mut tracker = loaded(&["a"]);
    let active = code(&mut tracker, goal("a", Some(GoalStatus::Active)));
    assert_eq!((active.goals, active.working), (1, 0));
    let working = code(&mut tracker, started("a"));
    assert_eq!((working.goals, working.working), (0, 1));
    assert!(code(&mut tracker, ended("a")).stays(), "the goal goes on");
    assert!(!code(&mut tracker, goal("a", Some(GoalStatus::Paused))).stays());
    code(&mut tracker, goal("a", Some(GoalStatus::Active)));
    assert!(!code(&mut tracker, goal("a", None)).stays());
}

#[test]
fn a_background_command_outlives_its_turn_and_counts_until_it_ends() {
    let mut tracker = loaded(&["a", "b"]);
    code(&mut tracker, started("a"));
    code(&mut tracker, call("a", "dev", CallState::Background));
    let left = code(&mut tracker, ended("a"));
    assert_eq!((left.working, left.commands), (0, 1));
    // Its output can still be reported as an ordinary running step.
    assert_eq!(
        code(&mut tracker, call("a", "dev", CallState::Running)).commands,
        1
    );
    assert!(!code(&mut tracker, call("a", "dev", CallState::Failed)).stays());

    // Ended without a last word (undo stops it): the session says it is idle.
    code(&mut tracker, call("a", "two", CallState::Background));
    code(&mut tracker, call("b", "three", CallState::Background));
    let idle = code(
        &mut tracker,
        CodeEvent::SessionIdle {
            session_id: "a".into(),
        },
    );
    assert_eq!(idle.commands, 1, "only that session's commands");
    assert!(
        !code(
            &mut tracker,
            CodeEvent::Archived {
                session_id: "b".into()
            }
        )
        .stays()
    );
}

#[test]
fn a_terminal_counts_while_its_shell_runs() {
    let mut tracker = loaded(&["a"]);
    let numbered = |console, screen| CodeEvent::Console {
        session_id: "a".into(),
        console,
        screen,
    };
    let console = |screen| numbered(1, screen);
    assert_eq!(
        code(&mut tracker, console(Some(ConsoleScreen::default()))).terminals,
        1
    );
    let ended = ConsoleScreen {
        ended: Some("The shell ended.".into()),
        ..ConsoleScreen::default()
    };
    assert!(!code(&mut tracker, console(Some(ended))).stays());
    code(&mut tracker, console(Some(ConsoleScreen::default())));
    // Each of an agent's terminals counts, and one that ends leaves the other.
    let second = numbered(2, Some(ConsoleScreen::default()));
    assert_eq!(code(&mut tracker, second).terminals, 2);
    assert_eq!(code(&mut tracker, console(None)).terminals, 1);
    assert!(!code(&mut tracker, numbered(2, None)).stays());
    code(&mut tracker, numbered(2, Some(ConsoleScreen::default())));
    let archived = CodeEvent::Archived {
        session_id: "a".into(),
    };
    assert_eq!(code(&mut tracker, archived).terminals, 0);
}

#[test]
fn training_phone_access_and_replies_are_folded() {
    let mut tracker = Tracker::default();
    let training = |phase| {
        Event::Training(TrainingEvent::new(TrainingState {
            phase,
            ..TrainingState::default()
        }))
    };
    assert_eq!(tracker.observe(&training(TrainingPhase::Loading)), None);
    assert!(
        tracker
            .observe(&training(TrainingPhase::Running))
            .unwrap()
            .training
    );
    assert!(
        !tracker
            .observe(&training(TrainingPhase::Paused))
            .unwrap()
            .stays()
    );

    let teaching = |status, phase| {
        let mut state = TrainingState {
            phase: TrainingPhase::Ready,
            ..TrainingState::default()
        };
        state.tune.run = Some(TuneRunState {
            phase,
            ..TuneRunState::default()
        });
        state.tune.downloads = vec![ModelDownload {
            key: ModelKey::ALL[0],
            status,
        }];
        teaches(&state)
    };
    assert!(teaching(DownloadStatus::default(), TunePhase::Running));
    assert!(
        !teaching(DownloadStatus::default(), TunePhase::Downloading),
        "nobody is downloading it"
    );

    let phone = |on: bool| {
        Event::RemoteControl(Box::new(RemoteEvent::State(RemoteState {
            generation: on.then_some(DeviceId([1; 32])),
            ..RemoteState::default()
        })))
    };
    assert!(tracker.observe(&phone(true)).unwrap().phone_access);
    assert_eq!(tracker.observe(&phone(true)), None, "only changes are told");
    // Between two tries after a sleep nobody can connect, and it is still wanted.
    let between_tries = Event::RemoteControl(Box::new(RemoteEvent::State(RemoteState {
        coming_back: true,
        error: Some("No network.".into()),
        ..RemoteState::default()
    })));
    assert_eq!(
        tracker.observe(&between_tries),
        None,
        "nothing has finished"
    );
    assert!(!tracker.observe(&phone(false)).unwrap().stays());

    assert_eq!(tracker.replies(2).unwrap().replies, 2);
    assert_eq!(tracker.replies(2), None);
    assert!(!tracker.replies(0).unwrap().stays());
}

#[test]
fn after_the_last_reason_sovra_says_so_once_waits_ten_minutes_and_quits() {
    let start = Instant::now();
    let at = |minutes: u64| start + Duration::from_mins(minutes);
    let busy = Residency {
        working: 1,
        ..Residency::default()
    };
    let idle = Residency::default();
    let mut after = AfterClose::default();
    assert_eq!(after.step(&busy, at(0)), AfterCloseStep::Stay);
    assert_eq!(
        after.step(&idle, at(5)),
        AfterCloseStep::JustFinished { quit_in: LINGER }
    );
    assert_eq!(
        after.step(&idle, at(8)),
        AfterCloseStep::Waiting {
            quit_in: Duration::from_mins(7)
        }
    );
    // A phone gives it something to do: the wait starts over and is told again.
    assert_eq!(after.step(&busy, at(9)), AfterCloseStep::Stay);
    assert_eq!(
        after.step(&idle, at(20)),
        AfterCloseStep::JustFinished { quit_in: LINGER }
    );
    assert_eq!(after.step(&idle, at(30)), AfterCloseStep::Quit);
}

#[test]
fn another_versions_counts_are_still_read() {
    let newer: Residency =
        serde_json::from_str(r#"{"working":2,"something_new":true,"training":true}"#).unwrap();
    assert_eq!(
        newer,
        Residency {
            working: 2,
            training: true,
            ..Residency::default()
        }
    );
}

#[test]
fn an_update_asks_about_work_but_not_about_phone_access_alone() {
    let phone = Residency {
        phone_access: true,
        ..Residency::default()
    };
    assert!(phone.stays());
    assert_eq!(phone.sentence(), "Phone access is on.");
    assert!(!phone.interrupts_agents());
    assert_eq!(phone.will_stop(), [] as [String; 0]);
    assert_eq!(phone.will_go_on(), ["Phone access"]);
    let both = Residency {
        working: 2,
        ..phone
    };
    assert_eq!(both.will_stop(), ["2 sessions that are working"]);
    assert_eq!(both.will_go_on(), ["Phone access"]);
    assert_eq!(
        both.closed_notice(),
        "2 sessions are working and phone access is on. Open Sovra to see it or to stop it."
    );
}

fn workflows(tracker: &mut Tracker, in_progress: usize, needs_you: usize) -> Option<Residency> {
    tracker.observe(&Event::Workflow(WorkflowEvent::Standing(RunsStanding {
        in_progress,
        needs_you,
        questions: needs_you,
        everything_stopped: None,
    })))
}

#[test]
fn a_workflow_run_in_progress_or_waiting_for_an_answer_keeps_sovra() {
    let mut tracker = Tracker::default();
    assert_eq!(workflows(&mut tracker, 0, 0), None, "nothing runs");
    assert!(!tracker.now().stays());

    let running = workflows(&mut tracker, 1, 0).expect("a run started");
    assert!(running.stays());
    assert_eq!((running.workflows, running.workflow_questions), (1, 0));
    assert_eq!(running.sentence(), "1 workflow is running.");
    // Quitting does not end it, and neither does an update.
    assert_eq!(running.will_stop(), [] as [String; 0]);
    assert_eq!(running.will_go_on(), ["1 workflow that is running"]);
    assert!(!running.interrupts_agents());

    // The same run now waits for the person: counted once, as a question.
    let asking = workflows(&mut tracker, 1, 1).expect("it asked");
    assert_eq!((asking.workflows, asking.workflow_questions), (0, 1));
    assert_eq!(asking.sentence(), "1 workflow needs you.");
    assert_eq!(
        asking.keep_question().0,
        "Keep Sovra running?",
        "no session is interrupted"
    );

    let many = workflows(&mut tracker, 5, 2).expect("more started");
    assert_eq!(
        many.sentence(),
        "3 workflows are running and 2 workflows need you."
    );
    assert_eq!(
        many.will_go_on(),
        ["3 workflows that are running", "2 workflows that need you"]
    );
    assert_eq!(many.will_stop(), [] as [String; 0]);

    assert_eq!(
        workflows(&mut tracker, 5, 2),
        None,
        "the same counts are no news"
    );
    let done = workflows(&mut tracker, 0, 0).expect("everything ended");
    assert!(!done.stays());
}

fn set_times(tracker: &mut Tracker, next: &[NextStart]) -> Option<Residency> {
    let rows = next
        .iter()
        .enumerate()
        .map(|(at, next)| {
            let row = SetTimeRow {
                next: *next,
                not_started: None,
            };
            (WorkflowId::from(format!("w-{at}").as_str()), row)
        })
        .collect();
    tracker.observe(&Event::Workflow(WorkflowEvent::SetTimes { rows }))
}

#[test]
fn a_workflow_that_starts_at_a_set_time_keeps_sovra_until_its_last_time_is_over() {
    let mut tracker = Tracker::default();
    let next = NextStart::At(crate::Timestamp(1));
    let one = set_times(&mut tracker, &[next]).expect("one was turned on");
    assert!(one.stays());
    assert_eq!(one.sentence(), "1 workflow starts at a set time.");
    assert_eq!(one.will_stop(), [] as [String; 0]);
    assert_eq!(
        one.will_go_on(),
        ["1 workflow starts at a set time. A start that is missed meanwhile is made up for once."]
    );
    assert!(!one.interrupts_agents(), "an update may restart Sovra");
    assert_eq!(one.keep_question().0, "Keep Sovra running?");

    // One that starts in a moment is still to come. Those that are over are not.
    let due = NextStart::Due(crate::Timestamp(1));
    let rows = [next, due, NextStart::Over, NextStart::Passed];
    let two = set_times(&mut tracker, &rows).expect("three more");
    assert_eq!(two.set_times, 2);
    assert_eq!(two.sentence(), "2 workflows start at a set time.");
    assert_eq!(
        two.will_go_on(),
        ["2 workflows start at a set time. A start that is missed meanwhile is made up for once."]
    );

    let over = set_times(&mut tracker, &[NextStart::Over, NextStart::Passed]);
    assert!(!over.expect("the last time is over").stays());
}

#[test]
fn while_everything_is_stopped_no_set_time_keeps_sovra() {
    let mut tracker = Tracker::default();
    set_times(&mut tracker, &[NextStart::At(crate::Timestamp(1))]).expect("one is on");
    let mut standing = |stopped: Option<EverythingStopped>| {
        tracker
            .observe(&Event::Workflow(WorkflowEvent::Standing(RunsStanding {
                everything_stopped: stopped,
                ..RunsStanding::default()
            })))
            .expect("that changes what stays")
    };
    assert!(
        !standing(Some(EverythingStopped {
            stop: RunId::from("stop"),
            by: Who::Me,
            from: None,
        }))
        .stays()
    );
    assert_eq!(standing(None).set_times, 1, "workflows may run again");
}

#[test]
fn other_workflow_events_are_not_counted() {
    let mut tracker = Tracker::default();
    assert_eq!(
        tracker.observe(&Event::Workflow(WorkflowEvent::Resumed)),
        None
    );
    assert_eq!(
        tracker.observe(&Event::Workflow(WorkflowEvent::Questions {
            questions: Vec::new(),
            more: 0
        })),
        None
    );
}

#[test]
fn an_older_sovra_that_says_nothing_of_workflows_reads_as_none_running() {
    let old: Residency = serde_json::from_str(r#"{"working":1}"#).unwrap();
    assert_eq!(
        (old.workflows, old.workflow_questions, old.set_times),
        (0, 0, 0)
    );
}
