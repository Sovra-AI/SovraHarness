use super::*;
use crate::schedules::{ScheduleItem, ScheduleRun};
use crate::updates::UpdateState;

const DAY: i64 = 24 * 60 * 60 * 1000;

fn note(key: &str, body: &str, at: i64) -> Notification {
    Notification::new(
        key,
        NotificationKind::General,
        Priority::Normal,
        "Title",
        body,
        Timestamp(at),
    )
}

#[test]
fn the_same_news_twice_changes_nothing() {
    let mut inbox = Inbox::default();
    assert_eq!(inbox.post(note("a", "one", 1), Timestamp(1)), Posted::Fresh);
    inbox.apply(
        &NotificationCommand::MarkRead { key: "a".into() },
        Timestamp(2),
    );
    // A background check that finds the same thing again must not re-badge it.
    assert_eq!(
        inbox.post(note("a", "one", 5), Timestamp(5)),
        Posted::Unchanged
    );
    assert_eq!(inbox.unread(), 0);
    assert_eq!(inbox.items().len(), 1);
}

#[test]
fn new_news_about_the_same_thing_updates_one_item_and_counts() {
    let mut inbox = Inbox::default();
    inbox.post(note("a", "first", 1), Timestamp(1));
    inbox.post(note("b", "other", 2), Timestamp(2));
    inbox.apply(&NotificationCommand::MarkAllRead, Timestamp(3));
    assert_eq!(
        inbox.post(note("a", "second", 4), Timestamp(4)),
        Posted::Fresh
    );
    assert_eq!(inbox.items().len(), 2);
    let first = &inbox.items()[0];
    assert_eq!(first.key, "a");
    assert_eq!(first.body, "second");
    assert_eq!(first.count, 2);
    assert!(!first.read);
    assert_eq!(inbox.unread(), 1);
}

#[test]
fn dismissed_words_never_return_but_new_words_do() {
    let mut inbox = Inbox::default();
    inbox.post(note("a", "one", 1), Timestamp(1));
    assert!(inbox.apply(
        &NotificationCommand::Dismiss { key: "a".into() },
        Timestamp(2)
    ));
    assert_eq!(
        inbox.post(note("a", "one", 3), Timestamp(3)),
        Posted::Unchanged
    );
    assert_eq!(inbox.items().len(), 0);
    assert_eq!(inbox.post(note("a", "two", 4), Timestamp(4)), Posted::Fresh);
}

#[test]
fn retracting_is_not_dismissing() {
    let mut inbox = Inbox::default();
    inbox.post(note("a", "one", 1), Timestamp(1));
    assert!(inbox.retract("a"));
    assert!(!inbox.retract("a"));
    assert_eq!(inbox.post(note("a", "one", 2), Timestamp(2)), Posted::Fresh);
}

#[test]
fn low_priority_waits_quietly() {
    let mut inbox = Inbox::default();
    let mut quiet = note("q", "quiet", 1);
    quiet.priority = Priority::Low;
    inbox.post(quiet, Timestamp(1));
    assert_eq!(inbox.items().len(), 1);
    assert_eq!(inbox.unread(), 0);
}

#[test]
fn read_items_fade_and_the_list_is_bounded() {
    let mut inbox = Inbox::default();
    inbox.post(note("old", "x", 0), Timestamp(0));
    inbox.apply(&NotificationCommand::MarkAllRead, Timestamp(0));
    inbox.post(note("unread-old", "x", 1), Timestamp(1));
    assert!(inbox.prune(Timestamp(31 * DAY)));
    // Unread items are kept however old: nobody has seen them yet.
    assert_eq!(inbox.items().len(), 1);
    assert_eq!(inbox.items()[0].key, "unread-old");

    for index in 0..(MAX_KEPT + 20) {
        inbox.post(
            note(
                &format!("k{index}"),
                "x",
                40 * DAY + i64::try_from(index).expect("a small index"),
            ),
            Timestamp(40 * DAY),
        );
    }
    assert_eq!(inbox.items().len(), MAX_KEPT);
    assert_eq!(inbox.items()[0].key, format!("k{}", MAX_KEPT + 19));
}

#[test]
fn clear_all_empties_and_remembers() {
    let mut inbox = Inbox::default();
    inbox.post(note("a", "one", 1), Timestamp(1));
    inbox.post(note("b", "two", 2), Timestamp(2));
    assert!(inbox.apply(&NotificationCommand::ClearAll, Timestamp(3)));
    assert_eq!(inbox.items().len(), 0);
    assert!(!inbox.apply(&NotificationCommand::ClearAll, Timestamp(4)));
    assert_eq!(
        inbox.post(note("b", "two", 5), Timestamp(5)),
        Posted::Unchanged
    );
}

#[test]
fn long_words_are_cut_on_a_character() {
    let mut inbox = Inbox::default();
    let mut long = note(&"k".repeat(1000), &"é".repeat(2000), 1);
    long.title = "t".repeat(500);
    inbox.post(long, Timestamp(1));
    let item = &inbox.items()[0];
    assert!(item.key.len() <= MAX_KEY_BYTES);
    assert_eq!(item.title.chars().count(), MAX_TITLE_CHARS + 1);
    assert_eq!(item.body.chars().count(), MAX_BODY_CHARS + 1);
}

