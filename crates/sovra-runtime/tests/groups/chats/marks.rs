//! What a project chat's answers are marked with once the project is no longer shared, and
//! which later turns read them.

use super::two_places::{ADD_A_TASK, HOUSE, ai_that, live_at, offers, tool_results};
use super::*;
use sovra_core::group::{PersonId, ShareRequestId};
use sovra_core::projects::{LiveChoice, Project, ProjectCommand, ProjectEvent};

const TRIP: &str = "trip";
/// Words that only the two people who shared the project have seen.
const ONE_PERSON_SAYS: &str = "purple anchor";
const EARLIER: &str = "Who is paid for the boiler?";
/// Sent to Family to know that everything before it has arrived.
const LAST: &str = "sent after everything else";

impl TwoGroups {
    /// Switches Dad's computer off and on again, with this AI.
    pub(super) async fn with_this_ai(
        self,
        n: u8,
        ai: impl FnOnce(&Arc<Mutex<Vec<String>>>) -> Server,
        more_services: impl FnOnce(RuntimeServices) -> RuntimeServices,
    ) -> Self {
        let (store, more) = (self.dad.store.clone(), self.dad.more.clone());
        self.dad.switch_off().await;
        let server = ai(&self.heard);
        let (services, models) = with_ai_and_memory(&server, &self.diary);
        let dad =
            Computer::open_serving(&self.net, n + 2, None, store, more, more_services(services));
        dad.groups(|groups| groups.len() == 2).await;
        choose_the_ai(&dad).await;
        Self {
            dad,
            server,
            _models: models,
            ..self
        }
    }

    fn share(&self, project: &str, space: Space) {
        self.dad.send(GroupCommand::In {
            group: self.family,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: project.into(),
                space,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(1)),
            }),
        });
    }

    async fn changed(&self, fits: impl Fn(&Project) -> bool) {
        until(&self.dad, |event| match event {
            Event::Projects(ProjectEvent::Changed(project)) => fits(project).then_some(()),
            Event::Projects(ProjectEvent::Failed { message, .. }) => panic!("{message}"),
            Event::Group(group) => match &**group {
                GroupEvent::ShareFailed { problem, .. } => panic!("{}", problem.message()),
                _ => None,
            },
            _ => None,
        })
        .await;
    }

    /// Asks in the chat of the house after `history`. Gives back what the AI was sent, and
    /// the mark Sovra told the window to keep with this question.
    async fn ask_after(
        &self,
        history: &[ChatMessage],
        prompt: &str,
    ) -> (String, Option<FromGroup>) {
        let mut all = history.to_vec();
        all.push(ChatMessage::user(format!("q{}", all.len()), prompt, "now"));
        self.heard.lock().expect("not poisoned").clear();
        self.dad
            .client
            .send(Command::RunPrompt {
                context: Some(ConversationContext::before_current_turn(&all)),
                session_id: "house-chat".into(),
                prompt: prompt.into(),
            })
            .expect("accepted");
        let mut mark = None;
        until(&self.dad, |event| match event {
            Event::AgentError { message, .. } => panic!("{message}"),
            Event::ChatGroup(ChatGroupEvent::Using { from, .. }) => {
                mark = Some(*from);
                None
            }
            Event::AgentCompleted { .. } => Some(()),
            _ => None,
        })
        .await;
        (self.heard.lock().expect("not poisoned").join("\n"), mark)
    }
}

/// The chat as the window keeps it: the question with its mark, and the answer.
fn answered_with(mark: Option<FromGroup>) -> [ChatMessage; 2] {
    let mut question = ChatMessage::user("q0", EARLIER, "now");
    if let Some(mark) = mark {
        question.mark_from(mark);
    }
    let answer = format!("The house notes say: from the {ONE_PERSON_SAYS} account.");
    [
        question,
        ChatMessage::assistant("a0", &answer, "now", Vec::new()),
    ]
}

/// Mum shared the house with Dad alone, and that sharing has ended. Dad asks about it in
/// its chat and then moves the chat to the trip, which is live with everyone in Family.
/// The AI there is asked for a task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_one_person_wrote_does_not_reach_everyone_through_a_moved_chat() {
    let two = TwoGroups::with_projects(60, |family, _| {
        let at = sovra_core::Timestamp(1);
        let only_two = Space::pair(PersonId([3; 32]), PersonId([4; 32]));
        let place = SharedPlace::new(family, only_two, HOUSE);
        let about = format!("The boiler is paid from the {ONE_PERSON_SAYS} account");
        let mut book = ProjectBook::default();
        book.create(HOUSE, "House", at).expect("created");
        book.add_shared_place(HOUSE, place.clone(), at)
            .expect("shared");
        book.set_about(HOUSE, &about, at).expect("written");
        book.came_from(HOUSE, None, only_two, at)
            .expect("from the other person");
        book.forget_shared_place(HOUSE, Some(&place), at)
            .expect("the sharing ends");
        book.add_chat(HOUSE, "house-chat", at).expect("added");
        book.create(TRIP, "Trip", at).expect("created");
        book
    })
    .await
    .with_this_ai(
        60,
        |heard| {
            ai_that(heard, |request| {
                let body = request.body.to_string();
                let may = body.contains(ADD_A_TASK)
                    && body.contains(ONE_PERSON_SAYS)
                    && offers(request, "change_project_board")
                    && tool_results(request).is_empty();
                may.then(|| {
                    (
                        "change_project_board",
                        json!({
                            "action":"add","revision":0,"column":"to_do",
                            "title":format!("Boiler: use the {ONE_PERSON_SAYS} account"),
                        }),
                    )
                })
            })
        },
        |services| services,
    )
    .await;
    two.share(TRIP, Space::Group);
    live_at(&two.mum, |live| live.project_uid == TRIP).await;

    let (heard, mark) = two.ask_after(&[], EARLIER).await;
    assert!(
        heard.contains(ONE_PERSON_SAYS),
        "the house is read: {heard}"
    );
    assert!(mark.is_some(), "its answer is marked");

    two.dad
        .client
        .send(Command::Projects(ProjectCommand::AddChat {
            id: TRIP.into(),
            session_id: "house-chat".into(),
        }))
        .expect("accepted");
    two.changed(|project| project.id == TRIP && project.chats.iter().any(|c| c == "house-chat"))
        .await;
    let (heard, _) = two.ask_after(&answered_with(mark), ADD_A_TASK).await;

    // Everything Family was sent, until something that left after all of it.
    two.dad.send(GroupCommand::In {
        group: two.family,
        command: Box::new(GroupCommand::Share {
            text: LAST.into(),
            about: Vec::new(),
            with: None,
        }),
    });
    let mut boards = String::new();
    two.mum
        .wait(|event| match event {
            GroupEvent::LiveProjects(projects) => {
                boards = format!("{projects:?}");
                None
            }
            GroupEvent::Knowledge(details) => has(&details, LAST).then_some(()),
            _ => None,
        })
        .await;
    assert!(
        !boards.contains(ONE_PERSON_SAYS),
        "everyone in the group was sent what one person wrote for Dad. Its mark: {mark:?}"
    );
    assert!(
        !heard.contains(ONE_PERSON_SAYS),
        "the AI of a project that is live with everyone was sent it. Its mark: {mark:?}"
    );
}

