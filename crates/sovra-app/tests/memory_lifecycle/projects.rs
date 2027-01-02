//! Projects with the real store, the real folder index and a stand-in AI that
//! records everything it is sent. What reaches the AI is what is tested.

use super::*;
use sovra_core::file_index::{FileIndex, IndexEvent, IndexStatus};
use sovra_core::group::{GroupId, Space};
use sovra_core::projects::{Project, ProjectCommand, ProjectEvent, SourceKind};

/// Where a shared project came from: one group, and everyone in it.
const FAMILY: (GroupId, Space) = (GroupId([3; 32]), Space::Group);

fn everyone_in_family() -> sovra_core::chat_group::ShareTo {
    sovra_core::chat_group::ShareTo {
        group: FAMILY.0,
        who: sovra_core::chat_group::Who::Everyone,
    }
}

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
        request: 1,
        board: false,
        id: "kitchen".into(),
        person: "Ann".into(),
        to: everyone_in_family(),
        saved: true,
        chats: Vec::new(),
        anyway: std::collections::BTreeSet::new(),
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
        from: FAMILY,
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
        from: FAMILY,
        shared: "cd".repeat(32),
        text: text.replace("NOTECODE", "NEWERCODE"),
    });
    assert_eq!(newer.sources.len(), 1);
    let path = newer.sources[0].path.clone();
    let note = std::fs::read_to_string(&path).unwrap();
    assert!(note.contains("NEWERCODE") && !note.contains("NOTECODE"));

    // Keeping local edits must not turn a private note back on.
    driver.project(ProjectCommand::SetSourceOn {
        id: "theirs".into(),
        path: path.clone(),
        on: false,
    });
    std::fs::write(&path, "My own words OWNCODE.").unwrap();
    driver.send(Command::Projects(ProjectCommand::Join {
        id: "theirs".into(),
        name: "Kitchen".into(),
        by: "Ann".into(),
        from: FAMILY,
        shared: "ef".repeat(32),
        text: "Third version.".into(),
    }));
    let latest = driver.changed();
    assert_eq!(latest.sources.len(), 2);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Third version.");
    let own = std::fs::read_to_string(&latest.sources[1].path).unwrap();
    assert!(own.contains("OWNCODE"));
    assert_eq!(latest.in_use(), 0);
    driver.send(Command::Projects(ProjectCommand::PrepareShare {
        request: 2,
        board: false,
        id: "theirs".into(),
        person: "Ann".into(),
        to: everyone_in_family(),
        saved: false,
        chats: Vec::new(),
        anyway: std::collections::BTreeSet::new(),
    }));
    let Event::Projects(ProjectEvent::ShareReady { text, .. }) = driver.wait(|event| {
        matches!(
            event,
            Event::Projects(ProjectEvent::ShareReady { request: 2, .. })
        )
    }) else {
        unreachable!()
    };
    assert!(!text.contains("OWNCODE"), "{text}");
}

