//! Drive chat preparation through the real command loop. The only search
//! engine here is a fixture that records its input, or waits for cancellation.

use super::*;
use crate::{Client, CodeConfig, ModelsConfig, RuntimeServices, start_with_services};
use sovra_core::code_preparation::project_entry;
use sovra_core::models::ModelEvent;
use sovra_core::project_prep::{Journey, Step};
use sovra_core::{AgentConfig, Command};
use sovra_providers::{FileCredentialStore, ModelRepository, SavedModels};
use std::sync::Arc;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);
const PROMPT: &str = "Find the sovra testing folder, then I want you to search the web for the latest in react prjects as I want tto start a new react project called system monitoring";

fn start(root: &Path, search: SearchClient, models: Option<ModelsConfig>) -> Client {
    start_with_services(
        "project-preparation-test",
        AgentConfig::default(),
        RuntimeServices {
            code: Some(CodeConfig {
                directory: root.join(".sessions"),
                files: None,
                global_instructions: vec![],
                global_commands: None,
                global_config: None,
                variables: Arc::default(),
                projects: Some(root.join("Projects")),
                skill_files: None,
                home: Some(root.to_owned()),
                skill_library: None,
                agent_files: None,
            }),
            schedule_search: Some(search),
            models,
            ..RuntimeServices::default()
        },
    )
    .unwrap()
}