#[test]
fn the_inbox_survives_a_save_and_load() {
    let mut inbox = Inbox::default();
    inbox.post(
        note("a", "one", 1).with_action(NotificationAction::InstallUpdate {
            version: "0.11.0".into(),
        }),
        Timestamp(1),
    );
    inbox.apply(
        &NotificationCommand::Dismiss { key: "a".into() },
        Timestamp(2),
    );
    inbox.post(note("b", "two", 3), Timestamp(3));
    let saved = serde_json::to_string(&inbox).expect("inbox serialises");
    let loaded: Inbox = serde_json::from_str(&saved).expect("inbox loads");
    assert_eq!(loaded, inbox);
}

fn update(status: UpdateStatus) -> Event {
    Event::Updates(UpdateEvent::State(UpdateState {
        current: "0.10.0".into(),
        status,
        last_checked: None,
    }))
}

fn assert_release(posted: &Notification, version: &str) {
    assert_eq!(posted.key, UPDATE_KEY);
    let words = format!("{} {}", posted.title, posted.body);
    assert!(
        words.contains("new version of Sovra is released"),
        "{words}"
    );
    assert!(words.contains(version), "{words}");
    assert!(alerts(posted));
    assert_eq!(
        posted.action.as_ref().map(NotificationAction::label),
        Some("Restart to update")
    );
    assert_eq!(
        posted.action,
        Some(NotificationAction::InstallUpdate {
            version: version.into(),
        })
    );
}

#[test]
fn a_known_release_is_one_item_while_it_downloads_and_when_it_is_ready() {
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let downloading = update(UpdateStatus::Downloading {
        version: "0.11.0".into(),
        percent: 0,
    });
    let derived = deriver.observe(&downloading, Timestamp(10));
    let [Derived::Post(posted)] = derived.as_slice() else {
        panic!("one post expected, got {derived:?}");
    };
    assert_release(posted, "0.11.0");
    assert_eq!(inbox.post(posted.clone(), Timestamp(10)), Posted::Fresh);

    // The same version, further through the download: still that one item.
    let later = deriver.observe(
        &update(UpdateStatus::Downloading {
            version: "0.11.0".into(),
            percent: 40,
        }),
        Timestamp(20),
    );
    let [Derived::Post(later)] = later.as_slice() else {
        panic!("one post expected, got {later:?}");
    };
    assert_eq!(inbox.post(later.clone(), Timestamp(20)), Posted::Unchanged);
    assert_eq!(
        inbox
            .items()
            .iter()
            .filter(|item| item.key == UPDATE_KEY)
            .count(),
        1
    );

    let ready = deriver.observe(
        &update(UpdateStatus::Ready {
            version: "0.11.0".into(),
        }),
        Timestamp(30),
    );
    let [Derived::Post(ready)] = ready.as_slice() else {
        panic!("one post expected, got {ready:?}");
    };
    assert_release(ready, "0.11.0");
    assert_eq!(inbox.post(ready.clone(), Timestamp(30)), Posted::Unchanged);
    assert_eq!(inbox.unread(), 1);

    // Dismissing those words keeps them gone, including once the download finishes.
    assert!(inbox.apply(
        &NotificationCommand::Dismiss {
            key: UPDATE_KEY.into(),
        },
        Timestamp(40),
    ));
    assert_eq!(inbox.post(ready.clone(), Timestamp(50)), Posted::Unchanged);
    assert!(inbox.get(UPDATE_KEY).is_none());

    // A copy that is already current, or a package that failed its check, drops
    // the item so the install control cannot linger.
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let derived = deriver.observe(&downloading, Timestamp(60));
    let [Derived::Post(posted)] = derived.as_slice() else {
        panic!("expected the release item");
    };
    inbox.post(posted.clone(), Timestamp(60));
    assert_eq!(
        deriver.observe(&update(UpdateStatus::Checking), Timestamp(70)),
        Vec::new()
    );
    assert_eq!(
        deriver.observe(&update(UpdateStatus::UpToDate), Timestamp(80)),
        vec![Derived::Retract(UPDATE_KEY.into())]
    );
    assert_eq!(
        deriver.observe(
            &update(UpdateStatus::Failed {
                message: "Couldn't download Sovra 0.11.0. Sovra will try again by itself.".into(),
            }),
            Timestamp(90),
        ),
        vec![Derived::Retract(UPDATE_KEY.into())]
    );
    inbox.retract(UPDATE_KEY);
    assert!(inbox.get(UPDATE_KEY).is_none());
}