#[test]
fn a_full_project_keeps_local_edits_in_place_until_the_update_can_fit() {
    use sovra_core::projects::MAX_PROJECT_SOURCES;

    let fixture = Fixture::new();
    let mut driver = fixture.start();
    let update = |version: &str| ProjectCommand::Join {
        id: "theirs".into(),
        name: "Kitchen".into(),
        by: "Ann".into(),
        from: FAMILY,
        shared: version.repeat(32),
        text: format!("Shared {version}"),
    };
    let joined = driver.project(update("ab"));
    let note = &joined.sources[0].path;
    let paths = (1..MAX_PROJECT_SOURCES)
        .map(|i| {
            let path = fixture.root.join(format!("item-{i}.txt"));
            std::fs::write(&path, "File").unwrap();
            path
        })
        .collect();
    let full = driver.add(ProjectCommand::AddPaths {
        id: "theirs".into(),
        paths,
    });
    assert_eq!(full.sources.len(), MAX_PROJECT_SOURCES);
    // Replacing an unchanged note needs no extra space.
    driver.project(update("cd"));
    assert_eq!(std::fs::read_to_string(note).unwrap(), "Shared cd");
    std::fs::write(note, "My own words").unwrap();
    driver.send(Command::Projects(update("ef")));
    driver.wait(|event| {
        matches!(event,
            Event::Projects(ProjectEvent::Failed { id: Some(id), .. }) if id == "theirs"
        )
    });
    assert_eq!(std::fs::read_to_string(note).unwrap(), "My own words");
    driver.project(ProjectCommand::RemoveSource {
        id: "theirs".into(),
        path: full.sources[1].path.clone(),
    });
    let latest = driver.project(update("ef"));
    let own = latest.sources.last().unwrap();
    assert!(own.on);
    assert_eq!(std::fs::read_to_string(&own.path).unwrap(), "My own words");
    assert_eq!(std::fs::read_to_string(note).unwrap(), "Shared ef");
}

#[test]
fn a_new_chat_knows_the_enabled_folder_even_when_no_words_match_the_question() {
    use sovra_core::artifacts::{
        ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
    use sovra_core::projects::{BoardAction, BoardColumn};
    let fixture = Fixture::with_tools();
    let folder = fixture.root.join("adgm");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("regulation.txt"), "Only words about orchids.").unwrap();
    std::fs::write(folder.join("accounts.txt"), "Yearly results.").unwrap();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.project(ProjectCommand::Create {
        id: "test".into(),
        name: "test".into(),
        chat: Some("first".into()),
    });
    driver.add(ProjectCommand::AddPaths {
        id: "test".into(),
        paths: vec![folder.clone()],
    });
    driver.read(&folder, 2);
    for (session, title) in [("first", "Orchid notes"), ("outside", "SecretOutside")] {
        driver.send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            content: format!("Details for {title}"),
            kind: ArtifactKind::Document,
            title: title.into(),
            language: String::new(),
            source: ArtifactSource {
                session_id: session.into(),
                ..ArtifactSource::default()
            },
        })));
        driver.wait(
            |event| matches!(event, Event::Artifacts(ArtifactEvent::Saved(a)) if a.title==title),
        );
    }
    driver.project(ProjectCommand::Board {
        id: "test".into(),
        board_id: None,
        revision: 0,
        action: BoardAction::Add {
            title: "Phone florist".into(),
            details: "Before Tuesday".into(),
            column: BoardColumn::ToDo,
        },
    });
    driver.send(Command::Projects(ProjectCommand::AddChat {
        id: "test".into(),
        session_id: "second".into(),
    }));
    driver.changed();
    fixture.sent();
    driver.ask("second", "what files are in the test project?");
    let Event::AgentChunk { text, .. } =
        driver.wait(|e| matches!(e,Event::AgentChunk{session_id,..} if session_id=="second"))
    else {
        unreachable!()
    };
    for expected in ["adgm", "regulation.txt", "accounts.txt"] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(
        !fixture
            .sent()
            .contains("what files are in the test project?")
    );
    driver.ask("second", "Add a card: Check quotes");
    let added = driver.changed();
    assert_eq!(added.board.cards.last().unwrap().title, "Check quotes");
    driver.ask("second", "Move card 2 to Done");
    assert_eq!(driver.changed().board.cards[1].column, BoardColumn::Done);
    driver.ask("second", "Show board");
    driver.wait(|e|matches!(e,Event::AgentChunk{text,..} if text.contains("Check quotes") && text.contains("Done")));
    driver.ask("second", "Show saved work");
    driver.wait(|e|matches!(e,Event::AgentChunk{text,..} if text.contains("Orchid notes")&&!text.contains("SecretOutside")));
    driver.ask("second", "What do we have to work with?");
    let sent = fixture.sent();
    for expected in [
        "list_project_items",
        "read_project_artifact",
        "adgm",
        "regulation.txt",
        "accounts.txt",
        "Orchid notes",
        "Details for Orchid notes",
        "Phone florist",
        "Before Tuesday",
    ] {
        assert!(sent.contains(expected), "missing {expected}");
    }
    assert!(!sent.contains("change_project_board"));
    driver.ask("second", "Add a card for each delivery");
    assert!(fixture.sent().contains("change_project_board"));
    assert!(!sent.contains("SecretOutside"));
    driver.project(ProjectCommand::SetSourceOn {
        id: "test".into(),
        path: std::fs::canonicalize(&folder).unwrap(),
        on: false,
    });
    driver.ask("second", "Any updates?");
    let sent = fixture.sent();
    assert!(!sent.contains("regulation.txt"));
    assert!(sent.contains("Orchid notes"));
    driver.ask("outside", "Anything else?");
    let sent = fixture.sent();
    for private in ["regulation.txt", "Phone florist", "Orchid notes"] {
        assert!(!sent.contains(private), "{private}");
    }
    driver.close();
}

