use super::*;
use sovra_core::file_index::semantic::{
    EmbeddingTarget, EmbeddingVector, FolderSearchHelper, PendingCursor, SemanticIndex,
    SemanticSetting,
};
use sovra_core::models::{ModelConnection, ModelInfo, ProviderKind};
use std::fmt::Write as _;

pub(super) fn target() -> FolderSearchHelper {
    EmbeddingTarget::for_embeddings(
        &ModelConnection::new("local", ProviderKind::Ollama),
        &ModelInfo {
            id: "embed".into(),
            output_modalities: vec!["embeddings".into()],
            ..ModelInfo::default()
        },
    )
    .unwrap()
    .into()
}

#[test]
fn semantic_vectors_keep_current_citations_and_revoked_work_cannot_reappear() {
    let fixture = Fixture::new();
    fixture.write("notes/travel.txt", "A passenger jet crosses the Atlantic.");
    fixture.write("notes/cooking.txt", "Simmer the soup in a saucepan.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(store.settings().unwrap(), vec![]);
    store.configure(&root.id, Some(&target())).unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = store.pending(&setting).unwrap();
    let vectors: Vec<_> = inputs
        .iter()
        .map(|i| {
            EmbeddingVector::new(if i.text.contains("jet") {
                vec![1., 0.]
            } else {
                vec![0., 1.]
            })
            .unwrap()
        })
        .collect();
    assert!(store.commit(&setting, &inputs, &vectors[..1]).is_err());
    assert_eq!(store.status(&setting).unwrap().embedded, 0);
    store.commit(&setting, &inputs, &vectors).unwrap();
    assert!(store.pending(&setting).unwrap().is_empty());
    assert_eq!(fixture.store().status(&setting).unwrap().embedded, 2);
    let query = IndexQuery {
        text: "aircraft flight".into(),
        roots: vec![root.id.clone()],
        path_prefix: Some("notes/".into()),
        limit: 1,
    };
    assert_eq!(store.search(&query).unwrap(), vec![]);
    let vector = EmbeddingVector::new(vec![4., 0.]).unwrap();
    let result = store.nearest(&setting, &query, &vector).unwrap();
    assert_eq!(result[0].path, "notes/travel.txt");
    assert_eq!(store.read(&result[0].reference).unwrap(), result[0]);
    assert!(
        store
            .nearest(&setting, &query, &EmbeddingVector::new(vec![1.]).unwrap())
            .is_err()
    );
    let mut other = query.clone();
    other.roots = vec!["unapproved".into()];
    assert_eq!(store.nearest(&setting, &other, &vector).unwrap(), vec![]);
    other.roots = vec![];
    other.path_prefix = Some("elsewhere/".into());
    assert_eq!(store.nearest(&setting, &other, &vector).unwrap(), vec![]);
    fixture.write("notes/travel.txt", "Train tickets cost ten dollars.");
    store.scan(&root.id, &Observer::default()).unwrap();
    store.commit(&setting, &inputs, &vectors).unwrap();
    assert!(store.read(&result[0].reference).is_err());
    assert_eq!(store.pending(&setting).unwrap().len(), 1);
    assert_eq!(store.status(&setting).unwrap().embedded, 1);
    store.configure(&root.id, None).unwrap();
    assert!(store.commit(&setting, &inputs, &vectors).is_err());
    assert!(store.nearest(&setting, &query, &vector).is_err());
    store.configure(&root.id, Some(&target())).unwrap();
    let next = store.settings().unwrap().remove(0);
    assert!(next.id > setting.id);
    assert_eq!(store.status(&next).unwrap().embedded, 0);
    store.remove(&root.id).unwrap();
    assert_eq!(store.settings().unwrap(), vec![]);
    assert!(store.pending(&next).is_err());
}

#[test]
fn changed_dimensions_roll_back_the_whole_embedding_batch() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "first passage");
    fixture.write("b.txt", "second passage");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.configure(&root.id, Some(&target())).unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = store.pending(&setting).unwrap();
    assert!(
        store
            .commit(
                &setting,
                &inputs,
                &[
                    EmbeddingVector::new(vec![1., 0.]).unwrap(),
                    EmbeddingVector::new(vec![1.]).unwrap()
                ]
            )
            .is_err()
    );
    assert_eq!(store.status(&setting).unwrap().embedded, 0);
    store
        .commit(
            &setting,
            &inputs[..1],
            &[EmbeddingVector::new(vec![1., 0.]).unwrap()],
        )
        .unwrap();
    assert!(
        store
            .commit(
                &setting,
                &inputs[1..],
                &[EmbeddingVector::new(vec![1.]).unwrap()]
            )
            .is_err()
    );
    assert_eq!(store.status(&setting).unwrap().embedded, 1);
}

