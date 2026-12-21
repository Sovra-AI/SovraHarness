//! Projects with the real store, the real folder index and a stand-in AI that
//! records everything it is sent. What reaches the AI is what is tested.

use super::*;
use sovra_core::file_index::{FileIndex, IndexEvent, IndexStatus};
use sovra_core::projects::{Project, ProjectCommand, ProjectEvent, SourceKind};

const QUESTION: &str = "What do my files say about the marble worktop?";

impl Fixture {
    fn with_tools() -> Self {
        let fixture = Self::new();
        let mut saved = fixture.repository.load().unwrap();
        saved.preferences.agent_settings.tools_enabled = true;
        fixture.repository.save(&saved).unwrap();
        fixture
    }

    fn index(&self) -> Arc<dyn FileIndex> {
        Arc::new(sovra_files::LocalFileIndex::new(self.root.join("index")))
    }

    /// Everything sent to the AI since the last call, without extraction.
    fn sent(&self) -> String {
        let mut requests = self.server.requests.lock().unwrap();
        let text = requests
            .iter()
            .filter(|request| !is_extraction(request))
            .map(|request| request.body.to_string())
            .collect();
        requests.clear();
        text
    }
}

impl Driver {
    fn project(&mut self, command: ProjectCommand) -> Project {
        self.send(Command::Projects(command));
        self.changed()
    }
    fn changed(&mut self) -> Project {
        let Event::Projects(ProjectEvent::Changed(project)) = self.wait(|event| {
            assert!(
                !matches!(event, Event::Projects(ProjectEvent::Failed { .. })),
                "{event:?}"
            );
            matches!(event, Event::Projects(ProjectEvent::Changed(_)))
        }) else {
            unreachable!()
        };
        *project
    }
    fn add(&mut self, command: ProjectCommand) -> Project {
        let project = self.project(command);
        let Event::Projects(ProjectEvent::Added { problems, .. }) =
            self.wait(|event| matches!(event, Event::Projects(ProjectEvent::Added { .. })))
        else {
            unreachable!()
        };
        assert!(problems.is_empty(), "{problems:?}");
        project
    }
    /// Waits until this folder has been read with `files` files in it.
    fn read(&mut self, folder: &std::path::Path, files: u64) {
        let folder = std::fs::canonicalize(folder).unwrap();
        self.wait(|event| {
            matches!(event, Event::FileIndex(IndexEvent::Roots(roots)) if roots.iter().any(
                |root| root.path == folder && root.status == IndexStatus::Ready && root.progress.visited >= files
            ))
        });
    }
    fn ask(&mut self, session: &str, prompt: &str) {
        self.prompt(session, prompt, ConversationContext::default());
    }
}

