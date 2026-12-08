//! Folder reads must not hold up commands on the runtime's main queue.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use sovra_core::code::{
    Before, FolderEntry, Found, GrepMatch, PathPattern, ProjectFileError, ProjectFiles,
};
use sovra_core::file_explorer::{ExplorerCommand, ExplorerEvent};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::{CodeConfig, RuntimeServices};

#[derive(Debug)]
struct PausedFolder {
    started: async_channel::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl ProjectFiles for PausedFolder {
    fn list(&self, _: &str, _: &str) -> Result<Found<FolderEntry>, ProjectFileError> {
        self.started.send_blocking(()).expect("test is listening");
        self.release
            .lock()
            .expect("release lock")
            .recv_timeout(Duration::from_secs(15))
            .expect("release read");
        Ok(Found {
            items: vec![],
            truncated: false,
        })
    }

    fn read_text(&self, _: &str, _: &str) -> Result<String, ProjectFileError> {
        Ok("text from the selected folder\n".into())
    }

    fn glob(
        &self,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError> {
        panic!("explorer does not glob")
    }
    fn grep(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<GrepMatch>, ProjectFileError> {
        panic!("explorer does not grep")
    }
    fn write(&self, _: &str, _: &str, _: &[u8]) -> Result<(), ProjectFileError> {
        panic!("explorer must not write")
    }
    fn write_text_checked(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: &str,
        _: bool,
    ) -> Result<Option<Before>, ProjectFileError> {
        panic!("explorer must not write")
    }
    fn snapshot(&self, _: &str, _: &str) -> Result<Before, ProjectFileError> {
        panic!("explorer must not snapshot")
    }
    fn restore(&self, _: &str, _: &str, _: &Before) -> Result<(), ProjectFileError> {
        panic!("explorer must not restore")
    }
}

async fn wait_for(
    events: &async_channel::Receiver<Event>,
    predicate: impl Fn(&Event) -> bool,
) -> Event {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.expect("runtime event");
            if predicate(&event) {
                return event;
            }
        }
    })
    .await
    .expect("expected event before deadline")
}

#[tokio::test]
async fn file_explorer_reads_without_blocking_ping_and_preserves_request_ids() {
    let directory = tempfile::tempdir().expect("sessions");
    let (started, reading) = async_channel::bounded(1);
    let (release, held) = mpsc::channel();
    let client = sovra_runtime::start_with_services(
        "explorer-test",
        AgentConfig::default(),
        RuntimeServices {
            code: Some(CodeConfig {
                directory: directory.path().join("code"),
                files: Some(Arc::new(PausedFolder {
                    started,
                    release: Mutex::new(held),
                })),
                global_instructions: vec![],
                global_commands: None,
                global_config: None,
                projects: None,
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
                variables: Arc::default(),
            }),
            ..RuntimeServices::default()
        },
    )
    .expect("runtime");
    let events = client.events();
    wait_for(&events, |event| matches!(event, Event::Ready { .. })).await;
    client
        .send(Command::FileExplorer(ExplorerCommand::List {
            request_id: 17,
            root: "fixture".into(),
            relative: String::new(),
        }))
        .expect("list");
    tokio::time::timeout(Duration::from_secs(10), reading.recv())
        .await
        .expect("read began")
        .expect("reader");
    client.send(Command::Ping).expect("ping");
    let pong = tokio::time::timeout(
        Duration::from_secs(1),
        wait_for(&events, |event| *event == Event::Pong),
    )
    .await;
    release
        .send(())
        .expect("release folder read before asserting");
    assert!(pong.is_ok(), "a folder read held up the main command queue");
    let listed = wait_for(&events, |event| matches!(event, Event::FileExplorer(_))).await;
    assert_eq!(
        listed,
        Event::FileExplorer(ExplorerEvent::Listed {
            request_id: 17,
            result: Ok(Found {
                items: vec![],
                truncated: false
            })
        })
    );
    client
        .send(Command::FileExplorer(ExplorerCommand::Open {
            request_id: 18,
            root: "fixture".into(),
            relative: "note.txt".into(),
        }))
        .expect("open");
    let opened = wait_for(&events, |event| matches!(event, Event::FileExplorer(_))).await;
    assert_eq!(
        opened,
        Event::FileExplorer(ExplorerEvent::Opened {
            request_id: 18,
            result: Ok("text from the selected folder\n".into())
        })
    );
    client.send(Command::Shutdown).expect("shutdown");
    wait_for(&events, |event| *event == Event::Stopped).await;
}

#[tokio::test]
async fn file_explorer_reports_unavailable_files() {
    let client = sovra_runtime::start("explorer-unavailable").expect("runtime");
    let events = client.events();
    client
        .send(Command::FileExplorer(ExplorerCommand::Open {
            request_id: 9,
            root: "fixture".into(),
            relative: "note.txt".into(),
        }))
        .expect("open");
    let event = wait_for(&events, |event| matches!(event, Event::FileExplorer(_))).await;
    assert!(matches!(
        event,
        Event::FileExplorer(ExplorerEvent::Opened {
            request_id: 9,
            result: Err(_)
        })
    ));
    client.send(Command::Shutdown).expect("shutdown");
    wait_for(&events, |event| *event == Event::Stopped).await;
}
