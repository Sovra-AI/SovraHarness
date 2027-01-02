//! A chat uses one group at most. Two groups, each with a phrase of its own, on the
//! path a real message takes: the runtime, recall, and what the AI service is sent.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::http::{Reply, Request, Server};
use serde_json::json;
use sovra_core::chat_group::{ChatFor, ChatGroupEvent, FromGroup, SeenBy};
use sovra_core::group::{GroupId, Space};
use sovra_core::models::{
    Authentication, ModelCommand, ModelConnection, ModelError, ModelEvent, ModelKey,
    ModelPreferences, ModelSecret, ProviderKind,
};
use sovra_core::projects::{PROJECT_RECORD, ProjectBook, SharedPlace};
use sovra_core::teams::{TeamCommand, TeamRoom};
use sovra_core::{
    ChatMessage, ChatThread, ConversationContext, Episode, EpisodeId, FactId, MemoryCandidate,
    MemoryClaim, MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy,
    MemorySourceAdmission, MemorySourceReceipt, NewEpisode, NewFact, RecallQuery, RecalledFact,
};
use sovra_providers::{CompatibleProvider, CredentialStore, ModelRepository, SavedModels};
use sovra_runtime::ModelsConfig;

#[path = "chats/held_back.rs"]
mod held_back;
#[path = "chats/marks.rs"]
mod marks;
#[path = "chats/named_before.rs"]
mod named_before;
#[path = "chats/no_own_ai.rs"]
mod no_own_ai;
#[path = "chats/notebook_pages.rs"]
mod notebook_pages;
#[path = "chats/round_three.rs"]
mod round_three;
#[path = "chats/task_words.rs"]
mod task_words;
#[path = "chats/two_places.rs"]
mod two_places;
#[path = "chats/web_search_off.rs"]
mod web_search_off;
#[path = "chats/written_down.rs"]
mod written_down;

/// Words that only Mum's note in Family has, and only the boss's in Work.
const FAMILY_SAYS: &str = "zebra lantern";
const WORK_SAYS: &str = "copper falcon";
const QUESTION: &str = "When is the boiler serviced?";

#[derive(Default)]
struct NoKeys;
impl CredentialStore for NoKeys {
    fn get(&self, _: &str) -> Result<ModelSecret, ModelError> {
        Ok(ModelSecret::default())
    }
    fn set(&self, _: &str, _: &ModelSecret) -> Result<(), ModelError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), ModelError> {
        Ok(())
    }
}

/// What Dad's computer remembers by itself: nothing, with remembering on.
#[derive(Default)]
struct Diary {
    /// The disk is full: nothing about a project can be saved.
    full: std::sync::atomic::AtomicBool,
    projects: Vec<sovra_core::projects::Project>,
    /// Projects that were saved since, by their id.
    saved: Mutex<BTreeMap<String, String>>,
    chats: Mutex<BTreeMap<String, ChatThread>>,
    admitted: Mutex<Vec<MemorySourceAdmission>>,
    /// What was given to be remembered as the person's own words.
    said: Mutex<Vec<NewEpisode>>,
}

fn unused<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("unused in this test".into()))
}

#[async_trait::async_trait]
impl sovra_core::MemoryStore for Diary {
    async fn admit_memory_source(
        &self,
        source: MemorySourceAdmission,
    ) -> Result<MemorySourceReceipt, MemoryError> {
        let mut admitted = self.admitted.lock().expect("not poisoned");
        let receipt = MemorySourceReceipt {
            source_id: EpisodeId(format!("episode:{}", admitted.len())),
            version: source.version,
            has_processing_job: false,
        };
        admitted.push(source);
        Ok(receipt)
    }
    async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
        let mut chats = self.chats.lock().expect("not poisoned");
        chats.insert(thread.id.clone(), thread.clone());
        Ok(())
    }
    async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
        let chats = self.chats.lock().expect("not poisoned");
        Ok(chats.values().cloned().collect())
    }
    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let of_kind = self.projects.iter().filter(|_| kind == PROJECT_RECORD);
        let saved = self.saved.lock().expect("not poisoned");
        (of_kind.skip(offset).take(limit))
            .map(|project| {
                if let Some(saved) = saved.get(&project.id) {
                    return Ok(saved.clone());
                }
                let row = project.row();
                row.map(|row| row.record_json)
                    .map_err(|error| MemoryError::Backend(error.0))
            })
            .collect()
    }
    async fn save_record(
        &self,
        row: &sovra_core::records::RecordRow,
        _: u64,
    ) -> Result<(), MemoryError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(MemoryError::Backend("the disk is full".into()));
        }
        if row.kind == PROJECT_RECORD {
            let mut saved = self.saved.lock().expect("not poisoned");
            saved.insert(row.id.clone(), row.record_json.clone());
        }
        Ok(())
    }
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: true,
            generation: 1,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn enqueue_memory(&self, input: MemoryInput) -> Result<EpisodeId, MemoryError> {
        self.said.lock().expect("not poisoned").push(input.episode);
        unused()
    }
    async fn claim_memory(
        &self,
        _: sovra_core::Timestamp,
    ) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: sovra_core::Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: sovra_core::Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unused()
    }
    async fn fail_memory(
        &self,
        _: &MemoryClaim,
        _: &str,
        _: sovra_core::Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unused()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unused()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unused()
    }
    async fn invalidate_fact(
        &self,
        _: &FactId,
        _: sovra_core::Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
}