#[test]
fn a_projects_files_reach_its_chats_and_no_others() {
    let fixture = Fixture::with_tools();
    let documents = fixture.root.join("Documents");
    let kitchen = documents.join("Kitchen");
    std::fs::create_dir_all(&kitchen).unwrap();
    std::fs::write(kitchen.join("plan.txt"), "The marble worktop is PLANCODE.").unwrap();
    std::fs::write(documents.join("letter.txt"), "Marble worktop LETTERCODE.").unwrap();
    let quote = fixture.root.join("quote.txt");
    std::fs::write(&quote, "Marble worktop price QUOTECODE.").unwrap();

    let mut driver = fixture.start_with_index(Some(fixture.index()));
    let made = driver.project(ProjectCommand::Create {
        id: "kitchen".into(),
        name: "Kitchen".into(),
        chat: Some("project-chat".into()),
    });
    assert_eq!(made.chats, ["project-chat"], "made from a chat in one step");
    let added = driver.add(ProjectCommand::AddPaths {
        id: "kitchen".into(),
        paths: vec![kitchen.clone(), quote.clone()],
    });
    assert_eq!(added.sources.len(), 2);
    assert!(quote.exists(), "the original stays where it was");
    driver.read(&kitchen, 1);
    let home = added.home.clone().unwrap();
    driver.read(&home, 1);
    driver.add(ProjectCommand::AddNote {
        id: "kitchen".into(),
        title: "Colours".into(),
        text: "The marble worktop should match NOTECODE.".into(),
    });
    driver.read(&home, 2);
    driver.project(ProjectCommand::SetAbout {
        id: "kitchen".into(),
        about: "The budget is ABOUTCODE.".into(),
    });
    // Documents is then connected for everything, with Kitchen inside it.
    driver.send(Command::FileIndex(
        sovra_core::file_index::IndexCommand::AddRoots {
            paths: vec![documents.clone()],
        },
    ));
    driver.read(&documents, 2);

    fixture.sent();
    driver.ask("project-chat", QUESTION);
    let sent = fixture.sent();
    for code in ["PLANCODE", "QUOTECODE", "NOTECODE", "ABOUTCODE"] {
        assert!(sent.contains(code), "the project chat reads {code}: {sent}");
    }
    assert!(
        !sent.contains("LETTERCODE"),
        "only the project's own things"
    );

    driver.ask("ordinary-chat", QUESTION);
    let sent = fixture.sent();
    assert!(sent.contains("LETTERCODE"), "connected folders still work");
    for code in ["PLANCODE", "QUOTECODE", "NOTECODE", "ABOUTCODE"] {
        assert!(!sent.contains(code), "{code} left the project");
    }

    // Off means off, and it holds after a restart.
    let plan = added
        .sources
        .iter()
        .find(|source| source.kind == SourceKind::Folder)
        .unwrap();
    driver.project(ProjectCommand::SetSourceOn {
        id: "kitchen".into(),
        path: plan.path.clone(),
        on: false,
    });
    driver.close();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.send(Command::Projects(ProjectCommand::Load));
    let Event::Projects(ProjectEvent::Loaded(projects)) =
        driver.wait(|event| matches!(event, Event::Projects(ProjectEvent::Loaded(_))))
    else {
        unreachable!()
    };
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].in_use(), 2);
    fixture.sent();
    driver.ask("project-chat", QUESTION);
    let sent = fixture.sent();
    assert!(sent.contains("QUOTECODE") && !sent.contains("PLANCODE"));
    driver.ask("ordinary-chat", QUESTION);
    assert!(!fixture.sent().contains("QUOTECODE"));

    // Taking the folder out disconnects it; the person's folder is untouched.
    driver.project(ProjectCommand::RemoveSource {
        id: "kitchen".into(),
        path: plan.path.clone(),
    });
    let kitchen_path = std::fs::canonicalize(&kitchen).unwrap();
    driver.wait(|event| {
        matches!(event, Event::FileIndex(IndexEvent::Roots(roots)) if roots.iter().all(|root| root.path != kitchen_path))
    });
    assert!(kitchen.join("plan.txt").exists());
    driver.close();
}

#[test]
fn what_is_said_in_a_project_stays_in_it() {
    let fixture = Fixture::new();
    let mut driver = fixture.start();
    driver.project(ProjectCommand::Create {
        id: "kitchen".into(),
        name: "Kitchen".into(),
        chat: Some("project-chat".into()),
    });
    driver.ask("project-chat", "My fixture code is TILECODE");
    driver.processed("project-chat");
    driver.ask("ordinary-chat", "My fixture code is HOMECODE");
    driver.processed("ordinary-chat");
    driver.send(Command::Projects(ProjectCommand::AddChat {
        id: "kitchen".into(),
        session_id: "second-project-chat".into(),
    }));
    fixture.sent();
    // Sent straight after the chat was added, with no wait in between.
    driver.ask("second-project-chat", "What is my fixture code?");
    let sent = fixture.sent();
    assert!(
        sent.contains("TILECODE"),
        "another chat in the project knows"
    );
    assert!(
        sent.contains("HOMECODE"),
        "what is said outside is known inside"
    );

    driver.ask("another-ordinary-chat", "What is my fixture code?");
    let sent = fixture.sent();
    assert!(sent.contains("HOMECODE"));
    assert!(!sent.contains("TILECODE"), "a project detail got out");

    // The same words said outside are then known everywhere, although an
    // identical detail is already saved in the project.
    driver.ask("ordinary-chat", "My fixture code is TILECODE");
    driver.processed("ordinary-chat");
    fixture.sent();
    driver.ask("last-ordinary-chat", "What is my fixture code?");
    let request = fixture.request_for("What is my fixture code?");
    let evidence = evidence(&request).unwrap().to_string();
    assert!(evidence.contains("TILECODE"));
    assert_eq!(
        driver
            .facts(false)
            .iter()
            .filter(|fact| fact.content.contains("TILECODE"))
            .count(),
        2,
        "each place keeps its own copy"
    );
    driver.close();
}