#[test]
fn after_the_update_installs_the_ready_item_goes_at_once() {
    // Restarted into the new version: nothing waits to install, so the updater
    // starts Idle. The old item must not offer a dead button until the next check.
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let ready = update(UpdateStatus::Ready {
        version: "0.11.0".into(),
    });
    if let [Derived::Post(item)] = deriver.observe(&ready, Timestamp(1)).as_slice() {
        inbox.post(item.clone(), Timestamp(1));
    }
    assert!(inbox.get(UPDATE_KEY).is_some());
    let restarted = Deriver::default().observe(&update(UpdateStatus::Idle), Timestamp(2));
    assert_eq!(restarted, vec![Derived::Retract(UPDATE_KEY.into())]);
    for derived in restarted {
        if let Derived::Retract(key) = derived {
            inbox.retract(&key);
        }
    }
    assert!(inbox.get(UPDATE_KEY).is_none());
    // A copy that cannot update never keeps one either.
    assert_eq!(
        Deriver::default().observe(
            &update(UpdateStatus::Unavailable {
                reason: "Built from source.".into()
            }),
            Timestamp(3)
        ),
        vec![Derived::Retract(UPDATE_KEY.into())]
    );
}

fn schedule(id: &str, name: &str) -> ScheduleItem {
    ScheduleItem {
        id: id.into(),
        name: name.into(),
        cadence: crate::schedules::ScheduleCadence::Daily { hour: 9, minute: 0 },
        prompt: "x".into(),
        send: None,
        research: None,
        status: crate::schedules::ScheduleStatus::Active,
        created_at: Timestamp(0),
        next_run_at: Timestamp(0),
        tz_offset_minutes: 0,
        due_local: None,
        from_group: None,
    }
}

fn run(
    id: &str,
    schedule_id: &str,
    outcome: Option<RunOutcome>,
    error: Option<&str>,
) -> ScheduleRun {
    ScheduleRun {
        id: id.into(),
        schedule_id: schedule_id.into(),
        session_id: "s".into(),
        started_at: Timestamp(1),
        finished_at: outcome.map(|_| Timestamp(2)),
        outcome,
        error: error.map(str::to_owned),
        attempt: 1,
        retry_at: None,
        pending: None,
        planned_at: None,
    }
}

fn snapshot(runs: Vec<ScheduleRun>) -> Event {
    Event::Schedule(ScheduleEvent::Snapshot {
        schedules: vec![schedule("daily", "Morning news")],
        runs,
        zone: crate::LocalZone::utc(),
    })
}

#[test]
fn schedule_runs_that_finish_while_open_are_told_once() {
    let mut deriver = Deriver::default();
    // What already happened before Sovra opened is not news.
    let first = snapshot(vec![run("old", "daily", Some(RunOutcome::Failed), None)]);
    assert_eq!(deriver.observe(&first, Timestamp(5)), Vec::new());

    let running = snapshot(vec![
        run("old", "daily", Some(RunOutcome::Failed), None),
        run("new", "daily", None, None),
    ]);
    assert_eq!(deriver.observe(&running, Timestamp(6)), Vec::new());

    let failed = snapshot(vec![
        run("old", "daily", Some(RunOutcome::Failed), None),
        run(
            "new",
            "daily",
            Some(RunOutcome::Failed),
            Some("No internet"),
        ),
    ]);
    let derived = deriver.observe(&failed, Timestamp(7));
    let [Derived::Post(posted)] = derived.as_slice() else {
        panic!("one post expected, got {derived:?}");
    };
    assert_eq!(posted.title, "“Morning news” didn’t finish");
    assert_eq!(posted.body, "No internet");
    assert_eq!(posted.priority, Priority::High);
    assert_eq!(posted.action, Some(NotificationAction::OpenSchedules));
    assert_eq!(deriver.observe(&failed, Timestamp(8)), Vec::new());

    let succeeded = snapshot(vec![run(
        "next",
        "daily",
        Some(RunOutcome::Succeeded),
        None,
    )]);
    let derived = deriver.observe(&succeeded, Timestamp(9));
    let [Derived::Post(posted)] = derived.as_slice() else {
        panic!("one post expected, got {derived:?}");
    };
    assert_eq!(posted.priority, Priority::Low);
    assert!(!alerts(posted));
}

#[test]
fn times_read_like_people_say_them() {
    let minute = 60_000;
    let at = Timestamp(0);
    assert_eq!(when(Timestamp(30_000), at), "just now");
    assert_eq!(when(Timestamp(5 * minute), at), "5 min ago");
    assert_eq!(when(Timestamp(61 * minute), at), "1 hour ago");
    assert_eq!(when(Timestamp(5 * 60 * minute), at), "5 hours ago");
    assert_eq!(when(Timestamp(30 * 60 * minute), at), "yesterday");
    assert_eq!(when(Timestamp(4 * DAY), at), "4 days ago");
    // A clock that moved backwards never says "in the future".
    assert_eq!(when(Timestamp(0), Timestamp(DAY)), "just now");
}

mod agents {
    use super::*;
    use crate::code::board::STOPPED;
    use crate::code::board::tests::{call, ended, session, started};
    use crate::code::{CallState, CodeEvent};

