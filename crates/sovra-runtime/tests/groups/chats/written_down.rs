//! A project chat reads a group's notes only once the project is that group's, and only
//! what everyone the project is live with can read.

use super::two_places::{
    ADD_A_TASK, HOUSE, ai_that, ai_that_adds_a_task, live_at, offers, tool_results,
};
use super::*;
use sovra_core::code::{
    Before, CodeCommand, CodeEvent, FolderEntry, Found, GrepMatch, PathPattern, ProjectFileError,
    ProjectFiles,
};
use sovra_core::group::{LiveProjectState, ShareRequestId};
use sovra_core::projects::{LiveChoice, ProjectCommand, ProjectEvent};
use sovra_core::swarm::department::DepartmentId;

/// What only the people of Legal were told.
const LEGAL_SAYS: &str = "silver compass";

impl TwoGroups {
    fn share_the_house(&self, group: GroupId, request: u64) {
        self.dad.send(GroupCommand::In {
            group,
            command: Box::new(GroupCommand::ShareProjectLive {
                project_id: HOUSE.into(),
                space: Space::Group,
                choice: LiveChoice::default(),
                reviewed: None,
                request_id: Some(ShareRequestId(request)),
            }),
        });
    }

    /// Everything Work's computer hears about live projects until a note that was sent
    /// after all the rest is there.
    async fn what_work_was_sent(&self) -> Vec<LiveProjectState> {
        const LAST: &str = "sent after everything else";
        self.dad.send(GroupCommand::In {
            group: self.work,
            command: Box::new(GroupCommand::Share {
                text: LAST.into(),
                about: Vec::new(),
                with: None,
            }),
        });
        let mut sent = Vec::new();
        self.boss
            .wait(|event| match event {
                GroupEvent::LiveProjects(projects) => {
                    sent.extend(projects);
                    None
                }
                GroupEvent::Knowledge(details) => {
                    (details.iter().any(|one| one.text == LAST)).then_some(())
                }
                _ => None,
            })
            .await;
        sent
    }
}

/// The project is live with Work, and the person sets its
/// chat to Family. The project is Work's, so the chat reads nothing of Family's, and the
/// AI has nothing of theirs to write on the board Work sees.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_for_family_writes_nothing_in_a_project_that_is_live_with_work() {
    let two = TwoGroups::with_a_house(237, &["house-chat"], ai_that_adds_a_task).await;
    two.share_the_house(two.work, 1);
    live_at(&two.boss, |live| live.project_uid == HOUSE).await;
    let (heard, asked) = two.ask("house-chat", two.family, ADD_A_TASK).await;
    assert!(!heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert_eq!(asked, []);
    let sent = two.what_work_was_sent().await;
    assert!(sent.iter().all(|live| live.cards.is_empty()), "{sent:?}");
}

/// Both chats of one project are sent at the same moment, one for each group.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_chats_at_once_in_one_project_only_one_group_is_used() {
    let two =
        TwoGroups::with_a_house(242, &["home-chat", "office-chat"], ai_that_adds_a_task).await;
    for (session, group) in [("home-chat", two.family), ("office-chat", two.work)] {
        let question = ChatMessage::user(session, ADD_A_TASK, "now");
        let context = ConversationContext::before_current_turn(&[question]);
        two.dad
            .client
            .send(Command::RunPrompt {
                context: Some(context.for_chat(ChatFor::Group(group))),
                session_id: session.into(),
                prompt: ADD_A_TASK.into(),
            })
            .expect("accepted");
    }
    let mut ended = 0;
    until(&two.dad, |event| {
        match event {
            Event::AgentError { message, .. } => panic!("{message}"),
            Event::AgentCompleted { .. } => ended += 1,
            _ => {}
        }
        (ended == 2).then_some(())
    })
    .await;
    let heard = two.heard.lock().expect("not poisoned").join("\n");
    let asked: Vec<DeviceId> = (two.net.asked.lock().expect("not poisoned").iter())
        .map(|(_, to, _)| *to)
        .collect();
    let (words, other_words, owner) = if heard.contains(FAMILY_SAYS) {
        (FAMILY_SAYS, WORK_SAYS, two.mum.device)
    } else {
        (WORK_SAYS, FAMILY_SAYS, two.boss.device)
    };
    assert!(heard.contains(words), "one of them is used: {heard}");
    assert!(!heard.contains(other_words), "both groups were used");
    assert!(asked.iter().all(|to| *to == owner), "{asked:?}");
}

