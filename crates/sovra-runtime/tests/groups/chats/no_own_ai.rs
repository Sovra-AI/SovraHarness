//! A computer that has no AI of its own and borrows one from its group: what it says when
//! a task, or a message from somebody else, cannot use that one.

use super::*;
use sovra_core::connections::ConnectionEvent;
use sovra_core::group::WorkSettings;
use sovra_core::{ScheduleCommand, ScheduleEvent};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_and_somebody_elses_message_say_why_no_borrowed_ai_answers() {
    let net = Arc::new(Network::default());
    let worked = Arc::new(Mutex::new(Vec::new()));
    let owner = Computer::start_with(&net, 243, Some(Arc::new(Lender("Family", worked.clone()))));
    owner.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "PC".into(),
    });
    owner.roster(|state| state.name == "Family").await;
    owner.send(GroupCommand::SetWork(WorkSettings {
        help_others: true,
        use_group: false,
    }));
    owner
        .wait(|event| match event {
            GroupEvent::Work { settings, .. } if settings.help_others => Some(()),
            _ => None,
        })
        .await;
    owner.send(invite("Dad"));
    let link = owner.link().await;

    let nothing = listening_ai(&Arc::default());
    let (services, _models) = with_ai_and_memory(&nothing, &Arc::new(Diary::default()));
    let folder = tempfile::tempdir().expect("tempdir");
    // Dad has chosen no AI.
    let dad = Computer::open_serving(
        &net,
        244,
        None,
        Arc::default(),
        Arc::default(),
        RuntimeServices {
            schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(
                folder.path().join("schedules.json"),
            ))),
            ..services
        },
    );
    // The last thing said once the saved choice of AI is read. Until then the answer is
    // that the settings are still loading.
    until(&dad, |event| {
        matches!(event, Event::Models(ModelEvent::LayaStatus(_))).then_some(())
    })
    .await;
    let run_a_task = async |name: &str| {
        (dad.client)
            .send(Command::Schedule(ScheduleCommand::Create {
                name: name.into(),
                cadence: "every day at 9".into(),
                prompt: "Add up the bills".into(),
                send: None,
            }))
            .expect("accepted");
        let id = until(&dad, |event| match event {
            Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) => (schedules.iter())
                .find(|item| item.name == name)
                .map(|item| item.id.clone()),
            _ => None,
        })
        .await;
        (dad.client)
            .send(Command::Schedule(ScheduleCommand::RunNow {
                id: id.clone(),
                session_id: None,
            }))
            .expect("accepted");
        // What stands on the Schedules page beside Didn't finish.
        until(&dad, |event| match event {
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) => (runs.iter())
                .find(|run| run.schedule_id == id)
                .and_then(|run| run.error.clone()),
            _ => None,
        })
        .await
    };
    // In no group: the words everybody gets.
    let before = run_a_task("Alone").await;
    assert!(!before.to_lowercase().contains("group"), "{before}");

    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's PC".into(),
    });
    let family = dad.roster(|state| state.name == "Family").await.group;
    // Borrowing is off, so the group has nothing to do with it.
    assert_eq!(run_a_task("In a group").await, before);

    dad.send(GroupCommand::SetWork(WorkSettings {
        help_others: false,
        use_group: true,
    }));
    dad.groups(|groups| (groups.iter()).any(|one| one.group == family && one.can_borrow_ai))
        .await;
    let why = run_a_task("Borrowing").await;
    assert!(why.contains("scheduled task"), "{why}");
    assert!(why.contains("Connect an AI in Models"), "{why}");

    // Somebody else writes. No window shows that chat, so Connections says it.
    (dad.client)
        .send(Command::RunPrompt {
            context: None,
            session_id: sovra_core::connections::telegram_session_id("77"),
            prompt: "When do we meet?".into(),
        })
        .expect("accepted");
    let why = until(&dad, |event| match event {
        Event::Connections(ConnectionEvent::Notice(notice)) => Some(notice.clone()),
        _ => None,
    })
    .await;
    assert!(why.contains("message from somebody else"), "{why}");
    assert!(why.contains("Connect an AI in Models"), "{why}");
    assert_eq!(
        *worked.lock().expect("not poisoned"),
        [] as [&str; 0],
        "nothing was handed to Family"
    );
}