#[test]
fn work_to_embed_is_found_without_repeats_and_ranking_does_not_depend_on_row_order() {
    let fixture = Fixture::new();
    // Twenty files, so several batches; two hold the same passage under one name each.
    for n in 0..20 {
        fixture.write(
            &format!("notes/{n:02}.txt"),
            &format!("Orchid note number {n}."),
        );
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.configure(&root.id, Some(&target())).unwrap();
    let setting = store.settings().unwrap().remove(0);
    let mut seen = std::collections::BTreeSet::new();
    let mut batches = 0;
    loop {
        let inputs = store.pending(&setting).unwrap();
        if inputs.is_empty() {
            break;
        }
        batches += 1;
        assert!(batches < 20);
        assert!(inputs.len() <= sovra_core::file_index::semantic::EMBEDDING_BATCH);
        let vectors: Vec<_> = inputs
            .iter()
            .map(|input| {
                assert!(seen.insert(input.chunk_id.clone()), "offered twice");
                // Every passage scores the same, so only the tie-break orders them.
                EmbeddingVector::new(vec![1., 0.]).unwrap()
            })
            .collect();
        store.commit(&setting, &inputs, &vectors).unwrap();
    }
    assert_eq!(seen.len(), 20);
    let status = store.status(&setting).unwrap();
    assert_eq!((status.total, status.embedded), (20, 20));

    // A changed file's old vector is dropped and its new passage offered.
    fixture.write("notes/00.txt", "A rewritten orchid note.");
    store.scan(&root.id, &Observer::default()).unwrap();
    let inputs = store.pending(&setting).unwrap();
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].text.contains("rewritten"));
    assert_eq!(store.status(&setting).unwrap().embedded, 19);
    store
        .commit(
            &setting,
            &inputs,
            &[EmbeddingVector::new(vec![1., 0.]).unwrap()],
        )
        .unwrap();

    let query = IndexQuery {
        text: "orchid".into(),
        roots: vec![root.id],
        path_prefix: None,
        limit: 5,
    };
    let vector = EmbeddingVector::new(vec![2., 0.]).unwrap();
    let nearest = store.nearest(&setting, &query, &vector).unwrap();
    assert_eq!(nearest.len(), 5);
    let again = store.nearest(&setting, &query, &vector).unwrap();
    assert_eq!(nearest, again);
    let mut ids: Vec<_> = nearest
        .iter()
        .map(|p| p.reference.file_id.clone())
        .collect();
    let ordered = ids.clone();
    ids.sort();
    assert_eq!(ids, ordered, "equal scores come back in file order");
}

