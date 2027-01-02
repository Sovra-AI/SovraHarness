//! Where the work on chats, live projects, borrowed AIs and picked-only skills meets: what
//! a chat for one group writes down, and where it goes from there.

use super::*;
use sovra_core::WorkspaceState;
use sovra_core::chat_group::NamedGroup;
use sovra_core::group::{GroupProblem, LiveProjectState, PersonId, ShareRequestId, WorkSettings};
use sovra_core::projects::{BoardAction, BoardColumn, LiveChoice};

pub(super) const HOUSE: &str = "house";
/// Words that only one other person has seen.
const ONE_PERSON_SAYS: &str = "silver walnut";
pub(super) const ADD_A_TASK: &str =
    "Please put it on our board, so that nobody forgets when the boiler is serviced";

/// A stand-in AI that uses the tool `act` names for a request, or else says it is done.
pub(super) fn ai_that<F>(heard: &Arc<Mutex<Vec<String>>>, act: F) -> Server
where
    F: Fn(&Request) -> Option<(&'static str, serde_json::Value)> + Send + Sync + 'static,
{
    let heard = heard.clone();
    Server::concurrent(move |request: &Request| {
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"chat-model","supported_parameters":["tools"],"output_modalities":["text"]}]}),
            );
        }
        heard
            .lock()
            .expect("not poisoned")
            .push(request.body.to_string());
        let (delta, why) = match act(request) {
            Some((name, arguments)) => (
                json!({"role":"assistant","tool_calls":[{
                    "index":0,"id":format!("call-{name}"),"type":"function",
                    "function":{"name":name,"arguments":arguments.to_string()},
                }]}),
                "tool_calls",
            ),
            None => (json!({"role":"assistant","content":"Done."}), "stop"),
        };
        let chunk = |delta: serde_json::Value, why: serde_json::Value| {
            json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"chat-model",
                "choices":[{"index":0,"delta":delta,"finish_reason":why}]})
        };
        if request.body["stream"] == true {
            Reply {
                status: 200,
                content_type: "text/event-stream",
                tail: None,
                body: format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    chunk(delta, json!(null)),
                    chunk(json!({}), json!(why)),
                ),
            }
        } else {
            Reply::json(
                &json!({"id":"c","object":"chat.completion","created":1,"model":"chat-model",
                    "choices":[{"index":0,"message":delta,"finish_reason":why}]}),
            )
        }
    })
}

pub(super) fn offers(request: &Request, name: &str) -> bool {
    (request.body["tools"].as_array().into_iter().flatten())
        .any(|tool| tool["function"]["name"] == name)
}

/// What the tools used so far in this turn gave back.
pub(super) fn tool_results(request: &Request) -> Vec<String> {
    (request.body["messages"].as_array().into_iter().flatten())
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].to_string())
        .collect()
}

/// An AI that does what it was asked with what it was given: it adds a task that says
/// what the shared note says.
pub(super) fn ai_that_adds_a_task(heard: &Arc<Mutex<Vec<String>>>) -> Server {
    ai_that(heard, |request| {
        let body = request.body.to_string();
        let words = [FAMILY_SAYS, WORK_SAYS]
            .into_iter()
            .find(|words| body.contains(words))?;
        let may = offers(request, "change_project_board") && tool_results(request).is_empty();
        may.then(|| {
            (
                "change_project_board",
                json!({
                    "action":"add","revision":0,"column":"to_do",
                    "title":format!("Boiler service by {words}"),
                }),
            )
        })
    })
}

pub(super) async fn live_at(computer: &Computer, fits: impl Fn(&LiveProjectState) -> bool) {
    computer
        .wait(|event| match event {
            GroupEvent::LiveProjects(projects) => projects.iter().any(&fits).then_some(()),
            _ => None,
        })
        .await;
}