/// One text file that a message can bring.
struct OneFile;
impl sovra_core::files::FileStore for OneFile {
    fn prepare(
        &self,
        id: &str,
        _: &std::path::Path,
    ) -> Result<sovra_core::files::Attachment, sovra_core::files::FileError> {
        self.load(id).map(|file| file.attachment)
    }
    fn load(
        &self,
        id: &str,
    ) -> Result<sovra_core::files::FileContent, sovra_core::files::FileError> {
        Ok(sovra_core::files::FileContent {
            raw: None,
            attachment: sovra_core::files::Attachment {
                id: id.into(),
                name: "invoice.txt".into(),
                mime_type: "text/plain".into(),
                size_bytes: 42,
                purpose: sovra_core::files::ModelPurpose::Documents,
                sections: 1,
                note: None,
                thumbnail: Vec::new(),
            },
            text: "The invoice total is 93.".into(),
            media: Vec::new(),
        })
    }
    fn discard(&self, _: &str) -> Result<(), sovra_core::files::FileError> {
        Ok(())
    }
}

/// An AI service that writes down everything it is sent.
fn listening_ai(heard: &Arc<Mutex<Vec<String>>>) -> Server {
    let heard = heard.clone();
    Server::concurrent(move |request: &Request| {
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"chat-model","output_modalities":["text"]}]}),
            );
        }
        heard
            .lock()
            .expect("not poisoned")
            .push(request.body.to_string());
        let said = "Here is what I know.";
        if request.body["stream"] == true {
            Reply {
                status: 200,
                content_type: "text/event-stream",
                tail: None,
                body: format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"chat-model","choices":[{"index":0,"delta":{"role":"assistant","content":said},"finish_reason":null}]}),
                    json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"chat-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
                ),
            }
        } else {
            Reply::json(
                &json!({"id":"c","object":"chat.completion","created":1,"model":"chat-model","choices":[{"index":0,"message":{"role":"assistant","content":said},"finish_reason":"stop"}]}),
            )
        }
    })
}

struct ModelsFolder(std::path::PathBuf);
impl Drop for ModelsFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Dad's computer, in Family with Mum's and in Work with the boss's, both with a note
/// about the boiler and both with the question switch on.
struct TwoGroups {
    net: Arc<Network>,
    mum: Computer,
    boss: Computer,
    dad: Computer,
    family: GroupId,
    work: GroupId,
    heard: Arc<Mutex<Vec<String>>>,
    diary: Arc<Diary>,
    server: Server,
    _models: ModelsFolder,
}

fn with_ai_and_memory(server: &Server, diary: &Arc<Diary>) -> (RuntimeServices, ModelsFolder) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "sovra-group-chats-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let repository = ModelRepository::new(path.clone(), Arc::new(NoKeys), BTreeMap::new());
    let mut connection = ModelConnection::new("custom", ProviderKind::OpenAiCompatible);
    connection.base_url = format!("{}/v1", server.url());
    connection.authentication = Authentication::None;
    let mut preferences = ModelPreferences::default();
    preferences.agent_settings.memory_enabled = true;
    repository
        .save(&SavedModels {
            version: 1,
            connections: vec![connection],
            preferences,
        })
        .expect("models are saved");
    let store = diary.clone();
    let services = RuntimeServices {
        memory: Some(Box::new(move || {
            Box::pin(async move { Ok(store as Arc<dyn sovra_core::MemoryStore>) })
        })),
        models: Some(ModelsConfig {
            laya: None,
            hardware: None,
            readiness: None,
            repository,
            providers: vec![Arc::new(CompatibleProvider)],
        }),
        files: Some(Arc::new(OneFile)),
        ..RuntimeServices::default()
    };
    (services, ModelsFolder(path))
}

