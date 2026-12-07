use super::*;
use sovra_core::file_index::semantic::{EmbeddingTarget, EmbeddingVector, SemanticIndex};
use sovra_core::models::{ModelConnection, ModelInfo, ProviderKind};

pub(super) fn target() -> EmbeddingTarget {
    EmbeddingTarget::for_embeddings(
        &ModelConnection::new("local", ProviderKind::Ollama),
        &ModelInfo {
            id: "embed".into(),
            output_modalities: vec!["embeddings".into()],
            ..ModelInfo::default()
        },
    )
    .unwrap()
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
