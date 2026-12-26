//! A reader's note is short, and saved once however many places show it.

use super::*;
use crate::notes::MAX_NOTE_BYTES;
use sovra_core::LocalZone;
use sovra_core::file_index::automatic::AutomaticIndex as _;
use sovra_core::file_index::{ExtractionState, FileHistoryQuery, NoticeQuery};

/// An archive of pictures that cannot be read, beside one page of text.
fn pictures(count: usize) -> Vec<u8> {
    use std::io::Write as _;
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for n in 0..count {
        archive
            .start_file(format!("assets/images/picture-{n:05}.png"), options)
            .unwrap();
        archive
            .write_all(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\xff\xfe")
            .unwrap();
    }
    archive.start_file("page.txt", options).unwrap();
    archive.write_all(b"The orchid page is readable.").unwrap();
    archive.finish().unwrap().into_inner()
}

fn notices(root: &str) -> NoticeQuery {
    NoticeQuery {
        root_id: root.into(),
        kind: None,
        contains: None,
        match_case: false,
        cursor: None,
        limit: 20,
    }
}

fn history(root: &str, path: &str) -> FileHistoryQuery {
    FileHistoryQuery {
        root_id: root.into(),
        file_id: None,
        path: Some(path.into()),
        before: None,
        limit: 10,
    }
}

const SAVED: &str = "SELECT (SELECT coalesce(sum(octet_length(note)),0) FROM index_versions)
    + (SELECT coalesce(sum(octet_length(detail)),0) FROM index_files)
    + (SELECT coalesce(sum(octet_length(note)),0) FROM index_observations)
    + (SELECT coalesce(sum(octet_length(message)),0) FROM index_scan_notices)";

#[test]
fn an_archive_of_many_pictures_keeps_one_short_note_that_every_view_shows() {
    let fixture = Fixture::new();
    std::fs::write(fixture.source().join("site.zip"), pictures(1_500)).unwrap();
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    for _ in 0..2 {
        let scanned = store.scan(&root.id, &Observer::default()).unwrap();
        assert_eq!(scanned.status, IndexStatus::Ready);
        assert!(scanned.issues[0].starts_with("site.zip: Reading may be incomplete."));
        let hit = search(&store, "orchid").remove(0);
        let note = hit.note.unwrap();
        assert!(note.contains("This applies to 1500 parts"), "{note}");
        assert!(note.len() <= MAX_NOTE_BYTES);
        // One copy, with the version.
        let saved = count(&store.connect().unwrap(), SAVED);
        assert_eq!(saved, i64::try_from(note.len()).unwrap());

        let entry = store
            .catalogue(&CatalogQuery::default())
            .unwrap()
            .files
            .remove(0);
        assert_eq!(entry.extraction, ExtractionState::PartialText);
        assert_eq!(entry.note.as_ref(), Some(&note));
        let page = store.report(&notices(&root.id)).unwrap();
        assert_eq!((page.total, &page.notices[0].message), (1, &note));
        for (contains, total) in [("1500 PARTS", 1), ("site.zip", 1), ("not there", 0)] {
            let query = NoticeQuery {
                contains: Some(contains.into()),
                ..notices(&root.id)
            };
            assert_eq!(store.report(&query).unwrap().total, total, "{contains}");
        }
        let seen = store
            .history(&history(&root.id, "site.zip"))
            .unwrap()
            .observations;
        assert_eq!(seen.len(), 1, "looking again is not a change");
        assert_eq!(seen[0].note.as_ref(), Some(&note));
    }
}

#[test]
fn a_version_17_index_shortens_its_long_notes_and_loses_no_history() {
    let fixture = Fixture::new();
    let long = format!(
        "Reading may be incomplete. Check the original before relying on this file. Reader details:\n{}",
        (0..2_000)
            .map(|n| format!("picture-{n:04}.png: Not read."))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let db = older(&fixture, 17);
    older_root(&db, "home", "/home/mira");
    older_file(&db, "home", "site.zip", "Orchid page", Some(&long));
    older_file(&db, "home", "paid.zip", "Tulip page", Some(&long));
    older_file(
        &db,
        "home",
        "short.txt",
        "Daisy page",
        Some("A short note."),
    );
    // A file that could not be read has no version to keep its note.
    db.execute(
        "INSERT INTO index_files(id,root_id,path,identity,generation,available,extraction,detail) VALUES('failed','home','broken.zip','1:7:None',3,1,'failed',?1)",
        [&long],
    )
    .unwrap();
    db.execute(
        "INSERT INTO index_observations(file_id,path,identity,present,extraction,note,recorded,origin) VALUES('failed','broken.zip','1:7:None',1,'failed',?1,100,'scan')",
        [&long],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO index_scans(id,root_id,started,status,extractor_revision) VALUES(1,'home',1,'Ready','extract-v10');
         INSERT INTO index_scan_reports VALUES('home',1);
         INSERT INTO index_scan_notices(root_id,kind,path,message) SELECT 'home',3,path,detail FROM index_files;
         INSERT INTO index_summary_configurations(id,plan,enabled,created) VALUES(1,'{}',1,1);
         INSERT INTO index_summaries(id,configuration_id,kind,level,signature,created,details,search_text) VALUES(1,1,'passages',0,'paid',1,'{}','paid text');
         INSERT INTO index_summary_sources(summary_id,root_id,file_id,version_id,ordinal) VALUES(1,'home','file:home:paid.zip','version:home:paid.zip',0);",
    )
    .unwrap();
    let before = count(&db, SAVED);
    assert!(before > 11 * i64::try_from(long.len()).unwrap());
    drop(db);

    let store = fixture.store();
    let mut steps = 0;
    while store.advance(&LocalZone::utc()).unwrap() {
        steps += 1;
        assert!(steps < 100);
    }
    let db = store.connect().unwrap();
    let after = count(&db, SAVED);
    // The version a paid summary was made from is the only one left as it was.
    let paid = i64::try_from(long.len()).unwrap();
    assert!((paid..paid + 9_000).contains(&after), "{before} to {after}");
    assert_eq!(
        count(
            &db,
            "SELECT octet_length(note) FROM index_versions WHERE file_id='file:home:paid.zip'"
        ),
        paid
    );
    assert_eq!(count(&db, "SELECT count(*) FROM index_tidy"), 0);
    drop(db);

    let page = store.report(&notices("home")).unwrap();
    assert_eq!(page.total, 4);
    for notice in &page.notices {
        let expected = if notice.path == "short.txt" {
            "A short note."
        } else {
            "Reader details:\n"
        };
        assert!(notice.message.contains(expected), "{notice:?}");
        let seen = store
            .history(&history("home", &notice.path))
            .unwrap()
            .observations;
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].note.as_ref(),
            Some(&notice.message),
            "{}",
            notice.path
        );
    }
    let broken = page
        .notices
        .iter()
        .find(|notice| notice.path == "broken.zip")
        .unwrap();
    assert!(broken.message.contains("This applies to 2000 parts"));
    // Nothing about these files changed, so another look adds nothing to history.
    let db = store.connect().unwrap();
    for id in [
        "file:home:site.zip",
        "file:home:paid.zip",
        "file:home:short.txt",
        "failed",
    ] {
        super::super::history::observe(&db, id, 1).unwrap();
    }
    assert_eq!(count(&db, "SELECT count(*) FROM index_observations"), 4);
}
