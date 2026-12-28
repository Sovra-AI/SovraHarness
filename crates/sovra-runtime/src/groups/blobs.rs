//! Content-addressed encrypted blob storage for detached DAG payloads and chunked
//! shared files. Keeps `sovra-runtime` free of `sovra-mesh` and `rusqlite` while
//! supporting durable filesystem persistence (with atomic owner-only writes) and an
//! in-memory fallback for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use sovra_core::group::{Bytes, ContentHash};
use tokio::sync::RwLock;

/// Numbers each atomic blob temp write so concurrent puts never collide.
static NEXT_BLOB_TMP: AtomicU64 = AtomicU64::new(0);

/// Store of encrypted ciphertext blobs addressed by their BLAKE3 [`ContentHash`].
#[derive(Clone)]
pub(crate) enum BlobStore {
    Dir(PathBuf),
    Memory(Arc<RwLock<BTreeMap<ContentHash, Bytes>>>),
}

impl Default for BlobStore {
    fn default() -> Self {
        Self::Memory(Arc::default())
    }
}

impl BlobStore {
    pub(crate) fn from_dir(dir: Option<PathBuf>) -> Self {
        match dir {
            Some(path) => Self::Dir(path),
            None => Self::default(),
        }
    }

    fn path_for(dir: &std::path::Path, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        dir.join(&hex[..2]).join(format!("{hex}.bin"))
    }

    fn legacy_path_for(dir: &std::path::Path, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        dir.join(&hex[..2]).join(hex)
    }

    /// Stores `bytes` without syncing the parent directory immediately. Call
    /// [`Self::sync_dirs`] once after writing a batch of file chunks.
    pub(crate) async fn put_batch(&self, bytes: &[u8]) -> Result<ContentHash, String> {
        let hash = ContentHash::of(bytes);
        self.put_verified_inner(hash, bytes, false).await?;
        Ok(hash)
    }

    /// Stores `bytes` after checking `ContentHash::of(bytes) == expected`.
    pub(crate) async fn put_verified(
        &self,
        expected: ContentHash,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.put_verified_inner(expected, bytes, true).await
    }

    async fn put_verified_inner(
        &self,
        expected: ContentHash,
        bytes: &[u8],
        sync_parent: bool,
    ) -> Result<(), String> {
        if ContentHash::of(bytes) != expected {
            return Err("blob checksum mismatch".into());
        }
        match self {
            Self::Dir(dir) => {
                let path = Self::path_for(dir, &expected);
                let parent = path
                    .parent()
                    .ok_or_else(|| "invalid blob path".to_owned())?
                    .to_path_buf();
                let owned = bytes.to_vec();
                tokio::task::spawn_blocking(move || {
                    write_private_atomic(&parent, &path, &owned, sync_parent)
                })
                .await
                .map_err(|error| error.to_string())?
            }
            Self::Memory(map) => {
                map.write()
                    .await
                    .insert(expected, Bytes::from(bytes.to_vec()));
                Ok(())
            }
        }
    }

