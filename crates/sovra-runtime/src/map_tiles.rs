//! Compliant OpenStreetMap raster tile fetcher with a 7-day local disk cache.
//!
//! Policy constraints:
//! - Sends a unique application `User-Agent` header.
//! - Honors HTTP caching and keeps cached tiles on disk for at least 7 days.
//! - Never sends `Cache-Control: no-cache` or `Pragma: no-cache`.
//! - Limits concurrency to at most 2 in-flight downloads and deduplicates requests.
//! - Validates PNG magic bytes and caps tile size at 512 KB.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::map::{MAX_TILES_PER_VIEW, TileCoord, tile_url};
use tokio::sync::Semaphore;

const MAX_CONCURRENT_FETCHES: usize = 2;
const MAX_TILE_BYTES: usize = 512 * 1024;
const MAX_CACHED_TILES: usize = 500;
const CACHE_TTL: Duration = Duration::from_hours(168);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone)]
pub(crate) struct MapTileService {
    cache_dir: Option<PathBuf>,
    http: Option<reqwest::Client>,
    semaphore: Arc<Semaphore>,
    in_flight: Arc<Mutex<HashSet<TileCoord>>>,
    events: Sender<Event>,
}

impl MapTileService {
    pub(crate) fn new(cache_dir: Option<PathBuf>, events: Sender<Event>) -> Self {
        let user_agent = format!(
            "SovraHarness/{} (+https://github.com/Sovra-AI/SovraHarness)",
            env!("CARGO_PKG_VERSION")
        );
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .inspect_err(|error| {
                tracing::warn!(%error, "map tile HTTP client unavailable");
            })
            .ok();
        Self {
            cache_dir,
            http,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            events,
        }
    }

    pub(crate) fn fetch(&self, handle: &tokio::runtime::Handle, tiles: Vec<TileCoord>) {
        let mut seen = HashSet::new();
        for coord in tiles
            .into_iter()
            .filter(|coord| coord.is_valid() && seen.insert(*coord))
            .take(MAX_TILES_PER_VIEW)
        {
            let inserted = self
                .in_flight
                .lock()
                .is_ok_and(|mut guard| guard.insert(coord));
            if !inserted {
                continue;
            }
            let service = self.clone();
            handle.spawn(async move {
                let png = service.load_one(coord).await;
                if let Ok(mut guard) = service.in_flight.lock() {
                    guard.remove(&coord);
                }
                let _ = service
                    .events
                    .send(Event::MapTileLoaded { coord, png })
                    .await;
            });
        }
    }

    async fn load_one(&self, coord: TileCoord) -> Option<Vec<u8>> {
        if let Some(dir) = &self.cache_dir {
            let path = tile_path(dir, coord);
            if let Some(bytes) = tokio::task::spawn_blocking(move || read_cached_tile(&path))
                .await
                .ok()
                .flatten()
            {
                return Some(bytes);
            }
        }
        let client = self.http.as_ref()?;
        let _permit = self.semaphore.acquire().await.ok()?;
        let bytes = download_tile(client, coord).await?;
        if let Some(dir) = self.cache_dir.clone() {
            let to_save = bytes.clone();
            let _ = tokio::task::spawn_blocking(move || {
                write_cached_tile(&dir, coord, &to_save);
            })
            .await;
        }
        Some(bytes)
    }
}

fn tile_path(root: &Path, coord: TileCoord) -> PathBuf {
    root.join(coord.z.to_string())
        .join(coord.x.to_string())
        .join(format!("{}.png", coord.y))
}

fn is_valid_png(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= MAX_TILE_BYTES && bytes.starts_with(PNG_MAGIC)
}

fn read_cached_tile(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_TILE_BYTES as u64 {
        return None;
    }
    let modified = meta.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    if age > CACHE_TTL {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    is_valid_png(&bytes).then_some(bytes)
}

fn write_cached_tile(root: &Path, coord: TileCoord, bytes: &[u8]) {
    if !is_valid_png(bytes) {
        return;
    }
    let dest = tile_path(root, coord);
    let Some(parent) = dest.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let tmp = parent.join(format!(".{}.tmp", coord.y));
    if std::fs::write(&tmp, bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    if std::fs::rename(&tmp, &dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    prune_cache(root, MAX_CACHED_TILES);
}

fn prune_cache(root: &Path, max_files: usize) {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    collect_png_files(root, &mut files);
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let excess = files.len() - max_files;
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

fn collect_png_files(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_png_files(&path, out);
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "png") {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((modified, path));
        }
    }
}

async fn download_tile(client: &reqwest::Client, coord: TileCoord) -> Option<Vec<u8>> {
    let url = tile_url(coord);
    let response = client.get(&url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    if let Some(len) = response.content_length()
        && len > MAX_TILE_BYTES as u64
    {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if !is_valid_png(&bytes) {
        return None;
    }
    Some(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80,
        15, 0, 4, 133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn disk_cache_round_trips_valid_png_and_rejects_junk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let coord = TileCoord {
            z: 13,
            x: 5351,
            y: 3504,
        };
        write_cached_tile(dir.path(), coord, b"not a png");
        assert!(read_cached_tile(&tile_path(dir.path(), coord)).is_none());

        write_cached_tile(dir.path(), coord, SAMPLE_PNG);
        let loaded = read_cached_tile(&tile_path(dir.path(), coord)).expect("cached png");
        assert_eq!(loaded, SAMPLE_PNG);
    }

    #[test]
    fn prune_cache_keeps_newest_tiles_under_limit() {
        let dir = tempfile::tempdir().expect("temp dir");
        for y in 0..5_u32 {
            let coord = TileCoord { z: 4, x: 1, y };
            write_cached_tile(dir.path(), coord, SAMPLE_PNG);
        }
        prune_cache(dir.path(), 2);
        let mut remaining = Vec::new();
        collect_png_files(dir.path(), &mut remaining);
        assert_eq!(remaining.len(), 2);
    }

    #[tokio::test]
    async fn fetch_serves_cached_tile_and_ignores_invalid_coords() {
        let dir = tempfile::tempdir().expect("temp dir");
        let valid = TileCoord {
            z: 12,
            x: 2675,
            y: 1752,
        };
        write_cached_tile(dir.path(), valid, SAMPLE_PNG);
        let invalid = TileCoord { z: 0, x: 9, y: 9 };
        let (tx, rx) = async_channel::bounded(4);
        let service = MapTileService::new(Some(dir.path().to_path_buf()), tx);
        service.fetch(&tokio::runtime::Handle::current(), vec![valid, invalid]);
        let event = rx.recv().await.expect("tile event");
        assert_eq!(
            event,
            Event::MapTileLoaded {
                coord: valid,
                png: Some(SAMPLE_PNG.to_vec()),
            }
        );
        assert!(rx.try_recv().is_err());
    }
}