#[test]
fn a_kept_place_offers_every_passage_once_and_starts_over_for_files_changed_behind_it() {
    let fixture = Fixture::new();
    for n in 0..30 {
        fixture.write(
            &format!("notes/{n:02}.txt"),
            &format!("Juniper note number {n}."),
        );
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.configure(&root.id, Some(&target())).unwrap();
    let setting = store.settings().unwrap().remove(0);
    let embed = |inputs: &[sovra_core::file_index::semantic::EmbeddingInput]| {
        let vectors: Vec<_> = inputs
            .iter()
            .map(|_| EmbeddingVector::new(vec![1., 0.]).unwrap())
            .collect();
        store.commit(&setting, inputs, &vectors).unwrap();
    };

    // Without a place every look starts at the first file; this is the order
    // the kept place must reproduce.
    let mut place: Option<PendingCursor> = None;
    let mut offered = Vec::new();
    let mut places = Vec::new();
    loop {
        let (inputs, next) = store.pending_after(&setting, place.as_ref()).unwrap();
        if inputs.is_empty() {
            assert_eq!(next, None);
            break;
        }
        assert!(inputs.len() <= sovra_core::file_index::semantic::EMBEDDING_BATCH);
        offered.extend(inputs.iter().map(|input| input.text.clone()));
        embed(&inputs);
        if let Some(next) = &next {
            // The place only ever moves forward.
            assert!(places.last().is_none_or(|last: &PendingCursor| {
                (&last.path, last.ordinal) < (&next.path, next.ordinal)
            }));
            places.push(next.clone());
        }
        place = next;
        if place.is_none() {
            break;
        }
    }
    let expected: Vec<String> = (0..30)
        .map(|n| format!("Source: notes/{n:02}.txt\n\nJuniper note number {n}."))
        .collect();
    assert_eq!(offered, expected, "file order, each passage once");
    let status = store.status(&setting).unwrap();
    assert_eq!((status.total, status.embedded), (30, 30));

    // A file before the kept place changes. Looking on from the place finds
    // nothing and says the end was reached; the look from the beginning that
    // follows offers the changed passage and drops the vector it replaced.
    fixture.write("notes/02.txt", "A rewritten juniper note.");
    store.scan(&root.id, &Observer::default()).unwrap();
    let late = places.last().unwrap();
    assert_eq!(
        store.pending_after(&setting, Some(late)).unwrap().0.len(),
        0
    );
    let kept = || -> i64 {
        store
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM index_embeddings", [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    assert_eq!(kept(), 30, "nothing is dropped by a look from a kept place");
    let (inputs, _) = store.pending_after(&setting, None).unwrap();
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].text.contains("rewritten"));
    assert_eq!(kept(), 29);
    assert_eq!(store.status(&setting).unwrap().embedded, 29);
    // What the plain call returns is the look from the beginning.
    assert_eq!(
        store.pending(&setting).unwrap()[0].chunk_id,
        inputs[0].chunk_id
    );

    // The rows come in the order two indexes already hold: nothing is sorted or
    // gathered before the first row is read.
    let db = store.connect().unwrap();
    let plan: Vec<String> = db
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            crate::index::semantic::PENDING_AFTER
        ))
        .unwrap()
        .query_map(rusqlite::params![root.id, 1, "", -1], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let plan = plan.join(" | ");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    assert!(plan.contains("sqlite_autoindex_index_files_2"), "{plan}");
}