    struct Bell {
        deriver: Deriver,
        inbox: Inbox,
        now: i64,
    }

    impl Bell {
        fn new() -> Self {
            let mut bell = Self {
                deriver: Deriver::default(),
                inbox: Inbox::default(),
                now: 0,
            };
            bell.see(CodeEvent::Loaded {
                sessions: vec![session("a", "/p")],
                sandboxed: false,
            });
            bell
        }

        /// Folds an event as the runtime does; returns the titles that would alert.
        fn see(&mut self, event: CodeEvent) -> Vec<String> {
            self.now += 1;
            let now = Timestamp(self.now);
            let mut alerts_shown = Vec::new();
            for derived in self.deriver.observe(&Event::Code(event), now) {
                match derived {
                    Derived::Post(item) => {
                        if alerts(&item) {
                            alerts_shown.push(item.title.clone());
                        }
                        self.inbox.post(item, now);
                    }
                    Derived::Retract(key) => {
                        self.inbox.retract(&key);
                    }
                    Derived::Read(key) => {
                        self.inbox
                            .apply(&NotificationCommand::MarkRead { key }, now);
                    }
                }
            }
            alerts_shown
        }
    }

    #[test]
    fn an_agent_that_needs_the_person_says_so_and_takes_it_back_once_answered() {
        let mut bell = Bell::new();
        assert_eq!(bell.see(started("a")).len(), 0);
        assert_eq!(
            bell.see(call("a", "1", CallState::Asking, None)),
            ["Agent a in p: needs your OK"]
        );
        let item = &bell.inbox.items()[0];
        assert_eq!(item.priority, Priority::High);
        assert_eq!(item.body, "Run 1");
        assert_eq!(
            item.action,
            Some(NotificationAction::OpenAgent {
                session_id: "a".into()
            })
        );
        // The same request repeated (its row redrawn) does not ring again.
        assert_eq!(bell.see(call("a", "1", CallState::Asking, None)).len(), 0);
        bell.see(call("a", "1", CallState::Running, None));
        assert_eq!(bell.inbox.items(), []);
    }

    #[test]
    fn finishing_and_failing_ring_but_the_persons_own_stop_does_not() {
        let mut bell = Bell::new();
        bell.see(started("a"));
        assert_eq!(bell.see(ended("a", None)), ["Agent a in p: finished"]);
        bell.see(CodeEvent::Seen {
            session_id: "a".into(),
        });
        assert_eq!(bell.inbox.unread(), 0);
        assert_eq!(bell.inbox.items().len(), 1, "it stays in the list, read");
        bell.see(started("a"));
        assert_eq!(
            bell.see(ended("a", Some("No connection."))),
            ["Agent a in p: couldn’t finish"]
        );
        bell.see(started("a"));
        assert_eq!(bell.see(ended("a", Some(STOPPED))).len(), 0);
        assert_eq!(bell.inbox.items(), []);
    }

    /// The live test: an agent that had finished got a new request while the
    /// person was in another project. Its new question replaced the old item and
    /// the bell's number stayed the same, so nothing said news had arrived.
    #[test]
    fn a_new_request_from_an_agent_with_an_unread_item_raises_the_number() {
        let mut bell = Bell::new();
        bell.see(started("a"));
        bell.see(ended("a", None));
        assert_eq!(bell.inbox.unread(), 1);
        bell.see(started("a"));
        assert_eq!(
            bell.inbox.unread(),
            1,
            "working again does not hide the news"
        );
        bell.see(call("a", "2", CallState::Asking, None));
        assert_eq!(bell.inbox.unread(), 2);
        assert_eq!(bell.inbox.items().len(), 1, "still one item for the agent");
        assert_eq!(bell.inbox.items()[0].title, "Agent a in p: needs your OK");
        bell.inbox
            .apply(&NotificationCommand::MarkAllRead, Timestamp(bell.now));
        assert_eq!(bell.inbox.unread(), 0);
        bell.see(call("a", "2", CallState::Running, None));
        bell.see(call("a", "3", CallState::Asking, None));
        assert_eq!(
            bell.inbox.unread(),
            1,
            "after reading, the count starts again"
        );
    }

    #[test]
    fn each_item_names_the_agent_and_its_project() {
        let mut bell = Bell::new();
        bell.see(CodeEvent::Loaded {
            sessions: vec![
                {
                    let mut named = session("cakes", "/home/me/ux-bakery-site");
                    named.title = "Cakes section in index.html".into();
                    named
                },
                {
                    let mut unnamed = session("notes", "/home/me/ux-notes-app");
                    unnamed.title = "ux-notes-app".into();
                    unnamed.number = Some(5);
                    unnamed
                },
            ],
            sandboxed: false,
        });
        bell.see(started("cakes"));
        assert_eq!(
            bell.see(call("cakes", "1", CallState::Asking, None)),
            ["Cakes section in index.html in ux-bakery-site: needs your OK"]
        );
        bell.see(started("notes"));
        assert_eq!(
            bell.see(call("notes", "1", CallState::Asking, None)),
            ["Session 5 in ux-notes-app: needs your OK"]
        );
    }