#[test]
fn refreshing_project_sources_rescans_only_the_known_root_and_keeps_it_private() {
    let fixture = Fixture::with_tools();
    let index = fixture.index();
    let mut driver = fixture.start_with_index(Some(index.clone()));
    driver.project(ProjectCommand::Create {
        id: "refresh".into(),
        name: "Refresh".into(),
        chat: Some("project-chat".into()),
    });
    let folder = fixture.root.join("Plans");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plan.txt"),
        "The marble worktop is PRIVATEPLAN.",
    )
    .unwrap();
    let added = driver.add(ProjectCommand::AddPaths {
        id: "refresh".into(),
        paths: vec![folder.clone()],
    });
    driver.read(&folder, 1);
    let path = added.sources[0].path.clone();
    let refresh = |path| {
        Command::Projects(ProjectCommand::RefreshSource {
            id: "refresh".into(),
            path,
        })
    };
    driver.send(refresh(fixture.root.clone()));
    driver.wait(|event| matches!(event, Event::Projects(ProjectEvent::Failed { .. })));
    assert_eq!(index.list().unwrap().len(), 1);
    let note = driver.add(ProjectCommand::AddNote {
        id: "refresh".into(),
        title: "Materials".into(),
        text: "The marble worktop is PRIVATENOTE.".into(),
    });
    let home = note.home.as_ref().unwrap();
    driver.read(home, 1);
    let file = note
        .sources
        .iter()
        .find(|s| s.kind == SourceKind::Note)
        .unwrap();
    for (selected, root) in [(&file.path, home), (&path, &path)] {
        driver.send(refresh(selected.clone()));
        driver.wait(|event|matches!(event,Event::FileIndex(IndexEvent::RootRequest{path,status:IndexStatus::Pending}) if path==root));
        driver.read(root, 1);
    }
    assert_eq!(index.list().unwrap().len(), 2);
    fixture.sent();
    driver.ask("ordinary", QUESTION);
    let sent = fixture.sent();
    assert!(!sent.contains("PRIVATEPLAN") && !sent.contains("PRIVATENOTE"));
    driver.project(ProjectCommand::SetSourceOn {
        id: "refresh".into(),
        path: path.clone(),
        on: false,
    });
    driver.send(refresh(path));
    driver.wait(|event| matches!(event, Event::Projects(ProjectEvent::Failed { .. })));
    driver.close();
}

#[test]
fn a_project_refresh_without_a_folder_index_explains_what_is_unavailable() {
    let fixture = Fixture::with_tools();
    let mut driver = fixture.start();
    driver.project(ProjectCommand::Create {
        id: "refresh".into(),
        name: "Refresh".into(),
        chat: None,
    });
    let added = driver.add(ProjectCommand::AddNote {
        id: "refresh".into(),
        title: "Materials".into(),
        text: "Samples".into(),
    });
    driver.send(Command::Projects(ProjectCommand::RefreshSource {
        id: "refresh".into(),
        path: added.sources[0].path.clone(),
    }));
    driver.wait(|event|matches!(event,Event::Projects(ProjectEvent::Failed{message,..}) if message.contains("unavailable")));
    driver.close();
}

