//! The words of a scheduled task that the AI wrote from a group's notes: where they go
//! once the task runs.

use super::two_places::{ai_that, offers, tool_results};
use super::*;
use sovra_core::chat_group::NamedGroup;
use sovra_core::{EpisodeKind, ScheduleCommand, ScheduleEvent, ScheduleItem, WorkspaceState};

/// In a chat for Family the AI makes a task, and writes in it what Family's note says.
/// Gives back the task and the folder it is saved in.
async fn a_task_from_familys_notes(n: u8) -> (TwoGroups, ScheduleItem, tempfile::TempDir) {
    let folder = tempfile::tempdir().expect("tempdir");
    let file = folder.path().join("schedules.json");
    let two = TwoGroups::start(n)
        .await
        .with_this_ai(
            n,
            |heard| {
                ai_that(heard, |request| {
                    let asked = request.body.to_string().contains("Remind me");
                    if !asked || !tool_results(request).is_empty() {
                        return None;
                    }
                    let words = format!("Say that the boiler is serviced by {FAMILY_SAYS}");
                    if offers(request, "create_schedule") {
                        return Some((
                            "create_schedule",
                            json!({"name":"Boiler","cadence":"every day at 9","prompt":words}),
                        ));
                    }
                    (request.body.to_string().contains(FAMILY_SAYS)
                        && offers(request, "SchedulerAgent"))
                    .then(|| {
                        let ask = format!("Remind me every day at 9. {words}");
                        ("SchedulerAgent", json!({"request":ask}))
                    })
                })
            },
            |services| RuntimeServices {
                schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(file))),
                ..services
            },
        )
        .await;
    let question = "Remind me about the boiler with a scheduled task";
    let context =
        ConversationContext::before_current_turn(&[ChatMessage::user("q", question, "now")]);
    two.dad
        .client
        .send(Command::RunPrompt {
            context: Some(context.for_chat(ChatFor::Group(two.family))),
            session_id: "home".into(),
            prompt: question.into(),
        })
        .expect("accepted");
    let mut made = None;
    until(&two.dad, |event| match event {
        Event::AgentError { message, .. } => panic!("{message}"),
        Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) => {
            made = schedules.first().cloned().or(made.take());
            None
        }
        Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    let made = made.expect("the AI made a task");
    assert!(made.prompt.contains(FAMILY_SAYS), "{made:?}");
    assert_eq!(made.from_group.map(|from| from.group), Some(two.family));
    (two, made, folder)
}

