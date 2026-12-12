//! Exercise paired workspaces through the real Client/remote actor, sharing the
//! same store as desktop workspace commands.
use super::*;
use sovra_core::{plugins::*, remote_control::WorkspaceOperation, skills::SkillError};
use std::sync::Mutex;

#[derive(Debug)]
struct Store {
    library: Mutex<PluginLibrary>,
    bytes: Vec<u8>,
    data: Mutex<WorkspaceData>,
}
impl Store {
    fn installed() -> Arc<Self> {
        let example = WorkspaceExample::StockChart;
        let (entry, bytes) = example.package().unwrap();
        Arc::new(Self {
            library: Mutex::new(PluginLibrary {
                catalog_url: None,
                installed: vec![InstalledPlugin {
                    entry,
                    catalog_url: example.url().into(),
                    enabled: true,
                    github: None,
                }],
            }),
            bytes,
            data: Mutex::default(),
        })
    }
}
impl PluginStore for Store {
    fn load(&self) -> Result<PluginLibrary, SkillError> {
        Ok(self.library.lock().unwrap().clone())
    }
    fn save(&self, value: &PluginLibrary) -> Result<(), SkillError> {
        *self.library.lock().unwrap() = value.clone();
        Ok(())
    }
    fn package(&self, entry: &PluginEntry) -> Result<PluginPackage, SkillError> {
        entry.verify_package(&self.bytes)
    }
    fn cache(&self, _: &PluginEntry, _: &[u8]) -> Result<(), SkillError> {
        Err(SkillError("No downloads in this fixture".into()))
    }
    fn workspace_data(&self, id: &str, version: u32) -> Result<WorkspaceData, SkillError> {
        assert_eq!(id, WorkspaceExample::StockChart.id());
        assert_eq!(version, 1);
        Ok(self.data.lock().unwrap().clone())
    }
    fn save_workspace_data(
        &self,
        id: &str,
        version: u32,
        revision: u64,
        value: serde_json::Value,
    ) -> Result<WorkspaceData, SkillError> {
        assert_eq!(id, WorkspaceExample::StockChart.id());
        assert_eq!(version, 1);
        let mut data = self.data.lock().unwrap();
        *data = data.save(revision, value)?;
        Ok(data.clone())
    }
    fn remove_unused(&self, _: &PluginLibrary) -> Result<usize, SkillError> {
        Ok(0)
    }
    fn read_skill_file(&self, _: Option<&str>, _: &str) -> Result<PluginSkill, SkillError> {
        Err(SkillError("No imports in this fixture".into()))
    }
}

struct WorkspacePhone {
    phone: Phone,
    generation: DeviceId,
    session: DeviceId,
    sequence: u32,
}
impl WorkspacePhone {
    async fn call(&mut self, request: WorkspaceOperation) -> RemoteResponse {
        self.sequence += 1;
        self.phone
            .call(RemoteOperation::Workspace {
                generation: self.generation,
                session: self.session,
                sequence: self.sequence,
                request,
            })
            .await
    }
    async fn open(&mut self) -> u64 {
        let RemoteResponse::Result { value } = self
            .call(WorkspaceOperation::Open {
                plugin_id: WorkspaceExample::StockChart.id().into(),
            })
            .await
        else {
            panic!("workspace opens")
        };
        assert!(value["bridge"].as_str().unwrap().contains("saveState"));
        let package: PluginWorkspace = serde_json::from_value(value["package"].clone()).unwrap();
        package.validate().unwrap();
        value["workspace"].as_u64().unwrap()
    }
    async fn message(
        &mut self,
        workspace: u64,
        request_id: u32,
        action: WorkspaceAction,
    ) -> serde_json::Value {
        let RemoteResponse::Result { value } =
            self.call(WorkspaceOperation::Inspect { workspace }).await
        else {
            panic!("workspace inspected")
        };
        let revision = value["revision"].as_str().unwrap().into();
        let message = serde_json::to_string(&WorkspaceRequest {
            version: 1,
            request_id,
            action,
        })
        .unwrap();
        let RemoteResponse::Result { value } = self
            .call(WorkspaceOperation::Message {
                workspace,
                revision,
                message,
            })
            .await
        else {
            panic!("workspace message answered")
        };
        value
    }
}

