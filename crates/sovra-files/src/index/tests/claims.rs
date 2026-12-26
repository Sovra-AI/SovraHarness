//! What Sovra reads from a file by itself refers to the saved passage, and goes with it.

use super::unwanted::{origin, settle, suggestion};
use super::*;
use crate::index::derived::json;
use sovra_core::file_index::automatic::{AutomaticIndex, FindingQuery};
use sovra_core::file_index::graph::{
    DraftEndpoint, FileKnowledge as _, GraphDraft, GraphEndpoint, GraphPage, GraphQuery,
    GraphRelation, KnowledgeProposal, ProposalState, RelationDraft, RelationKind,
};
use sovra_core::knowledge_analysis::FindingKind;

/// Wording around the claims, so that a copy of the passage is easy to tell.
const AROUND: &str = "Marigolds line the southern path.";

fn plan(work: &str) -> String {
    format!("{AROUND}\n{work} depends on Priming.\n")
}

fn claims(store: &LocalFileIndex) -> GraphPage {
    store
        .query(&GraphQuery {
            include_stale: true,
            limit: 40,
            ..GraphQuery::default()
        })
        .unwrap()
}

/// Bytes the claims take for their own text and citations.
const COPIED: &str =
    "SELECT (SELECT coalesce(sum(length(details)),0) FROM index_knowledge_proposals)
    + (SELECT coalesce(sum(length(snapshot)),0) FROM index_knowledge_evidence)";

fn copies(store: &LocalFileIndex) -> i64 {
    count(
        &store.connect().unwrap(),
        &format!(
            "SELECT (SELECT count(*) FROM index_knowledge_proposals WHERE instr(details,'{AROUND}')>0)
             + (SELECT count(*) FROM index_knowledge_evidence WHERE instr(snapshot,'{AROUND}')>0)"
        ),
    )
}

#[test]
fn an_automatic_claim_refers_to_its_passage_and_still_quotes_the_version_it_read() {
    let fixture = Fixture::new();
    fixture.write("plan.txt", &plan("Painting"));
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    settle(&store);
    let page = claims(&store);
    assert_eq!(page.relations.len(), 1);
    assert_eq!(copies(&store), 0);
    let quoted = store.evidence(page.relations[0].evidence[0]).unwrap();
    let found = search(&store, "Priming").remove(0);
    assert_eq!(quoted.passage, found);
    assert!(quoted.passage.text.contains(AROUND) && quoted.source.current);

    // The file changes: the earlier claim keeps quoting what it was read from.
    fixture.write("plan.txt", "Painting depends on Sanding.\n");
    store.scan(&root.id, &Observer::default()).unwrap();
    settle(&store);
    let earlier = store.evidence(quoted.source.id).unwrap();
    assert_eq!(earlier.passage, quoted.passage);
    assert!(!earlier.source.current);
    // Reading the same version again adds nothing.
    let saved = count(
        &store.connect().unwrap(),
        "SELECT count(*) FROM index_knowledge_proposals",
    );
    let db = store.connect().unwrap();
    db.execute(
        "UPDATE index_auto_files SET next_ordinal=0,byte_offset=0",
        [],
    )
    .unwrap();
    drop(db);
    settle(&store);
    let db = store.connect().unwrap();
    assert_eq!(
        count(&db, "SELECT count(*) FROM index_knowledge_proposals"),
        saved
    );
    assert!(store.decide(page.relations[0].proposal_id, true).is_err());
}

#[test]
fn word_forms_are_not_saved_as_findings() {
    let fixture = Fixture::new();
    fixture.write("garden.txt", "The gardener gardens. Weigh 3 kg of seed.\n");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    settle(&store);
    let found = |kind| {
        let query = FindingQuery {
            kind,
            contains: None,
            before: None,
        };
        AutomaticIndex::search(&store, &query).unwrap().items.len()
    };
    assert_eq!(found(FindingKind::Morphology), 0);
    assert_eq!(found(FindingKind::Measurement), 1);
    assert_eq!(
        search(&store, "gardening").len(),
        1,
        "a search still matches them"
    );
}

/// Two folders with claims, and what a person did with the first one's.
struct Removal {
    fixture: Fixture,
    store: LocalFileIndex,
    root: String,
    accepted: KnowledgeProposal,
    waiting: KnowledgeProposal,
    /// An automatic claim that an accepted one replaced.
    replaced: GraphRelation,
}