async fn choose_the_ai(computer: &Computer) {
    loop {
        computer
            .client
            .send(Command::Models(ModelCommand::Activate {
                key: ModelKey {
                    connection_id: "custom".into(),
                    model_id: "chat-model".into(),
                },
            }))
            .expect("accepted");
        let chosen = until(computer, |event| match event {
            Event::Models(ModelEvent::PreferencesChanged(p)) if p.active.is_some() => Some(true),
            // The list of models is still on its way.
            Event::Models(ModelEvent::Error(_)) => Some(false),
            _ => None,
        })
        .await;
        if chosen {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn until<T>(computer: &Computer, mut found: impl FnMut(&Event) -> Option<T>) -> T {
    tokio::time::timeout(WAIT, async {
        loop {
            let event = computer.events.recv().await.expect("runtime running");
            if let Some(found) = found(&event) {
                return found;
            }
        }
    })
    .await
    .expect("expected event in time")
}

async fn answers_questions(computer: &Computer) {
    computer.send(GroupCommand::SetFederated(
        sovra_core::group::FederatedSettings {
            answer: true,
            ..Default::default()
        },
    ));
    computer
        .wait(|event| match event {
            GroupEvent::Federated { settings, .. } if settings.answer => Some(()),
            _ => None,
        })
        .await;
}

impl TwoGroups {
    async fn start(n: u8) -> Self {
        Self::with_projects(n, |_, _| ProjectBook::default()).await
    }

    /// `projects` is given the ids of Family and Work.
    async fn with_projects(n: u8, projects: impl FnOnce(GroupId, GroupId) -> ProjectBook) -> Self {
        let net = Arc::new(Network::default());
        let mum = founded(&net, n).await;
        mum.send(GroupCommand::Share {
            text: format!("The boiler is serviced in March by {FAMILY_SAYS}"),
            about: Vec::new(),
            with: None,
        });
        mum.knowledge(|details| !details.is_empty()).await;
        mum.send(invite("Dad"));
        let to_family = mum.link().await;
        answers_questions(&mum).await;

        let boss = Computer::start(&net, n + 1);
        boss.send(GroupCommand::Create {
            name: "Work".into(),
            your_name: "Boss".into(),
            computer_name: "Office".into(),
        });
        boss.roster(|state| state.name == "Work").await;
        boss.send(GroupCommand::Share {
            text: format!("The boiler is serviced in June by {WORK_SAYS}"),
            about: Vec::new(),
            with: None,
        });
        boss.knowledge(|details| !details.is_empty()).await;
        boss.send(invite("David"));
        let to_work = boss.link().await;
        answers_questions(&boss).await;

        // Joined before the AI and the projects are there, because the projects
        // have to name the groups.
        let first = Computer::start(&net, n + 2);
        let mut ids = Vec::new();
        for (name, link) in [("Family", to_family), ("Work", to_work)] {
            first.send(GroupCommand::Join {
                link,
                computer_name: "Dad's PC".into(),
            });
            let group = first.roster(|state| state.name == name).await.group;
            first.knowledge(|details| !details.is_empty()).await;
            first.send(GroupCommand::In {
                group,
                command: Box::new(GroupCommand::SetFederated(
                    sovra_core::group::FederatedSettings {
                        ask: true,
                        ..Default::default()
                    },
                )),
            });
            first
                .wait(|event| match event {
                    GroupEvent::Federated { settings, .. } if settings.ask => Some(()),
                    _ => None,
                })
                .await;
            ids.push(group);
        }
        let (family, work) = (ids[0], ids[1]);
        let (store, more) = (first.store.clone(), first.more.clone());
        first.switch_off().await;

        let heard = Arc::default();
        let server = listening_ai(&heard);
        let diary = Arc::new(Diary {
            projects: projects(family, work).all().to_vec(),
            ..Diary::default()
        });
        let (services, models) = with_ai_and_memory(&server, &diary);
        let dad = Computer::open_serving(&net, n + 2, None, store, more, services);
        dad.groups(|groups| groups.len() == 2).await;
        choose_the_ai(&dad).await;
        Self {
            net,
            mum,
            boss,
            dad,
            family,
            work,
            heard,
            diary,
            server,
            _models: models,
        }
    }

    /// Sends one message, waits for its answer, and gives back everything the AI was
    /// sent for it, and who was asked a question.
    async fn turn(&self, command: Command) -> (String, Vec<DeviceId>) {
        self.heard.lock().expect("not poisoned").clear();
        self.net.asked.lock().expect("not poisoned").clear();
        self.dad.client.send(command).expect("accepted");
        until(&self.dad, |event| match event {
            Event::AgentError { message, .. } => panic!("{message}"),
            Event::AgentCompleted { .. }
            | Event::AgUi {
                event: sovra_core::AgUiEvent::RunFinished { .. },
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        let heard = self.heard.lock().expect("not poisoned").join("\n");
        assert!(heard.contains("boiler"), "the question reached the AI");
        let asked = self.net.asked.lock().expect("not poisoned");
        let asked = asked.iter().map(|(from, to, _)| {
            assert_eq!(*from, self.dad.device);
            *to
        });
        (heard, asked.collect())
    }

    async fn chat(&self, session: &str, chat_for: ChatFor) -> (String, Vec<DeviceId>) {
        let mut question = ChatMessage::user("question", QUESTION, "now");
        question.source = Some(EpisodeId("episode:question".into()));
        let context = ConversationContext::before_current_turn(&[question]);
        self.turn(Command::RunPrompt {
            context: Some(context.for_chat(chat_for)),
            session_id: session.into(),
            prompt: QUESTION.into(),
        })
        .await
    }
}

/// Neither group's words nor its name.
fn nothing_shared(heard: &str) {
    for words in [FAMILY_SAYS, WORK_SAYS, "Family", "\"Work\"", "Mum", "Boss"] {
        assert!(!heard.contains(words), "{words} reached the AI: {heard}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_just_me_chat_uses_no_group_and_its_question_stays_here() {
    let two = TwoGroups::start(201).await;
    // A chat nobody chose anything for, a caller that says nothing, and Just me.
    for (session, context) in [
        ("plain", Some(ConversationContext::default())),
        ("silent", None),
        (
            "just-me",
            Some(ConversationContext::default().for_chat(ChatFor::JustMe)),
        ),
    ] {
        let (heard, asked) = two
            .turn(Command::RunPrompt {
                context,
                session_id: session.into(),
                prompt: QUESTION.into(),
            })
            .await;
        nothing_shared(&heard);
        assert_eq!(asked, [], "{session}: the question left this computer");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_for_one_group_uses_that_group_and_asks_only_its_computers() {
    let two = TwoGroups::start(204).await;
    let (heard, asked) = two.chat("home", ChatFor::Group(two.family)).await;
    assert!(heard.contains(FAMILY_SAYS), "{heard}");
    assert!(!heard.contains(WORK_SAYS), "{heard}");
    assert!(!asked.is_empty() && asked.iter().all(|to| *to == two.mum.device));

    let (heard, asked) = two.chat("office", ChatFor::Group(two.work)).await;
    assert!(heard.contains(WORK_SAYS), "{heard}");
    assert!(!heard.contains(FAMILY_SAYS), "{heard}");
    assert!(!asked.is_empty() && asked.iter().all(|to| *to == two.boss.device));

    // The same chat, now for the other group: the first one's notes are gone.
    let (heard, _) = two.chat("home", ChatFor::Group(two.work)).await;
    assert!(heard.contains(WORK_SAYS) && !heard.contains(FAMILY_SAYS));

    // With this group's own switch off, its notes here are still used.
    two.dad.send(GroupCommand::In {
        group: two.family,
        command: Box::new(GroupCommand::SetFederated(
            sovra_core::group::FederatedSettings::default(),
        )),
    });
    let family_store = two.dad.store.clone();
    tokio::time::timeout(WAIT, async {
        while family_store.0.lock().expect("not poisoned").federated.ask {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the switch is saved");
    let (heard, asked) = two.chat("home", ChatFor::Group(two.family)).await;
    assert!(heard.contains(FAMILY_SAYS));
    assert_eq!(asked, [], "the switch of that group is off");

    // A group this computer is not in is no group.
    let (heard, asked) = two.chat("home", ChatFor::Group(GroupId([250; 32]))).await;
    nothing_shared(&heard);
    assert_eq!(asked, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_chat_follows_the_one_group_it_is_shared_with() {
    const IN_HOME: &str = "Ask about the teal kettle";
    let two = TwoGroups::with_projects(207, |family, work| {
        let mut book = ProjectBook::default();
        let at = sovra_core::Timestamp(1);
        for (id, group) in [("home", Some(family)), ("own", None)] {
            book.create(id, id, at).expect("created");
            book.add_chat(id, &format!("{id}-chat"), at).expect("added");
            if let Some(group) = group {
                let place = SharedPlace::new(group, Space::Group, id);
                book.add_shared_place(id, place, at).expect("shared");
            }
        }
        // The second group is refused, and the project stays the first one's.
        let second = SharedPlace::new(work, Space::Group, "home");
        assert!(book.add_shared_place("home", second, at).is_err());
        book.set_about("home", IN_HOME, at).expect("saved");
        book
    })
    .await;
    let (heard, asked) = two.chat("home-chat", ChatFor::Unchosen).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert!(heard.contains(IN_HOME));
    assert!(!asked.is_empty() && asked.iter().all(|to| *to == two.mum.device));

    // Shared with none, chosen against, or for a group it is not shared with. A Just me
    // chat still reads what is in its project. A chat that is set to another group than
    // its project is for reads neither, because its answer would be for both.
    for (session, chat_for, reads_the_project) in [
        ("own-chat", ChatFor::Unchosen, false),
        ("home-chat", ChatFor::JustMe, true),
        ("home-chat", ChatFor::Group(two.work), false),
    ] {
        let (heard, asked) = two.chat(session, chat_for).await;
        for words in [FAMILY_SAYS, WORK_SAYS] {
            assert!(!heard.contains(words), "{session} {chat_for:?}: {heard}");
        }
        assert_eq!(heard.contains(IN_HOME), reads_the_project, "{chat_for:?}");
        assert_eq!(asked, [], "{session} {chat_for:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_with_files_helpers_and_messaging_follow_the_same_rule() {
    let two = TwoGroups::start(210).await;
    let family = ChatFor::Group(two.family);
    let with_file = |session: &str, chat_for: ChatFor| Command::RunWithFiles {
        context: Some(ConversationContext::default().for_chat(chat_for)),
        session_id: session.into(),
        prompt: QUESTION.into(),
        attachment_ids: vec!["invoice".into()],
    };
    let helpers = |session: &str, chat_for: ChatFor| {
        Command::Teams(TeamCommand::Run {
            session_id: session.into(),
            prompt: QUESTION.into(),
            context: ConversationContext::default().for_chat(chat_for),
            room: TeamRoom::all_helpers(),
        })
    };
    for command in [
        with_file("files", ChatFor::Unchosen),
        helpers("team", ChatFor::Unchosen),
    ] {
        let (heard, asked) = two.turn(command).await;
        nothing_shared(&heard);
        assert_eq!(asked, []);
    }
    for command in [with_file("files", family), helpers("team", family)] {
        let (heard, asked) = two.turn(command).await;
        assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
        assert!(asked.iter().all(|to| *to == two.mum.device));
    }
    // Somebody writing on Telegram gets nothing, whatever the message claims.
    let session = sovra_core::connections::telegram_session_id("77");
    for command in [
        Command::RunPrompt {
            context: Some(ConversationContext::default().for_chat(family)),
            session_id: session.clone(),
            prompt: QUESTION.into(),
        },
        with_file(&session, family),
        helpers(&session, family),
    ] {
        two.heard.lock().expect("not poisoned").clear();
        two.net.asked.lock().expect("not poisoned").clear();
        two.dad.client.send(command).expect("accepted");
        // Such a turn ends at the phone service, which is not there. What the AI was
        // sent is what there is to wait for.
        let heard = tokio::time::timeout(WAIT, async {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let heard = two.heard.lock().expect("not poisoned").join("\n");
                if heard.contains("boiler") {
                    return heard;
                }
            }
        })
        .await
        .expect("the AI is asked");
        nothing_shared(&heard);
        assert_eq!(*two.net.asked.lock().expect("not poisoned"), []);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_choice_is_there_after_a_restart_and_goes_when_the_group_is_left() {
    let two = TwoGroups::start(213).await;
    let mut thread = ChatThread::new("home", sovra_core::Timestamp(1));
    thread.chat_for = ChatFor::Group(two.family);
    thread.messages.push(ChatMessage::user("m", "Hello", "now"));
    two.dad
        .client
        .send(Command::SaveChatThread {
            thread: Box::new(thread),
        })
        .expect("accepted");
    let (store, more) = (two.dad.store.clone(), two.dad.more.clone());
    two.dad.switch_off().await;

    let (services, models) = with_ai_and_memory(&two.server, &two.diary);
    let dad = Computer::open_serving(&two.net, 215, None, store, more, services);
    dad.groups(|groups| groups.len() == 2).await;
    choose_the_ai(&dad).await;
    dad.client.send(Command::LoadChatHistory).expect("accepted");
    let chat_for = until(&dad, |event| match event {
        Event::ChatHistoryLoaded { threads } => threads
            .iter()
            .find(|thread| thread.id == "home")
            .map(|thread| thread.chat_for),
        _ => None,
    })
    .await;
    assert_eq!(chat_for, ChatFor::Group(two.family));
    let two = TwoGroups {
        dad,
        _models: models,
        ..two
    };
    let (heard, asked) = two.chat("home", chat_for).await;
    assert!(heard.contains(FAMILY_SAYS) && !heard.contains(WORK_SAYS));
    assert!(asked.iter().all(|to| *to == two.mum.device));

    two.dad.send(GroupCommand::In {
        group: two.family,
        command: Box::new(GroupCommand::Leave),
    });
    two.dad.groups(|groups| groups.len() == 1).await;
    let (heard, asked) = two.chat("home", chat_for).await;
    nothing_shared(&heard);
    assert_eq!(asked, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_that_has_something_is_mentioned_without_asking_anyone() {
    let two = TwoGroups::start(216).await;
    let ask = |chat_for: ChatFor, prompt: &str| {
        two.heard.lock().expect("not poisoned").clear();
        two.net.asked.lock().expect("not poisoned").clear();
        let question = ChatMessage::user("question", prompt, "now");
        let context = ConversationContext::before_current_turn(&[question]).for_chat(chat_for);
        two.dad
            .client
            .send(Command::RunPrompt {
                context: Some(context),
                session_id: "plain".into(),
                prompt: prompt.into(),
            })
            .expect("accepted");
    };
    // Everything about groups that the window hears until the answer is done, and a
    // little after: the check runs beside the answer and can end later.
    let told = async || {
        let mut told = Vec::new();
        let mut done = false;
        while let Ok(event) = tokio::time::timeout(
            if done {
                Duration::from_millis(600)
            } else {
                WAIT
            },
            two.dad.events.recv(),
        )
        .await
        {
            match event.expect("runtime running") {
                Event::ChatGroup(event) => told.push(event),
                Event::AgentCompleted { .. } => done = true,
                _ => {}
            }
        }
        assert!(done, "the answer came");
        told
    };
    ask(ChatFor::Unchosen, QUESTION);
    let heard = told().await;
    let [
        ChatGroupEvent::Found {
            session_id,
            message,
            groups,
        },
    ] = heard.as_slice()
    else {
        panic!("one offer: {heard:?}");
    };
    assert_eq!(session_id, "plain");
    assert_eq!(message.as_deref(), Some("question"));
    let mut groups = groups.clone();
    groups.sort();
    let mut both = vec![two.family, two.work];
    both.sort();
    assert_eq!(groups, both);
    nothing_shared(&two.heard.lock().expect("not poisoned").join("\n"));
    assert_eq!(*two.net.asked.lock().expect("not poisoned"), []);

    // Nothing fits, the person said Just me, or the group is used already.
    ask(ChatFor::Unchosen, "Write a poem about the sea");
    assert_eq!(told().await, []);
    ask(ChatFor::JustMe, QUESTION);
    assert_eq!(told().await, []);
    ask(ChatFor::Group(two.family), QUESTION);
    assert_eq!(
        told().await,
        [ChatGroupEvent::Using {
            session_id: "plain".into(),
            message: Some("question".into()),
            from: FromGroup {
                group: two.family,
                seen_by: SeenBy::Everyone,
            },
        }]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_made_with_a_group_is_not_remembered_for_other_chats() {
    let two = TwoGroups::start(219).await;
    let replies = || -> Vec<bool> {
        let admitted = two.diary.admitted.lock().expect("not poisoned");
        admitted
            .iter()
            .filter(|source| !source.needs_extraction())
            .map(|source| source.dependencies.is_some())
            .collect()
    };
    let saved = async |count: usize| {
        tokio::time::timeout(WAIT, async {
            while replies().len() < count {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the reply is saved");
    };
    two.chat("plain", ChatFor::Unchosen).await;
    saved(1).await;
    two.chat("home", ChatFor::Group(two.family)).await;
    saved(2).await;
    assert_eq!(
        replies(),
        [true, false],
        "only a reply whose sources are all known can be found from another chat"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn earlier_answers_from_a_group_stay_out_once_the_chat_is_for_someone_else() {
    let two = TwoGroups::start(222).await;
    let mut question = ChatMessage::user("one", "Who looks after the heating?", "now");
    question.mark_from(FromGroup {
        group: two.family,
        seen_by: SeenBy::Everyone,
    });
    let history = [
        question,
        ChatMessage::assistant("two", "Mum wrote: purple anchor", "now", Vec::new()),
        ChatMessage::user("three", QUESTION, "now"),
    ];
    let ask = |chat_for: ChatFor| {
        two.turn(Command::RunPrompt {
            context: Some(ConversationContext::before_current_turn(&history).for_chat(chat_for)),
            session_id: "moved".into(),
            prompt: QUESTION.into(),
        })
    };
    let (heard, _) = ask(ChatFor::Group(two.family)).await;
    assert!(heard.contains("purple anchor"));
    for chat_for in [ChatFor::Unchosen, ChatFor::JustMe, ChatFor::Group(two.work)] {
        let (heard, _) = ask(chat_for).await;
        assert!(!heard.contains("purple anchor"), "{chat_for:?}: {heard}");
        assert!(heard.contains("Who looks after the heating?"));
    }
}

/// An AI on another computer that says who it was.
struct Lender(&'static str, Arc<Mutex<Vec<&'static str>>>);
#[async_trait::async_trait]
impl sovra_core::group::WorkModel for Lender {
    async fn answer(
        &self,
        _: sovra_core::group::ChatJob,
        out: &(dyn for<'a> Fn(&'a str) + Send + Sync),
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<(), sovra_core::group::WorkError> {
        self.1.lock().expect("not poisoned").push(self.0);
        out("Answered.");
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_borrowed_ai_is_never_one_of_another_group() {
    let net = Arc::new(Network::default());
    let worked = Arc::new(Mutex::new(Vec::new()));
    let lends = |use_group: bool, help_others: bool| {
        GroupCommand::SetWork(sovra_core::group::WorkSettings {
            help_others,
            use_group,
        })
    };
    let mut links = Vec::new();
    let mut owners = Vec::new();
    for (n, name) in [(225, "Family"), (226, "Work")] {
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
    let dad = Computer::start(&net, 227);
    let mut ids = Vec::new();
    for (name, link) in links {
        dad.send(GroupCommand::Join {
            link,
            computer_name: "Dad's PC".into(),
        });
        ids.push(dad.roster(|state| state.name == name).await.group);
    }
    let set = async |group: GroupId, on: bool| {
        dad.send(GroupCommand::In {
            group,
            command: Box::new(lends(on, false)),
        });
        dad.groups(|groups| {
            groups
                .iter()
                .any(|one| one.group == group && one.can_borrow_ai == on)
        })
        .await;
    };
    let ask = async |chat_for: ChatFor| {
        worked.lock().expect("not poisoned").clear();
        dad.client
            .send(Command::RunPrompt {
                context: Some(ConversationContext::default().for_chat(chat_for)),
                session_id: "chat".into(),
                prompt: QUESTION.into(),
            })
            .expect("accepted");
        let answered = reply(&dad, "chat").await;
        (answered, worked.lock().expect("not poisoned").clone())
    };
    let (family, work) = (ids[0], ids[1]);
    set(family, true).await;
    // The one group that lends is used, as it was switched on for.
    assert_eq!(ask(ChatFor::Unchosen).await.1, ["Family"]);
    assert_eq!(ask(ChatFor::Group(family)).await.1, ["Family"]);
    // A chat for Work is not handed to the family's computer.
    assert_eq!(ask(ChatFor::Group(work)).await.1, [] as [&str; 0]);
    set(work, true).await;
    assert_eq!(ask(ChatFor::Group(work)).await.1, ["Work"]);
    // Two could be meant, so neither is.
    assert_eq!(ask(ChatFor::Unchosen).await.1, [] as [&str; 0]);
    drop(owners);
}
