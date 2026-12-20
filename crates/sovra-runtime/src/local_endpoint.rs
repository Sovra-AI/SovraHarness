//! A private door into a running Sovra, for other programs of the same person.
//!
//! One loopback port, named in an owner-only file beside an OS-held lock. Every
//! request carries the secret from that file, has a size limit and must arrive
//! quickly. A wrong secret gets no answer at all. Development mode and
//! [`crate::presence`] each open their own, with their own requests; nothing sent to
//! one is understood by the other.

use std::fs::File;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::private_storage::{
    io_error, private_directory, private_file, random_secret, read_private, write_private,
};

const DESCRIPTOR: &str = "endpoint.json";
const LOCK: &str = "owner.lock";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Descriptor {
    version: u8,
    port: u16,
    pub(crate) token: String,
    pub(crate) generation: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    token: String,
    request: T,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum OpenError {
    #[error("Another Sovra instance owns this folder.")]
    Held,
    #[error("{0}")]
    Failed(String),
}

impl From<String> for OpenError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

pub(crate) struct Active {
    pub(crate) descriptor: Descriptor,
    pub(crate) listener: TcpListener,
    directory: PathBuf,
    // An OS-held lock, released only after our descriptor is removed.
    _lock: Arc<File>,
}

impl Active {
    /// Takes the folder's lock and opens its door.
    pub(crate) async fn open(directory: &Path) -> Result<Self, OpenError> {
        let root = directory.to_owned();
        let lock = tokio::task::spawn_blocking(move || owner_lock(&root))
            .await
            .map_err(|_| "Local connection setup failed.".to_owned())??;
        Self::listen(directory, Arc::new(lock)).await
    }

    /// Opens the door of a folder whose lock the caller holds already.
    pub(crate) async fn listen(directory: &Path, lock: Arc<File>) -> Result<Self, OpenError> {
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
        write_private(directory, DESCRIPTOR, &descriptor).await?;
        Ok(Self {
            descriptor,
            listener,
            directory: directory.to_owned(),
            _lock: lock,
        })
    }

    pub(crate) async fn close(self) {
        if let Err(error) = tokio::fs::remove_file(self.directory.join(DESCRIPTOR)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove the local endpoint; its listener is closed");
        }
    }
}

/// Takes the lock that says this process owns `root`. Blocking.
pub(crate) fn owner_lock(root: &Path) -> Result<File, OpenError> {
    private_directory(root)?;
    let lock_path = root.join(LOCK);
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
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(OpenError::Held),
        Err(std::fs::TryLockError::Error(error)) => Err(OpenError::Failed(io_error(&error))),
    }
}

/// Removes a descriptor left by a run that ended without closing (a crash). A client
/// would otherwise send that run's secret to whatever listens on its old port now.
/// The caller holds the lock. Blocking.
pub(crate) fn remove_descriptor(root: &Path) -> bool {
    let descriptor = root.join(DESCRIPTOR);
    std::fs::symlink_metadata(&descriptor).is_ok() && std::fs::remove_file(descriptor).is_ok()
}

pub(crate) async fn read_frame<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    BufReader::new(reader.take(u64::try_from(limit + 1).map_err(|_| "Invalid frame limit")?))
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|error| io_error(&error))?;
    if bytes.len() > limit || bytes.last() != Some(&b'\n') {
        return Err("Invalid or oversized local request.".into());
    }
    Ok(bytes)
}

/// The request of one new connection, once it has shown the right secret. Any local
/// account can reach a loopback port, so a connection that says nothing gives up its
/// place after `patience`.
pub(crate) async fn read_request<T: DeserializeOwned>(
    stream: &mut TcpStream,
    token: &str,
    limit: usize,
    patience: Duration,
) -> Result<T, String> {
    let bytes = tokio::time::timeout(patience, read_frame(stream, limit))
        .await
        .map_err(|_| "The client sent no request in time.".to_owned())??;
    let envelope: Envelope<T> =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid local request")?;
    if envelope.token.len() != token.len()
        || envelope
            .token
            .bytes()
            .zip(token.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            != 0
    {
        return Err("Invalid local credential.".into());
    }
    Ok(envelope.request)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallError {
    /// No descriptor, or nothing listens where it points: starting, stopping or off.
    Absent,
    /// The descriptor or the answer makes no sense.
    Invalid,
    Failed(String),
    TimedOut,
}

/// Sends one request to the copy that owns `directory` and waits for its answer.
pub(crate) async fn call<Q: Serialize, A: DeserializeOwned>(
    directory: &Path,
    request: Q,
    max_answer: usize,
    patience: Duration,
) -> Result<A, CallError> {
    tokio::time::timeout(patience, async {
        let bytes = read_private(directory, DESCRIPTOR)
            .await
            .map_err(|_| CallError::Absent)?;
        let descriptor: Descriptor =
            serde_json::from_slice(&bytes).map_err(|_| CallError::Invalid)?;
        if descriptor.version != 1 || descriptor.token.len() != 64 || descriptor.port == 0 {
            return Err(CallError::Invalid);
        }
        let mut stream =
            TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, descriptor.port))
                .await
                .map_err(|_| CallError::Absent)?;
        let mut bytes = serde_json::to_vec(&Envelope {
            token: descriptor.token,
            request,
        })
        .map_err(|_| CallError::Invalid)?;
        bytes.push(b'\n');
        stream
            .write_all(&bytes)
            .await
            .map_err(|error| CallError::Failed(io_error(&error)))?;
        let answer = read_frame(&mut stream, max_answer)
            .await
            .map_err(CallError::Failed)?;
        serde_json::from_slice(&answer).map_err(|_| CallError::Invalid)
    })
    .await
    .map_err(|_| CallError::TimedOut)?
}
