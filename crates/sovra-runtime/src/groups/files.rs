//! Chunked AEAD-sealed shared files and detached blob helpers for groups.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::StreamExt as _;
use sovra_core::group::{
    Bytes, ContentHash, ContentHasher, FILE_CHUNK_BYTES, GroupCipher, GroupEvent, GroupId,
    GroupProblem, KnowledgeBody, KnowledgeOp, LaneId, MAX_SHARED_FILE_BYTES, OpHash, PeerAddress,
    PeerRequest, PeerResponse, ShareRequestId, SharedFile, SharedFileManifest, Space,
    check_file_manifest,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{Groups, Inner, REQUEST_TIMEOUT};

/// Numbers temporary local save files so concurrent saves never collide.
static NEXT_SAVE_TMP: AtomicU64 = AtomicU64::new(0);
/// Maximum concurrent chunk downloads per file fetch.
const CHUNK_FETCH_CONCURRENCY: usize = 4;

/// Associated data binding an encrypted file chunk to its group, lane, key, and index.
pub(super) fn chunk_aad(group: &GroupId, lane: &LaneId, key: &OpHash, chunk_index: u32) -> Vec<u8> {
    let mut aad = b"sovra-file-chunk-v1".to_vec();
    aad.extend_from_slice(group.as_bytes());
    aad.extend_from_slice(lane.0.as_bytes());
    aad.extend_from_slice(key.as_bytes());
    aad.extend_from_slice(&chunk_index.to_le_bytes());
    aad
}

/// Sanitizes a file name to a single safe basename with no path separators.
pub(super) fn sanitize_file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or("shared-file");
    let cleaned: String = base
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '/' | '\\'))
        .collect();
    let trimmed = cleaned.trim().replace("..", "_");
    if trimmed.is_empty() {
        "shared-file".into()
    } else {
        trimmed
    }
}

/// Collects every chunk hash still referenced by unredacted files or active live
/// project attachments so redacting one copy never breaks another reference.
pub(super) fn referenced_chunk_hashes(inner: &Inner) -> BTreeSet<ContentHash> {
    let mut keep = BTreeSet::new();
    for view in std::iter::once(&inner.view).chain(inner.pairs.values()) {
        for file in view.files.values() {
            if !matches!(file.status, sovra_core::group::DetailStatus::Redacted) {
                keep.extend(file.manifest.chunks.iter().copied());
                if let Some(preview) = file.manifest.preview_blob {
                    keep.insert(preview);
                }
            }
        }
        for project in view.live_projects.values() {
            for attached in project.files.values() {
                if attached.active {
                    keep.extend(attached.manifest.chunks.iter().copied());
                    if let Some(preview) = attached.manifest.preview_blob {
                        keep.insert(preview);
                    }
                }
            }
        }
    }
    keep
}

/// Finds the lane key id that sealed a given operation (`Sealed` or `Detached`).
pub(super) fn key_id_of_op(knowledge: &[KnowledgeOp], id: &OpHash) -> Option<OpHash> {
    knowledge.iter().find_map(|op| {
        if op.hash() != *id {
            return None;
        }
        match &op.unsigned().body {
            KnowledgeBody::Sealed { key, .. } | KnowledgeBody::Detached { key, .. } => Some(*key),
            _ => None,
        }
    })
}

/// Decrypts one chunk using the primary lane key or any spare bytes offered under it.
fn decrypt_chunk(
    cipher: &dyn GroupCipher,
    key_id: &OpHash,
    lane_keys: &BTreeMap<OpHash, [u8; 32]>,
    spare_keys: &BTreeMap<OpHash, Vec<[u8; 32]>>,
    aad: &[u8],
    ciphertext: &[u8],
) -> Option<Vec<u8>> {
    if let Some(primary) = lane_keys.get(key_id)
        && let Some(plain) = cipher.decrypt(primary, aad, ciphertext)
    {
        return Some(plain);
    }
    spare_keys
        .get(key_id)
        .into_iter()
        .flatten()
        .find_map(|spare| cipher.decrypt(spare, aad, ciphertext))
}