#[test]
fn local_meaning_search_starts_once_preserves_choices_and_tracks_model_changes() {
    let fixture = Fixture::new();
    fixture.write(
        "Profile.txt",
        "Employment history and professional qualifications.",
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let first = store.settings().unwrap().remove(0);
    assert_eq!(
        first.target,
        FolderSearchHelper::BuiltIn {
            model: "local@1".into()
        }
    );
    store.initialize_built_in("local@1").unwrap();
    assert_eq!(store.settings().unwrap(), vec![first.clone()]);
    store.initialize_built_in("local@2").unwrap();
    assert!(store.settings().unwrap()[0].id > first.id);
    store.configure(&root.id, Some(&target())).unwrap();
    store.initialize_built_in("local@3").unwrap();
    assert_eq!(store.settings().unwrap()[0].target, target());
    store.configure(&root.id, None).unwrap();
    fixture.store().initialize_built_in("local@4").unwrap();
    assert!(
        store.settings().unwrap().is_empty(),
        "turning it off survives restart"
    );
}

#[test]
fn meaning_search_rejects_unrelated_passages_and_repeated_copies() {
    let fixture = Fixture::new();
    fixture.write(
        "Profile.txt",
        "Employment history and professional qualifications.",
    );
    fixture.write(
        "Profile copy.txt",
        "Employment history and professional qualifications.",
    );
    fixture.write(
        "audit.txt",
        "Certificate of technical audit for analytical software.",
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = store.pending(&setting).unwrap();
    let vectors: Vec<_> = inputs
        .iter()
        .map(|input| {
            EmbeddingVector::new(if input.text.contains("Employment") {
                vec![1., 0.]
            } else {
                vec![0., 1.]
            })
            .unwrap()
        })
        .collect();
    store.commit(&setting, &inputs, &vectors).unwrap();
    let query = IndexQuery {
        text: "my CV".into(),
        roots: vec![],
        path_prefix: None,
        limit: 6,
    };
    let hits = store
        .nearest(
            &setting,
            &query,
            &EmbeddingVector::new(vec![1., 0.]).unwrap(),
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].text.contains("Employment"));
}

#[test]
fn duplicate_files_collapse_but_shared_wording_in_different_documents_does_not() {
    let fixture = Fixture::new();
    let shared = "common paragraph words ".repeat(600);
    let first = format!("{shared}\nAlice owns this document.");
    fixture.write("first.txt", &first);
    fixture.write("first copy.txt", &first);
    fixture.write("second.txt", &format!("{shared}\nBob owns this document."));
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let references: Vec<_> = store
        .search(&IndexQuery {
            text: "common".into(),
            roots: vec![],
            path_prefix: None,
            limit: sovra_core::file_index::MAX_SEARCH_RESULTS,
        })
        .unwrap()
        .into_iter()
        .filter(|hit| hit.reference.ordinal == 0)
        .map(|hit| hit.reference)
        .collect();
    assert_eq!(references.len(), 3);
    let distinct = store.read_distinct(&references).unwrap();
    assert_eq!(distinct.len(), 2);
    assert_eq!(
        sovra_core::file_index::passage_wording(&distinct[0].text),
        sovra_core::file_index::passage_wording(&distinct[1].text)
    );
    store.remove(&root.id).unwrap();
    assert_eq!(store.read_distinct(&references).unwrap(), vec![]);
}
fn vectors(count: usize) -> Vec<EmbeddingVector> {
    vec![EmbeddingVector::new(vec![1., 0.]).unwrap(); count]
}

/// Passages and passages with a vector, counted the slow way.
fn truth(store: &LocalFileIndex) -> (u64, u64) {
    let number = |sql| u64::try_from(count(&store.connect().unwrap(), sql)).unwrap();
    (
        number(
            "SELECT count(*) FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version WHERE f.available=1",
        ),
        number(
            "SELECT count(*) FROM index_files f JOIN index_version_chunks vc ON vc.version_id=f.current_version JOIN index_embeddings e ON e.chunk_id=vc.chunk_id WHERE f.available=1",
        ),
    )
}

fn numbers(store: &LocalFileIndex, setting: &SemanticSetting) -> (u64, u64) {
    let status = store.status(setting).unwrap();
    (status.total, status.embedded)
}

#[test]
fn a_folder_is_counted_and_looked_through_again_only_after_a_file_changed() {
    let fixture = Fixture::new();
    for n in 0..5 {
        fixture.write(&format!("{n}.txt"), &format!("Fern note {n}."));
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = store.pending(&setting).unwrap();
    store.commit(&setting, &inputs, &vectors(5)).unwrap();
    assert_eq!(numbers(&store, &setting), (5, 5));
    assert!(store.pending(&setting).unwrap().is_empty());

    // Only a walk through the folder could notice this. An unchanged folder has none,
    // also after a scan that found nothing new and in a new session.
    let lose_a_vector = || {
        store
            .connect()
            .unwrap()
            .execute("DELETE FROM index_embeddings WHERE rowid=(SELECT min(rowid) FROM index_embeddings)", [])
            .unwrap();
    };
    lose_a_vector();
    store.scan(&root.id, &Observer::default()).unwrap();
    let reopened = fixture.store();
    for store in [&store, &reopened] {
        assert_eq!(numbers(store, &setting), (5, 5));
        assert!(!store.recount(&setting).unwrap());
        assert!(store.pending(&setting).unwrap().is_empty());
        let writes = store.connect().unwrap();
        writes.execute_batch("BEGIN IMMEDIATE").unwrap();
        store.initialize_built_in("local@1").unwrap();
    }

    fixture.write("3.txt", "Fern note, rewritten.");
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(numbers(&store, &setting), (5, 3));
    assert_eq!(store.pending(&setting).unwrap().len(), 2);
}

#[test]
fn a_large_folder_is_prepared_in_short_parts_and_its_count_stays_exact() {
    let fixture = Fixture::new();
    for n in 0..350 {
        fixture.write(
            &format!("notes/{n:03}.txt"),
            &format!("Moss note number {n}."),
        );
    }
    let mut store = fixture.store();
    // Every part ends as soon as it may.
    store.meaning.part = Duration::ZERO;
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);

    // Before the first count is finished it must not look as if all was prepared.
    assert_eq!(numbers(&store, &setting), (101, 0));
    // Vectors saved while the count is under way, before and after its place.
    let (first, place) = store.pending_after(&setting, None).unwrap();
    store
        .commit(&setting, &first, &vectors(first.len()))
        .unwrap();
    assert_eq!(first.len(), 8);
    let mut last = place.clone().unwrap();
    last.path = "notes/345.txt".into();
    let (late, _) = store.pending_after(&setting, Some(&last)).unwrap();
    store.commit(&setting, &late, &vectors(late.len())).unwrap();
    let mut parts = 0;
    while store.recount(&setting).unwrap() {
        parts += 1;
    }
    assert_eq!(parts, 2);
    assert_eq!(numbers(&store, &setting), (350, 12));
    assert_eq!(numbers(&store, &setting), truth(&store));

    // The way the background worker goes on.
    let prepare = |mut place: Option<PendingCursor>| {
        let (mut offered, mut looks) = (0, 0);
        loop {
            looks += 1;
            assert!(looks < 200);
            let (inputs, next) = store.pending_after(&setting, place.as_ref()).unwrap();
            if !inputs.is_empty() {
                store
                    .commit(&setting, &inputs, &vectors(inputs.len()))
                    .unwrap();
                offered += inputs.len();
            }
            place = next;
            if place.is_none() {
                return (offered, looks);
            }
        }
    };
    assert_eq!(prepare(place).0, 338);
    assert_eq!(numbers(&store, &setting), (350, 350));
    assert_eq!(prepare(None).0, 0);
    assert_eq!(
        prepare(None),
        (0, 1),
        "nothing changed, so there is no walk"
    );

    fixture.write("notes/200.txt", "Moss note, rewritten.");
    std::fs::remove_file(fixture.source().join("notes/300.txt")).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(prepare(None).0, 1);
    while store.recount(&setting).unwrap() {}
    assert_eq!(numbers(&store, &setting), (349, 349));
    assert_eq!(numbers(&store, &setting), truth(&store));
}

#[test]
fn passages_are_prepared_while_a_scan_is_at_work() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "Clover grows here.");
    let store = std::sync::Arc::new(fixture.store());
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    // A scan holds this from its first folder to its last file.
    let _scan = store.writes.lock().unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    let worker = store.clone();
    std::thread::spawn(move || {
        worker.initialize_built_in("local@1").unwrap();
        let setting = worker.settings().unwrap().remove(0);
        let inputs = worker.pending(&setting).unwrap();
        worker.commit(&setting, &inputs, &vectors(1)).unwrap();
        worker.configure(&setting.root_id, None).unwrap();
        done.send(inputs.len()).unwrap();
    });
    let prepared = finished.recv_timeout(Duration::from_secs(10));
    assert_eq!(prepared, Ok(1));
}

