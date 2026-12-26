use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::private_storage::write_private;
use sovra_core::storage::{StorageEntry, StorageService};

use super::*;

/// One place's files in memory; any secret works.
#[derive(Debug, Default)]
struct Memory(Mutex<BTreeMap<String, Vec<u8>>>);

#[async_trait::async_trait]
impl StorageConnector for Memory {
    fn secret(&self, _: &StoragePlace) -> Result<Option<StorageSecret>, StorageError> {
        Ok(StorageSecret::new("secret"))
    }
    fn set_secret(&self, _: &StoragePlace, _: Option<&StorageSecret>) -> Result<(), StorageError> {
        Ok(())
    }
    async fn list(
        &self,
        _: &StoragePlace,
        _: &StorageSecret,
        folder: &str,
        limit: usize,
    ) -> Result<Listing, StorageError> {
        let entries = self
            .0
            .lock()
            .expect("lock")
            .keys()
            .filter(|path| sovra_core::storage::parent_folder(path) == folder)
            .map(|path| StorageEntry {
                path: path.clone(),
                name: StorageEntry::name_of(path),
                folder: false,
                size: None,
                modified: None,
            })
            .collect();
        Ok(Listing {
            entries,
            more: false,
        }
        .tidy(folder, limit))
    }
    async fn exists(
        &self,
        _: &StoragePlace,
        _: &StorageSecret,
        path: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.0.lock().expect("lock").contains_key(path))
    }
    async fn read(
        &self,
        _: &StoragePlace,
        _: &StorageSecret,
        path: &str,
        _: usize,
    ) -> Result<Vec<u8>, StorageError> {
        self.0
            .lock()
            .expect("lock")
            .get(path)
            .cloned()
            .ok_or_else(|| StorageError::Failed("That file was not found.".into()))
    }
    async fn write(
        &self,
        _: &StoragePlace,
        _: &StorageSecret,
        path: &str,
        bytes: Vec<u8>,
        _: &str,
    ) -> Result<(), StorageError> {
        self.0.lock().expect("lock").insert(path.to_owned(), bytes);
        Ok(())
    }
}

fn shared(allow_saving: bool) -> (Shared, Arc<Memory>) {
    let memory = Arc::new(Memory::default());
    memory
        .0
        .lock()
        .expect("lock")
        .insert("notes/old.md".into(), b"# Old notes".to_vec());
    let place = StoragePlace {
        id: "place-1".into(),
        name: "Notes".into(),
        bucket: "notes".into(),
        user: "key".into(),
        allow_saving,
        ..StoragePlace::new(StorageService::AmazonS3)
    };
    let shared = Shared {
        places: Arc::new(RwLock::new(vec![PlaceView {
            place,
            has_secret: true,
        }])),
        connector: memory.clone(),
    };
    (shared, memory)
}

fn save(path: &str, replace: bool) -> StorageRequest {
    StorageRequest::Save {
        place: "notes".into(),
        path: path.into(),
        text: "new".into(),
        replace,
    }
}

#[tokio::test]
async fn tools_list_and_read_text_inside_the_named_place() {
    let (shared, _) = shared(false);
    let places = call(&shared, None, StorageRequest::Places)
        .await
        .expect("places");
    assert_eq!(places["places"][0]["name"], "Notes");
    assert_eq!(places["places"][0]["can_save"], false);
    let listing = call(
        &shared,
        None,
        StorageRequest::List {
            place: String::new(),
            folder: "/notes/".into(),
        },
    )
    .await
    .expect("one place needs no name");
    assert_eq!(listing["entries"][0]["path"], "notes/old.md");
    let read = call(
        &shared,
        None,
        StorageRequest::Read {
            place: "Notes".into(),
            path: "notes/old.md".into(),
        },
    )
    .await
    .expect("read");
    assert_eq!(read["text"], "# Old notes");
    assert_eq!(read["untrusted"], UNTRUSTED);
    let escape = call(
        &shared,
        None,
        StorageRequest::Read {
            place: "Notes".into(),
            path: "../etc/passwd".into(),
        },
    )
    .await;
    assert!(escape.is_err());
}

#[tokio::test]
async fn saving_needs_permission_and_never_replaces_without_being_asked() {
    let (read_only, memory) = shared(false);
    let refused = call(&read_only, None, save("notes/new.md", false))
        .await
        .expect_err("saving is off");
    assert!(refused.contains("turned off"), "{refused}");
    assert!(!memory.0.lock().expect("lock").contains_key("notes/new.md"));

    let (writable, memory) = shared(true);
    let saved = call(&writable, None, save("notes/new.md", false))
        .await
        .expect("saved");
    assert_eq!(saved["replaced"], false);
    assert_eq!(
        memory
            .0
            .lock()
            .expect("lock")
            .get("notes/new.md")
            .map(Vec::as_slice),
        Some(b"new".as_slice())
    );

    let kept = call(&writable, None, save("notes/old.md", false))
        .await
        .expect_err("an existing file is kept");
    assert!(kept.contains("already exists"), "{kept}");
    assert_eq!(
        memory
            .0
            .lock()
            .expect("lock")
            .get("notes/old.md")
            .map(Vec::as_slice),
        Some(b"# Old notes".as_slice())
    );
    let replaced = call(&writable, None, save("notes/old.md", true))
        .await
        .expect("replaced when asked");
    assert_eq!(replaced["replaced"], true);
    // The model's `replace` is not proof the person agreed, so the file that
    // was there is kept beside the new one.
    let backup = replaced["backup"].as_str().expect("a backup name");
    assert!(
        backup.starts_with("notes/.old.md.sovra-backup-"),
        "{backup}"
    );
    let files = memory.0.lock().expect("lock");
    assert_eq!(
        files.get(backup).map(Vec::as_slice),
        Some(b"# Old notes".as_slice())
    );
    assert_eq!(
        files.get("notes/old.md").map(Vec::as_slice),
        Some(b"new".as_slice())
    );
}

