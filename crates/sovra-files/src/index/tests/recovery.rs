//! A traversal failure must not prevent readable siblings from being refreshed, or
//! files that are gone elsewhere from leaving the search.

use super::*;

#[cfg(unix)]
#[test]
fn inaccessible_subfolders_keep_their_sources_and_do_not_stop_siblings_or_retirement() {
    use std::os::unix::fs::PermissionsExt as _;
    struct RestorePermissions(Vec<PathBuf>);
    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    let fixture = Fixture::new();
    for path in ["blocked-one/source.txt", "nested/blocked-two/source.txt"] {
        fixture.write(path, "Unreadvisitedneedle remains as an older snapshot.");
    }
    // Beside a folder that cannot be read, also where the names begin alike.
    for path in [
        "missing.txt",
        "blocked-one-more/missing.txt",
        "nested/missing.txt",
    ] {
        fixture.write(path, &format!("Missingneedle was at {path}."));
    }
    for n in 0..24 {
        fixture.write(
            &format!("sibling-{n}/source.txt"),
            "Original sibling content.",
        );
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let first = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(first.status, IndexStatus::Ready);
    for n in 0..24 {
        fixture.write(
            &format!("sibling-{n}/source.txt"),
            &format!("Siblingfreshneedle {n}"),
        );
    }
    std::fs::remove_file(fixture.source().join("missing.txt")).unwrap();
    std::fs::remove_file(fixture.source().join("nested/missing.txt")).unwrap();
    std::fs::remove_dir_all(fixture.source().join("blocked-one-more")).unwrap();
    let blocked = RestorePermissions(vec![
        fixture.source().join("blocked-one"),
        fixture.source().join("nested/blocked-two"),
    ]);
    for path in &blocked.0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::read_dir(path).is_err(),
            "this test needs ordinary filesystem permissions"
        );
    }
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    drop(blocked);
    assert_eq!(scanned.status, IndexStatus::Failed);
    assert_eq!(scanned.progress.failed, 2);
    assert_eq!(scanned.progress.indexed, 24);
    assert_eq!(scanned.progress.removed, 3);
    assert_eq!(scanned.completed_at, first.completed_at);
    assert_eq!(search(&store, "Siblingfreshneedle").len(), 24);
    assert_eq!(search(&store, "Unreadvisitedneedle").len(), 2);
    assert_eq!(search(&store, "Missingneedle"), [] as [IndexPassage; 0]);
    let history = store
        .history(&sovra_core::file_index::FileHistoryQuery {
            root_id: root.id.clone(),
            file_id: None,
            path: Some("missing.txt".into()),
            before: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(
        history.observations.len(),
        2,
        "what was read is kept as history"
    );
    let page = store
        .report(&sovra_core::file_index::NoticeQuery {
            root_id: root.id.clone(),
            kind: Some(sovra_core::file_index::NoticeKind::Failed),
            contains: None,
            match_case: false,
            cursor: None,
            limit: 40,
        })
        .unwrap();
    assert_eq!(page.status, IndexStatus::Failed);
    assert_eq!(
        page.total, scanned.progress.failed,
        "each failed location is counted once"
    );
    for path in ["blocked-one", "nested/blocked-two"] {
        assert!(
            page.notices
                .iter()
                .any(|n| n.path == path && n.message.contains("not allowed to open")),
            "{page:?}"
        );
    }
    let recovered = fixture
        .store()
        .scan(&root.id, &Observer::default())
        .unwrap();
    assert_eq!(recovered.status, IndexStatus::Ready);
    assert_eq!(recovered.progress.failed, 0);
    assert_eq!(recovered.progress.removed, 0);
    assert_eq!(search(&store, "Unreadvisitedneedle").len(), 2);
}

/// A disk that was read on the way down and is not connected now.
#[test]
fn files_of_a_disk_that_is_not_connected_are_kept_until_it_is_back() {
    let fixture = Fixture::new();
    fixture.write("disks/photos/rome.txt", "Colosseumneedle in the evening.");
    fixture.write("disks/photos-old/oslo.txt", "Fjordneedle in winter.");
    fixture.write("letter.txt", "Letterneedle.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO index_mounts(root_id,path) VALUES(?1,'disks/photos')",
            [&root.id],
        )
        .unwrap();

    // Its place is empty, or gone altogether.
    std::fs::remove_file(fixture.source().join("disks/photos/rome.txt")).unwrap();
    std::fs::remove_dir_all(fixture.source().join("disks/photos-old")).unwrap();
    for gone in [false, true] {
        if gone {
            std::fs::remove_dir(fixture.source().join("disks/photos")).unwrap();
        }
        let scanned = store.scan(&root.id, &Observer::default()).unwrap();
        // Unplugging a disk is not a fault.
        assert_eq!(scanned.status, IndexStatus::Ready);
        assert_eq!(scanned.progress.failed, 0);
        assert_eq!(scanned.progress.removed, u64::from(!gone));
        assert_eq!(search(&store, "Colosseumneedle").len(), 1);
        assert_eq!(search(&store, "Fjordneedle"), [] as [IndexPassage; 0]);
        let page = store
            .report(&sovra_core::file_index::NoticeQuery {
                root_id: root.id.clone(),
                kind: None,
                contains: None,
                match_case: false,
                cursor: None,
                limit: 40,
            })
            .unwrap();
        assert_eq!(page.total, 1, "{page:?}");
        assert_eq!(page.notices[0].path, "disks/photos");
        assert!(page.notices[0].message.contains("not connected"));
    }

    // A setting that leaves the place out takes its files out first. That ends the notice.
    std::fs::create_dir_all(fixture.source().join("disks/photos")).unwrap();
    let db = store.connect().unwrap();
    db.execute(
        "UPDATE index_files SET available=0 WHERE path LIKE 'disks/%'",
        [],
    )
    .unwrap();
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.progress.skipped, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM index_mounts"), 0);
}