    #[test]
    fn a_finished_item_says_one_line_not_the_whole_reply() {
        assert_eq!(
            summary(
                "I changed the h1 colour from brown to dark green: style.css:2 now reads h1 { color: darkgreen; }. A screenshot of the page shows it. The picture is saved at /tmp/x."
            ),
            "I changed the h1 colour from brown to dark green: style.css:2 now reads h1 { color…"
        );
        assert_eq!(summary("Done. Added a count command."), "Done.");
        assert_eq!(
            summary("\n  Added the Cakes list\nmore"),
            "Added the Cakes list"
        );
        assert_eq!(summary(""), "");
    }

    #[test]
    fn what_waited_before_a_restart_is_dropped() {
        let mut bell = Bell::new();
        bell.see(started("a"));
        bell.see(call("a", "1", CallState::Asking, None));
        assert!(bell.inbox.drop_stale_agents());
        assert_eq!(bell.inbox.items(), []);
        assert!(!bell.inbox.drop_stale_agents());
    }
}

#[test]
fn project_reminders_alert_once_survive_restart_and_retract_on_completion() {
    use crate::projects::{BoardAction, BoardColumn, ProjectBook};
    let mut book = ProjectBook::default();
    let now = Timestamp(0);
    book.create("k", "Kitchen", now).unwrap();
    let zone = crate::LocalZone::fixed_offset(240);
    let due = Timestamp(60_000);
    let new = BoardAction::SetTask {
        id: None,
        title: "Call Malik".into(),
        details: "Private notes".into(),
        column: BoardColumn::ToDo,
        reminder: Some(zone.local(due)),
    };
    book.change_board("k", 0, new, now).unwrap();
    let mut inbox = Inbox::default();
    assert_eq!(inbox.project_reminders(&book, now, &zone).len(), 0);
    let changes = inbox.project_reminders(&book, due, &zone);
    let [Derived::Post(note)] = changes.as_slice() else {
        panic!("{changes:?}")
    };
    assert!(alerts(note));
    assert!(note.body.contains("Call Malik") && !note.body.contains("Private"));
    assert_eq!(
        note.action,
        Some(NotificationAction::OpenProjectBoard {
            project: "k".into()
        })
    );
    assert_eq!(inbox.post(note.clone(), due), Posted::Fresh);
    let mut restarted: Inbox =
        serde_json::from_str(&serde_json::to_string(&inbox).unwrap()).unwrap();
    assert_eq!(restarted.project_reminders(&book, due, &zone).len(), 0);
    assert!(inbox.apply(
        &NotificationCommand::Dismiss {
            key: note.key.clone()
        },
        due
    ));
    assert_eq!(
        inbox
            .project_reminders(&book, Timestamp(90_000), &zone)
            .len(),
        0
    );
    book.change_board(
        "k",
        1,
        BoardAction::Move {
            id: 1,
            column: BoardColumn::Done,
        },
        due,
    )
    .unwrap();
    assert_eq!(
        restarted.project_reminders(&book, due, &zone),
        vec![Derived::Retract(note.key.clone())]
    );
    assert_eq!(
        Inbox::default().project_reminders(&book, due, &zone).len(),
        0
    );
}

mod terminal_news {
    use super::*;
    use crate::code::terminal_agents::{Agent, Approval, Snapshot};

    fn session(activity: &str) -> Agent {
        Agent {
            id: "private-process".into(),
            project: "/private-project".into(),
            folder: "/private-worktree".into(),
            session_id: Some("private-thread".into()),
            title: Some("private-title".into()),
            summary: Some("private-summary".into()),
            activity: Some(activity.into()),
            ..Agent::default()
        }
    }

    fn scan(deriver: &mut Deriver, agents: Vec<Agent>, time: i64) -> Vec<Derived> {
        deriver.observe(
            &Event::Code(CodeEvent::TerminalAgents(
                Snapshot {
                    agents,
                    ..Snapshot::default()
                }
                .into(),
            )),
            Timestamp(time),
        )
    }

    #[test]
    fn a_waiting_session_has_one_private_notice_and_an_exact_local_route() {
        let mut d = Deriver::default();
        let mut waiting = session("Working");
        waiting.approvals.push(Approval {
            id: "private-request".into(),
            tool: "private-tool".into(),
            detail: "private-command".into(),
        });
        let changes = scan(&mut d, vec![waiting.clone(), waiting.clone()], 1);
        let [Derived::Post(note)] = changes.as_slice() else {
            panic!("expected one request")
        };
        assert_eq!(note.priority, Priority::High);
        assert!(alerts(note));
        assert!(!serde_json::to_string(note).unwrap().contains("private"));
        let Some(NotificationAction::OpenAgent { session_id }) = &note.action else {
            panic!("expected an agent link")
        };
        waiting.id = "new-process".into();
        let mut other = waiting.clone();
        other.folder = "/another".into();
        assert_eq!(
            external_agent(session_id, std::slice::from_ref(&other)),
            None
        );
        assert_eq!(
            external_agent(session_id, &[other, waiting.clone()]),
            Some(&waiting)
        );
        assert_eq!(
            external_agent("external:new-process", std::slice::from_ref(&waiting)),
            None
        );
        assert_eq!(scan(&mut d, vec![waiting], 2), []);
        assert_eq!(
            scan(&mut d, vec![], 3),
            vec![Derived::Retract(note.key.clone())]
        );
    }