    /// Syncs each unique parent subdirectory containing `hashes` once after a batch upload.
    pub(crate) async fn sync_dirs(&self, hashes: &[ContentHash]) -> Result<(), String> {
        let Self::Dir(dir) = self else {
            return Ok(());
        };
        if hashes.is_empty() {
            return Ok(());
        }
        let parents: BTreeSet<PathBuf> = hashes
            .iter()
            .filter_map(|hash| {
                Self::path_for(dir, hash)
                    .parent()
                    .map(std::path::Path::to_path_buf)
            })
            .collect();
        tokio::task::spawn_blocking(move || {
            #[cfg(unix)]
            for parent in parents {
                if let Ok(file) = std::fs::File::open(&parent) {
                    file.sync_all().map_err(|error| error.to_string())?;
                }
            }
            #[cfg(not(unix))]
            let _ = parents;
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// Reads and hash-verifies a stored blob off the async worker threads.
    /// Falls back to the legacy path without `.bin` if present.
    pub(crate) async fn get(&self, hash: &ContentHash) -> Option<Bytes> {
        match self {
            Self::Dir(dir) => {
                let path = Self::path_for(dir, hash);
                let legacy = Self::legacy_path_for(dir, hash);
                let expected = *hash;
                tokio::task::spawn_blocking(move || {
                    let bytes = match std::fs::read(&path) {
                        Ok(bytes) => bytes,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            std::fs::read(&legacy).ok()?
                        }
                        Err(_) => return None,
                    };
                    if ContentHash::of(&bytes) != expected {
                        tracing::warn!(hash = %expected.to_hex(), "corrupt blob ignored");
                        return None;
                    }
                    Some(Bytes::from(bytes))
                })
                .await
                .ok()
                .flatten()
            }
            Self::Memory(map) => map.read().await.get(hash).cloned(),
        }
    }

    /// Checks whether a blob exists without reading the full file on disk.
    pub(crate) async fn has(&self, hash: &ContentHash) -> bool {
        match self {
            Self::Dir(dir) => {
                if tokio::fs::try_exists(Self::path_for(dir, hash))
                    .await
                    .unwrap_or(false)
                {
                    return true;
                }
                tokio::fs::try_exists(Self::legacy_path_for(dir, hash))
                    .await
                    .unwrap_or(false)
            }
            Self::Memory(map) => map.read().await.contains_key(hash),
        }
    }

    /// Physically deletes a blob (used when `Redact` erases detached payloads or chunks).
    pub(crate) async fn delete(&self, hash: &ContentHash) -> bool {
        match self {
            Self::Dir(dir) => {
                let mut removed = false;
                for path in [Self::path_for(dir, hash), Self::legacy_path_for(dir, hash)] {
                    match tokio::fs::remove_file(&path).await {
                        Ok(()) => removed = true,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            tracing::warn!(%error, hash = %hash.to_hex(), "failed to delete redacted blob");
                        }
                    }
                }
                removed
            }
            Self::Memory(map) => map.write().await.remove(hash).is_some(),
        }
    }
}

fn write_private_atomic(
    parent: &std::path::Path,
    target: &std::path::Path,
    bytes: &[u8],
    sync_parent: bool,
) -> Result<(), String> {
    crate::private_storage::private_directory(parent)?;
    if target.exists() {
        return Ok(());
    }
    let seq = NEXT_BLOB_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".tmp.{}.{seq}", std::process::id());
    let tmp = parent.join(tmp_name);
    {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|error| error.to_string())?;
        file.write_all(bytes).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
    }
    if let Err(error) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    #[cfg(unix)]
    if sync_parent {
        std::fs::File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| error.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = sync_parent;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_puts_use_unique_tmp_and_read_legacy_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "sovra-blob-test-{}-{}",
            std::process::id(),
            NEXT_BLOB_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        let store = BlobStore::from_dir(Some(dir.clone()));
        let payload = b"shared-concurrent-blob-bytes";
        let expected = ContentHash::of(payload);

        let futs = (0..8).map(|_| {
            let store = store.clone();
            async move { store.put_verified(expected, payload).await }
        });
        for result in futures::future::join_all(futs).await {
            result.expect("put");
        }
        let bin_path = BlobStore::path_for(&dir, &expected);
        assert!(bin_path.to_string_lossy().ends_with(".bin"));
        assert!(bin_path.is_file());
        assert_eq!(
            store.get(&expected).await.as_deref(),
            Some(payload.as_slice())
        );

        // Verify fallback read when an older blob exists without `.bin`.
        let legacy_bytes = b"legacy-blob-without-ext";
        let legacy_hash = ContentHash::of(legacy_bytes);
        let legacy_path = BlobStore::legacy_path_for(&dir, &legacy_hash);
        std::fs::create_dir_all(legacy_path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&legacy_path, legacy_bytes).expect("write legacy");
        assert!(store.has(&legacy_hash).await);
        assert_eq!(
            store.get(&legacy_hash).await.as_deref(),
            Some(legacy_bytes.as_slice())
        );
        assert!(store.delete(&legacy_hash).await);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
