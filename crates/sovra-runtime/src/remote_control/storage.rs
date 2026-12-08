//! Acquire one owner for the phone allowlist and restore only validated records.
use crate::private_storage::{io_error, private_directory, private_file, read_private};
use sovra_core::remote_control::RemoteAccess;
use std::{fs::File, path::Path};

/// Holds a JSON `true` while access should start with the app.
pub(super) const KEEP_ON_FILE: &str = "keep-on.json";

pub(super) async fn open(directory: &Path) -> Result<(File, RemoteAccess), String> {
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
            let bytes = read_private(directory, "phones.json").await?;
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