#[test]
fn a_version_17_index_keeps_its_vectors_and_offers_only_what_is_missing() {
    let fixture = Fixture::new();
    let db = older(&fixture, 17);
    older_root(&db, "home", "/home/mira");
    for name in ["a.txt", "b.txt", "c.txt"] {
        older_file(&db, "home", name, &format!("Ivy {name}"), None);
    }
    db.execute_batch(
        "INSERT INTO index_semantic_settings(id,root_id,target,dimensions) VALUES(4,'home','{\"built_in\":\"local@1\"}',2);
         INSERT INTO index_embeddings SELECT 4,vc.chunk_id,x'0000803f00000000' FROM index_version_chunks vc WHERE version_id<>'version:home:b.txt';",
    )
    .unwrap();
    drop(db);
    let store = fixture.store();
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    assert_eq!(setting.id, 4);
    assert_eq!(numbers(&store, &setting), (3, 2));
    let inputs = store.pending(&setting).unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].text, "Ivy b.txt");
    store.commit(&setting, &inputs, &vectors(1)).unwrap();
    assert_eq!(numbers(&store, &setting), (3, 3));
}

#[test]
fn meaning_search_returns_one_best_passage_per_document() {
    let fixture = Fixture::new();
    let long_audit = (0..10)
        .map(|i| {
            format!(
                "Audit section {i}: {}",
                "analytical compliance wording ".repeat(80)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    fixture.write("audit.txt", &long_audit);
    fixture.write(
        "Resume.txt",
        "Senior software engineer with ten years building distributed systems.",
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    let mut after = None;
    loop {
        let (inputs, next) = store.pending_after(&setting, after.as_ref()).unwrap();
        if inputs.is_empty() {
            break;
        }
        let vectors: Vec<_> = inputs
            .iter()
            .map(|input| {
                EmbeddingVector::new(if input.text.contains("Audit section") {
                    vec![1.0, 0.0]
                } else {
                    vec![0.98, 0.19]
                })
                .unwrap()
            })
            .collect();
        store.commit(&setting, &inputs, &vectors).unwrap();
        after = next;
        if after.is_none() {
            break;
        }
    }
    let query = IndexQuery {
        text: "my CV".into(),
        roots: vec![],
        path_prefix: None,
        limit: 2,
    };
    let hits = store
        .nearest(
            &setting,
            &query,
            &EmbeddingVector::new(vec![1.0, 0.0]).unwrap(),
        )
        .unwrap();
    let paths: std::collections::BTreeSet<_> = hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(hits.len(), 2);
    assert_eq!(
        paths,
        std::collections::BTreeSet::from(["audit.txt", "Resume.txt"])
    );
}

/// Only the best passages are looked up, so this compares the result with one worked out
/// from every passage: many equal scores, files with the same contents, passages that
/// left the folder and are not cleaned up yet, a part of the folder, and both policies.
#[test]
fn the_nearest_passages_are_those_a_look_at_every_passage_finds() {
    let built_in = || FolderSearchHelper::BuiltIn {
        model: "built-in".into(),
    };
    // With two kinds of vectors nearly all scores are equal, with nine most differ.
    for (target, kinds) in [
        (target(), 2),
        (target(), 9),
        (built_in(), 2),
        (built_in(), 9),
    ] {
        let fixture = Fixture::new();
        let body = |n: usize| {
            let mut text = format!("Orchid bed {n}.\n");
            for line in 0..n * 12 {
                writeln!(text, "Row {line} of bed {n}: water it early.").unwrap();
            }
            text
        };
        for n in 0..24 {
            fixture.write(
                &format!("{}/{n:02}.txt", ["beds", "paths"][n % 2]),
                &body(n),
            );
            // The same contents once more, elsewhere.
            if n % 5 == 0 {
                fixture.write(&format!("copies/{n:02}.txt"), &body(n));
            }
        }
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        store.scan(&root.id, &Observer::default()).unwrap();
        store.configure(&root.id, Some(&target)).unwrap();
        let setting = store.settings().unwrap().remove(0);
        let mut given = 0_u8;
        loop {
            let inputs = store.pending(&setting).unwrap();
            if inputs.is_empty() {
                break;
            }
            let vectors: Vec<_> = inputs
                .iter()
                .map(|_| {
                    given = given.wrapping_add(7);
                    EmbeddingVector::new(vec![
                        f32::from(given % kinds),
                        4.,
                        f32::from(given % 5 % kinds),
                    ])
                    .unwrap()
                })
                .collect();
            store.commit(&setting, &inputs, &vectors).unwrap();
        }
        // Their old vectors are still there.
        for n in [3, 4, 15] {
            fixture.write(
                &format!("{}/{n:02}.txt", ["beds", "paths"][n % 2]),
                "Something else.",
            );
        }
        store.scan(&root.id, &Observer::default()).unwrap();

        let db = store.connect().unwrap();
        let question = EmbeddingVector::new(vec![3., 1., 2.]).unwrap();
        let every: Vec<(f64, String, u32, String, String)> = db
            .prepare(
                "SELECT e.vector,f.id,vc.ordinal,f.path,v.digest FROM index_embeddings e
                 JOIN index_version_chunks vc ON vc.chunk_id=e.chunk_id
                 JOIN index_versions v ON v.id=vc.version_id
                 JOIN index_files f ON f.current_version=v.id WHERE f.available=1",
            )
            .unwrap()
            .query_map([], |row| {
                let vector: Vec<u8> = row.get(0)?;
                let alike = sovra_core::file_index::semantic::dot_le_blob_normalized(
                    question.values(),
                    &vector,
                );
                Ok((
                    f64::from(alike.unwrap()),
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(every.len() > 60, "{} passages", every.len());
        assert!(count(&db, "SELECT count(*) FROM index_embeddings") > 60);
        for prefix in ["", "beds/", "copies/", "nowhere/"] {
            let mut all: Vec<_> = every.iter().filter(|p| p.3.starts_with(prefix)).collect();
            all.sort_by(|a, b| {
                b.0.total_cmp(&a.0)
                    .then_with(|| (&a.1, a.2).cmp(&(&b.1, b.2)))
            });
            let mut contents = std::collections::BTreeSet::new();
            all.retain(|passage| contents.insert(&passage.4));
            for limit in [1, 2, 7, 13, 40] {
                let expected: Vec<_> = all
                    .iter()
                    .take(limit)
                    .filter(|passage| target.admits(passage.0, all[0].0))
                    .map(|passage| (passage.3.clone(), passage.2))
                    .collect();
                let query = IndexQuery {
                    text: "orchid".into(),
                    roots: vec![],
                    path_prefix: (!prefix.is_empty()).then(|| prefix.into()),
                    limit,
                };
                let found: Vec<_> = store
                    .nearest(&setting, &query, &question)
                    .unwrap()
                    .into_iter()
                    .map(|passage| (passage.path, passage.reference.ordinal))
                    .collect();
                assert_eq!(found, expected, "{prefix:?}, {limit}, {target:?}");
            }
        }
    }
}