#[test]
fn a_backup_sits_beside_the_file_it_copies() {
    assert_eq!(backup_path("a.md", 5), ".a.md.sovra-backup-5");
    assert_eq!(backup_path("x/y/a.md", 5), "x/y/.a.md.sovra-backup-5");
}

/// Regression: only the first part of a big folder is listed, and a file
/// further down was replaced without `replace` because it was "not there".
/// The exact file is asked about now, so a new name in a big folder saves.
#[tokio::test]
async fn a_file_out_of_sight_in_a_big_folder_is_not_replaced_unasked() {
    let (writable, memory) = shared(true);
    {
        let mut files = memory.0.lock().expect("lock");
        for index in 0..=MAX_LISTING {
            files.insert(format!("notes/a{index:04}.md"), Vec::new());
        }
        files.insert("notes/summary.md".into(), b"keep me".to_vec());
    }
    let refused = call(&writable, None, save("notes/summary.md", false))
        .await
        .expect_err("the file already exists");
    assert!(refused.contains("already exists"), "{refused}");
    assert_eq!(
        memory
            .0
            .lock()
            .expect("lock")
            .get("notes/summary.md")
            .map(Vec::as_slice),
        Some(b"keep me".as_slice())
    );
    let brand_new = call(&writable, None, save("notes/zzz-new.md", false))
        .await
        .expect("a free name saves, however big the folder");
    assert_eq!(brand_new["replaced"], false);
    assert!(brand_new["backup"].is_null());
}

fn worker(directory: &std::path::Path) -> (Worker, Receiver<Event>, Arc<RwLock<Vec<PlaceView>>>) {
    let (events, seen) = async_channel::unbounded();
    let (messages, _) = async_channel::bounded(8);
    let places = Arc::new(RwLock::new(Vec::new()));
    let worker = Worker {
        shared: Shared {
            places: places.clone(),
            connector: Arc::new(Memory::default()),
        },
        directory: directory.to_owned(),
        vault: sovra_core::SharedVaultCipher::plaintext(),
        events,
        messages,
        tasks: tokio::task::JoinSet::new(),
        now_ms: || 7,
        loaded: false,
    };
    (worker, seen, places)
}

fn place(name: &str) -> StoragePlace {
    StoragePlace {
        id: format!("place-{name}"),
        name: name.into(),
        bucket: "notes".into(),
        user: "key".into(),
        ..StoragePlace::new(StorageService::AmazonS3)
    }
}

/// Regression: a list that could not be read was treated as empty, and the
/// next save or removal wrote that empty list over it.
#[tokio::test]
async fn a_list_that_could_not_be_read_is_never_saved_over() {
    let temp = tempfile::tempdir().expect("temp");
    let directory = temp.path().join("storage");
    write_private(&directory, PLACES_FILE, &vec![place("Notes")])
        .await
        .expect("seed");
    let file = directory.join(PLACES_FILE);
    let saved = std::fs::read(&file).expect("saved");
    // Too big to read: the same refusal a passing read error gives.
    let padded = [saved.clone(), vec![b' '; 300 * 1024]].concat();
    crate::private_storage::write_private_bytes(&directory, PLACES_FILE, padded.clone())
        .await
        .expect("oversized");

    let (mut worker, events, places) = worker(&directory);
    worker.load().await;
    assert!(!worker.loaded);
    worker
        .save(place("Photos"), StorageSecret::new("secret"), 3)
        .await;
    worker
        .save_checked(
            place("Photos"),
            StorageSecret::new("secret").expect("secret"),
            Ok(()),
            3,
        )
        .await;
    assert_eq!(
        std::fs::read(&file).expect("still there"),
        padded,
        "the unread list is untouched"
    );
    let mut refused = false;
    while let Ok(event) = events.try_recv() {
        refused |= matches!(
            event,
            Event::Storage(StorageEvent::SaveRefused { token: 3, .. })
        );
    }
    assert!(refused, "the person is told the save did not happen");

    // Readable again: the saved place comes back, and a transient failure
    // afterwards does not empty the list on screen.
    places.write().await.clear();
    crate::private_storage::write_private_bytes(&directory, PLACES_FILE, saved.clone())
        .await
        .expect("restored");
    worker.load().await;
    assert!(worker.loaded);
    assert_eq!(places.read().await.len(), 1);
    crate::private_storage::write_private_bytes(&directory, PLACES_FILE, padded.clone())
        .await
        .expect("oversized");
    worker.load().await;
    assert_eq!(places.read().await.len(), 1, "the shown list is kept");
}

#[tokio::test]
async fn a_damaged_list_is_kept_aside_before_a_new_one_is_written() {
    let temp = tempfile::tempdir().expect("temp");
    let directory = temp.path().join("storage");
    crate::private_storage::write_private_bytes(&directory, PLACES_FILE, b"{not a list".to_vec())
        .await
        .expect("seed");
    let (mut worker, _events, places) = worker(&directory);
    worker.load().await;
    assert!(worker.loaded);
    assert!(places.read().await.is_empty());
    assert_eq!(
        std::fs::read(directory.join(format!("{PLACES_FILE}.unreadable-7"))).expect("kept"),
        b"{not a list"
    );
}