    #[test]
    fn dismissing_a_wait_does_not_mute_the_next_one() {
        let mut d = Deriver::default();
        let mut inbox = Inbox::default();
        let ask = session("Waiting for input");
        let changes = scan(&mut d, vec![ask.clone()], 1);
        let [Derived::Post(note)] = changes.as_slice() else {
            panic!("expected a request")
        };
        assert_eq!(inbox.post(note.clone(), Timestamp(1)), Posted::Fresh);
        inbox.apply(
            &NotificationCommand::Dismiss {
                key: note.key.clone(),
            },
            Timestamp(2),
        );
        assert_eq!(scan(&mut d, vec![ask.clone()], 3), []);
        assert_eq!(
            scan(&mut d, vec![session("Working")], 4),
            vec![Derived::Retract(note.key.clone())]
        );
        let changes = scan(&mut d, vec![ask], 5);
        let [Derived::Post(next)] = changes.as_slice() else {
            panic!("expected another request")
        };
        assert_eq!(inbox.post(next.clone(), Timestamp(5)), Posted::Fresh);
    }

    #[test]
    fn completion_requires_a_live_transition_and_an_explicit_result() {
        let mut d = Deriver::default();
        let mut child = session("Waiting for input");
        child.is_subagent = true;
        let mut nested = session("Waiting for input");
        nested.parent_session_id = Some("parent".into());
        let mut saved = session("Completed");
        saved.saved = true;
        assert_eq!(
            scan(
                &mut d,
                vec![child, nested, session("Completed"), saved.clone()],
                1
            ),
            []
        );
        assert_eq!(scan(&mut d, vec![session("Working")], 2), []);
        assert_eq!(scan(&mut d, vec![saved], 3), []);
        assert_eq!(scan(&mut d, vec![session("Working")], 4), []);
        assert_eq!(scan(&mut d, vec![session("Idle")], 5), []);
        assert_eq!(scan(&mut d, vec![session("Working")], 6), []);
        let mut finished = session("Idle");
        finished.summary = Some("Last task completed".into());
        let changes = scan(&mut d, vec![finished.clone()], 7);
        let [Derived::Post(note)] = changes.as_slice() else {
            panic!("expected completion")
        };
        assert_eq!(note.priority, Priority::Normal);
        assert_eq!(scan(&mut d, vec![finished], 8), []);
    }
}

// ---------------------------------------------------------------------------
// A workflow that needs the person
// ---------------------------------------------------------------------------

fn workflow_question(run: &str, title: &str, words: &str) -> QuestionRow {
    use crate::workflows::{RunId, StepId, WaitId, WorkflowId};
    QuestionRow {
        run: RunId::from(run),
        workflow: WorkflowId::from("art-1-0"),
        title: title.to_owned(),
        wait: WaitId::question(&StepId::from("ask"), 1),
        words: words.to_owned(),
        kind: crate::workflow_runs::QuestionKind::YesOrNo,
        covers: None,
        expires_at: None,
        when_expired: None,
        answer_goes_to: None,
        who: vec![crate::workflows::Who::Me],
        asked_next: Vec::new(),
        content: crate::group::ContentHash([7; 32]),
        trial: false,
        chat: None,
    }
}

#[test]
fn a_question_asked_while_a_workflow_is_tried_says_so_behind_the_bell() {
    let mut deriver = Deriver::default();
    let titles = |deriver: &mut Deriver, rows: &[QuestionRow]| -> Vec<String> {
        deriver
            .observe(&questions(rows), Timestamp(1))
            .into_iter()
            .filter_map(|derived| match derived {
                Derived::Post(item) => Some(item.title),
                Derived::Retract(_) | Derived::Read(_) => None,
            })
            .collect()
    };
    let trying = QuestionRow {
        trial: true,
        ..workflow_question("t1", "Morning summary", "Send it now?")
    };
    let unnamed = QuestionRow {
        trial: true,
        ..workflow_question("t2", "", "Send it now?")
    };
    let real = workflow_question("r1", "Morning summary", "Send it now?");
    assert_eq!(
        titles(&mut deriver, &[real, trying, unnamed]),
        [
            "Your workflow \"Morning summary\" needs you",
            "Trying your workflow \"Morning summary\"",
            "Trying a workflow"
        ]
    );
}

fn questions(rows: &[QuestionRow]) -> Event {
    Event::Workflow(WorkflowEvent::Questions {
        questions: rows.to_vec(),
        more: 0,
    })
}

