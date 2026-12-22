//! Opening links after restart and starting a project via a selected folder.
use super::{client, next, next_matching, open, send, stop};
use sovra_core::{
    Command, Event,
    code::{CodeCommand, CodeEvent},
    projects::{Project, ProjectCommand, ProjectEvent},
};

async fn changed(client: &crate::Client) -> Project {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Projects(ProjectEvent::Changed(project)) => return *project,
                Event::Projects(ProjectEvent::Failed { message, .. })
                | Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn picking_a_folder_links_only_after_code_opens_without_sending_any_prompt() {
    let root = tempfile::tempdir().unwrap();
    let app = client(&root.path().join("storage"));
    app.send(Command::Projects(ProjectCommand::Create {
        id: "home".into(),
        name: "Home".into(),
        chat: None,
    }))
    .unwrap();
    let made = changed(&app).await;
    let folder = root.path().join("garden");
    let choose = || CodeCommand::OpenLinked {
        folder: folder.to_str().unwrap().into(),
        add_to: Some(made.id.clone()),
    };
    send(&app, choose());
    assert!(matches!(next(&app).await, CodeEvent::Error(_)));
    assert!(!folder.exists());
    std::fs::create_dir(&folder).unwrap();
    send(&app, choose());
    assert!(matches!(next(&app).await, CodeEvent::Loaded { .. }));
    let CodeEvent::Opened(session) = next(&app).await else {
        panic!()
    };
    let linked = changed(&app).await;
    assert_eq!(linked.revision, made.revision + 1);
    assert_eq!(linked.code_projects, [session.folder]);
    assert_eq!(linked.sources.len(), 0);
    assert_eq!(linked.chats.len(), 0);
    send(&app, choose());
    assert!(
        matches!(next_matching(&app, |e| matches!(e, CodeEvent::Opened(_) | CodeEvent::Error(_))).await, CodeEvent::Opened(again) if session.id == again.id)
    );
    stop(app).await;
}

#[tokio::test]
async fn listing_deduplicates_workspaces_and_a_link_resumes_the_latest_live_session_only() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("storage");
    let first = client(&store);
    let folder = root.path().join("garden");
    let old = open(&first, &folder).await;
    let latest = open(&first, &folder).await;
    let other = open(&first, &root.path().join("other")).await;
    stop(first).await;

    let app = client(&store);
    send(&app, CodeCommand::ListProjects);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match app.events().recv().await.unwrap() {
                Event::Projects(ProjectEvent::CodingProjects(choices)) => {
                    assert_eq!(
                        choices.unwrap(),
                        [latest.folder.as_str(), other.folder.as_str()]
                    );
                    break;
                }
                Event::Code(e) => panic!("Listing projects should not open one: {e:?}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let follow = || CodeCommand::OpenLinked {
        folder: latest.folder.clone(),
        add_to: None,
    };
    for expected in [&latest, &old] {
        send(&app, follow());
        let opened = next_matching(&app, |e| {
            matches!(e, CodeEvent::Opened(_) | CodeEvent::Error(_))
        })
        .await;
        assert!(matches!(opened, CodeEvent::Opened(session) if session.id == expected.id));
        send(
            &app,
            CodeCommand::Archive {
                session_id: expected.id.clone(),
            },
        );
        let archived = next_matching(&app, |e| {
            matches!(e, CodeEvent::Archived { .. } | CodeEvent::Error(_))
        })
        .await;
        assert!(matches!(archived, CodeEvent::Archived {session_id} if session_id == expected.id));
    }
    send(&app, follow());
    let result = next_matching(&app, |e| {
        matches!(e, CodeEvent::Opened(_) | CodeEvent::Error(_))
    })
    .await;
    assert!(
        matches!(result, CodeEvent::Error(message) if message.contains("No open coding session"))
    );
    stop(app).await;
}