#[test]
fn a_deleted_project_keeps_its_secrets_and_comes_back() {
    let fixture = Fixture::new();
    let mut driver = fixture.start();
    driver.project(ProjectCommand::Create {
        id: "kitchen".into(),
        name: "Kitchen".into(),
        chat: Some("project-chat".into()),
    });
    driver.ask("project-chat", "My fixture code is TILECODE");
    driver.processed("project-chat");
    assert!(
        driver
            .project(ProjectCommand::Delete {
                id: "kitchen".into()
            })
            .deleted_at
            .is_some()
    );
    fixture.sent();
    driver.ask("ordinary-chat", "What is my fixture code?");
    assert!(!fixture.sent().contains("TILECODE"));
    driver.project(ProjectCommand::Restore {
        id: "kitchen".into(),
    });
    driver.ask("project-chat", "What is my fixture code?");
    assert!(fixture.sent().contains("TILECODE"));
    driver.close();
}

#[test]
fn a_shared_project_carries_its_words_and_is_readable_where_it_lands() {
    let fixture = Fixture::with_tools();
    let quote = fixture.root.join("quote.txt");
    std::fs::write(&quote, "Marble worktop price QUOTECODE.").unwrap();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.project(ProjectCommand::Create {
        id: "kitchen".into(),
        name: "Kitchen".into(),
        chat: None,
    });
    driver.add(ProjectCommand::AddPaths {
        id: "kitchen".into(),
        paths: vec![quote],
    });
    driver.add(ProjectCommand::AddNote {
        id: "kitchen".into(),
        title: "Colours".into(),
        text: "The marble worktop should match NOTECODE.".into(),
    });
    let off = driver.add(ProjectCommand::AddNote {
        id: "kitchen".into(),
        title: "Private".into(),
        text: "Switched off OFFCODE.".into(),
    });
    driver.project(ProjectCommand::SetSourceOn {
        id: "kitchen".into(),
        path: off.sources.last().unwrap().path.clone(),
        on: false,
    });
    driver.send(Command::Projects(ProjectCommand::PrepareShare {
        id: "kitchen".into(),
        person: "Ann".into(),
        saved: true,
        chats: Vec::new(),
    }));
    let Event::Projects(ProjectEvent::ShareReady { text, .. }) =
        driver.wait(|event| matches!(event, Event::Projects(ProjectEvent::ShareReady { .. })))
    else {
        unreachable!()
    };
    assert!(
        text.contains("NOTECODE") && text.contains("quote.txt"),
        "{text}"
    );
    assert!(!text.contains("QUOTECODE"), "files are named, never sent");
    assert!(!text.contains("OFFCODE"), "switched off stays here");

    // The same text, arriving on a computer that adds it.
    let joined = driver.project(ProjectCommand::Join {
        id: "theirs".into(),
        name: "Kitchen".into(),
        by: "Ann".into(),
        shared: "ab".repeat(32),
        text: text.clone(),
    });
    assert_eq!(joined.joined.as_ref().unwrap().by, "Ann");
    let home = joined.home.unwrap();
    driver.read(&home, 1);
    driver.send(Command::Projects(ProjectCommand::AddChat {
        id: "theirs".into(),
        session_id: "their-chat".into(),
    }));
    driver.changed();
    fixture.sent();
    driver.ask("their-chat", QUESTION);
    assert!(fixture.sent().contains("NOTECODE"));

    // A newer version replaces the words, and is the same one thing.
    let newer = driver.project(ProjectCommand::Join {
        id: "theirs".into(),
        name: "Kitchen".into(),
        by: "Ann".into(),
        shared: "cd".repeat(32),
        text: text.replace("NOTECODE", "NEWERCODE"),
    });
    assert_eq!(newer.sources.len(), 1);
    let path = newer.sources[0].path.clone();
    let note = std::fs::read_to_string(&path).unwrap();
    assert!(note.contains("NEWERCODE") && !note.contains("NOTECODE"));

    // Someone who wrote in it keeps what they wrote.
    std::fs::write(&path, "My own words OWNCODE.").unwrap();
    driver.send(Command::Projects(ProjectCommand::Join {
        id: "theirs".into(),
        name: "Kitchen".into(),
        by: "Ann".into(),
        shared: "ef".repeat(32),
        text: "Third version.".into(),
    }));
    let latest = driver.changed();
    assert_eq!(latest.sources.len(), 2);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Third version.");
    let own = std::fs::read_to_string(&latest.sources[1].path).unwrap();
    assert!(own.contains("OWNCODE"));
}
