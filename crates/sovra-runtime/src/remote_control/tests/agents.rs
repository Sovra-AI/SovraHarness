//! A phone reaches one coding agent by name, through the real runtimes.

use super::*;
use sovra_core::code::{CodeCommand, CodeEvent};
use sovra_core::remote_control::{AgentOperation, DataQuery};

async fn opened(client: &crate::Client) -> String {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Event::Code(CodeEvent::Opened(session)) = client.events().recv().await.unwrap() {
                return session.id;
            }
        }
    })
    .await
    .expect("the agent opens")
}

#[tokio::test]
async fn a_paired_phone_lists_agents_and_reaches_one_by_name() {
    let fixture = Fixture::new();
    // Not in the fixture's own folder: phone control keeps that one private.
    let work = tempfile::tempdir().unwrap();
    let project = work.path().join("garden");
    std::fs::create_dir_all(&project).unwrap();
    let (remote, endpoints) = fixture.config();
    let client = crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            remote_control: Some(remote),
            code: Some(crate::CodeConfig {
                directory: work.path().join("code"),
                files: None,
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
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap();
    state(&client).await;
    client.send(Command::Code(CodeCommand::Load)).unwrap();
    client
        .send(Command::Code(CodeCommand::Open {
            folder: project.display().to_string(),
        }))
        .unwrap();
    let garden = opened(&client).await;

    send(&client, RemoteCommand::Start);
    let invitation = state(&client).await.invitation.unwrap();
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(DeviceId([6; 32])).await;
    let ask = |sequence, generation, session, request| RemoteOperation::Agent {
        generation,
        session,
        sequence,
        request,
    };
    let show = |agent: &str| AgentOperation::Open {
        agent: agent.into(),
    };
    let nobody = DeviceId([0; 32]);
    assert!(
        matches!(
            phone.call(ask(1, nobody, nobody, show(&garden))).await,
            RemoteResponse::Error { .. }
        ),
        "a stranger reaches no agent"
    );
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Pocket".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    state(&client).await;
    let RemoteResponse::Ready {
        generation,
        session,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("ready")
    };
    let RemoteResponse::Result { value } = phone
        .call(RemoteOperation::Data {
            generation,
            session,
            sequence: 1,
            query: DataQuery::Agents { limit: None },
        })
        .await
    else {
        panic!("agents")
    };
    assert_eq!(value["agents"][0]["id"], garden, "{value}");
    assert!(
        matches!(
            phone
                .call(ask(2, generation, session, show("nowhere")))
                .await,
            RemoteResponse::Error {
                code: ErrorCode::StaleObservation,
                ..
            }
        ),
        "an agent that is gone is not guessed at"
    );
    assert_eq!(
        phone.call(ask(3, generation, session, show(&garden))).await,
        RemoteResponse::Result {
            value: serde_json::json!({ "accepted": true })
        }
    );
    let mut told = false;
    let shown = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::OpenedByPhone { session_id }) => {
                    assert_eq!(session_id, garden);
                    told = true;
                }
                Event::Code(CodeEvent::Opened(session)) => return session.id,
                _ => {}
            }
        }
    })
    .await
    .expect("the agent opens");
    assert_eq!(shown, garden, "it opens on the computer");
    assert!(told, "the window hears first that a phone opened it");
    assert!(
        matches!(
            phone.call(ask(3, generation, session, show(&garden))).await,
            RemoteResponse::Error {
                code: ErrorCode::StaleSession,
                ..
            }
        ),
        "the same request never runs twice"
    );
    // The window hears that the phone asked for something.
    let stop_garden = AgentOperation::Stop {
        agent: garden.clone(),
    };
    assert!(matches!(
        phone.call(ask(4, generation, session, stop_garden)).await,
        RemoteResponse::Result { .. }
    ));
    tokio::time::timeout(Duration::from_secs(30), async {
        while !matches!(
            client.events().recv().await.unwrap(),
            Event::Code(CodeEvent::AskedByPhone)
        ) {}
    })
    .await
    .expect("the window is told");
    // Any folder of the computer, or a new one made in it, starts a project.
    let RemoteResponse::Result { value } = phone
        .call(RemoteOperation::Data {
            generation,
            session,
            sequence: 5,
            query: DataQuery::Folders {
                path: Some(work.path().display().to_string()),
            },
        })
        .await
    else {
        panic!("folders")
    };
    assert!(value["folders"].to_string().contains("garden"), "{value}");
    let new_project = |name: &str| AgentOperation::OpenProject {
        folder: work.path().display().to_string(),
        new_folder: Some(name.into()),
    };
    assert!(matches!(
        phone
            .call(ask(6, generation, session, new_project("My shop")))
            .await,
        RemoteResponse::Result { .. }
    ));
    opened(&client).await;
    assert!(work.path().join("My shop").is_dir());
    let RemoteResponse::Error { code, message, .. } = phone
        .call(ask(7, generation, session, new_project("garden")))
        .await
    else {
        panic!("a folder that is there is not taken")
    };
    assert_eq!(code, ErrorCode::InvalidRequest);
    assert!(message.contains("already"), "{message}");
    stop(&client, &fixture).await;
}
