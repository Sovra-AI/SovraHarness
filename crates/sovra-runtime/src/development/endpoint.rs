//! Development mode's side of the private local connection: its requests, its saved
//! on/off choice and its words. The connection itself is [`crate::local_endpoint`].
use super::{CREDENTIAL_TIMEOUT, Incoming, MAX_FRAME, MAX_RESPONSE, REQUEST_TIMEOUT};
use crate::local_endpoint::{self, CallError, OpenError, owner_lock, remove_descriptor};
use crate::private_storage::{io_error, read_private, write_private};
use async_channel::Sender;
use sovra_core::development::UiRequest;
use std::path::Path;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    sync::oneshot,
};

pub(super) use crate::local_endpoint::Active;

/// Why development mode could not be switched on.
pub(super) fn opening_problem(error: OpenError) -> String {
    match error {
        OpenError::Held => "Another Sovra instance owns development mode.".to_owned(),
        OpenError::Failed(message) => message,
    }
}

/// Removes a descriptor left by a run that ended without closing (a crash).
/// Nothing is touched while another app holds the owner lock.
pub(super) async fn remove_stale(directory: &Path) {
    let root = directory.to_owned();
    let removed = tokio::task::spawn_blocking(move || {
        // Looked for first, so a folder nobody used is not created here.
        if std::fs::symlink_metadata(root.join("endpoint.json")).is_err() {
            return false;
        }
        let Ok(_lock) = owner_lock(&root) else {
            return false;
        };
        remove_descriptor(&root)
    })
    .await
    .unwrap_or(false);
    if removed {
        tracing::info!("removed a development endpoint left by an earlier run");
    }
}

pub(super) async fn load_enabled(directory: &Path) -> Result<bool, String> {
    if !tokio::fs::try_exists(directory.join("settings.json"))
        .await
        .map_err(|error| io_error(&error))?
    {
        return Ok(false);
    }
    serde_json::from_slice(&read_private(directory, "settings.json").await?)
        .map_err(|_| "Invalid development setting; mode remains off.".into())
}

pub(super) async fn save_enabled(directory: &Path, enabled: bool) -> Result<(), String> {
    if !enabled {
        return match tokio::fs::remove_file(directory.join("settings.json")).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(&error)),
        };
    }
    write_private(directory, "settings.json", &enabled).await
}

pub(super) async fn serve_connection(
    mut stream: TcpStream,
    token: &str,
    generation: String,
    incoming: Sender<Incoming>,
) -> Result<(), String> {
    let request: UiRequest =
        local_endpoint::read_request(&mut stream, token, MAX_FRAME, CREDENTIAL_TIMEOUT).await?;
    // The credential was right, so from here every refusal is told to the
    // client in its own words. (A wrong credential gets silence, above.)
    let Some(result) = answer(&mut stream, generation, request, &incoming).await else {
        return Err("Development client disconnected or sent extra input.".into());
    };
    let mut bytes =
        serde_json::to_vec(&result).map_err(|_| "Could not encode development reply")?;
    if bytes.len() >= MAX_RESPONSE {
        bytes = serde_json::to_vec(&Err::<serde_json::Value, _>(RESPONSE_TOO_LARGE))
            .map_err(|_| "Could not encode development reply")?;
    }
    bytes.push(b'\n');
    stream
        .write_all(&bytes)
        .await
        .map_err(|error| io_error(&error))
}

const RESPONSE_TOO_LARGE: &str = "UI snapshot exceeds the response limit.";
pub(super) const BUSY_TEXT: &str = "Development mode is busy; inspect again shortly.";

/// The reply for one authenticated request; `None` when the client went away.
async fn answer(
    stream: &mut TcpStream,
    generation: String,
    request: UiRequest,
    incoming: &Sender<Incoming>,
) -> Option<Result<serde_json::Value, String>> {
    if let Err(problem) = request.validate() {
        return Some(Err(problem.to_owned()));
    }
    let (reply, receiver) = oneshot::channel();
    if incoming
        .try_send(Incoming {
            generation,
            request,
            reply,
        })
        .is_err()
    {
        return Some(Err(BUSY_TEXT.to_owned()));
    }
    tokio::select! {
        result = receiver => Some(result.unwrap_or_else(|_| Err("Request expired or development mode was disabled; inspect before retrying an action.".into()))),
        _ = stream.read_u8() => None,
    }
}

pub(super) async fn call(
    directory: &Path,
    request: UiRequest,
) -> Result<serde_json::Value, String> {
    request.validate().map_err(str::to_owned)?;
    local_endpoint::call::<_, Result<serde_json::Value, String>>(
        directory,
        request,
        MAX_RESPONSE,
        REQUEST_TIMEOUT,
    )
    .await
    .map_err(|error| match error {
        // No descriptor at all means the mode is off; one nobody answers at means
        // the app is on its way up or down.
        CallError::Absent
            if std::fs::symlink_metadata(directory.join("endpoint.json")).is_err() =>
        {
            "Open Sovra and enable Development mode in Settings.".to_owned()
        }
        CallError::Absent => {
            "Sovra is restarting or development mode is off. Inspect again when the app is ready."
                .to_owned()
        }
        CallError::Invalid => "Unsupported development endpoint or reply.".to_owned(),
        CallError::Failed(message) => message,
        CallError::TimedOut => {
            "Development request timed out. Inspect state before retrying an action.".to_owned()
        }
    })?
}