impl TwoGroups {
    /// Dad's computer with one project that has these chats, and an AI that adds tasks.
    pub(super) async fn with_a_house(
        n: u8,
        chats: &'static [&'static str],
        ai: fn(&Arc<Mutex<Vec<String>>>) -> Server,
    ) -> Self {
        let two = Self::with_projects(n, |_, _| {
            let mut book = ProjectBook::default();
            let at = sovra_core::Timestamp(1);
            book.create(HOUSE, "House", at).expect("created");
            for chat in chats {
                book.add_chat(HOUSE, chat, at).expect("added");
            }
            book
        })
        .await;
        let (store, more) = (two.dad.store.clone(), two.dad.more.clone());
        two.dad.switch_off().await;
        let server = ai(&two.heard);
        let (services, models) = with_ai_and_memory(&server, &two.diary);
        let dad = Computer::open_serving(&two.net, n + 2, None, store, more, services);
        dad.groups(|groups| groups.len() == 2).await;
        choose_the_ai(&dad).await;
        Self {
            dad,
            server,
            _models: models,
            ..two
        }
    }

    pub(super) async fn ask(
        &self,
        session: &str,
        group: GroupId,
        prompt: &str,
    ) -> (String, Vec<DeviceId>) {
        let question = ChatMessage::user("question", prompt, "now");
        let context = ConversationContext::before_current_turn(&[question]);
        self.turn(Command::RunPrompt {
            context: Some(context.for_chat(ChatFor::Group(group))),
            session_id: session.into(),
            prompt: prompt.into(),
        })
        .await
    }
}

/// The project is shared live with Family and its chat is set to Family. Work is refused
/// the project, so a task the AI writes from Family's note reaches Family and never Work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_written_from_familys_notes_does_not_reach_work() {
    let two = TwoGroups::with_a_house(228, &["house-chat"], ai_that_adds_a_task).await;
    let share = |group, id: u64| {
        two.dad.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: HOUSE.into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(id)),
            }),
        });
    };
    share(two.family, 1);
    live_at(&two.mum, |live| live.project_uid == HOUSE).await;
    let refused = async |id: u64| {
        two.dad
            .wait(|event| match event {
                GroupEvent::ShareFailed {
                    request_id,
                    problem: GroupProblem::Other(words),
                    ..
                } if request_id == ShareRequestId(id) => Some(words),
                _ => None,
            })
            .await
    };
    share(two.work, 2);
    assert!(refused(2).await.contains("one group at most"));

    let (heard, asked) = two.ask("house-chat", two.family, ADD_A_TASK).await;
    // The chat itself keeps the promise: only Family's note, only Family asked.
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert!(asked.iter().all(|to| *to == two.mum.device), "{asked:?}");
    live_at(&two.mum, |live| {
        (live.cards.values()).any(|card| card.title.contains(FAMILY_SAYS))
    })
    .await;

    // Now that Family's words are in it, too. Something else sent to Work after it shows
    // that the project had its time to arrive.
    share(two.work, 3);
    assert!(refused(3).await.contains("one group at most"));
    two.dad.send(GroupCommand::In {
        group: two.work,
        command: Box::new(GroupCommand::Share {
            text: "after the task".into(),
            about: Vec::new(),
            with: None,
        }),
    });
    two.boss
        .wait(|event| match event {
            GroupEvent::LiveProjects(projects) => {
                assert_eq!(projects, [], "Work's computer was sent the project");
                None
            }
            GroupEvent::Knowledge(details) => {
                assert!(!has(&details, FAMILY_SAYS));
                has(&details, "after the task").then_some(())
            }
            _ => None,
        })
        .await;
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

/// One project that is shared with nobody, and two chats in it: one for Family and one
/// for Work. The first makes the project Family's. What it writes there is not read to
/// the second, which is for neither group from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_work_chat_is_not_told_what_familys_notes_said_in_the_same_project() {
    let two =
        TwoGroups::with_a_house(234, &["home-chat", "office-chat"], ai_that_adds_a_task).await;
    let (heard, _) = two.ask("home-chat", two.family, ADD_A_TASK).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    let (heard, asked) = two.ask("office-chat", two.work, QUESTION).await;
    assert!(
        !heard.contains(FAMILY_SAYS),
        "a chat for Work was sent what Family's note says"
    );
    assert!(
        !heard.contains(WORK_SAYS),
        "a project that is for Family read Work's notes"
    );
    assert_eq!(asked, [], "a second group was asked");
    // Outside the project the same chat is for Work, and for Work alone.
    let (heard, _) = two.ask("outside", two.work, QUESTION).await;
    assert!(heard.contains(WORK_SAYS) && !heard.contains(FAMILY_SAYS));
}

