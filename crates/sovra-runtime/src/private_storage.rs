//! Owner-private bounded files shared by local control and phone pairing.
use serde::Serialize;
use std::{fs::File, path::Path};

pub(crate) fn random_secret() -> Result<String, String> {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Secure randomness unavailable.".to_owned())?;
    let mut result = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    Ok(result)
}

pub(crate) fn private_directory(path: &Path) -> Result<(), String> {
    if !path.exists() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700);
        }
        builder.create(path).map_err(|error| io_error(&error))?;
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|error| io_error(&error))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Private directory must be a real, private directory.".into());
    }
    #[cfg(windows)]
    {
        // A newly created directory still has the process's default list.
        // Replace it before the check, and leave an already-private directory
        // alone when the check passes.
        if check_permissions(path, &metadata).is_err() {
            sovra_providers::apply_owner_only_dacl(path)?;
        }
    }
    check_permissions(path, &metadata)
}

pub(crate) fn private_file(path: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| io_error(&error))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Private file must be a real, private file.".into());
    }
    check_permissions(path, &metadata)
}

fn check_permissions(path: &Path, metadata: &std::fs::Metadata) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = path;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err("Private files must be accessible only to their owner (directory 0700, files 0600).".into());
        }
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        sovra_providers::require_owner_only_dacl(path)?;
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, metadata);
    }
    Ok(())
}

pub(crate) fn io_error(error: &std::io::Error) -> String {
    format!("Private control IO failed: {}", error.kind())
}

pub(crate) async fn write_private<T: Serialize>(
    directory: &Path,
    name: &str,
    value: &T,
) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| "Could not encode private settings.".to_owned())?;
    write_private_bytes(directory, name, bytes).await
}

pub(crate) async fn write_private_bytes(
    directory: &Path,
    name: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    write_private_bytes_owned(directory, name, bytes, ()).await
}

/// Retains the caller's ownership guard until blocking IO really finishes, even
/// when the awaiting task is cancelled. An aborted task cannot release a writer
/// lock while its already-started save is still replacing a file.
pub(crate) async fn write_private_bytes_owned<T: Send + 'static>(
    directory: &Path,
    name: &str,
    bytes: Vec<u8>,
    owner: T,
) -> Result<(), String> {
    let root = directory.to_owned();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let _owner = owner;
        write_private_now(&root, &name, &bytes)
    })
    .await
    .map_err(|_| "Private file task failed.".to_owned())?
}

/// Replaces `root/name` with `bytes` as an owner-only file, whole or not at
/// all: written beside it, synced, then renamed over it. Blocking.
pub(crate) fn write_private_now(root: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    private_directory(root)?;
    let temporary = root.join(format!(".{}", random_secret()?));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary).map_err(|error| io_error(&error))?;
        file.write_all(bytes).map_err(|error| io_error(&error))?;
        file.sync_all().map_err(|error| io_error(&error))?;
        let saved = root.join(name);
        std::fs::rename(&temporary, &saved).map_err(|error| io_error(&error))?;
        #[cfg(windows)]
        sovra_providers::apply_owner_only_dacl(&saved)?;
        #[cfg(unix)]
        File::open(root)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| io_error(&error))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

pub(crate) async fn read_private(directory: &Path, name: &str) -> Result<Vec<u8>, String> {
    read_private_bounded(directory, name, 4096).await
}

pub(crate) async fn read_private_bounded(
    directory: &Path,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let directory = directory.to_owned();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        private_directory(&directory)?;
        let path = directory.join(name);
        private_file(&path)?;
        let file = File::open(path).map_err(|error| io_error(&error))?;
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
            return Err("Private file exceeds its limit.".into());
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| "Private file task failed.".to_owned())?
}

/// Atomically writes `bytes` to `path` with owner-only permissions (0600 on Unix,
/// owner-only DACL on Windows), without requiring the parent directory to be 0700.
pub(crate) fn write_atomic_owner_only(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        std::fs::create_dir_all(parent).map_err(|error| io_error(&error))?;
    }
    let temporary = parent.join(format!(".{}", random_secret()?));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary).map_err(|error| io_error(&error))?;
        file.write_all(bytes).map_err(|error| io_error(&error))?;
        file.sync_all().map_err(|error| io_error(&error))?;
        std::fs::rename(&temporary, path).map_err(|error| io_error(&error))?;
        #[cfg(windows)]
        sovra_providers::apply_owner_only_dacl(path)?;
        #[cfg(unix)]
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| io_error(&error))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

/// Encrypts `bytes` through `vault` (when active) and writes `root/name` atomically
/// with owner-only permissions. Blocking.
pub(crate) fn write_private_vault_now(
    root: &Path,
    name: &str,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    bytes: &[u8],
) -> Result<(), String> {
    let encoded = vault
        .encrypt_for(domain, name.as_bytes(), bytes)
        .map_err(|error| error.to_string())?;
    write_private_now(root, name, &encoded)
}

/// Encrypts `bytes` through `vault` and writes `directory/name` atomically on a
/// blocking worker.
pub(crate) async fn write_private_vault(
    directory: &Path,
    name: &str,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    bytes: Vec<u8>,
) -> Result<(), String> {
    write_private_vault_owned(directory, name, domain, vault, bytes, ()).await
}

