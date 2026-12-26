//! Acquire one owner for the phone allowlist and restore only validated records.
use crate::private_storage::{
    io_error, private_directory, private_file, read_private, read_private_vault,
};
use sovra_core::remote_control::RemoteAccess;
use std::{fs::File, path::Path};

pub(super) const NAME_FILE: &str = "computer-name.json";

pub(super) async fn computer_name(directory: &Path) -> Result<Option<String>, String> {
    match tokio::fs::symlink_metadata(directory.join(NAME_FILE)).await {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&error)),
        Ok(_) => {}
    }
    let bytes = read_private(directory, NAME_FILE).await?;
    serde_json::from_slice::<String>(&bytes)
        .ok()
        .and_then(|name| {
            sovra_core::remote_control::computer_label(&name)
                .ok()
                .map(str::to_owned)
        })
        .map(Some)
        .ok_or_else(|| {
            "Couldn’t read this computer’s name. Enter it again and choose Save name.".into()
        })
}

/// Holds a JSON `true` while access should start with the app.
pub(super) const KEEP_ON_FILE: &str = "keep-on.json";

pub(super) async fn open(
    directory: &Path,
    vault: &sovra_core::SharedVaultCipher,
) -> Result<(File, RemoteAccess), String> {
    let root = directory.to_owned();
    let lock = tokio::task::spawn_blocking(move || {
        private_directory(&root)?;
        let path = root.join("owner.lock");
        match std::fs::symlink_metadata(&path) {
            Ok(_) => private_file(&path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&error)),
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(|error| io_error(&error))?;
        file.try_lock()
            .map_err(|_| "Another Sovra instance owns phone control.".to_owned())?;
        Ok::<_, String>(file)
    })
    .await
    .map_err(|_| "Phone storage worker stopped.".to_owned())??;
    let policy = match tokio::fs::symlink_metadata(directory.join("phones.json")).await {
        Ok(_) => {
            let bytes = read_private_vault(
                directory,
                "phones.json",
                crate::vault::DOMAIN_REMOTE_CONTROL,
                vault,
                4096,
            )
            .await?;
            let phones = serde_json::from_slice(&bytes)
                .map_err(|_| "Saved phone list is damaged; remote control remains off.")?;
            RemoteAccess::restore(phones, keep_on(directory).await?)
                .map_err(|error| error.to_string())?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => RemoteAccess::default(),
        Err(error) => return Err(io_error(&error)),
    };
    Ok((lock, policy))
}

/// Whether access comes back on its own at launch. Missing means off, as before this
/// file existed; a damaged file also means off, since staying unreachable is the safe
/// way to fail and the person can press Start.
async fn keep_on(directory: &Path) -> Result<bool, String> {
    match tokio::fs::symlink_metadata(directory.join(KEEP_ON_FILE)).await {
        Ok(_) => {
            let bytes = read_private(directory, KEEP_ON_FILE).await?;
            Ok(serde_json::from_slice(&bytes).unwrap_or(false))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(&error)),
    }
}

// Direct-only phones cannot discover a new port after a desktop restart. Store
// neither the interface addresses nor the relay, which may change between runs.
const PORTS_FILE: &str = "listener-ports.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Ports {
    device: super::DeviceId,
    ipv4: Option<u16>,
    ipv6: Option<u16>,
}

pub(super) async fn remember_ports(directory: &Path, endpoint: &dyn super::RemoteEndpoint) {
    let sockets = endpoint.listening_sockets();
    if sockets.is_empty() {
        return;
    }
    let ports = Ports {
        device: endpoint.address().device,
        ipv4: sockets
            .iter()
            .find(|s| s.is_ipv4())
            .map(std::net::SocketAddr::port),
        ipv6: sockets
            .iter()
            .find(|s| s.is_ipv6())
            .map(std::net::SocketAddr::port),
    };
    if let Err(error) = crate::private_storage::write_private(directory, PORTS_FILE, &ports).await {
        tracing::warn!(%error, "could not remember direct phone ports for restart");
    }
}

pub(super) async fn restart_hint(directory: &Path) -> Option<super::PeerAddress> {
    let bytes = read_private(directory, PORTS_FILE).await.ok()?;
    let ports: Ports = serde_json::from_slice(&bytes).ok()?;
    let mut addrs = Vec::new();
    if let Some(port) = ports.ipv4.filter(|port| *port >= 1024) {
        addrs.push(format!("0.0.0.0:{port}"));
    }
    if let Some(port) = ports.ipv6.filter(|port| *port >= 1024) {
        addrs.push(format!("[::]:{port}"));
    }
    (!addrs.is_empty()).then_some(super::PeerAddress {
        device: ports.device,
        relay: None,
        addrs,
    })
}