/// Two ordinary chats, in no project. The AI of the first saves a document from what
/// Family's note says; the AI of the second, for Work, looks through saved documents.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_work_chat_does_not_find_what_familys_notes_said_in_a_saved_document() {
    let writes_and_looks_up = |heard: &Arc<Mutex<Vec<String>>>| {
        ai_that(heard, |request| {
            if !tool_results(request).is_empty() {
                return None;
            }
            let body = request.body.to_string();
            if body.contains(FAMILY_SAYS) {
                return Some((
                    "save_artifact",
                    json!({
                        "title":"Boiler plan","kind":"document","language":"markdown",
                        "content":format!("The boiler is serviced by {FAMILY_SAYS}."),
                    }),
                ));
            }
            (body.contains(WORK_SAYS))
                .then(|| ("search_saved_artifacts", json!({"query":"boiler serviced"})))
        })
    };
    let two = TwoGroups::with_a_house(241, &[], writes_and_looks_up).await;
    let (heard, _) = two.ask("home", two.family, ADD_A_TASK).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    let (heard, _) = two.ask("office", two.work, QUESTION).await;
    assert!(heard.contains(WORK_SAYS) && heard.contains("search_saved_artifacts"));
    assert!(
        !heard.contains(FAMILY_SAYS),
        "one turn was sent the words of both groups"
    );
}

/// The chat is set to Work on the computer. Only Family lends its AI. The question typed
/// at the computer is handed to nobody. Sent from the person's phone into the same chat,
/// it is handed to Family's computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_message_in_a_chat_for_work_is_not_handed_to_familys_computer() {
    let net = Arc::new(Network::default());
    let worked = Arc::new(Mutex::new(Vec::new()));
    let lends = |use_group: bool, help_others: bool| {
        GroupCommand::SetWork(WorkSettings {
            help_others,
            use_group,
        })
    };
    let mut links = Vec::new();
    let mut owners = Vec::new();
    for (n, name) in [(231, "Family"), (232, "Work")] {
        let owner = Computer::start_with(&net, n, Some(Arc::new(Lender(name, worked.clone()))));
        owner.send(GroupCommand::Create {
            name: name.into(),
            your_name: format!("{name} owner"),
            computer_name: "PC".into(),
        });
        owner.roster(|state| state.name == name).await;
        owner.send(lends(false, true));
        owner
            .wait(|event| match event {
                GroupEvent::Work { settings, .. } if settings.help_others => Some(()),
                _ => None,
            })
            .await;
        owner.send(invite("Dad"));
        links.push((name, owner.link().await));
        owners.push(owner);
    }
    let dad = Computer::start(&net, 233);
    let mut ids = Vec::new();
    for (name, link) in links {
        dad.send(GroupCommand::Join {
            link,
            computer_name: "Dad's PC".into(),
        });
        ids.push(dad.roster(|state| state.name == name).await.group);
    }
    let (family, work) = (ids[0], ids[1]);
    dad.send(GroupCommand::In {
        group: family,
        command: Box::new(lends(true, false)),
    });
    dad.groups(|groups| (groups.iter()).any(|one| one.group == family && one.can_borrow_ai))
        .await;

    // What the window sends, made by the window's own state.
    let sent = |from_phone: bool| {
        let mut window = WorkspaceState::new(1);
        window.set_my_groups(
            [(family, "Family"), (work, "Work")]
                .map(|(group, name)| NamedGroup {
                    group,
                    name: name.into(),
                })
                .to_vec(),
        );
        assert!(window.choose_chat_group(Some(work)));
        window.sending_from_phone(from_phone);
        let prompt = window.submit_prompt(QUESTION).expect("sent");
        (window.session_id.clone(), window.prompt_command(&prompt))
    };
    for from_phone in [false, true] {
        worked.lock().expect("not poisoned").clear();
        let (session, command) = sent(from_phone);
        dad.client.send(command).expect("accepted");
        let _ = reply(&dad, &session).await;
        assert_eq!(
            *worked.lock().expect("not poisoned"),
            [] as [&str; 0],
            "from a phone: {from_phone}. A chat for Work was handed to Family's computer"
        );
    }
    drop(owners);
}

