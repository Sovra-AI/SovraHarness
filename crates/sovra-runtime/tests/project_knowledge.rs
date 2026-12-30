//! Owner search and map read one live project book, even without a model.
use sovra_core::{
    Command, Event,
    knowledge_analysis::{AnalysisOptions, Citation, ExploreRequest},
    knowledge_map::{Branch, Layer, MapRequest},
    projects::{BoardAction, BoardColumn, ProjectCommand},
};
use std::time::Duration;

#[tokio::test]
async fn project_knowledge_follows_rename_archive_and_deletion() {
    let client = sovra_runtime::start("test").unwrap();
    let events = client.events();
    let send = |command| client.send(Command::Projects(command)).unwrap();
    let map = |id| {
        client
            .send(Command::KnowledgeMap(MapRequest {
                id,
                branch: Branch::Overview,
                history: false,
            }))
            .unwrap();
    };
    let inspect = async |id| {
        map(id);
        loop {
            if let Event::KnowledgeMapped { result, .. } = events.recv().await.unwrap() {
                break result.unwrap();
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        send(ProjectCommand::Create {
            id: "kitchen".into(),
            name: "Apartment".into(),
            chat: Some("quotes".into()),
        });
        send(ProjectCommand::Board {
            id: "kitchen".into(),
            board_id: None,
            revision: 0,
            action: BoardAction::Add {
                title: "Order tiles".into(),
                details: "Quote XK-123".into(),
                column: BoardColumn::ToDo,
            },
        });
        let page = inspect(1).await;
        let card = "project:kitchen:card:1";
        assert_eq!(page.nodes[card].layer, Layer::Projects);
        assert_eq!(page.project_ids["chat:quotes"], "kitchen");
        send(ProjectCommand::Rename {
            id: "kitchen".into(),
            name: "Kitchen".into(),
        });
        client
            .send(Command::Explore(ExploreRequest {
                id: 2,
                query: "XK-123".into(),
                options: AnalysisOptions::default(),
            }))
            .unwrap();
        loop {
            if let Event::Explored { result, .. } = events.recv().await.unwrap() {
                let result = result.unwrap();
                let hit = &result.readings[0].excerpt;
                assert_eq!(hit.provenance, "Kitchen · To do");
                assert!(matches!(&hit.citation, Citation::Project { id, node, .. }
                    if id == "kitchen" && node == card));
                break;
            }
        }
        send(ProjectCommand::Board {
            id: "kitchen".into(),
            board_id: None,
            revision: 1,
            action: BoardAction::Archive { id: 1 },
        });
        let page = inspect(3).await;
        assert!(!page.nodes.contains_key(card));
        assert_eq!(page.nodes["project:kitchen"].label, "Kitchen");
        send(ProjectCommand::Delete {
            id: "kitchen".into(),
        });
        assert!(inspect(4).await.project_ids.is_empty());
        client.send(Command::Shutdown).unwrap();
        while !matches!(events.recv().await.unwrap(), Event::Stopped) {}
    })
    .await
    .expect("local knowledge requests finished");
}