#[test]
fn document_answers_cite_only_the_enabled_copy_and_fail_closed_after_revocation() {
    let fixture = Fixture::with_tools();
    let linked = fixture.root.join("adgm");
    let other = fixture.root.join("other");
    for (dir, words) in [
        (&linked, "Orchid deadline Tuesday LINKEDTEST"),
        (&other, "Orchid deadline Wednesday OUTSIDETEST"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("policy.txt"), words).unwrap();
    }
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.send(Command::FileIndex(
        sovra_core::file_index::IndexCommand::AddRoots {
            paths: vec![other.clone()],
        },
    ));
    driver.read(&other, 1);
    driver.project(ProjectCommand::Create {
        id: "test".into(),
        name: "test".into(),
        chat: Some("read".into()),
    });
    let added = driver.add(ProjectCommand::AddPaths {
        id: "test".into(),
        paths: vec![linked.clone()],
    });
    driver.read(&linked, 1);
    driver.ask("outside", "My fixture code is HOMECODE");
    driver.processed("outside");
    fixture.sent();
    let q = "Find the orchid deadline in the linked documents";
    driver.ask("read", q);
    // The provider instructions can name a tool they forbid. Check the
    // actual function declarations separately from the evidence text.
    let request = fixture.request_for(q);
    let names = request.body["tools"]
        .as_array()
        .expect("provider tool declarations")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"search_indexed_files"), "{names:?}");
    assert!(
        names.iter().all(|name| matches!(
            *name,
            "search_indexed_files"
                | "read_indexed_file"
                | "query_indexed_files"
                | "list_indexed_folders"
        )),
        "{names:?}"
    );
    let sent = fixture.sent();
    assert!(sent.contains("LINKEDTEST") && sent.contains("citation"));
    for unrelated in ["OUTSIDETEST", "HOMECODE"] {
        assert!(!sent.contains(unrelated), "leaked {unrelated}");
    }
    let Event::AgentChunk { text, .. } =
        driver.wait(|e| matches!(e,Event::AgentChunk{session_id,..} if session_id=="read"))
    else {
        unreachable!()
    };
    assert!(
        text.contains("Tuesday [1]") && text.contains("- [1] `adgm/policy.txt` · line 1"),
        "{text}"
    );
    driver.project(ProjectCommand::SetSourceOn {
        id: "test".into(),
        path: added.sources[0].path.clone(),
        on: false,
    });
    driver.ask("read", q);
    let sent = fixture.sent();
    assert!(!sent.contains("LINKEDTEST") && !sent.contains("OUTSIDETEST"));
    let Event::AgentChunk { text, .. } =
        driver.wait(|e| matches!(e,Event::AgentChunk{session_id,..} if session_id=="read"))
    else {
        unreachable!()
    };
    assert!(
        text.contains("couldn’t verify") && !text.contains("policy.txt"),
        "{text}"
    );
    driver.close();
}