/// Dad shares the house with Mum alone and later stops. Nothing else changes: it is the
/// same chat in the same project, and only Dad sees it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_chat_keeps_its_own_answers_when_sharing_with_one_person_ends() {
    let two = TwoGroups::with_a_house(64, &["house-chat"], |heard| ai_that(heard, |_| None)).await;
    two.mum.send(GroupCommand::Load);
    let roster = two.mum.roster(|state| state.people.len() == 2).await;
    let people: Vec<PersonId> = roster.people.keys().copied().collect();
    let only_two = Space::pair(people[0], people[1]);
    two.share(HOUSE, only_two);
    two.changed(|project| project.shared_places.iter().any(|p| p.space == only_two))
        .await;

    let (_, mark) = two.ask_after(&[], EARLIER).await;
    let history = answered_with(mark);
    let (heard, _) = two.ask_after(&history, QUESTION).await;
    assert!(
        heard.contains(ONE_PERSON_SAYS),
        "while it is shared, the AI has its own answer: {mark:?}"
    );

    two.dad
        .client
        .send(Command::Projects(ProjectCommand::StopSharing {
            id: HOUSE.into(),
            place: Some(Box::new(SharedPlace::new(two.family, only_two, HOUSE))),
        }))
        .expect("accepted");
    two.changed(|project| project.shared_places.is_empty())
        .await;
    let (heard, now) = two.ask_after(&history, QUESTION).await;
    assert!(
        heard.contains(ONE_PERSON_SAYS),
        "the AI lost its own earlier answer. It is marked {mark:?}, and this turn is {now:?}"
    );
}

/// The house is shared live with two people, each by themselves, and one of them wrote
/// its instructions. What the AI writes there goes to both, so it is not given them. Dad
/// sees them, also when he asks for them in the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_one_of_two_people_wrote_is_shown_to_the_person_and_not_to_the_ai() {
    let with = |other: u8| Space::pair(PersonId([3; 32]), PersonId([other; 32]));
    let two = TwoGroups::with_projects(86, |family, _| {
        let at = sovra_core::Timestamp(1);
        let mut book = ProjectBook::default();
        book.create(HOUSE, "House", at).expect("created");
        for other in [4, 5] {
            let place = SharedPlace::new(family, with(other), HOUSE);
            book.add_shared_place(HOUSE, place, at).expect("shared");
        }
        let about = format!("The boiler is paid from the {ONE_PERSON_SAYS} account");
        book.set_about(HOUSE, &about, at).expect("written");
        book.came_from(HOUSE, None, with(4), at)
            .expect("from one of them");
        book.add_chat(HOUSE, "house-chat", at).expect("added");
        book
    })
    .await;
    let (heard, mark) = two.ask_after(&[], EARLIER).await;
    assert!(heard.contains(EARLIER) && heard.contains("This chat is in the person's project"));
    assert!(
        !heard.contains(ONE_PERSON_SAYS),
        "the AI was given what one person wrote: {heard}"
    );
    assert!(heard.contains(sovra_core::chat_group::LEFT_OUT_OF_PROJECT));
    let all = FromGroup {
        group: two.family,
        seen_by: SeenBy::Everyone,
    };
    assert_eq!(mark, Some(all));

    let command = "Show project status";
    let question = ChatMessage::user("q", command, "now");
    two.dad
        .client
        .send(Command::RunPrompt {
            context: Some(ConversationContext::before_current_turn(&[question])),
            session_id: "house-chat".into(),
            prompt: command.into(),
        })
        .expect("accepted");
    let (mut shown, mut mark) = (String::new(), None);
    until(&two.dad, |event| match event {
        Event::AgentError { message, .. } => panic!("{message}"),
        Event::AgentChunk { text, .. } => {
            shown.push_str(text);
            None
        }
        Event::ChatGroup(ChatGroupEvent::Using { from, .. }) => {
            mark = Some(*from);
            None
        }
        Event::AgentCompleted { .. } => Some(()),
        _ => None,
    })
    .await;
    assert!(shown.contains(ONE_PERSON_SAYS), "{shown}");
    let few = FromGroup {
        seen_by: SeenBy::Only(with(4)),
        ..all
    };
    assert_eq!(mark, Some(few), "no AI of this project reads it back");
}