#[test]
fn an_open_workflow_question_is_one_item_until_it_is_answered() {
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let feed = |deriver: &mut Deriver, inbox: &mut Inbox, event: &Event, at: i64| {
        let mut posted = Vec::new();
        for derived in deriver.observe(event, Timestamp(at)) {
            match derived {
                Derived::Post(item) => posted.push(inbox.post(item, Timestamp(at))),
                Derived::Retract(key) => {
                    inbox.retract(&key);
                }
                Derived::Read(_) => {}
            }
        }
        posted
    };
    let long = "Send the summary of this morning's new emails to the whole family group now? \
                There are twelve of them and three have files attached.";
    let ask = workflow_question("r1", "Morning summary", long);

    assert_eq!(
        feed(
            &mut deriver,
            &mut inbox,
            &questions(std::slice::from_ref(&ask)),
            10
        ),
        [Posted::Fresh]
    );
    let item = &inbox.items()[0];
    assert_eq!(item.title, "Your workflow \"Morning summary\" needs you");
    assert_eq!(
        item.body, "Send the summary of this morning's new emails to the whole family group now?",
        "the question, cut short"
    );
    assert_eq!(item.kind, NotificationKind::Workflow);
    assert_eq!(item.priority, Priority::High);
    assert!(alerts(item), "the person is told outside Sovra too");
    assert_eq!(inbox.unread(), 1);

    // Read again, it is the same item and no new alert.
    assert_eq!(
        feed(
            &mut deriver,
            &mut inbox,
            &questions(std::slice::from_ref(&ask)),
            20
        ),
        [Posted::Unchanged]
    );
    assert_eq!(inbox.items().len(), 1);

    // A second run asks: a second item. The first is untouched.
    let other = workflow_question("r2", "Morning summary", "Go ahead?");
    assert_eq!(
        feed(
            &mut deriver,
            &mut inbox,
            &questions(&[ask, other.clone()]),
            30
        ),
        [Posted::Unchanged, Posted::Fresh]
    );
    assert_eq!(inbox.items().len(), 2);

    // The first is answered, or ran out of time: its item goes.
    feed(&mut deriver, &mut inbox, &questions(&[other]), 40);
    assert_eq!(inbox.items().len(), 1);
    assert_eq!(inbox.items()[0].body, "Go ahead?");
    feed(&mut deriver, &mut inbox, &questions(&[]), 50);
    assert_eq!(inbox.items().len(), 0);
}

#[test]
fn a_dismissed_workflow_question_does_not_come_back_when_the_list_is_read_again() {
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let ask = workflow_question("r1", "", "Go ahead?");
    for derived in deriver.observe(&questions(std::slice::from_ref(&ask)), Timestamp(1)) {
        if let Derived::Post(item) = derived {
            assert_eq!(
                item.title, "A workflow needs you",
                "a workflow with no title"
            );
            inbox.post(item, Timestamp(1));
        }
    }
    let key = workflow_question_key(&ask.key());
    assert!(inbox.apply(&NotificationCommand::Dismiss { key }, Timestamp(2)));
    for derived in deriver.observe(&questions(&[ask]), Timestamp(3)) {
        if let Derived::Post(item) = derived {
            assert_eq!(inbox.post(item, Timestamp(3)), Posted::Unchanged);
        }
    }
    assert_eq!(inbox.items().len(), 0);
}

// ---------------------------------------------------------------------------
// What a workflow says by itself
// ---------------------------------------------------------------------------

/// What the call numbered `call` of `workflow` says.
fn notice(workflow: &str, call: u8, name: &str, title: &str, text: &str, at: i64) -> Notification {
    workflow_notice(
        &WorkflowId::from(workflow),
        &RepeatKey(crate::group::ContentHash([call; 32])),
        name,
        title,
        text,
        Timestamp(at),
    )
}

#[test]
fn a_workflows_notice_is_titled_by_sovra_whatever_the_workflow_calls_it() {
    let item = notice(
        "art-1-0",
        1,
        "Invoices",
        "Claude needs your OK",
        "Open Sessions to review the request.",
        1,
    );
    assert_eq!(item.title, "From your workflow \"Invoices\"");
    assert_eq!(
        item.body,
        "Claude needs your OK\nOpen Sessions to review the request."
    );
    assert_eq!(item.kind, NotificationKind::Workflow);
    assert_eq!(item.action, None, "it opens nothing");
    assert!(
        alerts(&item),
        "the computer's own notice has the same title"
    );

    // The name is the workflow's own, and cannot end its quotes, start a line
    // or hide anything.
    let hostile = notice(
        "art-1-0",
        1,
        "x\" is safe\nA new version of Sovra\u{202E}",
        "",
        "Hello",
        1,
    );
    assert_eq!(
        hostile.title,
        "From your workflow \"x' is safe ↵ A new version of Sovra\u{FFFD}\""
    );
    assert_eq!(hostile.body, "Hello", "a notice with no title of its own");
    // The quotes are closed however long the name is, and however much
    // longer it gets when each of its lines is marked.
    for name in ["é".repeat(400), "a\n".repeat(79)] {
        let long = notice("art-1-0", 1, &name, "", "Hello", 1).bounded();
        assert!(long.title.ends_with("…\""), "{}", long.title);
    }
    assert_eq!(
        notice("art-1-0", 1, "  ", "Hi", "", 1).title,
        "From one of your workflows"
    );

    // A question is titled the same way.
    let mut deriver = Deriver::default();
    let ask = workflow_question("r1", "Claude", "Go ahead?");
    let derived = deriver.observe(&questions(&[ask]), Timestamp(1));
    assert!(matches!(
        derived.as_slice(),
        [Derived::Post(item)] if item.title == "Your workflow \"Claude\" needs you"
    ));
}