#[test]
fn project_meeting_actions_persist_and_only_the_right_chat_gets_meeting_context() {
    use sovra_core::projects::MeetingDraft;
    let fixture = Fixture::with_tools();
    let mut driver = fixture.start();
    driver.project(ProjectCommand::Create {
        id: "test".into(),
        name: "test".into(),
        chat: Some("work".into()),
    });
    let draft = MeetingDraft {
        id: "one".into(),
        revision: 0,
        title: "Staff catch-up".into(),
        notes: "MEETINGONLY445\nTodo: Call Malik tomorrow at 9am".into(),
        add_actions: true,
        board_id: None,
    };
    driver.send(Command::Projects(ProjectCommand::SaveMeeting {
        id: "test".into(),
        meeting: draft.clone(),
    }));
    let changed = driver.changed();
    assert_eq!(changed.board.cards[0].title, "Call Malik");
    assert!(changed.board.cards[0].reminder.is_some());
    driver.wait(|e| {
        matches!(
            e,
            Event::Projects(ProjectEvent::MeetingSaved { added: 1, .. })
        )
    });
    driver.send(Command::Projects(ProjectCommand::SaveMeeting {
        id: "test".into(),
        meeting: draft,
    }));
    driver.wait(|e| {
        matches!(
            e,
            Event::Projects(ProjectEvent::MeetingSaved { added: 0, .. })
        )
    });
    driver.close();
    let mut driver = fixture.start();
    driver.send(Command::Projects(ProjectCommand::Load));
    let Event::Projects(ProjectEvent::Loaded(projects)) =
        driver.wait(|e| matches!(e, Event::Projects(ProjectEvent::Loaded(_))))
    else {
        unreachable!()
    };
    assert_eq!(projects[0], changed);
    driver.ask("work", "add todo to follow up with malik on ontractinng");
    let updated = driver.changed();
    assert_eq!(
        updated.board.cards[1].title,
        "follow up with malik on ontractinng"
    );
    driver.ask("work", "Add todo to review budget tomorrow at 10am");
    let timed = driver.changed();
    assert_eq!(timed.board.cards[2].title, "review budget");
    assert!(timed.board.cards[2].reminder.is_some());
    driver.ask("work", "Show meetings");
    driver.wait(|e| matches!(e,Event::AgentChunk{text,..} if text.contains("Staff catch-up")));
    fixture.sent();
    driver.ask("work", "Summarise our last meeting");
    assert!(fixture.sent().contains("MEETINGONLY445"));
    driver.ask("outside", "Summarise our last meeting");
    assert!(!fixture.sent().contains("MEETINGONLY445"));
    driver.ask("work", "Ask files: What was discussed?");
    assert!(!fixture.sent().contains("MEETINGONLY445"));
    driver.close();
}

#[test]
fn project_chat_note_meeting_card_and_reminder_survive_reopening() {
    let fixture = Fixture::with_tools();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.project(ProjectCommand::Create {
        id: "test".into(),
        name: "Test".into(),
        chat: Some("work".into()),
    });
    driver.ask("work", "Add new note Budget: Allow up to 500");
    let first = driver.changed();
    assert_eq!(first.sources[0].label(), "Budget");
    let path = first.sources[0].path.clone();
    driver.ask("work", "Append to note Budget: Include delivery");
    driver.ask("work", "Append to note Budget: Include delivery");
    assert_eq!(
        std::fs::read_to_string(&path)
            .unwrap()
            .matches("Include delivery")
            .count(),
        1
    );
    driver.ask("work", "Create meeting: Weekly");
    let meeting = driver.changed();
    assert_eq!(meeting.meetings[0].title, "Weekly");
    driver.ask("work", "Link note Budget to meeting Weekly");
    let linked = driver.changed();
    assert!(linked.meetings[0].notes.contains("Include delivery"));
    driver.ask("work", "Link note Budget to meeting Weekly");
    driver.ask("work", "Add note to meeting Weekly: Action: Call Malik");
    let pending = driver.changed();
    assert_eq!(
        pending.meetings[0]
            .notes
            .matches("Include delivery")
            .count(),
        1
    );
    assert_eq!(pending.board.cards, []);
    driver.ask("work", "Add actions from meeting Weekly");
    let board = driver.changed();
    assert_eq!(board.board.cards[0].title, "Call Malik");
    driver.ask("work", "Set reminder for card 1 tomorrow at 9am");
    let saved = driver.changed();
    assert!(saved.board.cards[0].reminder.is_some());
    assert_eq!(
        saved.meetings[0].actions[0].card_id,
        saved.board.cards[0].id
    );
    driver.close();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.send(Command::Projects(ProjectCommand::Load));
    let Event::Projects(ProjectEvent::Loaded(projects)) =
        driver.wait(|event| matches!(event, Event::Projects(ProjectEvent::Loaded(_))))
    else {
        unreachable!()
    };
    assert_eq!(projects[0], saved);
    driver.ask("work", "Show note Budget");
    driver.wait(
        |event| matches!(event,Event::AgentChunk{text,..} if text.contains("Include delivery")),
    );
    driver.close();
}

