//! What can still get out after words, tasks and projects were given a mark. Each test
//! fails for as long as the way is open.

use super::two_places::{HOUSE, ai_that, offers, tool_results};
use super::*;
use sovra_core::chat_group::NamedGroup;
use sovra_core::group::PersonId;
use sovra_core::projects::{BoardAction, BoardColumn};
use sovra_core::{EpisodeKind, ScheduleEvent, WorkspaceState};

/// Words that only one other person has seen.
const ONE_PERSON_SAYS: &str = "silver walnut";

pub(super) fn window_of(two: &TwoGroups, chat_for: GroupId) -> WorkspaceState {
    let mut window = WorkspaceState::new(1);
    window.set_my_groups(
        [(two.family, "Family"), (two.work, "Work")]
            .map(|(group, name)| NamedGroup {
                group,
                name: name.into(),
            })
            .to_vec(),
    );
    assert!(window.choose_chat_group(Some(chat_for)));
    window
}

/// Sends `words` from the window as a button does, and puts the whole answer in the
/// window. Gives back what the AI was sent and what was asked of which computer.
pub(super) async fn say(
    two: &TwoGroups,
    window: &mut WorkspaceState,
    words: &str,
    typed: bool,
) -> (String, Vec<(DeviceId, String)>) {
    let before = window.typing(typed);
    let prompt = window.submit_prompt(words).expect("sent");
    window.typing(before);
    two.heard.lock().expect("not poisoned").clear();
    two.net.asked.lock().expect("not poisoned").clear();
    (two.dad.client)
        .send(window.prompt_command(&prompt))
        .expect("accepted");
    let session = window.session_id.clone();
    tokio::time::timeout(WAIT, async {
        loop {
            let event = two.dad.events.recv().await.expect("runtime running");
            window.apply_event(&event);
            match event {
                Event::AgentCompleted { session_id } if session_id == session => break,
                Event::AgentError { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("an answer");
    let heard = two.heard.lock().expect("not poisoned").join("\n");
    let asked = two.net.asked.lock().expect("not poisoned");
    let asked = asked.iter().map(|(_, to, words)| (*to, words.clone()));
    (heard, asked.collect())
}

/// In a chat for Family the AI shows a card with a button, and writes on it what Family's
/// note says. Dad presses it. Gives back the window with the chat in it, and the button.
async fn a_button_with_familys_words(n: u8) -> (TwoGroups, WorkspaceState, String) {
    let two = TwoGroups::start(n)
        .await
        .with_this_ai(
            n,
            |heard| {
                ai_that(heard, |request| {
                    let body = request.body.to_string();
                    let may = body.contains("Who should I call")
                        && body.contains(FAMILY_SAYS)
                        && !body.contains(WORK_SAYS)
                        && offers(request, "render_confirm")
                        && tool_results(request).is_empty();
                    may.then(|| {
                        (
                            "render_confirm",
                            json!({
                                "title":"Boiler","message":"Shall I write it down?",
                                "confirm_action":"yes",
                                "confirm_label":format!("Call {FAMILY_SAYS} in March"),
                            }),
                        )
                    })
                })
            },
            |services| services,
        )
        .await;
    let mut window = window_of(&two, two.family);
    say(&two, &mut window, "Who should I call for the boiler?", true).await;
    let shown = serde_json::to_string(&window.messages).expect("the chat can be saved");
    let button = format!("Call {FAMILY_SAYS} in March");
    assert!(shown.contains(&button), "the AI's button is shown: {shown}");
    // What `Shell::send_ai_words` does with the label of the button.
    say(&two, &mut window, &button, false).await;
    (two, window, button)
}

/// The button's words are Family's. The person then makes the same chat one for Work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_the_ai_made_from_familys_notes_does_not_reach_a_turn_for_work() {
    let (two, mut window, button) = a_button_with_familys_words(90).await;
    assert!(window.choose_chat_group(Some(two.work)));
    let (heard, _) = say(&two, &mut window, "And when is the boiler serviced?", true).await;
    assert!(heard.contains(WORK_SAYS), "the turn reads Work's notes");
    let with_familys: Vec<serde_json::Value> = heard
        .lines()
        .filter_map(|body| serde_json::from_str::<serde_json::Value>(body).ok())
        .flat_map(|body| body["messages"].as_array().cloned().unwrap_or_default())
        .filter(|message| message.to_string().contains(FAMILY_SAYS))
        .collect();
    assert!(
        with_familys.is_empty(),
        "a turn for Work was sent the button {button:?} in: {with_familys:?}"
    );
}

/// What is remembered as the person's own words is found by every other chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_the_ai_made_from_familys_notes_is_not_remembered_as_the_persons_own() {
    let (two, _window, _) = a_button_with_familys_words(94).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let said = two.diary.said.lock().expect("not poisoned");
    assert!(
        said.iter().any(|one| one.content.contains("Who should I")),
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

/// The house is shared with two people, each by themselves. One of them wrote the details
/// of a task that is the person's. The AI is asked to change something about that task, in
/// each of the ways it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_a_task_does_not_give_the_ai_what_one_of_two_people_wrote_in_it() {
    const WAYS: [(&str, &str); 3] = [
        ("remind", "Please remind me of the boiler task on our board"),
        ("move", "Please move the boiler task to done on our board"),
        (
            "move_to_board",
            "Please put the boiler task on the board Garden",
        ),
    ];
    let with = |other: u8| Space::pair(PersonId([3; 32]), PersonId([other; 32]));
    let two = TwoGroups::with_projects(98, |family, _| {
        let at = sovra_core::Timestamp(1);
        let mut book = ProjectBook::default();
        book.create(HOUSE, "House", at).expect("created");
        for other in [4, 5] {
            let place = SharedPlace::new(family, with(other), HOUSE);
            book.add_shared_place(HOUSE, place, at).expect("shared");
        }
        let add = BoardAction::Add {
            title: "Pay for the boiler".into(),
            details: String::new(),
            column: BoardColumn::ToDo,
        };
        let before = book.change_board(HOUSE, 0, add, at).expect("added");
        let card = before.board.cards[0].id;
        let edit = BoardAction::Edit {
            id: card,
            title: "Pay for the boiler".into(),
            details: format!("From the {ONE_PERSON_SAYS} account"),
        };
        book.change_board(HOUSE, before.board.revision, edit, at)
            .expect("written");
        book.came_from(HOUSE, Some(&before), with(4), at)
            .expect("the details are one person's");
        book.create_board(HOUSE, "garden", "Garden", 0, at)
            .expect("a board");
        book.add_chat(HOUSE, "house-chat", at).expect("added");
        book
    })
    .await
    .with_this_ai(
        98,
        |heard| {
            ai_that(heard, |request| {
                if !offers(request, "change_project_board") || !tool_results(request).is_empty() {
                    return None;
                }
                let body = request.body.to_string();
                let (way, _) = WAYS.iter().find(|(_, asks)| body.contains(asks))?;
                Some((
                    "change_project_board",
                    match *way {
                        "move" => json!({"action":"move","revision":3,"id":1,"column":"done"}),
                        "remind" => json!({"action":"remind","id":1,"when":"tomorrow at 9am"}),
                        _ => json!({"action":"move_to_board","id":1,"board":"Garden"}),
                    },
                ))
            })
        },
        |services| services,
    )
    .await;
    let mut given = Vec::new();
    for (way, asks) in WAYS {
        let question = ChatMessage::user("q", asks, "now");
        let (heard, _) = two
            .turn(Command::RunPrompt {
                context: Some(ConversationContext::before_current_turn(&[question])),
                session_id: "house-chat".into(),
                prompt: asks.into(),
            })
            .await;
        assert!(heard.contains("Pay for the boiler"), "{way}: {heard}");
        assert!(
            heard.contains("call-change_project_board"),
            "{way}: {heard}"
        );
        if heard.contains(ONE_PERSON_SAYS) {
            given.push(way);
        }
    }
    assert_eq!(
        given,
        [] as [&str; 0],
        "the AI was given what one person wrote"
    );
}

/// Gran told Dad something alone. In his chat for Family the AI makes a task of it. Dad
/// presses Run in chat on that task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_a_task_with_one_persons_words_does_not_ask_the_whole_family() {
    let folder = tempfile::tempdir().expect("tempdir");
    let file = folder.path().join("schedules.json");
    let two = TwoGroups::start(102).await;
    two.mum.send(invite("Gran"));
    let gran = joined(&two.net, 106, two.mum.link().await, 3).await;
    gran.send(GroupCommand::Load);
    let roster = gran.roster(|state| state.people.len() == 3).await;
    let dad = roster.owner_of(&two.dad.device).expect("Dad").person;
    two.dad.send(GroupCommand::Switch { group: two.family });
    gran.send(GroupCommand::Share {
        text: format!("The boiler is paid from the {ONE_PERSON_SAYS} account"),
        about: Vec::new(),
        with: Some(dad),
    });
    two.dad.send(GroupCommand::Load);
    (two.dad)
        .knowledge(|details| has(details, ONE_PERSON_SAYS))
        .await;
    let two = two
        .with_this_ai(
            102,
            |heard| {
                ai_that(heard, |request| {
                    let body = request.body.to_string();
                    if !body.contains("Remind me") || !tool_results(request).is_empty() {
                        return None;
                    }
                    let words = format!("Pay for the boiler from the {ONE_PERSON_SAYS} account");
                    if offers(request, "create_schedule") {
                        return Some((
                            "create_schedule",
                            json!({"name":"Boiler","cadence":"every day at 9","prompt":words}),
                        ));
                    }
                    (body.contains(ONE_PERSON_SAYS) && offers(request, "SchedulerAgent")).then(
                        || {
                            let ask = format!("Remind me every day at 9. {words}");
                            ("SchedulerAgent", json!({"request":ask}))
                        },
                    )
                })
            },
            |services| RuntimeServices {
                schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(file))),
                ..services
            },
        )
        .await;
    let mut window = window_of(&two, two.family);
    let question = "Remind me to pay for the boiler with a scheduled task";
    say(&two, &mut window, question, true).await;
    let task = match window.schedules.first() {
        Some(task) => task.clone(),
        None => {
            until(&two.dad, |event| match event {
                Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) => {
                    schedules.first().cloned()
                }
                _ => None,
            })
            .await
        }
    };
    assert!(task.prompt.contains(ONE_PERSON_SAYS), "{task:?}");
    let mark = task.from_group.expect("the task has a mark");
    assert!(
        matches!(mark.seen_by, SeenBy::Only(Space::Pair { .. })),
        "only Dad and Gran know it: {mark:?}"
    );

    window.apply_event(&Event::Schedule(ScheduleEvent::Snapshot {
        schedules: vec![task.clone()],
        runs: Vec::new(),
        zone: sovra_core::LocalZone::utc(),
    }));
    // What `Shell::run_schedule_in_chat` does.
    let prompt = window.trigger_schedule(&task.id).expect("it runs");
    two.net.asked.lock().expect("not poisoned").clear();
    (two.dad.client)
        .send(window.prompt_command(&prompt))
        .expect("accepted");
    until(&two.dad, |event| match event {
        Event::AgentError { message, .. } => panic!("{message}"),
        Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    let told: Vec<String> = (two.net.asked.lock().expect("not poisoned").iter())
        .filter(|(_, to, words)| *to == two.mum.device && words.contains(ONE_PERSON_SAYS))
        .map(|(_, _, words)| words.clone())
        .collect();
    assert_eq!(
        told,
        [] as [String; 0],
        "Mum's computer was sent what Gran told Dad alone"
    );
}