/// Like [`write_private_vault`], retaining `owner` until blocking IO completes.
pub(crate) async fn write_private_vault_owned<T: Send + 'static>(
    directory: &Path,
    name: &str,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    bytes: Vec<u8>,
    owner: T,
) -> Result<(), String> {
    let root = directory.to_owned();
    let name = name.to_owned();
    let domain = domain.to_owned();
    let vault = vault.clone();
    tokio::task::spawn_blocking(move || {
        let _owner = owner;
        write_private_vault_now(&root, &name, &domain, &vault, &bytes)
    })
    .await
    .map_err(|_| "Private file task failed.".to_owned())?
}

/// Reads `directory/name` with bounded overhead for `SVE1` envelopes and decrypts
/// through `vault`. Blocking.
pub(crate) fn read_private_vault_now(
    directory: &Path,
    name: &str,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    limit: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    private_directory(directory)?;
    let path = directory.join(name);
    private_file(&path)?;
    // Allow bounded envelope overhead (magic, nonces, per-64 KiB tags) while still
    // bounding disk reads before decryption.
    let disk_limit = limit.saturating_add(limit / 1024).saturating_add(4096);
    let file = File::open(path).map_err(|error| io_error(&error))?;
    let mut raw = Vec::new();
    file.take(disk_limit.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|error| io_error(&error))?;
    if u64::try_from(raw.len()).unwrap_or(u64::MAX) > disk_limit {
        return Err("Private file exceeds its limit.".into());
    }
    let plaintext = vault
        .decrypt_for(domain, name.as_bytes(), &raw)
        .map_err(|error| error.to_string())?;
    if u64::try_from(plaintext.len()).unwrap_or(u64::MAX) > limit {
        return Err("Private file exceeds its limit.".into());
    }
    Ok(plaintext)
}

/// Async wrapper over [`read_private_vault_now`].
pub(crate) async fn read_private_vault(
    directory: &Path,
    name: &str,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let directory = directory.to_owned();
    let name = name.to_owned();
    let domain = domain.to_owned();
    let vault = vault.clone();
    tokio::task::spawn_blocking(move || {
        read_private_vault_now(&directory, &name, &domain, &vault, limit)
    })
    .await
    .map_err(|_| "Private file task failed.".to_owned())?
}

/// Atomically migrates a single file between plaintext and `SVE1` encrypted format.
///
/// Missing files are a no-op (`Ok(())`). Already-migrated files are left untouched
/// so interrupted migrations can be resumed safely. Blocking.
pub(crate) fn migrate_private_file(
    path: &Path,
    domain: &str,
    vault: &sovra_core::SharedVaultCipher,
    encrypt: bool,
) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(&error)),
        Ok(metadata) => {
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err("Migrated private file must be a real file, not a link.".into());
            }
        }
    }
    let aad = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Migrated private file has an invalid name.".to_owned())?
        .as_bytes();
    let raw = std::fs::read(path).map_err(|error| io_error(&error))?;
    let transformed = if encrypt {
        if sovra_core::vault::is_encrypted_blob(&raw) {
            return Ok(());
        }
        vault
            .encrypt_for(domain, aad, &raw)
            .map_err(|error| error.to_string())?
    } else {
        if !sovra_core::vault::is_encrypted_blob(&raw) {
            return Ok(());
        }
        vault
            .decrypt_strict(domain, aad, &raw)
            .map_err(|error| error.to_string())?
    };
    write_atomic_owner_only(path, &transformed)
}

#[cfg(test)]
mod tests {
    use std::{fs::File, sync::Arc, time::Duration};

    #[test]
    fn cancelling_a_save_keeps_its_writer_lock_until_blocking_io_finishes() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("private");
        super::private_directory(&directory).unwrap();
        let lock_path = directory.join("writer.lock");
        let lock = Arc::new(File::create(&lock_path).unwrap());
        lock.try_lock().unwrap();
        let contender = File::open(&lock_path).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            // Hold the only blocking worker so the save has definitely been queued,
            // but cannot yet finish when its awaiting future is cancelled.
            let (release, waiting) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || waiting.recv().unwrap());
            let mut save = Box::pin(super::write_private_bytes_owned(
                &directory,
                "saved.json",
                b"durable data".to_vec(),
                lock,
            ));
            assert!(futures::poll!(&mut save).is_pending());
            drop(save);
            assert!(
                contender.try_lock().is_err(),
                "A queued save must still own the writer lock"
            );
            release.send(()).unwrap();
            blocker.await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while contender.try_lock().is_err() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(
                std::fs::read(directory.join("saved.json")).unwrap(),
                b"durable data"
            );
        });
    }

    #[cfg(unix)]
    #[test]
    fn private_files_reject_links_and_group_access() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("private");
        super::private_directory(&directory).unwrap();
        let linked = temp.path().join("linked");
        symlink(&directory, &linked).unwrap();
        assert!(super::private_directory(&linked).is_err());

        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(super::private_directory(&directory).is_err());
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();

        let file = directory.join("saved.json");
        std::fs::write(&file, b"secret").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(super::private_file(&file).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        super::private_file(&file).unwrap();

        let alias = directory.join("alias.json");
        symlink(&file, &alias).unwrap();
        assert!(super::private_file(&alias).is_err());
    }
}