/// The task runs by itself. Nobody typed its words, and they are Family's. What is
/// remembered as the person's own words is found by every other chat, also one for Work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_words_of_a_task_from_a_group_are_not_remembered_as_the_persons_own() {
    let (two, task, _folder) = a_task_from_familys_notes(70).await;
    two.dad
        .client
        .send(Command::Schedule(ScheduleCommand::RunNow {
            id: task.id,
            session_id: None,
        }))
        .expect("accepted");
    until(&two.dad, |event| match event {
        Event::AgentError { message, .. } => panic!("{message}"),
        Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    // Long enough for the queue to be written.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let said = two.diary.said.lock().expect("not poisoned");
    assert!(
        said.iter().any(|one| one.content.contains("Remind me")),
        "what the person typed is remembered: {said:?}"
    );
    let wrong: Vec<_> = (said.iter())
        .filter(|one| one.kind == EpisodeKind::UserMessage && one.content.contains(FAMILY_SAYS))
        .collect();
    assert!(
        wrong.is_empty(),
        "Family's words are remembered as the person's own: {wrong:?}"
    );
}

/// The chat that is open is for Work. On the Schedules page the person presses Run in
/// chat on the task that the AI wrote from Family's notes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_a_task_from_family_in_a_work_chat_tells_work_nothing() {
    let (two, task, _folder) = a_task_from_familys_notes(74).await;
    let mut window = WorkspaceState::new(1);
    window.set_my_groups(
        [(two.family, "Family"), (two.work, "Work")]
            .map(|(group, name)| NamedGroup {
                group,
                name: name.into(),
            })
            .to_vec(),
    );
    assert!(window.choose_chat_group(Some(two.work)));
    window.apply_event(&Event::Schedule(ScheduleEvent::Snapshot {
        schedules: vec![task.clone()],
        runs: Vec::new(),
        zone: sovra_core::LocalZone::utc(),
    }));
    // What `Shell::run_schedule_in_chat` does.
    let Some(prompt) = window.trigger_schedule(&task.id) else {
        return;
    };
    let command = window.prompt_command(&prompt);
    two.heard.lock().expect("not poisoned").clear();
    two.net.asked.lock().expect("not poisoned").clear();
    two.dad.client.send(command).expect("accepted");
    until(&two.dad, |event| match event {
        Event::AgentError { .. } | Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    let told: Vec<String> = (two.net.asked.lock().expect("not poisoned").iter())
        .filter(|(_, to, words)| *to == two.boss.device && words.contains(FAMILY_SAYS))
        .map(|(_, _, words)| words.clone())
        .collect();
    assert_eq!(
        told,
        [] as [String; 0],
        "Work's computer was sent what Family's note says"
    );
    let heard = two.heard.lock().expect("not poisoned").join("\n");
    assert!(
        !(heard.contains(FAMILY_SAYS) && heard.contains(WORK_SAYS)),
        "one turn was sent the words of both groups"
    );
}

/// Nobody typed them either way, and the helpers get a run as well as one AI does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_run_asks_by_itself_is_never_the_persons_words() {
    let folder = tempfile::tempdir().expect("tempdir");
    let file = folder.path().join("schedules.json");
    let two = TwoGroups::start(78)
        .await
        .with_this_ai(
            78,
            |heard| ai_that(heard, |_| None),
            |services| RuntimeServices {
                schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(file))),
                ..services
            },
        )
        .await;
    for prompt in ["Water the cactus", "/team water the cactus"] {
        two.dad
            .client
            .send(Command::Schedule(ScheduleCommand::Create {
                name: "Cactus".into(),
                cadence: "every day at 9".into(),
                prompt: prompt.into(),
                send: None,
            }))
            .expect("accepted");
        let id = until(&two.dad, |event| match event {
            Event::Schedule(ScheduleEvent::Created { schedule }) => Some(schedule.id.clone()),
            _ => None,
        })
        .await;
        two.heard.lock().expect("not poisoned").clear();
        two.dad
            .client
            .send(Command::Schedule(ScheduleCommand::RunNow {
                id: id.clone(),
                session_id: None,
            }))
            .expect("accepted");
        until(&two.dad, |event| match event {
            Event::AgentError { message, .. } => panic!("{message}"),
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) => runs
                .iter()
                .any(|run| run.schedule_id == id && run.finished_at.is_some())
                .then_some(()),
            _ => None,
        })
        .await;
        let heard = two.heard.lock().expect("not poisoned").join("\n");
        assert!(heard.contains("ater the cactus"), "it ran: {heard}");
    }
    // What the person types in the chat of a run is theirs.
    let typed = "The cactus is from Aunt Rose";
    let question = ChatMessage::user("q", typed, "now");
    two.dad
        .client
        .send(Command::RunPrompt {
            context: Some(ConversationContext::before_current_turn(&[question])),
            session_id: "sched-going-on".into(),
            prompt: typed.into(),
        })
        .expect("accepted");
    until(&two.dad, |event| match event {
        Event::AgentError { message, .. } => panic!("{message}"),
        Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let said = two.diary.said.lock().expect("not poisoned");
    let words: Vec<_> = (said.iter())
        .filter(|one| one.kind == EpisodeKind::UserMessage)
        .map(|one| one.content.as_str())
        .collect();
    assert_eq!(words, [typed]);
}

/// The chat of a run shows the task's words as a message of the person. Going on there
/// for another group leaves it out of what is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn going_on_after_a_run_keeps_its_words_with_their_group() {
    const MORE: &str = "Say the boiler thing shorter";
    let (two, task, _folder) = a_task_from_familys_notes(82).await;
    let mut window = WorkspaceState::new(1);
    window.set_my_groups(
        [(two.family, "Family"), (two.work, "Work")]
            .map(|(group, name)| NamedGroup {
                group,
                name: name.into(),
            })
            .to_vec(),
    );
    window.apply_event(&Event::Schedule(ScheduleEvent::Snapshot {
        schedules: vec![task.clone()],
        runs: Vec::new(),
        zone: sovra_core::LocalZone::utc(),
    }));
    window.apply_event(&Event::Schedule(ScheduleEvent::Fired {
        schedule_id: task.id.clone(),
        session_id: "sched-9-now-9".into(),
        name: task.name.clone(),
    }));
    assert!(window.select_thread("sched-9-now-9"));
    window.is_generating = false;
    window.typing(true);
    window.submit_prompt(MORE).expect("it is sent");
    for (chat_for, reads_it) in [
        (Some(two.work), false),
        (None, false),
        (Some(two.family), true),
    ] {
        window.choose_chat_group(chat_for);
        let (heard, asked) = two.turn(window.prompt_command(MORE)).await;
        assert_eq!(heard.contains(&task.prompt), reads_it, "{chat_for:?}");
        if chat_for == Some(two.work) {
            assert!(!heard.contains(FAMILY_SAYS), "{heard}");
            assert!(!asked.contains(&two.mum.device));
        }
    }
}
