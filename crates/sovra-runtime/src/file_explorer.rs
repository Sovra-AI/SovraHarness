//! Reads a folder the person chose for the File explorer, through the project file port.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::code::ProjectFiles;
use sovra_core::file_explorer::{ExplorerCommand, ExplorerEvent};

pub(crate) async fn browse(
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
