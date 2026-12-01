//! Reads a folder the person chose for the File explorer, through the project file port.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::code::ProjectFiles;
use sovra_core::file_explorer::{ExplorerCommand, ExplorerEvent};

pub(crate) struct ExplorerRuntime {
    commands: Sender<ExplorerCommand>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
}

impl ExplorerRuntime {
    pub(crate) fn start(
        files: Option<Arc<dyn ProjectFiles>>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        // One reader and a bounded queue keep slow disks from occupying the
        // command loop or creating an unbounded number of blocking IO tasks.
        let (commands, receiver) = async_channel::bounded(8);
        let task = handle.spawn({
            let events = events.clone();
            async move {
                while let Ok(command) = receiver.recv().await {
                    browse(files.clone(), command, events.clone()).await;
                }
            }
        });
        Self {
            commands,
            events,
            task,
        }
    }

    pub(crate) fn send(&self, command: ExplorerCommand) {
        if let Err(error) = self.commands.try_send(command) {
            let command = error.into_inner();
            let event = failed(
                matches!(command, ExplorerCommand::Open { .. }),
                request_id(&command),
            );
            let _ = self.events.try_send(Event::FileExplorer(event));
        }
    }

    pub(crate) async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for ExplorerRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn browse(
    files: Option<Arc<dyn ProjectFiles>>,
    command: ExplorerCommand,
    events: Sender<Event>,
) {
    let request_id = request_id(&command);
    let opening = matches!(command, ExplorerCommand::Open { .. });
    let event = match files {
        Some(files) => {
            match tokio::task::spawn_blocking(move || read(files.as_ref(), command)).await {
                Ok(event) => event,
                Err(_) => failed(opening, request_id),
            }
        }
        None => failed(opening, request_id),
    };
    let _ = events.send(Event::FileExplorer(event)).await;
}

fn request_id(command: &ExplorerCommand) -> u64 {
    match command {
        ExplorerCommand::List { request_id, .. } | ExplorerCommand::Open { request_id, .. } => {
            *request_id
        }
    }
}

fn read(files: &dyn ProjectFiles, command: ExplorerCommand) -> ExplorerEvent {
    match command {
        ExplorerCommand::List {
            request_id,
            root,
            relative,
        } => ExplorerEvent::Listed {
            request_id,
            result: files
                .list(&root, &relative)
                .map_err(|error| error.to_string()),
        },
        ExplorerCommand::Open {
            request_id,
            root,
            relative,
        } => ExplorerEvent::Opened {
            request_id,
            result: files
                .read_text(&root, &relative)
                .map_err(|error| error.to_string()),
        },
    }
}

fn failed(opening: bool, request_id: u64) -> ExplorerEvent {
    let message = "File explorer cannot read folders right now.".to_owned();
    if opening {
        ExplorerEvent::Opened {
            request_id,
            result: Err(message),
        }
    } else {
        ExplorerEvent::Listed {
            request_id,
            result: Err(message),
        }
    }
}
