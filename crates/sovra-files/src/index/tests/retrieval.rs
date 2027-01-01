//! A granted folder is searched by the question, not by the file name.

use super::semantic::target;
use super::*;
use sovra_core::file_index::semantic::{EmbeddingVector, SemanticIndex, answer_from_index};

const LEVY: &str = "# Keeper note\n\nThe allotment levy ZX-ORCHID-991 is forty-two dinars.\n";
const SEAL: &str = "# Warehouse\n\nThe warehouse seal is QX-NEEDLE-17.\n";
const PARAPHRASE: &str = "What sum was reserved for the greenhouse plot?";

/// Maps the levy passage and its paraphrase onto one direction, and everything
/// else onto another. This stands in for a consented embedding model: the test
/// commits the vectors it returns through the shipped index.
fn embed(input: &[String]) -> Result<Vec<EmbeddingVector>, IndexError> {
    input.iter().map(|text| embed_text(text)).collect()
}

fn embed_text(text: &str) -> Result<EmbeddingVector, IndexError> {
    let lower = text.to_ascii_lowercase();
    let levy = lower.contains("allotment")
        || lower.contains("zx-orchid-991")
        || lower.contains("dinars")
        || lower.contains("keeper");
    let paraphrase =
        lower.contains("greenhouse") || lower.contains("reserved") || lower.contains("plot");
    EmbeddingVector::new(if levy || paraphrase {
        vec![1.0, 0.0]
    } else {
        vec![0.0, 1.0]
    })
}

fn query(text: &str) -> IndexQuery {
    IndexQuery {
        text: text.to_owned(),
        roots: vec![],
        path_prefix: None,
        limit: 8,
    }
}