impl Removal {
    fn new() -> Self {
        let fixture = Fixture::new();
        for n in 0..30 {
            fixture.write(&format!("jobs/{n}.txt"), &plan(&format!("Painting{n}")));
        }
        let other = fixture.0.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("kept.txt"), plan("Sowing")).unwrap();
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        let second = store.add_root(&other).unwrap();
        for id in [&root.id, &second.id] {
            store.scan(id, &Observer::default()).unwrap();
        }
        settle(&store);
        let page = claims(&store);
        assert_eq!(page.relations.len(), 31);
        let replaced = page
            .relations
            .iter()
            .find(|relation| relation.statement.contains("Painting7 "))
            .unwrap()
            .clone();
        let source = store.evidence(replaced.evidence[0]).unwrap().source;
        let endpoint = |endpoint: &GraphEndpoint| match endpoint {
            GraphEndpoint::Entity(id) => DraftEndpoint::Entity(id.clone()),
            GraphEndpoint::Source(_) => panic!("the claim joins two things"),
        };
        let better = GraphDraft {
            title: "Better wording".into(),
            evidence: vec![source.reference.clone()],
            entities: vec![],
            relations: vec![RelationDraft {
                subject: endpoint(&replaced.subject),
                relation: RelationKind::DependsOn,
                object: endpoint(&replaced.object),
                statement: "Painting waits for the primer.".into(),
                evidence: vec![0],
                confidence: None,
                valid_time: None,
                replaces: Some(replaced.id.clone()),
            }],
        };
        let accepted = store.propose(&better, &origin()).unwrap();
        store.decide(accepted.id, true).unwrap();
        let waiting = store
            .propose(&suggestion(&source.reference, "Primer"), &origin())
            .unwrap();
        Self {
            root: root.id,
            fixture,
            store,
            accepted,
            waiting,
            replaced,
        }
    }

    /// Only what the person accepted is left of the folder, and the other folder's own.
    fn check(&self) {
        let db = self.store.connect().unwrap();
        let state = |id: u64| -> String {
            db.query_row(
                "SELECT state FROM index_knowledge_proposals WHERE id=?1",
                [i64::try_from(id).unwrap()],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(
            state(self.accepted.id),
            json(&ProposalState::Accepted).unwrap()
        );
        assert_eq!(
            state(self.waiting.id),
            json(&ProposalState::Rejected).unwrap()
        );
        for (rows, sql) in [
            // The other folder's claim, the accepted one, the claim it replaced, and
            // the suggestion nobody answered.
            (4, "SELECT count(*) FROM index_knowledge_proposals"),
            (3, "SELECT count(*) FROM index_knowledge_relations"),
            (4, "SELECT count(*) FROM index_knowledge_entities"),
            (0, "SELECT count(*) FROM index_tidy"),
            (0, "SELECT count(*) FROM pragma_foreign_key_check"),
        ] {
            assert_eq!(count(&db, sql), rows, "{sql}");
        }
        assert_eq!(
            count(
                &db,
                &format!(
                    "SELECT count(*) FROM index_knowledge_relations WHERE id='{}'",
                    self.replaced.id
                )
            ),
            1
        );
        // The quotation of the accepted record is the only copy: its details and citation.
        drop(db);
        assert_eq!(copies(&self.store), 2);
        let page = claims(&self.store);
        assert_eq!(page.relations.len(), 1);
        assert!(page.relations[0].statement.contains("Sowing"));
        let quoted = self.store.evidence(page.relations[0].evidence[0]).unwrap();
        assert!(quoted.passage.text.contains(AROUND));
    }
}

#[test]
fn removing_a_folder_takes_its_claims_and_leaves_what_a_person_accepted() {
    let removal = Removal::new();
    removal.store.remove(&removal.root).unwrap();
    // Out of sight at once, before the background work has begun.
    assert_eq!(claims(&removal.store).relations.len(), 1);
    settle(&removal.store);
    removal.check();
}

#[test]
fn a_version_17_index_loses_its_copies_and_word_forms_and_shows_the_same_claims() {
    let removal = Removal::new();
    let store = &removal.store;
    let before = claims(store);
    let quotes = |store: &LocalFileIndex| {
        before
            .relations
            .iter()
            .map(|relation| store.evidence(relation.evidence[0]).unwrap())
            .collect::<Vec<_>>()
    };
    let quoted = quotes(store);
    // Version 17 saved the whole passage with each automatic claim, twice.
    let db = store.connect().unwrap();
    for (relation, quote) in before.relations.iter().zip(&quoted) {
        let id = i64::try_from(relation.proposal_id).unwrap();
        if relation.proposal_id == removal.accepted.id {
            continue;
        }
        let details = KnowledgeProposal {
            id: relation.proposal_id,
            state: ProposalState::Automatic,
            sources: vec![quote.passage.clone()],
            ..removal.accepted.clone()
        };
        db.execute(
            "UPDATE index_knowledge_proposals SET details=?2 WHERE id=?1",
            params![id, json(&details).unwrap()],
        )
        .unwrap();
        db.execute(
            "UPDATE index_knowledge_evidence SET snapshot=?2 WHERE proposal_id=?1",
            params![id, json(&quote.passage).unwrap()],
        )
        .unwrap();
    }
    let file: String = db
        .query_row("SELECT file_id FROM index_auto_files LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    for detail in [
        "“gardens” is matched by its root “garden”, so a search finds other forms of it (English)",
        "“gardens” and “garden” are forms of one word (root “garden”), so a search for either finds both",
        "2 × 2 binary mask · foreground 2 pixels",
    ] {
        db.execute(
            "INSERT INTO index_auto_findings(file_id,ordinal,line,category,detail) VALUES(?1,0,1,?2,?3)",
            params![file, json(&FindingKind::Morphology).unwrap(), detail],
        )
        .unwrap();
    }
    db.execute_batch(
        "DROP TABLE index_unwanted; DROP TABLE index_unwanted_words; DROP TABLE index_tidy; PRAGMA user_version=17;",
    )
    .unwrap();
    let copied = count(&db, COPIED);
    drop(db);
    assert!(copies(store) > 60);

    let store = removal.fixture.store();
    settle(&store);
    assert_eq!(claims(&store), before);
    assert_eq!(quotes(&store), quoted);
    // Two of the accepted record, and two of the suggestion that still waits.
    assert_eq!(copies(&store), 4);
    let db = store.connect().unwrap();
    assert!(count(&db, COPIED) < copied / 2);
    let left: Vec<String> = db
        .prepare("SELECT detail FROM index_auto_findings WHERE category='\"Morphology\"'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(left, ["2 × 2 binary mask · foreground 2 pixels"]);
    // A folder removed by an earlier version left its claims behind. They go as well.
    db.execute_batch(&format!(
        "DELETE FROM index_files WHERE root_id='{0}'; DELETE FROM index_roots WHERE id='{0}';
         DROP TABLE index_tidy; PRAGMA user_version=17;",
        removal.root
    ))
    .unwrap();
    drop(db);
    let store = removal.fixture.store();
    settle(&store);
    removal.check();
}