fn recorded_search() -> (SearchClient, async_channel::Receiver<String>) {
    let (sender, queries) = async_channel::unbounded();
    let search = SearchClient::from_fn(move |query| {
        sender.try_send(query).unwrap();
        async {
            Ok(r#"{"results":[{"title":"React project setup","url":"https://react.dev/learn","content":"React documentation for new applications."}]}"#.to_owned())
        }
    });
    (search, queries)
}

async fn ask(client: &Client, request: Request) -> Response {
    let id = request.id;
    client.send(Command::PrepareProject(request)).unwrap();
    timeout(LIMIT, async {
        let events = client.events();
        loop {
            if let Event::ProjectPrepared(response) = events.recv().await.unwrap() {
                assert_eq!(response.id, id);
                return response;
            }
        }
    })
    .await
    .expect("project preparation reply")
}

async fn stop(client: Client) {
    client.send(Command::Shutdown).unwrap();
    timeout(LIMIT, client.stopped())
        .await
        .expect("runtime stop");
}

#[tokio::test]
async fn locate_before_research_and_review_without_writing() {
    let home = tempfile::tempdir().unwrap();
    let parent = home.path().join("Private Client/Sovra-Testing");
    let existing = parent.join("system-monitoring");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::create_dir_all(home.path().join("node_modules/sovra_testing")).unwrap();
    let (search, queries) = recorded_search();
    let client = start(home.path(), search, None);

    let earlier = "Please use large text";
    let (_, plan) = project_entry(PROMPT, &[earlier], true).unwrap();
    let said = sovra_core::EarlierWords {
        messages: vec![earlier.into()],
        left_out: false,
    };
    let mut journey = Journey::new("chat".into(), PROMPT.into(), said, plan);
    let located = ask(&client, journey.request(1)).await;
    assert!(journey.accept(&located));
    assert_eq!(journey.parent.as_deref(), parent.to_str());
    assert!(journey.review().is_none());
    assert!(queries.is_empty());

    let prepared = ask(&client, journey.request(2)).await;
    assert!(!journey.accept(&prepared));
    let (path, context) = journey.review().unwrap();
    assert_eq!(Path::new(&path), parent.join("system-monitoring-2"));
    assert!(context.contains(PROMPT) && context.contains(earlier));
    assert!(context.contains("https://react.dev/learn"));
    let sent = std::iter::from_fn(|| queries.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        sent.iter()
            .any(|query| query == "latest React project setup")
    );
    assert!(
        sent.iter()
            .all(|query| matches!(query.as_str(), "latest React project setup" | "React"))
    );
    stop(client).await;
    assert_eq!(std::fs::read_dir(parent).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(existing).unwrap().count(), 0);
}

fn prepare_request(id: u64, parent: &Path, query: &str) -> Request {
    Request {
        id,
        action: Action::Prepare {
            parent: Some(parent.to_str().unwrap().to_owned()),
            name: "new-app".into(),
            query: Some(query.into()),
        },
    }
}

#[tokio::test]
async fn ambiguous_or_missing_locations_and_unknown_topics_never_reach_search() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    for name in [
        "work/Client Apps",
        "play/Client_Apps",
        ".hidden/client-apps",
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let (search, queries) = recorded_search();
    let client = start(root, search, None);
    let prompt = "Find the Client Apps folder, research React and build a website";
    let (_, plan) = project_entry(prompt, &[], true).unwrap();
    let nothing = sovra_core::EarlierWords::default();
    let mut journey = Journey::new("chat".into(), prompt.into(), nothing, plan);
    let located = ask(&client, journey.request(1)).await;
    assert!(!journey.accept(&located));
    assert!(matches!(journey.step, Step::Choose(ref paths) if paths.len() == 2));
    assert!(journey.review().is_none());

    let missing = ask(&client, prepare_request(2, &root.join("gone"), "React")).await;
    assert!(missing.result.is_err());
    let unresolved = ask(&client, prepare_request(3, root, "")).await;
    assert!(unresolved.result.is_err());
    stop(client).await;
    assert!(queries.is_empty());
    assert!(!root.join("new-app").exists());
}

#[tokio::test]
async fn disabled_web_search_fails_before_sending_a_query() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let repository = ModelRepository::new(
        root.join("models"),
        Arc::new(FileCredentialStore::new(root.join("credentials"))),
        std::collections::BTreeMap::new(),
    );
    let mut saved = SavedModels::default();
    saved.connections.clear();
    saved.preferences.agent_settings.web_search_enabled = false;
    repository.save(&saved).unwrap();
    let (search, queries) = recorded_search();
    let client = start(
        root,
        search,
        Some(ModelsConfig {
            repository,
            providers: vec![],
            readiness: None,
            laya: None,
            hardware: None,
        }),
    );
    timeout(LIMIT, async {
        let events = client.events();
        loop {
            if let Event::Models(ModelEvent::Loaded { preferences, .. }) =
                events.recv().await.unwrap()
            {
                assert!(!preferences.agent_settings.web_search_enabled);
                break;
            }
        }
    })
    .await
    .expect("load saved preferences");
    let result = ask(&client, prepare_request(1, root, "React")).await.result;
    assert!(result.unwrap_err().contains("Web search is off"));
    stop(client).await;
    assert!(queries.is_empty());
    assert!(!root.join("new-app").exists());
}

#[tokio::test]
async fn cancelling_drops_the_running_search_and_allows_another_request() {
    let home = tempfile::tempdir().unwrap();
    let (started, searches) = async_channel::unbounded();
    let search = SearchClient::from_fn(move |_| {
        let (gate, wait) = tokio::sync::oneshot::channel();
        started.try_send(gate).unwrap();
        async move { wait.await.map_err(|_| "cancelled".to_owned()) }
    });
    let client = start(home.path(), search, None);
    client
        .send(Command::PrepareProject(prepare_request(
            1,
            home.path(),
            "React",
        )))
        .unwrap();
    let mut gate = timeout(LIMIT, searches.recv())
        .await
        .expect("search starts")
        .unwrap();
    client
        .send(Command::PrepareProject(Request {
            id: 1,
            action: Action::Cancel,
        }))
        .unwrap();
    timeout(LIMIT, gate.closed())
        .await
        .expect("search dropped before retry");
    let next = ask(
        &client,
        Request {
            id: 2,
            action: Action::Locate("missing".into()),
        },
    )
    .await;
    assert_eq!(next.result, Ok(Outcome::Folders(vec![])));
    stop(client).await;
    assert!(!home.path().join("new-app").exists());
}