impl Groups {
    /// Shares a local file by splitting it into 256 KiB AEAD-sealed blobs and
    /// storing only its content-addressed manifest in the knowledge DAG.
    pub(super) async fn share_file(
        self: &Arc<Self>,
        path: String,
        file_name: String,
        mime_type: String,
        caption: String,
        space: Space,
        request_id: Option<ShareRequestId>,
    ) {
        let fail = |problem: GroupProblem| async {
            if let Some(request_id) = request_id {
                let group = self.group().await;
                self.tell(GroupEvent::ShareFailed {
                    request_id,
                    group,
                    problem,
                })
                .await;
            } else {
                self.emit(GroupEvent::Problem(problem)).await;
            }
        };
        let metadata = match tokio::fs::metadata(&path).await {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => {
                fail(GroupProblem::Other("Choose a file, not a folder.".into())).await;
                return;
            }
            Err(error) => {
                fail(GroupProblem::Other(format!(
                    "Couldn't read that file: {error}."
                )))
                .await;
                return;
            }
        };
        if metadata.len() > MAX_SHARED_FILE_BYTES {
            fail(GroupProblem::Other(
                "That file is too large to share in a group (limit 256 MB).".into(),
            ))
            .await;
            return;
        }
        let file = match tokio::fs::File::open(&path).await {
            Ok(file) => file,
            Err(error) => {
                fail(GroupProblem::Other(format!(
                    "Couldn't read that file: {error}."
                )))
                .await;
                return;
            }
        };
        let safe_name = sanitize_file_name(if file_name.trim().is_empty() {
            &path
        } else {
            &file_name
        });
        let (group, lane, key_id, key, key_parcels) = {
            let mut inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                fail(GroupProblem::Other("Create or join a group first.".into())).await;
                return;
            };
            if Self::view_of(&inner, &space).is_none() {
                fail(GroupProblem::Other(
                    "You aren't in that group space.".into(),
                ))
                .await;
                return;
            }
            let lane = space.lane(&roster.group);
            let Some((key_id, key, added)) = self.ensure_key(&mut inner, &roster, &space).await
            else {
                fail(GroupProblem::Other(
                    "Couldn't prepare an encryption key for this file.".into(),
                ))
                .await;
                return;
            };
            let peers = self.peers(&inner);
            let parcels = Self::pack(&mut inner, peers, &added);
            (roster.group, lane, key_id, key, parcels)
        };
        if !key_parcels.is_empty() {
            self.broadcast(group, &[], key_parcels);
        }
        let expected_chunks = usize::try_from(metadata.len())
            .unwrap_or(0)
            .div_ceil(FILE_CHUNK_BYTES);
        let mut chunks = Vec::with_capacity(expected_chunks);
        let mut hasher = ContentHasher::new();
        let mut total_bytes: u64 = 0;
        let mut reader = tokio::io::BufReader::with_capacity(FILE_CHUNK_BYTES, file);
        let mut buf = vec![0u8; FILE_CHUNK_BYTES];
        let mut chunk_idx: u32 = 0;
        loop {
            let mut filled = 0usize;
            while filled < FILE_CHUNK_BYTES {
                match reader.read(&mut buf[filled..]).await {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(error) => {
                        fail(GroupProblem::Other(format!(
                            "Couldn't read that file: {error}."
                        )))
                        .await;
                        return;
                    }
                }
            }
            if filled == 0 {
                break;
            }
            let next_total = total_bytes.saturating_add(filled as u64);
            if next_total > MAX_SHARED_FILE_BYTES {
                fail(GroupProblem::Other(
                    "That file is too large to share in a group (limit 256 MB).".into(),
                ))
                .await;
                return;
            }
            let plain = &buf[..filled];
            hasher.update(plain);
            total_bytes = next_total;
            let aad = chunk_aad(&group, &lane, &key_id, chunk_idx);
            chunk_idx = chunk_idx.saturating_add(1);
            let Some(ciphertext) = self.cipher.encrypt(&key, &aad, plain) else {
                fail(GroupProblem::Other("Couldn't encrypt file chunk.".into())).await;
                return;
            };
            match self.blobs.put_batch(&ciphertext).await {
                Ok(hash) => chunks.push(hash),
                Err(error) => {
                    fail(GroupProblem::Other(format!(
                        "Couldn't save encrypted file chunk: {error}."
                    )))
                    .await;
                    return;
                }
            }
        }
        if let Err(error) = self.blobs.sync_dirs(&chunks).await {
            fail(GroupProblem::Other(format!(
                "Couldn't flush encrypted file chunks: {error}."
            )))
            .await;
            return;
        }
        let root_hash = hasher.finalize();
        let manifest = SharedFileManifest {
            file_name: safe_name,
            mime_type: mime_type.trim().to_owned(),
            total_bytes,
            root_hash,
            chunks,
            preview_blob: None,
        };
        if let Err(error) = check_file_manifest(&manifest, &caption) {
            fail(GroupProblem::Other(format!("Can't share file: {error}."))).await;
            return;
        }
        let body = KnowledgeBody::ShareFile {
            manifest,
            caption,
            replaces: Vec::new(),
            origin: path,
        };
        if let Err(problem) = self
            .save_knowledge_with_key(space, body, None, request_id, Some((key_id, key)))
            .await
        {
            if let Some(request_id) = request_id {
                self.tell(GroupEvent::ShareFailed {
                    request_id,
                    group: Some(group),
                    problem,
                })
                .await;
            } else {
                self.emit(GroupEvent::Problem(problem)).await;
            }
        }
    }

    /// Stores plaintext bytes directly into a chunked shared file (used by phone uploads).
    pub(super) async fn share_file_bytes(
        self: &Arc<Self>,
        bytes: Vec<u8>,
        file_name: String,
        mime_type: String,
        caption: String,
        space: Space,
    ) -> Result<OpHash, GroupProblem> {
        if bytes.len() as u64 > MAX_SHARED_FILE_BYTES {
            return Err(GroupProblem::Other(
                "That file is too large to share in a group (limit 256 MB).".into(),
            ));
        }
        let safe_name = sanitize_file_name(&file_name);
        let total_bytes = bytes.len() as u64;
        let root_hash = ContentHash::of(&bytes);
        let (group, lane, key_id, key, key_parcels) = {
            let mut inner = self.inner.lock().await;
            let Some(roster) = inner.roster.clone() else {
                return Err(GroupProblem::Other("Create or join a group first.".into()));
            };
            if Self::view_of(&inner, &space).is_none() {
                return Err(GroupProblem::Other(
                    "You aren't in that group space.".into(),
                ));
            }
            let lane = space.lane(&roster.group);
            let Some((key_id, key, added)) = self.ensure_key(&mut inner, &roster, &space).await
            else {
                return Err(GroupProblem::Other(
                    "Couldn't prepare an encryption key for this file.".into(),
                ));
            };
            let peers = self.peers(&inner);
            let parcels = Self::pack(&mut inner, peers, &added);
            (roster.group, lane, key_id, key, parcels)
        };
        if !key_parcels.is_empty() {
            self.broadcast(group, &[], key_parcels);
        }
        let mut chunks = Vec::with_capacity(bytes.len().div_ceil(FILE_CHUNK_BYTES));
        for (idx, chunk) in bytes.chunks(FILE_CHUNK_BYTES).enumerate() {
            let chunk_index = u32::try_from(idx).unwrap_or(u32::MAX);
            let aad = chunk_aad(&group, &lane, &key_id, chunk_index);
            let ciphertext = self
                .cipher
                .encrypt(&key, &aad, chunk)
                .ok_or_else(|| GroupProblem::Other("Couldn't encrypt file chunk.".into()))?;
            let hash = self
                .blobs
                .put_batch(&ciphertext)
                .await
                .map_err(GroupProblem::Other)?;
            chunks.push(hash);
        }
        self.blobs
            .sync_dirs(&chunks)
            .await
            .map_err(GroupProblem::Other)?;
        let manifest = SharedFileManifest {
            file_name: safe_name,
            mime_type: mime_type.trim().to_owned(),
            total_bytes,
            root_hash,
            chunks,
            preview_blob: None,
        };
        check_file_manifest(&manifest, &caption)
            .map_err(|error| GroupProblem::Other(format!("Can't share file: {error}.")))?;
        let body = KnowledgeBody::ShareFile {
            manifest,
            caption,
            replaces: Vec::new(),
            origin: String::new(),
        };
        self.save_knowledge_returning_id(space, body, None, None, Some((key_id, key)))
            .await
    }

    /// Finds a `SharedFile` and its space among the views this computer holds.
    pub(super) fn find_file(inner: &Inner, id: &OpHash) -> Option<(SharedFile, Space, OpHash)> {
        let (file, space) = std::iter::once(&inner.view)
            .chain(inner.pairs.values())
            .find_map(|view| view.files.get(id).map(|f| (f.clone(), view.space)))?;
        let key_id = key_id_of_op(&inner.record.knowledge, id)?;
        Some((file, space, key_id))
    }

    /// Downloads any missing encrypted chunks for `id` from online group peers.
    pub(super) async fn fetch_file(self: &Arc<Self>, id: OpHash) -> Result<(), String> {
        self.fetch_file_inner(id, 100).await
    }

    async fn fetch_file_inner(
        self: &Arc<Self>,
        id: OpHash,
        done_percent: u8,
    ) -> Result<(), String> {
        let (group, file, peers) = {
            let inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                return Err("Not in a group.".into());
            };
            let Some((file, _, _)) = Self::find_file(&inner, &id) else {
                return Err("That shared file isn't available yet.".into());
            };
            (group, file, self.peers(&inner))
        };
        let total = file.manifest.chunks.len();
        if total == 0 {
            self.set_file_progress(id, done_percent).await;
            return Ok(());
        }
        let mut ready = 0usize;
        let mut missing = Vec::new();
        for (idx, chunk_hash) in file.manifest.chunks.iter().copied().enumerate() {
            if self.blobs.has(&chunk_hash).await {
                ready += 1;
            } else {
                missing.push((idx, chunk_hash));
            }
        }
        if !missing.is_empty() {
            let mut fetched_hashes = Vec::with_capacity(missing.len());
            let mut stream = futures::stream::iter(missing)
                .map(|(idx, chunk_hash)| {
                    let transport = self.transport.clone();
                    let blobs = self.blobs.clone();
                    let peers = peers.clone();
                    async move {
                        let chunk_index = u32::try_from(idx).ok();
                        let mut outcomes = Vec::with_capacity(peers.len());
                        for peer in &peers {
                            let request = PeerRequest::GetBlobChunk {
                                group,
                                hash: chunk_hash,
                                chunk_index,
                            };
                            match tokio::time::timeout(
                                REQUEST_TIMEOUT,
                                transport.request(peer, request),
                            )
                            .await
                            {
                                Ok(Ok(PeerResponse::BlobChunk { hash, data }))
                                    if hash == chunk_hash
                                        && blobs
                                            .put_verified(chunk_hash, data.as_slice())
                                            .await
                                            .is_ok() =>
                                {
                                    outcomes.push((peer.device, None));
                                    return (Some(chunk_hash), outcomes);
                                }
                                Ok(Ok(_)) => {
                                    outcomes.push((peer.device, Some("unexpected reply".into())));
                                }
                                Ok(Err(error)) => {
                                    outcomes.push((peer.device, Some(error.to_string())));
                                }
                                Err(_) => {
                                    outcomes.push((peer.device, Some("no answer in time".into())));
                                }
                            }
                        }
                        (None, outcomes)
                    }
                })
                .buffer_unordered(CHUNK_FETCH_CONCURRENCY);
            while let Some((result, outcomes)) = stream.next().await {
                for (device, err) in outcomes {
                    if let Some(error) = err {
                        self.record_miss(device, &error).await;
                    } else {
                        self.saw(device).await;
                    }
                }
                if let Some(hash) = result {
                    fetched_hashes.push(hash);
                    ready += 1;
                    let pct = u8::try_from((ready * usize::from(done_percent)) / total)
                        .unwrap_or(done_percent);
                    self.set_file_progress(id, pct).await;
                } else {
                    let pct =
                        u8::try_from((ready * usize::from(done_percent)) / total).unwrap_or(0);
                    self.set_file_progress(id, pct).await;
                    return Err("Some parts of that file couldn't be reached right now.".into());
                }
            }
            let _ = self.blobs.sync_dirs(&fetched_hashes).await;
        }
        self.set_file_progress(id, done_percent).await;
        Ok(())
    }

    async fn fetch_single_chunk(
        self: &Arc<Self>,
        group: GroupId,
        peers: &[PeerAddress],
        idx: usize,
        chunk_hash: ContentHash,
    ) -> Result<(), String> {
        if self.blobs.has(&chunk_hash).await {
            return Ok(());
        }
        let chunk_index = u32::try_from(idx).ok();
        for peer in peers {
            let request = PeerRequest::GetBlobChunk {
                group,
                hash: chunk_hash,
                chunk_index,
            };
            if let Ok(PeerResponse::BlobChunk { hash, data }) =
                self.ask_within(peer, request, REQUEST_TIMEOUT).await
                && hash == chunk_hash
                && self
                    .blobs
                    .put_verified(chunk_hash, data.as_slice())
                    .await
                    .is_ok()
            {
                return Ok(());
            }
        }
        Err("Some parts of that file couldn't be reached right now.".into())
    }

    async fn set_file_progress(&self, id: OpHash, percent: u8) {
        let changed = {
            let mut inner = self.inner.lock().await;
            let entry = inner.file_progress.entry(id).or_insert(u8::MAX);
            if *entry == percent {
                false
            } else {
                *entry = percent;
                true
            }
        };
        if changed {
            self.emit(GroupEvent::FileProgress { id, percent }).await;
        }
    }

    /// Fetches and decrypts only the 256 KiB chunk(s) overlapping `[offset, offset + len)`.
    /// Returns `(sanitized_file_name, slice_bytes, has_more)`.
    pub(super) async fn read_file_slice(
        self: &Arc<Self>,
        id: OpHash,
        offset: u64,
        len: usize,
    ) -> Result<(String, Vec<u8>, bool), String> {
        let (group, lane, file, key_id, lane_keys, spare_keys, peers) = {
            let inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                return Err("Not in a group.".into());
            };
            let Some((file, space, key_id)) = Self::find_file(&inner, &id) else {
                return Err("That shared file isn't available yet.".into());
            };
            (
                group,
                space.lane(&group),
                file,
                key_id,
                inner.lane_keys.clone(),
                inner.spare_keys.clone(),
                self.peers(&inner),
            )
        };
        let safe_name = sanitize_file_name(&file.manifest.file_name);
        let total = file.manifest.total_bytes;
        if offset >= total || len == 0 || file.manifest.chunks.is_empty() {
            return Ok((safe_name, Vec::new(), false));
        }
        let end = offset.saturating_add(len as u64).min(total);
        let chunk_size = FILE_CHUNK_BYTES as u64;
        let first_idx =
            usize::try_from(offset / chunk_size).map_err(|_| "Invalid offset.".to_owned())?;
        let last_idx = usize::try_from((end - 1) / chunk_size)
            .map_err(|_| "Invalid offset.".to_owned())?
            .min(file.manifest.chunks.len().saturating_sub(1));

        let mut out = Vec::with_capacity(usize::try_from(end - offset).unwrap_or(0));
        for idx in first_idx..=last_idx {
            let chunk_hash = file.manifest.chunks[idx];
            self.fetch_single_chunk(group, &peers, idx, chunk_hash)
                .await?;
            let ciphertext = self
                .blobs
                .get(&chunk_hash)
                .await
                .ok_or_else(|| "A file chunk is missing.".to_owned())?;
            let chunk_index = u32::try_from(idx).unwrap_or(u32::MAX);
            let aad = chunk_aad(&group, &lane, &key_id, chunk_index);
            let piece = decrypt_chunk(
                self.cipher.as_ref(),
                &key_id,
                &lane_keys,
                &spare_keys,
                &aad,
                ciphertext.as_slice(),
            )
            .ok_or_else(|| "This computer doesn't hold the key for that file.".to_owned())?;
            let chunk_start = (idx as u64) * chunk_size;
            let slice_start = usize::try_from(offset.saturating_sub(chunk_start))
                .unwrap_or(0)
                .min(piece.len());
            let slice_end = usize::try_from(end.saturating_sub(chunk_start))
                .unwrap_or(piece.len())
                .min(piece.len());
            out.extend_from_slice(&piece[slice_start..slice_end]);
        }
        Ok((safe_name, out, end < total))
    }

    /// Fetches, decrypts, verifies, and streams a shared file chunk-by-chunk
    /// into a temporary file before atomically renaming it into place.
    pub(super) async fn save_file_locally(
        self: &Arc<Self>,
        id: OpHash,
        target_path: Option<String>,
    ) {
        if let Err(error) = self.fetch_file_inner(id, 99).await {
            self.emit(GroupEvent::Problem(GroupProblem::Other(error)))
                .await;
            return;
        }
        let (group, lane, file, key_id, lane_keys, spare_keys) = {
            let inner = self.inner.lock().await;
            let Some(group) = inner.record.group else {
                self.emit(GroupEvent::Problem(GroupProblem::Other(
                    "Not in a group.".into(),
                )))
                .await;
                return;
            };
            let Some((file, space, key_id)) = Self::find_file(&inner, &id) else {
                self.emit(GroupEvent::Problem(GroupProblem::Other(
                    "That shared file isn't available.".into(),
                )))
                .await;
                return;
            };
            (
                group,
                space.lane(&group),
                file,
                key_id,
                inner.lane_keys.clone(),
                inner.spare_keys.clone(),
            )
        };
        let file_name = sanitize_file_name(&file.manifest.file_name);
        let dest = match target_path {
            Some(path) if !path.trim().is_empty() => PathBuf::from(path),
            _ => {
                let base = std::env::var_os("HOME")
                    .map_or_else(|| PathBuf::from("."), PathBuf::from)
                    .join("Downloads");
                base.join(&file_name)
            }
        };
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if let Err(error) = tokio::fs::create_dir_all(parent).await {
            self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                "Couldn't create folder: {error}."
            ))))
            .await;
            return;
        }
        let seq = NEXT_SAVE_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
        let mut out = match tokio::fs::File::create(&tmp).await {
            Ok(file) => file,
            Err(error) => {
                self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                    "Couldn't save file: {error}."
                ))))
                .await;
                return;
            }
        };
        let mut hasher = ContentHasher::new();
        for (idx, chunk_hash) in file.manifest.chunks.iter().enumerate() {
            let Some(ciphertext) = self.blobs.get(chunk_hash).await else {
                let _ = tokio::fs::remove_file(&tmp).await;
                self.emit(GroupEvent::Problem(GroupProblem::Other(
                    "A file chunk is missing.".into(),
                )))
                .await;
                return;
            };
            let chunk_index = u32::try_from(idx).unwrap_or(u32::MAX);
            let aad = chunk_aad(&group, &lane, &key_id, chunk_index);
            let Some(piece) = decrypt_chunk(
                self.cipher.as_ref(),
                &key_id,
                &lane_keys,
                &spare_keys,
                &aad,
                ciphertext.as_slice(),
            ) else {
                let _ = tokio::fs::remove_file(&tmp).await;
                self.emit(GroupEvent::Problem(GroupProblem::Other(
                    "This computer doesn't hold the key for that file.".into(),
                )))
                .await;
                return;
            };
            hasher.update(&piece);
            if let Err(error) = out.write_all(&piece).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                    "Couldn't save file: {error}."
                ))))
                .await;
                return;
            }
        }
        if hasher.finalize() != file.manifest.root_hash {
            let _ = tokio::fs::remove_file(&tmp).await;
            self.emit(GroupEvent::Problem(GroupProblem::Other(
                "That file failed its integrity check.".into(),
            )))
            .await;
            return;
        }
        if let Err(error) = out.sync_all().await {
            let _ = tokio::fs::remove_file(&tmp).await;
            self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                "Couldn't save file: {error}."
            ))))
            .await;
            return;
        }
        drop(out);
        if let Err(error) = tokio::fs::rename(&tmp, &dest).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            self.emit(GroupEvent::Problem(GroupProblem::Other(format!(
                "Couldn't save file: {error}."
            ))))
            .await;
            return;
        }
        self.set_file_progress(id, 100).await;
    }

    /// Loads encrypted ciphertext for any `Detached` ops in `knowledge` whose plaintext
    /// is not yet cached in `inner.opened`.
    pub(super) async fn preload_detached(&self, inner: &Inner) -> BTreeMap<OpHash, Bytes> {
        let mut blobs = BTreeMap::new();
        for op in &inner.record.knowledge {
            let hash = op.hash();
            if inner.opened.contains_key(&hash) {
                continue;
            }
            if let KnowledgeBody::Detached { payload_hash, .. } = &op.unsigned().body
                && let Some(data) = self.blobs.get(payload_hash).await
            {
                blobs.insert(hash, data);
            }
        }
        blobs
    }

    /// Physically deletes detached ciphertext and unreferenced file chunks for redacted ops.
    pub(super) async fn purge_redacted_blobs(&self, inner: &Inner, targets: &[OpHash]) {
        if targets.is_empty() {
            return;
        }
        let still_referenced = referenced_chunk_hashes(inner);
        for target in targets {
            if let Some(op) = inner
                .record
                .knowledge
                .iter()
                .find(|op| op.hash() == *target)
                && let KnowledgeBody::Detached { payload_hash, .. } = &op.unsigned().body
            {
                let _ = self.blobs.delete(payload_hash).await;
            }
            if let Some(KnowledgeBody::ProjectOp {
                change: sovra_core::group::ProjectSyncBody::AttachFile { manifest, .. },
                ..
            }) = inner.opened.get(target)
            {
                for chunk in &manifest.chunks {
                    if !still_referenced.contains(chunk) {
                        let _ = self.blobs.delete(chunk).await;
                    }
                }
                if let Some(preview) = manifest.preview_blob
                    && !still_referenced.contains(&preview)
                {
                    let _ = self.blobs.delete(&preview).await;
                }
            }
            for view in std::iter::once(&inner.view).chain(inner.pairs.values()) {
                if let Some(file) = view.files.get(target)
                    && matches!(file.status, sovra_core::group::DetailStatus::Redacted)
                {
                    for chunk in &file.manifest.chunks {
                        if !still_referenced.contains(chunk) {
                            let _ = self.blobs.delete(chunk).await;
                        }
                    }
                    if let Some(preview) = file.manifest.preview_blob
                        && !still_referenced.contains(&preview)
                    {
                        let _ = self.blobs.delete(&preview).await;
                    }
                }
            }
        }
    }
}