#[test]
fn project_reader_opens_saved_notes_and_only_granted_indexed_files() {
    use sovra_core::projects::{SourcePage, SourceView};
    let fixture = Fixture::with_tools();
    let folder = fixture.root.join("Documents");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Plan.txt"), "Plan for Monday").unwrap();
    let mut driver = fixture.start_with_index(Some(fixture.index()));
    driver.project(ProjectCommand::Create {
        id: "test".into(),
        name: "Test".into(),
        chat: None,
    });
    let added = driver.add(ProjectCommand::AddPaths {
        id: "test".into(),
        paths: vec![folder.clone(), folder.join("Plan.txt")],
    });
    driver.read(&folder, 1);
    driver.read(added.home.as_deref().unwrap(), 1);
    let body = "## 1. msg-user-3\n\nKitchen plans\nAction: Buy tiles";
    let project = driver.add(ProjectCommand::AddNote {
        id: "test".into(),
        title: String::new(),
        text: body.into(),
    });
    driver.read(added.home.as_deref().unwrap(), 2);
    assert_eq!(project.board.cards.len(), 0);
    let path = |kind| {
        project
            .sources
            .iter()
            .find(|s| s.kind == kind)
            .unwrap()
            .path
            .clone()
    };
    let note = path(SourceKind::Note);
    assert_eq!(note.file_stem().unwrap(), "Kitchen plans");
    // Exclude startup and indexing requests from the preview assertion.
    fixture.sent();
    let read = |driver: &mut Driver, path, page| {
        driver.send(Command::Projects(ProjectCommand::ReadSource {
            id: "test".into(),
            path,
            request: 3,
            page: Box::new(page),
        }));
        let Event::Projects(ProjectEvent::SourceRead { result, .. }) = driver.wait(|event| {
            matches!(
                event,
                Event::Projects(ProjectEvent::SourceRead { request: 3, .. })
            )
        }) else {
            unreachable!()
        };
        result.map(|page| *page)
    };
    assert_eq!(
        read(&mut driver, note.clone(), SourcePage::Open).unwrap(),
        SourceView::Note(body.into())
    );
    assert!(read(&mut driver, fixture.root.clone(), SourcePage::Open).is_err());
    let SourceView::Folder(list) =
        read(&mut driver, path(SourceKind::Folder), SourcePage::Open).unwrap()
    else {
        panic!()
    };
    assert_eq!(list.files.len(), 1);
    let file = &list.files[0];
    let page = SourcePage::Part {
        reference: file.passage_at(0).unwrap(),
        count: file.passage_count,
    };
    assert!(read(&mut driver, path(SourceKind::File), page.clone()).is_err());
    for (kind, page) in [
        (SourceKind::File, SourcePage::Open),
        (SourceKind::Folder, page),
    ] {
        let SourceView::Part { passage, .. } = read(&mut driver, path(kind), page).unwrap() else {
            panic!()
        };
        assert!(passage.text.contains("Plan for Monday"));
    }
    driver.project(ProjectCommand::SetSourceOn {
        id: "test".into(),
        path: note.clone(),
        on: false,
    });
    assert!(read(&mut driver, note, SourcePage::Open).is_err());
    assert!(
        fixture.sent().is_empty(),
        "previewing must not contact an AI"
    );
    driver.close();
}

