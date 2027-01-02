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