#[tokio::test]
async fn paired_workspace_saves_share_desktop_data_and_revocation_invalidates_its_lease() {
    let fixture = Fixture::new();
    let store = Store::installed();
    let (client, endpoints) = fixture.start_with_plugins(Some(store.clone()));
    send(&client, RemoteCommand::Start);
    // Startup can emit an initial state before the remote listener is ready.
    let invitation = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(invitation) = state(&client).await.invitation {
                break invitation;
            }
        }
    })
    .await
    .expect("remote listener supplies a pairing invitation");
    let endpoint = endpoints.recv().await.unwrap();
    let phone = endpoint.phone(DeviceId([3; 32])).await;
    assert_eq!(
        phone
            .call(RemoteOperation::Pair {
                secret: invitation.secret,
                name: "Workspace test phone".into()
            })
            .await,
        RemoteResponse::Paired {}
    );
    let RemoteResponse::Ready {
        generation,
        session,
        ..
    } = phone.call(RemoteOperation::Hello {}).await
    else {
        panic!("paired phone ready")
    };
    let mut phone = WorkspacePhone {
        phone,
        generation,
        session,
        sequence: 0,
    };
    let workspace = phone.open().await;
    assert_eq!(
        phone
            .message(workspace, 1, WorkspaceAction::ReadState {})
            .await["value"]["revision"],
        0
    );
    let note = serde_json::json!({"notes": "A note written on the phone"});
    let saved = phone
        .message(
            workspace,
            2,
            WorkspaceAction::SaveState {
                expected_revision: 0,
                value: note.clone(),
            },
        )
        .await;
    assert_eq!(saved["status"], "ok");
    assert_eq!(
        store
            .workspace_data(WorkspaceExample::StockChart.id(), 1)
            .unwrap()
            .value,
        note
    );

    // A desktop view writes the same namespace through Client, not a test-only shortcut.
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Open {
                plugin_id: WorkspaceExample::StockChart.id().into(),
                request_id: 42,
            },
        )))
        .unwrap();
    let desktop = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Plugins(PluginEvent::Workspace(WorkspaceEvent::Opened {
                request_id: 42,
                session,
                ..
            })) = client.events().recv().await.unwrap()
            {
                break session;
            }
        }
    })
    .await
    .unwrap();
    assert_ne!(desktop, workspace);
    assert!(matches!(
        phone
            .call(WorkspaceOperation::Inspect { workspace: desktop })
            .await,
        RemoteResponse::Error { .. }
    ));
    client
        .send(Command::Plugins(PluginCommand::Workspace(
            WorkspaceCommand::Request {
                session: desktop,
                message: serde_json::to_string(&WorkspaceRequest {
                    version: 1,
                    request_id: 1,
                    action: WorkspaceAction::SaveState {
                        expected_revision: 1,
                        value: serde_json::json!({"notes":"A newer desktop note"}),
                    },
                })
                .unwrap(),
            },
        )))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Plugins(PluginEvent::Workspace(WorkspaceEvent::Replied {
                session, ..
            })) = client.events().recv().await.unwrap()
                && session == desktop
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    let conflict = phone
        .message(
            workspace,
            3,
            WorkspaceAction::SaveState {
                expected_revision: 1,
                value: note,
            },
        )
        .await;
    assert_eq!(conflict["status"], "error");
    assert!(conflict["message"].as_str().unwrap().contains("newer copy"));
    assert_eq!(
        phone
            .message(workspace, 4, WorkspaceAction::ReadState {})
            .await["value"]["value"]["notes"],
        "A newer desktop note"
    );
    // Replaying a browser request is refused even with a newly issued observation.
    let RemoteResponse::Result { value } =
        phone.call(WorkspaceOperation::Inspect { workspace }).await
    else {
        panic!("inspect")
    };
    let replay = serde_json::to_string(&WorkspaceRequest {
        version: 1,
        request_id: 4,
        action: WorkspaceAction::ReadState {},
    })
    .unwrap();
    assert!(matches!(
        phone
            .call(WorkspaceOperation::Message {
                workspace,
                revision: value["revision"].as_str().unwrap().into(),
                message: replay
            })
            .await,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    client
        .send(Command::Plugins(PluginCommand::SetEnabled {
            id: WorkspaceExample::StockChart.id().into(),
            enabled: false,
        }))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Plugins(PluginEvent::Workspace(WorkspaceEvent::Closed {
                session, ..
            })) = client.events().recv().await.unwrap()
                && session == workspace
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        phone.call(WorkspaceOperation::Inspect { workspace }).await,
        RemoteResponse::Error { .. }
    ));
    assert_eq!(
        store.data.lock().unwrap().value["notes"],
        "A newer desktop note"
    );
    stop(&client, &fixture).await;
}
