//! Private, authenticated, bounded local IPC behind the stdio MCP transport.
use super::{CREDENTIAL_TIMEOUT, Incoming, MAX_FRAME, MAX_RESPONSE, REQUEST_TIMEOUT};
use crate::private_storage::{
    io_error, private_directory, private_file, random_secret, read_private, write_private,
};
use async_channel::Sender;
use serde::{Deserialize, Serialize};
use sovra_core::development::UiRequest;
use std::{
    fs::File,
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Descriptor {
    version: u8,
    port: u16,
    pub(super) token: String,
    pub(super) generation: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    token: String,
    request: UiRequest,
}

pub(super) struct Active {
    pub(super) descriptor: Descriptor,
    pub(super) listener: TcpListener,
    directory: PathBuf,
    // An OS-held lock, released only after our descriptor is removed.
    _lock: File,
}

impl Active {
    pub(super) async fn open(directory: &Path) -> Result<Self, String> {
        let root = directory.to_owned();
        let lock = tokio::task::spawn_blocking(move || owner_lock(&root))
            .await
            .map_err(|_| "Development setup task failed.".to_owned())??;
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| io_error(&error))?;
        let descriptor = Descriptor {
            version: 1,
            port: listener
                .local_addr()
                .map_err(|error| io_error(&error))?
                .port(),
            token: random_secret()?,
            generation: random_secret()?,
        };
        write_private(directory, "endpoint.json", &descriptor).await?;
        Ok(Self {
            descriptor,
            listener,
            directory: directory.to_owned(),
            _lock: lock,
        })
    }

    pub(super) async fn close(self) {
        // The lock guarantees no other app could have replaced this descriptor.
        if let Err(error) = tokio::fs::remove_file(self.directory.join("endpoint.json")).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove development endpoint; listener is revoked");
        }
    }
}

/// Takes the lock that says this app owns development mode in `root`. Blocking.
fn owner_lock(root: &Path) -> Result<File, String> {
    private_directory(root)?;
    let lock_path = root.join("owner.lock");
    if lock_path.exists() {
        private_file(&lock_path)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(lock_path).map_err(|error| io_error(&error))?;
    file.try_lock()
        .map_err(|_| "Another Sovra instance owns development mode.".to_owned())?;
    Ok(file)
}

/// Removes a descriptor left by a run that ended without closing (a crash).
/// The bridge would otherwise send that run's token to whatever listens on its
/// old port now. Nothing is touched while another app holds the owner lock.
pub(super) async fn remove_stale(directory: &Path) {
    let root = directory.to_owned();
    let removed = tokio::task::spawn_blocking(move || {
        let descriptor = root.join("endpoint.json");
        if std::fs::symlink_metadata(&descriptor).is_err() {
            return false;
        }
        let Ok(_lock) = owner_lock(&root) else {
            return false;
        };
        std::fs::remove_file(descriptor).is_ok()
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

async fn read_frame<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    BufReader::new(reader.take(u64::try_from(limit + 1).map_err(|_| "Invalid frame limit")?))
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|error| io_error(&error))?;
    if bytes.len() > limit || bytes.last() != Some(&b'\n') {
        return Err("Invalid or oversized development frame.".into());
    }
    Ok(bytes)
}

pub(super) async fn serve_connection(
    mut stream: TcpStream,
    token: &str,
    generation: String,
    incoming: Sender<Incoming>,
) -> Result<(), String> {
    let bytes = tokio::time::timeout(CREDENTIAL_TIMEOUT, read_frame(&mut stream, MAX_FRAME))
        .await
        .map_err(|_| "Development client sent no request in time.".to_owned())??;
    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid development request")?;
    if envelope.token.len() != token.len()
        || envelope
            .token
            .bytes()
            .zip(token.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            != 0
    {
        return Err("Invalid development credential.".into());
    }
    // The credential was right, so from here every refusal is told to the
    // client in its own words. (A wrong credential gets silence, above.)
    let Some(result) = answer(&mut stream, generation, envelope.request, &incoming).await else {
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
    tokio::time::timeout(REQUEST_TIMEOUT, async {
        let descriptor: Descriptor = serde_json::from_slice(
            &read_private(directory, "endpoint.json")
                .await
                .map_err(|_| "Open Sovra and enable Development mode in Settings.".to_owned())?,
        )
        .map_err(|_| "Invalid local development descriptor.")?;
        if descriptor.version != 1 || descriptor.token.len() != 64 || descriptor.port == 0 {
            return Err("Unsupported development endpoint.".into());
        }
        let mut stream = TcpStream::connect(SocketAddrV4::new(
            Ipv4Addr::LOCALHOST,
            descriptor.port,
        ))
        .await
        .map_err(|_| {
            "Sovra is restarting or development mode is off. Inspect again when the app is ready."
                .to_owned()
        })?;
        let mut bytes = serde_json::to_vec(&Envelope {
            token: descriptor.token,
            request,
        })
        .map_err(|_| "Invalid request")?;
        bytes.push(b'\n');
        stream
            .write_all(&bytes)
            .await
            .map_err(|error| io_error(&error))?;
        let response = read_frame(&mut stream, MAX_RESPONSE).await?;
        serde_json::from_slice::<Result<serde_json::Value, String>>(&response)
            .map_err(|_| "Invalid development response".to_owned())?
    })
    .await
    .map_err(|_| {
        "Development request timed out. Inspect state before retrying an action.".to_owned()
    })?
}