/// The project cannot be written down as Family's. Without that, a chat for Work could
/// later read there what this one writes, so the notes stay out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_that_cannot_be_saved_reads_no_groups_notes() {
    let two = TwoGroups::with_a_house(245, &["home-chat"], ai_that_adds_a_task).await;
    two.diary.full.store(true, Ordering::SeqCst);
    let (heard, asked) = two.ask("home-chat", two.family, QUESTION).await;
    assert!(!heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert_eq!(asked, []);
    two.diary.full.store(false, Ordering::SeqCst);
    let (heard, _) = two.ask("home-chat", two.family, QUESTION).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
}

/// Mum and Dad are in Legal, a part of Family. What the AI writes on a board that is live
/// with everyone in Family goes there by itself, so it reads only what everyone can.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_for_legal_does_not_reach_a_board_that_is_live_with_everyone() {
    let writes_all_it_reads = |heard: &Arc<Mutex<Vec<String>>>| {
        ai_that(heard, |request| {
            let body = request.body.to_string();
            let words: Vec<&str> = [FAMILY_SAYS, LEGAL_SAYS, WORK_SAYS]
                .into_iter()
                .filter(|words| body.contains(words))
                .collect();
            let may = offers(request, "change_project_board")
                && tool_results(request).is_empty()
                && !words.is_empty();
            may.then(|| {
                (
                    "change_project_board",
                    json!({
                        "action":"add","revision":0,"column":"to_do",
                        "title":format!("Boiler service by {}", words.join(" and ")),
                    }),
                )
            })
        })
    };
    let two = TwoGroups::with_a_house(248, &["house-chat"], writes_all_it_reads).await;
    let legal = DepartmentId::new("legal").expect("valid");
    two.mum.send(GroupCommand::Load);
    let roster = two.mum.roster(|state| state.people.len() == 2).await;
    two.mum.send(GroupCommand::SetDepartment {
        slug: legal.clone(),
        name: "Legal".into(),
        members: roster.people.keys().copied().collect(),
    });
    two.mum.roster(|state| !state.departments.is_empty()).await;
    let department = sovra_core::group::department_ref(&two.family, &legal);
    two.mum.send(GroupCommand::ShareInDepartment {
        department,
        text: format!("The boiler is serviced with the {LEGAL_SAYS} contract"),
        about: Vec::new(),
    });
    // It is here once a chat outside the project reads it. Dad may read it, after all.
    tokio::time::timeout(WAIT, async {
        while !(two.ask("outside", two.family, QUESTION).await.0).contains(LEGAL_SAYS) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Legal's note arrives");

    two.share_the_house(two.family, 1);
    live_at(&two.mum, |live| live.project_uid == HOUSE).await;
    let (heard, _) = two.ask("house-chat", two.family, ADD_A_TASK).await;
    assert!(
        heard.contains(FAMILY_SAYS),
        "what everyone can read is read"
    );
    assert!(
        !heard.contains(LEGAL_SAYS),
        "Legal's note was read: {heard}"
    );
    live_at(&two.mum, |live| {
        let board = format!("{:?}", live.cards);
        assert!(!board.contains(LEGAL_SAYS), "everyone was sent it: {board}");
        board.contains(FAMILY_SAYS)
    })
    .await;
}

/// The same project, live with Legal alone: everyone who sees it may read both notes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_board_that_is_live_with_legal_alone_reads_legals_notes_too() {
    let legal = DepartmentId::new("legal").expect("valid");
    let two = TwoGroups::with_projects(251, |family, _| {
        let mut book = ProjectBook::default();
        let at = sovra_core::Timestamp(1);
        let space = Space::Department {
            id: sovra_core::group::department_ref(&family, &legal),
        };
        book.create(HOUSE, "House", at).expect("created");
        book.add_chat(HOUSE, "house-chat", at).expect("added");
        let place = SharedPlace::new(family, space, HOUSE);
        book.add_shared_place(HOUSE, place, at).expect("shared");
        book
    })
    .await;
    two.mum.send(GroupCommand::Load);
    let roster = two.mum.roster(|state| state.people.len() == 2).await;
    two.mum.send(GroupCommand::SetDepartment {
        slug: legal.clone(),
        name: "Legal".into(),
        members: roster.people.keys().copied().collect(),
    });
    two.mum.roster(|state| !state.departments.is_empty()).await;
    two.mum.send(GroupCommand::ShareInDepartment {
        department: sovra_core::group::department_ref(&two.family, &legal),
        text: format!("The boiler is serviced with the {LEGAL_SAYS} contract"),
        about: Vec::new(),
    });
    tokio::time::timeout(WAIT, async {
        loop {
            let (heard, _) = two.chat("house-chat", ChatFor::Unchosen).await;
            assert!(heard.contains(FAMILY_SAYS), "the whole group's note too");
            if heard.contains(LEGAL_SAYS) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Legal's note is read");
}

/// A coding project with no files in it.
#[derive(Debug)]
struct NoFiles;

fn no_file<T>(relative: &str) -> Result<T, ProjectFileError> {
    Err(ProjectFileError::NotFound(relative.to_owned()))
}

fn nothing<T>() -> Found<T> {
    Found {
        items: Vec::new(),
        truncated: false,
    }
}

impl ProjectFiles for NoFiles {
    fn read_text(&self, _: &str, relative: &str) -> Result<String, ProjectFileError> {
        no_file(relative)
    }
    fn list(&self, _: &str, _: &str) -> Result<Found<FolderEntry>, ProjectFileError> {
        Ok(nothing())
    }
    fn glob(
        &self,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError> {
        Ok(nothing())
    }
    fn grep(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<GrepMatch>, ProjectFileError> {
        Ok(nothing())
    }
    fn write(&self, _: &str, relative: &str, _: &[u8]) -> Result<(), ProjectFileError> {
        no_file(relative)
    }
    fn write_text_checked(
        &self,
        _: &str,
        relative: &str,
        _: Option<&str>,
        _: &str,
        _: bool,
    ) -> Result<Option<Before>, ProjectFileError> {
        no_file(relative)
    }
    fn snapshot(&self, _: &str, relative: &str) -> Result<Before, ProjectFileError> {
        no_file(relative)
    }
    fn restore(&self, _: &str, relative: &str, _: &Before) -> Result<(), ProjectFileError> {
        no_file(relative)
    }
}

/// Dad's computer with Code, and an AI that looks in the saved notes once per request.
struct Coding {
    two: TwoGroups,
    /// Where Code keeps its sessions, and the folder the person codes in.
    kept: tempfile::TempDir,
    folder: tempfile::TempDir,
    /// The models folder of each start.
    models: Vec<ModelsFolder>,
}

impl Coding {
    async fn start(n: u8) -> Self {
        let folder = tempfile::tempdir().expect("tempdir");
        let linked = Self::path(&folder);
        let two = TwoGroups::with_projects(n, |family, work| {
            let mut book = ProjectBook::default();
            let at = sovra_core::Timestamp(1);
            for (id, group) in [("home", family), ("site", work)] {
                book.create(id, id, at).expect("created");
                let place = SharedPlace::new(group, Space::Group, id);
                book.add_shared_place(id, place, at).expect("shared");
            }
            book.set_code_link("home", &linked, true, at)
                .expect("linked");
            book
        })
        .await;
        let server = ai_that(&two.heard, |request| {
            let last = request.body["messages"].as_array()?.last()?;
            (last["role"] == "user" && offers(request, "search_knowledge"))
                .then(|| ("search_knowledge", json!({"query": "boiler serviced"})))
        });
        let kept = tempfile::tempdir().expect("tempdir");
        let mut coding = Self {
            two: TwoGroups { server, ..two },
            kept,
            folder,
            models: Vec::new(),
        };
        coding.restart().await;
        coding
    }

    fn path(folder: &tempfile::TempDir) -> String {
        let path = folder.path().canonicalize().expect("a real path");
        path.to_string_lossy().into_owned()
    }

    async fn restart(&mut self) {
        let two = &mut self.two;
        let (store, more) = (two.dad.store.clone(), two.dad.more.clone());
        let device = two.dad.device.0[0];
        two.dad.stop().await;
        let (services, models) = with_ai_and_memory(&two.server, &two.diary);
        let services = RuntimeServices {
            code: Some(sovra_runtime::CodeConfig {
                // Made by Sovra, so that only its owner can open it.
                directory: self.kept.path().join("code"),
                files: Some(Arc::new(NoFiles)),
                global_instructions: Vec::new(),
                global_commands: None,
                global_config: None,
                variables: Arc::default(),
                projects: None,
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
            }),
            ..services
        };
        two.dad = Computer::open_serving(&two.net, device, None, store, more, services);
        self.models.push(models);
        two.dad.groups(|groups| groups.len() == 2).await;
        choose_the_ai(&two.dad).await;
    }

    fn send(&self, command: CodeCommand) {
        let sent = self.two.dad.client.send(Command::Code(command));
        sent.expect("accepted");
    }

    async fn until_code<T>(&self, mut found: impl FnMut(&CodeEvent) -> Option<T>) -> T {
        until(&self.two.dad, |event| match event {
            Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
            Event::Code(event) => found(event),
            _ => None,
        })
        .await
    }

    async fn open(&self) -> String {
        self.send(CodeCommand::Open {
            folder: Self::path(&self.folder),
        });
        self.until_code(|event| match event {
            CodeEvent::Opened(session) => Some(session.id.clone()),
            _ => None,
        })
        .await
    }

    /// One request, and all the AI was sent for it.
    async fn ask(&self, session: &str) -> String {
        self.two.heard.lock().expect("not poisoned").clear();
        self.send(CodeCommand::Send {
            session_id: session.to_owned(),
            prompt: QUESTION.into(),
        });
        self.until_code(|event| match event {
            CodeEvent::TurnEnded {
                session_id, error, ..
            } if session_id == session => {
                assert_eq!(*error, None);
                Some(())
            }
            _ => None,
        })
        .await;
        let heard = self.two.heard.lock().expect("not poisoned").join("\n");
        assert!(heard.contains("search_knowledge"), "it looked: {heard}");
        heard
    }

    async fn link(&self, project: &str, linked: bool) {
        let command = ProjectCommand::SetCodeLink {
            id: project.into(),
            folder: Self::path(&self.folder),
            linked,
        };
        let sent = self.two.dad.client.send(Command::Projects(command));
        sent.expect("accepted");
        until(&self.two.dad, |event| match event {
            Event::Projects(ProjectEvent::Changed(changed)) if changed.id == project => Some(()),
            _ => None,
        })
        .await;
    }
}

/// The folder is Family's, and later Work's. The conversation that was given Family's
/// notes still holds them, so it is not given Work's too, also after Sovra was closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_coding_session_uses_one_groups_notes_also_after_a_restart() {
    const A_NEW_ONE: &str = "a new session in this project can use them";
    let mut coding = Coding::start(216).await;
    let first = coding.open().await;
    let heard = coding.ask(&first).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert!(!heard.contains(A_NEW_ONE), "{heard}");

    coding.link("home", false).await;
    coding.link("site", true).await;
    let heard = coding.ask(&first).await;
    assert!(!heard.contains(WORK_SAYS), "both groups' notes: {heard}");
    assert!(heard.contains(A_NEW_ONE), "{heard}");

    coding.restart().await;
    coding.send(CodeCommand::Resume {
        session_id: first.clone(),
    });
    let heard = coding.ask(&first).await;
    assert!(!heard.contains(WORK_SAYS), "after a restart: {heard}");
    assert!(heard.contains(A_NEW_ONE), "{heard}");

    // What it says is true.
    let second = coding.open().await;
    let heard = coding.ask(&second).await;
    assert!(heard.contains(WORK_SAYS) && !heard.contains(FAMILY_SAYS));
}