#[test]
fn a_linked_artifact_reopens_live_without_sharing_its_chat_or_earlier_versions() {
    use sovra_core::artifacts::{
        ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
    let fixture = Fixture::with_tools();
    let mut driver = fixture.start();
    for (id, chat) in [("home", "personal"), ("studio", "review")] {
        driver.project(ProjectCommand::Create {
            id: id.into(),
            name: id.into(),
            chat: Some(chat.into()),
        });
    }
    let save = |driver: &mut Driver, content: &str| {
        driver.send(Command::Artifacts(ArtifactCommand::Save(ArtifactDraft {
            title: "Brief".into(),
            content: content.into(),
            kind: ArtifactKind::Document,
            language: String::new(),
            source: ArtifactSource {
                session_id: "personal".into(),
                ..ArtifactSource::default()
            },
        })));
        let Event::Artifacts(ArtifactEvent::Saved(artifact)) = driver.wait(
            |e| matches!(e, Event::Artifacts(ArtifactEvent::Saved(a)) if a.content == content),
        ) else {
            unreachable!()
        };
        artifact.id
    };
    let id = save(&mut driver, "BEFORE-EDIT");
    save(&mut driver, "PRIVATE-SIBLING");
    let link = |linked| ProjectCommand::SetArtifactLink {
        id: "studio".into(),
        artifact_id: id.clone(),
        linked,
    };
    let linked = driver.project(link(true));
    assert_eq!(linked.artifact_ids, [id.as_str()]);
    assert_eq!(driver.project(link(true)), linked);
    assert_eq!(linked.chats, ["review"]);
    driver.send(Command::Artifacts(ArtifactCommand::Edit {
        id: id.clone(),
        title: "Updated brief".into(),
        content: "CURRENT-WORDS".into(),
    }));
    driver.wait(|e| matches!(e, Event::Artifacts(ArtifactEvent::Saved(a)) if a.id==id && a.content=="CURRENT-WORDS"));
    driver.close();

    let mut driver = fixture.start();
    fixture.sent();
    driver.ask("review", "What do we have to work with?");
    let sent = fixture.sent();
    assert!(sent.contains("CURRENT-WORDS"));
    assert!(!sent.contains("BEFORE-EDIT"));
    assert!(!sent.contains("PRIVATE-SIBLING"));
    driver.send(Command::Projects(ProjectCommand::PrepareShare {
        request: 5,
        board: false,
        id: "studio".into(),
        person: "Ann".into(),
        to: everyone_in_family(),
        saved: true,
        chats: Vec::new(),
        anyway: std::collections::BTreeSet::new(),
    }));
    let Event::Projects(ProjectEvent::ShareReady { text, .. }) = driver.wait(|e| {
        matches!(
            e,
            Event::Projects(ProjectEvent::ShareReady { request: 5, .. })
        )
    }) else {
        unreachable!()
    };
    assert!(!text.contains("Updated brief"));
    assert!(!text.contains("CURRENT-WORDS"));

    let removed = driver.project(link(false));
    assert_eq!(driver.project(link(false)), removed);
    driver.project(ProjectCommand::AddChat {
        id: "studio".into(),
        session_id: "fresh".into(),
    });
    driver.ask("fresh", "What do we have to work with?");
    assert!(!fixture.sent().contains("CURRENT-WORDS"));
    driver.ask("personal", "What's available to help me?");
    let sent = fixture.sent();
    assert!(sent.contains("CURRENT-WORDS"));
    assert!(sent.contains("PRIVATE-SIBLING"));
    driver.send(Command::Projects(ProjectCommand::SetArtifactLink {
        id: "studio".into(),
        artifact_id: "art-missing".into(),
        linked: true,
    }));
    driver.wait(
        |e| matches!(e, Event::Projects(ProjectEvent::Failed { id: Some(p), .. }) if p=="studio"),
    );
    driver.close();
}