fn joined(report: &sovra_core::file_index::semantic::SearchReport) -> String {
    report
        .passages
        .iter()
        .map(|passage| {
            format!(
                "{}:{}-{}:{}",
                passage.path, passage.start_line, passage.end_line, passage.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn granted_folder_answers_a_question_that_names_no_file() {
    let fixture = Fixture::new();
    fixture.write("aa-misc.txt", LEVY);
    fixture.write("bb-misc.txt", SEAL);
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();

    let asked = "Where is the allotment levy written?";
    assert!(!asked.contains("aa-misc"));
    assert!(!asked.contains("bb-misc"));
    let levy_terms = sovra_core::file_index::content_terms(LEVY);
    let paraphrase_terms = sovra_core::file_index::content_terms(PARAPHRASE);
    assert!(
        paraphrase_terms.iter().all(|term| !levy_terms
            .iter()
            .any(|body| body.eq_ignore_ascii_case(term))),
        "paraphrase must share no distinctive passage word"
    );

    let natural = answer_from_index(&store, &query(asked), &[]).unwrap();
    let natural_text = joined(&natural);
    assert!(natural_text.contains("forty-two dinars"), "{natural_text}");
    assert!(natural_text.contains("aa-misc.txt"));
    assert!(natural_text.contains("Keeper note"));
    assert!(natural.passages.iter().any(|passage| {
        passage.path == "aa-misc.txt"
            && passage.start_line >= 1
            && passage.end_line >= passage.start_line
    }));
    assert!(
        natural
            .notices
            .iter()
            .any(|notice| notice.contains("Search coverage is incomplete"))
    );

    let lexical_paraphrase = answer_from_index(&store, &query(PARAPHRASE), &[]).unwrap();
    assert!(
        !joined(&lexical_paraphrase).contains("forty-two"),
        "lexical search must miss a paraphrase with no shared words"
    );

    let identifier = answer_from_index(&store, &query("ZX-ORCHID-991"), &[]).unwrap();
    assert!(joined(&identifier).contains("aa-misc.txt"));
    assert!(joined(&identifier).contains("ZX-ORCHID-991"));

    store.configure(&root.id, Some(&target())).unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = store.pending(&setting).unwrap();
    let vectors = embed(
        &inputs
            .iter()
            .map(|input| input.text.clone())
            .collect::<Vec<_>>(),
    )
    .expect("vectors");
    let orchid: Vec<_> = inputs
        .iter()
        .zip(vectors.iter())
        .filter(|(input, _)| input.text.contains("ZX-ORCHID-991"))
        .map(|(input, vector)| (input.clone(), vector.clone()))
        .collect();
    assert_ne!(orchid.len(), 0);
    let (partial_inputs, partial_vectors): (Vec<_>, Vec<_>) = orchid.into_iter().unzip();
    store
        .commit(&setting, &partial_inputs, &partial_vectors)
        .unwrap();
    let status = store.status(&setting).unwrap();
    assert!(status.embedded < status.total);

    let paraphrase_vector = embed(&[PARAPHRASE.to_owned()]).expect("vectors").remove(0);
    let hybrid = answer_from_index(
        &store,
        &query(PARAPHRASE),
        &[(&setting, &paraphrase_vector)],
    )
    .unwrap();
    let hybrid_text = joined(&hybrid);
    assert!(
        hybrid_text.contains("forty-two dinars"),
        "hybrid search must find the paraphrase: {hybrid_text}"
    );
    assert!(hybrid_text.contains("aa-misc.txt"));
    assert!(hybrid_text.contains("Keeper note"));
    assert!(
        hybrid
            .notices
            .iter()
            .any(|notice| notice.contains("Search coverage is incomplete")
                && notice.contains("not proof"))
    );

    let partial_identifier = answer_from_index(
        &store,
        &query("QX-NEEDLE-17"),
        &[(&setting, &paraphrase_vector)],
    )
    .unwrap();
    assert!(
        joined(&partial_identifier).contains("QX-NEEDLE-17"),
        "a missing vector must not drop the word match"
    );
    assert!(
        partial_identifier
            .notices
            .iter()
            .any(|notice| notice.contains("Search coverage is incomplete"))
    );

    let rest = store.pending(&setting).unwrap();
    let rest_vectors = embed(
        &rest
            .iter()
            .map(|input| input.text.clone())
            .collect::<Vec<_>>(),
    )
    .expect("vectors");
    store.commit(&setting, &rest, &rest_vectors).unwrap();
    assert_eq!(
        store.status(&setting).unwrap().embedded,
        store.status(&setting).unwrap().total
    );
    let complete = answer_from_index(
        &store,
        &query(PARAPHRASE),
        &[(&setting, &paraphrase_vector)],
    )
    .unwrap();
    assert!(joined(&complete).contains("forty-two dinars"));
    assert!(
        !complete
            .notices
            .iter()
            .any(|notice| notice.contains("Search coverage is incomplete"))
    );

    store.remove(&root.id).unwrap();
    let removed = answer_from_index(&store, &query(asked), &[]).unwrap();
    let removed_text = joined(&removed);
    assert!(!removed_text.contains("forty-two"));
    assert!(!removed_text.contains("QX-NEEDLE-17"));
    assert_eq!(removed.passages.len(), 0);
}

#[test]
fn saved_answer_keeps_the_wording_that_was_read() {
    use sovra_core::file_index::{IndexEvent, IndexState};

    let fixture = Fixture::new();
    fixture.write(
        "keeper-note.txt",
        "# Keeper note\n\nThe allotment levy ZX-ORCHID-991 is forty-two dinars.\n",
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();

    let found = store.search(&query("ZX-ORCHID-991")).unwrap();
    let passage = found
        .into_iter()
        .find(|passage| passage.path == "keeper-note.txt" && passage.text.contains("forty-two"))
        .expect("granted folder returns the passage that was read");
    let mut state = IndexState::default();
    state.apply(&IndexEvent::Roots(vec![root.clone()]));
    let request_id = state.begin_search();
    state.apply(&IndexEvent::Results {
        request_id,
        passages: vec![passage.clone()],
    });
    let saved = store
        .save_answer(&state.passages[0].reference)
        .expect("the shown passage saves");
    assert_eq!(
        store.save_answer(&state.passages[0].reference).unwrap(),
        saved
    );
    state.apply(&IndexEvent::AnswerSaved(saved.clone()));
    let reading = saved.reread();
    assert_eq!(reading.file, passage.path);
    assert_eq!(reading.wording, passage.text);
    assert_eq!(reading.read_on, passage.observed_at);
    assert_eq!(reading.start_line, passage.start_line);
    assert_eq!(reading.end_line, passage.end_line);
    assert_eq!(saved.reference(), &passage.reference);

    fixture.write(
        "keeper-note.txt",
        "# Keeper note\n\nThe allotment levy ZX-ORCHID-991 is ninety-nine dinars.\n",
    );
    store.scan(&root.id, &Observer::default()).unwrap();
    let updated = store
        .search(&query("ZX-ORCHID-991"))
        .unwrap()
        .into_iter()
        .find(|passage| passage.path == "keeper-note.txt")
        .expect("a new search sees the edited file");
    assert!(updated.text.contains("ninety-nine"), "{}", updated.text);
    assert!(
        !updated.text.contains("forty-two"),
        "current search must not keep the old wording: {}",
        updated.text
    );
    assert_ne!(updated.reference.version_id, passage.reference.version_id);

    let still = saved.reread();
    assert_eq!(still.file, reading.file);
    assert_eq!(still.wording, reading.wording);
    assert_eq!(still.read_on, reading.read_on);
    assert_eq!(
        (still.start_line, still.end_line),
        (reading.start_line, reading.end_line)
    );
    assert!(still.wording.contains("forty-two"));
    let request_id = state.begin_search();
    state.apply(&IndexEvent::Results {
        request_id,
        passages: vec![updated],
    });
    assert_eq!(state.saved_answers[0].reread().wording, reading.wording);
    drop(store);
    let reopened = fixture.store();
    let stored = reopened.saved_answers(None).unwrap();
    assert_eq!(stored.answers, vec![saved]);
    reopened.remove(&root.id).unwrap();
    assert_eq!(reopened.saved_answers(None).unwrap().answers, Vec::new());
}

#[test]
fn folder_words_expand_inflections_but_identifiers_keep_literal_tokens() {
    let fixture = Fixture::new();
    fixture.write(
        "grove.txt",
        "An orange contains a nutrient. The serial is QX-DYES-21.",
    );
    fixture.write("yard.txt", "Cranes are feeding. The serial is QX-DYE-21.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    for (term, path) in [
        ("oranges nutrients", "grove.txt"),
        ("crane", "yard.txt"),
        ("QX-DYE-21", "yard.txt"),
    ] {
        let hits = search(&store, term);
        assert_eq!(hits.len(), 1, "{term}");
        assert_eq!(hits[0].path, path);
    }
    let saved = search(&store, "orange")[0].reference.clone();
    // Simulate an existing v11 installation containing real saved chunks.
    let db = store.connect().unwrap();
    db.execute_batch("DROP TRIGGER word_forms_insert; DROP TRIGGER word_forms_delete; DROP TABLE index_word_forms; PRAGMA user_version=11;").unwrap();
    drop(db);
    let reopened = fixture.store();
    assert_eq!(search(&reopened, "oranges")[0].reference, saved);
    reopened.remove(&root.id).unwrap();
    assert_eq!(search(&reopened, "oranges"), Vec::new());
}

#[test]
fn selected_language_postings_backfill_then_follow_new_files_and_grant_removal() {
    use sovra_core::knowledge_analysis::Language;
    let fixture = Fixture::new();
    let forms = [
        (Language::English, "orange", "oranges"),
        (Language::French, "maison", "maisons"),
        (Language::German, "Garten", "Gärten"),
        (Language::Spanish, "gato", "gatos"),
        (Language::Italian, "ragazzo", "ragazzi"),
        (Language::Portuguese, "livro", "livros"),
        (Language::Dutch, "appel", "appels"),
        (Language::Arabic, "كتاب", "الكتاب"),
    ];
    for (lang, first, second) in forms {
        assert_eq!(lang.stem_text(first), lang.stem_text(second), "{lang:?}");
        fixture.write(&format!("{}.txt", lang.name()), second);
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    for (language, first, _) in forms {
        let query = IndexQuery {
            text: first.into(),
            roots: vec![root.id.clone()],
            path_prefix: None,
            limit: 4,
        };
        let found = store.search_language(&query, language).unwrap();
        assert!(
            found
                .iter()
                .any(|p| p.path == format!("{}.txt", language.name())),
            "{language:?}: {found:?}"
        );
    }
    fixture.write("additional.txt", "Les nouvelles maisons.");
    store.scan(&root.id, &Observer::default()).unwrap();
    let query = IndexQuery {
        text: "maison".into(),
        roots: vec![],
        path_prefix: None,
        limit: 4,
    };
    assert_eq!(
        fixture
            .store()
            .search_language(&query, Language::French)
            .unwrap()
            .len(),
        2
    );
    store.remove(&root.id).unwrap();
    assert_eq!(
        store.search_language(&query, Language::French).unwrap(),
        Vec::new()
    );
}
#[test]
fn actual_mask_pixels_reopen_and_follow_the_source_grant() {
    use sovra_core::knowledge_analysis::mask::Operation;
    let fixture = Fixture::new();
    let raster = image::GrayImage::from_fn(5, 5, |x, y| {
        image::Luma([if (1..4).contains(&x) && (1..4).contains(&y) {
            0
        } else {
            255
        }])
    });
    raster
        .save(fixture.source().join("silhouette.png"))
        .unwrap();
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let hit = search(&store, "silhouette").remove(0);
    let mask = fixture
        .store()
        .binary_mask(&hit.reference)
        .unwrap()
        .unwrap();
    assert_eq!(mask.foreground(), 9);
    assert_eq!(mask.apply(Operation::Erode, 1).unwrap().foreground(), 1);
    assert_eq!(mask.apply(Operation::Dilate, 1).unwrap().foreground(), 25);
    store.remove(&root.id).unwrap();
    assert!(store.binary_mask(&hit.reference).unwrap().is_none());
}

#[test]
fn a_matching_late_table_row_keeps_its_header_and_complete_source_order() {
    use std::fmt::Write as _;
    let fixture = Fixture::new();
    let mut table = String::from("timestamp,value,unit,instrument\n");
    for i in 0..401 {
        writeln!(table, "2026-11-23,{i},g,scale{i}").unwrap();
    }
    fixture.write("neutral.csv", &table);
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let hit = search(&store, "scale400").remove(0);
    assert!(hit.reference.ordinal > 0);
    assert_eq!(
        store.table_wording(&hit.reference).unwrap().as_deref(),
        Some(table.as_str())
    );
    store.remove(&root.id).unwrap();
    assert_eq!(store.table_wording(&hit.reference).unwrap(), None);
}

#[test]
fn saved_answer_pages_resume_after_newer_saves_without_duplicates() {
    let fixture = Fixture::new();
    for i in 0..23 {
        fixture.write(&format!("quote{i}.txt"), &format!("Reference citation{i}"));
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    for i in 0..22 {
        store
            .save_answer(&search(&store, &format!("citation{i}"))[0].reference)
            .unwrap();
    }
    let first = store.saved_answers(None).unwrap();
    assert_eq!(first.answers.len(), 20);
    store
        .save_answer(&search(&store, "citation22")[0].reference)
        .unwrap();
    let next = fixture.store().saved_answers(first.next_before).unwrap();
    assert_eq!(
        next.answers
            .iter()
            .map(sovra_core::file_index::DatedAnswer::file)
            .collect::<Vec<_>>(),
        ["quote1.txt", "quote0.txt"]
    );
    assert!(next.next_before.is_none());
}

/// Regression: a saved answer could never be taken off the list again.
#[test]
fn removing_a_saved_answer_forgets_only_that_one_and_never_touches_the_file() {
    let fixture = Fixture::new();
    for i in 0..23 {
        fixture.write(&format!("quote{i}.txt"), &format!("Reference citation{i}"));
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    for i in 0..23 {
        store
            .save_answer(&search(&store, &format!("citation{i}"))[0].reference)
            .unwrap();
    }
    let first = store.saved_answers(None).unwrap();
    let last_shown = first.answers.last().unwrap().reference().clone();
    store.remove_answer(&last_shown).unwrap();
    store
        .remove_answer(&last_shown)
        .expect("doing it twice does no harm");
    // The next page goes on from where the first one ended, although the answer it
    // ended with is gone.
    let next = fixture.store().saved_answers(first.next_before).unwrap();
    let files = |page: &sovra_core::file_index::SavedAnswerPage| {
        page.answers
            .iter()
            .map(|answer| answer.file().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(files(&next), ["quote2.txt", "quote1.txt", "quote0.txt"]);
    let reopened = files(&fixture.store().saved_answers(None).unwrap());
    assert!(!reopened.contains(&"quote3.txt".to_owned()), "{reopened:?}");
    assert_eq!(
        std::fs::read_to_string(fixture.source().join("quote3.txt")).unwrap(),
        "Reference citation3"
    );
    // The file can still be found, and the same answer can be saved again.
    let found = search(&store, "citation3");
    store.save_answer(&found[0].reference).unwrap();
    assert_eq!(files(&store.saved_answers(None).unwrap())[0], "quote3.txt");
}

/// What a person sees under a file as its earlier versions.
#[test]
fn earlier_versions_keep_the_wording_of_each_reading() {
    use sovra_core::file_index::{FileHistoryQuery, VersionPage};
    let fixture = Fixture::new();
    fixture.write("plan.txt", "Meet on Monday");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    fixture.write("plan.txt", "Meet on Thursday instead");
    store.scan(&root.id, &Observer::default()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let now = search(&store, "Thursday");
    let page: VersionPage = store
        .history(&FileHistoryQuery {
            root_id: root.id.clone(),
            file_id: Some(now[0].reference.file_id.clone()),
            ..FileHistoryQuery::default()
        })
        .unwrap()
        .into();
    assert_eq!(page.versions.len(), 2, "{page:?}");
    let wording = |place: usize| {
        store
            .read_history(page.versions[place].first.as_ref().unwrap())
            .unwrap()
            .passage
            .text
    };
    assert!(wording(0).contains("Thursday"));
    assert!(wording(1).contains("Monday"));
}

#[test]
fn every_connection_commits_without_syncing_the_log_each_time() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.add_root(&fixture.source()).unwrap();
    for _ in 0..2 {
        let mode: i64 = store
            .connect()
            .unwrap()
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, 1, "NORMAL");
    }
}

#[test]
fn several_passages_are_read_in_one_go_in_the_order_asked() {
    let fixture = Fixture::new();
    fixture.write("one.txt", "The first orchid note.");
    fixture.write("two.txt", "The second orchid note.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let found = search(&store, "orchid");
    assert_eq!(found.len(), 2);
    let mut gone = found[0].reference.clone();
    gone.version_id = "no-such-version".into();
    let references = vec![found[1].reference.clone(), gone, found[0].reference.clone()];
    let read = store.read_many(&references);
    assert_eq!(read.len(), 3);
    assert_eq!(read[0].as_ref().unwrap(), &found[1]);
    assert!(read[1].is_err());
    assert_eq!(read[2].as_ref().unwrap(), &found[0]);
    for (reference, many) in references.iter().zip(&read) {
        assert_eq!(&store.read(reference), many);
    }
}

#[test]
fn removing_a_small_folder_beside_a_large_one_keeps_search_right() {
    let fixture = Fixture::new();
    for n in 0..40 {
        fixture.write(
            &format!("big/{n}.txt"),
            &format!("Orchid ledger entry {n}."),
        );
    }
    let small = fixture.0.join("small");
    std::fs::create_dir_all(&small).unwrap();
    std::fs::write(small.join("note.txt"), "A single tulip memo.").unwrap();
    let store = fixture.store();
    let big = store.add_root(&fixture.source()).unwrap();
    let little = store.add_root(&small).unwrap();
    store.scan(&big.id, &Observer::default()).unwrap();
    store.scan(&little.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "tulip").len(), 1);
    let triggers = |store: &LocalFileIndex| -> i64 {
        store
            .connect()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='trigger'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    let before = triggers(&store);

    // The small one is deleted row by row; the search indexes are not rebuilt.
    store.remove(&little.id).unwrap();
    assert_eq!(search(&store, "tulip"), Vec::new());
    assert_eq!(search(&store, "ledger").len(), 40);
    assert_eq!(
        search(&store, "entries").len(),
        40,
        "word forms still match"
    );
    assert_eq!(triggers(&store), before);

    // The large one takes the rebuild path and leaves nothing behind.
    store.remove(&big.id).unwrap();
    assert_eq!(search(&store, "ledger"), Vec::new());
    assert_eq!(triggers(&store), before);
    let chunks: i64 = store
        .connect()
        .unwrap()
        .query_row("SELECT count(*) FROM index_chunks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(chunks, 0);
}

#[test]
fn a_language_index_is_filled_in_steps_and_stays_current_meanwhile() {
    use sovra_core::knowledge_analysis::Language;
    let fixture = Fixture::new();
    for n in 0..9 {
        fixture.write(
            &format!("{n}.txt"),
            &format!("Les maisons du quartier {n}."),
        );
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let query = IndexQuery {
        text: "maison".into(),
        roots: vec![],
        path_prefix: None,
        limit: 40,
    };
    let db = store.connect().unwrap();
    let past = std::time::Instant::now();
    // Out of time at once: the table exists but nothing claims it is complete.
    assert!(!matching::language_fill_in(&db, Language::French, past, 2).unwrap());
    assert_eq!(
        matching::language_ready(&db, Language::French).unwrap(),
        None
    );

    // One step of two passages, then time runs out again.
    let mut steps = 0;
    let stepping = std::time::Instant::now() + Duration::from_secs(60);
    let filled = |db: &Connection| -> i64 {
        db.query_row(
            "SELECT position FROM index_language_state WHERE name='index_stems_french'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(filled(&db), 0);
    // A file changed and a file added while the fill is part-way.
    fixture.write("0.txt", "Une maison rouge.");
    fixture.write("new.txt", "Deux maisons vertes.");
    store.scan(&root.id, &Observer::default()).unwrap();
    while !matching::language_fill_in(&db, Language::French, stepping, 2).unwrap() {
        steps += 1;
        assert!(steps < 100);
    }
    assert!(
        matching::language_ready(&db, Language::French)
            .unwrap()
            .is_some()
    );
    let found = store.search_language(&query, Language::French).unwrap();
    assert_eq!(found.len(), 10, "{found:?}");

    // Kept current by its triggers afterwards.
    fixture.write("later.txt", "Trois maisons bleues.");
    std::fs::remove_file(fixture.source().join("1.txt")).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let found = store.search_language(&query, Language::French).unwrap();
    assert_eq!(found.len(), 10, "{found:?}");
    assert!(found.iter().any(|p| p.path == "later.txt"));
    assert!(found.iter().all(|p| p.path != "1.txt"));
}

#[test]
fn a_search_in_another_language_does_not_wait_for_or_break_a_running_scan() {
    use sovra_core::knowledge_analysis::Language;
    let fixture = Fixture::new();
    fixture.write("maison.txt", "Les maisons du quartier.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let query = IndexQuery {
        text: "maisons".into(),
        roots: vec![],
        path_prefix: None,
        limit: 4,
    };
    // A scan holds the write guard for as long as it runs.
    let scanning = store.writes.lock().unwrap();
    let found = store.search_language(&query, Language::French).unwrap();
    assert_eq!(found.len(), 1, "exact words are still found meanwhile");
    assert_eq!(
        matching::language_ready(&store.connect().unwrap(), Language::French).unwrap(),
        None,
        "nothing was written behind the scan's back"
    );
    drop(scanning);
    let stem = IndexQuery {
        text: "maison".into(),
        ..query
    };
    assert_eq!(
        store
            .search_language(&stem, Language::French)
            .unwrap()
            .len(),
        1
    );
}