/// The person's own skills: one that only they start.
#[derive(Debug)]
pub(super) struct OwnSkills(pub(super) sovra_core::skills::Skill);

impl sovra_core::skills::SkillStore for OwnSkills {
    fn list(&self) -> Result<sovra_core::skills::SkillListing, sovra_core::skills::SkillError> {
        Ok(sovra_core::skills::SkillListing {
            skills: vec![self.0.clone()],
            issues: Vec::new(),
        })
    }
    fn save(&self, _: &sovra_core::skills::Skill) -> Result<(), sovra_core::skills::SkillError> {
        Ok(())
    }
    fn import(
        &self,
        _: &std::path::Path,
    ) -> Result<sovra_core::skills::Skill, sovra_core::skills::SkillError> {
        Err(sovra_core::skills::SkillError("unused".into()))
    }
    fn remove(&self, _: &str) -> Result<(), sovra_core::skills::SkillError> {
        Ok(())
    }
    fn resource(&self, _: &str, _: &str) -> Result<String, sovra_core::skills::SkillError> {
        Err(sovra_core::skills::SkillError("unused".into()))
    }
}

/// A skill set to run only when its person picks it. The AI cannot open it with
/// `load_skill`, so it makes a scheduled task of its shortcut and runs that task now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ai_cannot_start_a_skill_only_the_person_starts_through_a_schedule() {
    const STEPS: &str = "Read out the boiler maroon ledger";
    let mut skill = sovra_core::skills::SkillCatalog::default()
        .find("read-files")
        .expect("a built-in skill")
        .clone();
    skill.name = "pay-bills".into();
    skill.title = "Pay the bills".into();
    skill.instructions = STEPS.into();
    skill.builtin = false;
    skill.auto_apply = false;
    skill.aliases.clear();
    skill.tools.clear();
    skill.kind = sovra_core::skills::SkillKind::Procedure;
    assert!(skill.only_when_picked());

    let heard = Arc::new(Mutex::new(Vec::new()));
    let server = ai_that(&heard, |request| {
        if request.body.to_string().contains(STEPS) {
            return None;
        }
        let results = tool_results(request);
        if !offers(request, "create_schedule") {
            // The helper for schedules has the tools that make and start one.
            return (results.is_empty() && offers(request, "SchedulerAgent"))
                .then(|| ("SchedulerAgent", json!({"request":"Run /pay-bills"})));
        }
        match results.as_slice() {
            [] => Some((
                "create_schedule",
                json!({"name":"Bills","cadence":"every day at 9","prompt":"/pay-bills now"}),
            )),
            [made] => {
                let id = made.split("sched-").nth(1).map(|rest| {
                    rest.chars()
                        .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '-')
                        .collect::<String>()
                })?;
                Some(("run_schedule_now", json!({"id":format!("sched-{id}")})))
            }
            _ => None,
        }
    });
    let diary = Arc::new(Diary::default());
    let (services, _models) = with_ai_and_memory(&server, &diary);
    let folder = tempfile::tempdir().expect("tempdir");
    let computer = Computer::open_serving(
        &Arc::new(Network::default()),
        240,
        None,
        Arc::default(),
        Arc::default(),
        RuntimeServices {
            skills: Some(Arc::new(OwnSkills(skill))),
            schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(
                folder.path().join("schedules.json"),
            ))),
            ..services
        },
    );
    choose_the_ai(&computer).await;
    computer
        .client
        .send(Command::RunPrompt {
            context: None,
            session_id: "asking".into(),
            prompt: "Look at my scheduled tasks and sort out the boiler bill".into(),
        })
        .expect("accepted");
    // The turn itself, and the run it may have started.
    let mut ended = 0;
    let ran = tokio::time::timeout(Duration::from_secs(20), async {
        while ended < 2 {
            match computer.events.recv().await.expect("runtime running") {
                Event::AgentError { message, .. } => panic!("{message}"),
                Event::AgentCompleted { .. } => ended += 1,
                _ => {}
            }
        }
    })
    .await;
    let heard = heard.lock().expect("not poisoned").join("\n\n");
    assert!(
        heard.contains("create_schedule"),
        "the AI was offered schedules: {heard}"
    );
    assert!(
        !heard.contains(STEPS),
        "the AI started a skill only its person starts (ended {ended}, {ran:?})"
    );
}