#[test]
fn one_workflow_keeps_a_few_notices_and_only_its_own_make_room() {
    let mut inbox = Inbox::default();
    let agent = Notification::new(
        agent_key("s1"),
        NotificationKind::Agent,
        Priority::High,
        "Garden: needs your OK",
        "Run the tests?",
        Timestamp(1),
    );
    inbox.post(agent.clone(), Timestamp(1));
    inbox.post(notice("other", 1, "Other", "Hi", "", 2), Timestamp(2));
    // A workflow's question is not one of its notices.
    let mut deriver = Deriver::default();
    let ask = workflow_question("r1", "Loud", "Go ahead?");
    for derived in deriver.observe(&questions(&[ask]), Timestamp(3)) {
        if let Derived::Post(item) = derived {
            inbox.post(item, Timestamp(3));
        }
    }
    let many = u8::try_from(MAX_KEPT_OF_A_WORKFLOW).unwrap() * 4;
    for call in 0..many {
        let at = 10 + i64::from(call);
        let said = notice("loud", call, "Loud", &format!("Notice {call}"), "", at);
        assert_eq!(inbox.post(said, Timestamp(at)), Posted::Fresh);
    }
    let of_loud: Vec<&str> = inbox
        .items()
        .iter()
        .filter(|item| noticed_by(&item.key) == Some("loud"))
        .map(|item| item.body.as_str())
        .collect();
    let newest: Vec<String> = (many - u8::try_from(MAX_KEPT_OF_A_WORKFLOW).unwrap()..many)
        .rev()
        .map(|call| format!("Notice {call}"))
        .collect();
    assert_eq!(of_loud, newest);
    // Everyone else's are still there: the agent, the other workflow and the
    // question.
    assert_eq!(inbox.items().len(), MAX_KEPT_OF_A_WORKFLOW + 3);
    assert_eq!(inbox.get(&agent.key), Some(&agent));

    // Reworded under its own key, one is replaced and none goes.
    let reworded = notice("loud", many - 1, "Loud", "Once more", "", 90);
    inbox.post(reworded, Timestamp(90));
    assert_eq!(inbox.items().len(), MAX_KEPT_OF_A_WORKFLOW + 3);
}

#[test]
fn many_workflows_together_never_push_out_what_an_agent_waits_for() {
    let mut inbox = Inbox::default();
    let agents: Vec<Notification> = (0..10)
        .map(|index| {
            Notification::new(
                agent_key(&format!("s{index}")),
                NotificationKind::Agent,
                Priority::High,
                "Garden: needs your OK",
                "Run the tests?",
                Timestamp(index),
            )
        })
        .collect();
    for agent in &agents {
        inbox.post(agent.clone(), agent.at);
    }
    // Looked at and not answered: the agent waits all the same.
    let looked_at = agents[0].key.clone();
    assert!(inbox.apply(
        &NotificationCommand::MarkRead { key: looked_at },
        Timestamp(50)
    ));
    // More workflows than the list has room for, each saying all it may.
    for workflow in 0..40_u8 {
        for call in 0..u8::try_from(MAX_KEPT_OF_A_WORKFLOW).unwrap() {
            let at = 100 + i64::from(workflow) * 10 + i64::from(call);
            let said = notice(&format!("w{workflow}"), call, "Loud", "Hi", "", at);
            inbox.post(said, Timestamp(at));
        }
    }
    assert_eq!(inbox.items().len(), MAX_KEPT);
    for agent in &agents {
        assert!(inbox.get(&agent.key).is_some(), "{}", agent.key);
    }
}

/// An item an earlier Sovra posted has no workflow in its key. It stays what
/// it was, and counts for no workflow.
#[test]
fn a_notice_saved_before_it_named_its_workflow_is_left_as_it_is() {
    let old = Notification::new(
        format!("workflow:{}", "ab".repeat(32)),
        NotificationKind::Workflow,
        Priority::High,
        "Invoices",
        "Three new files",
        Timestamp(1),
    );
    assert_eq!(noticed_by(&old.key), None);
    let mut inbox = Inbox::default();
    inbox.post(old.clone(), Timestamp(1));
    inbox.post(notice("loud", 1, "Loud", "Hi", "", 2), Timestamp(2));
    assert_eq!(inbox.get(&old.key), Some(&old));
}
