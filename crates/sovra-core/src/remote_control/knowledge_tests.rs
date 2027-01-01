//! Knowledge on a paired phone: the examples both phone apps are built
//! against, and what a phone can and cannot say.

use super::*;
use crate::{
    EpisodeId, FactId, MemoryFactChat, MemoryOverview, MemoryPage,
    file_index::{IndexProgress, PassageRef, ScanOptions},
    people::Handle,
    remote_control::{RemoteOperation, RemoteRequest, phone_fixtures::is_the_example},
};

fn request(sequence: u32, query: DataQuery) -> RemoteRequest {
    RemoteRequest {
        version: 1,
        operation: RemoteOperation::Data {
            generation: crate::group::DeviceId([1; 32]),
            session: crate::group::DeviceId([3; 32]),
            sequence,
            query,
        },
    }
}

fn list_of(part: KnowledgePart) -> DataQuery {
    DataQuery::KnowledgeList {
        part,
        query: None,
        after: None,
        past: false,
    }
}

fn change(change: PhoneKnowledgeChange) -> DataQuery {
    DataQuery::KnowledgeChange { change }
}

fn fact(id: &str, text: &str, at: i64) -> Fact {
    Fact {
        id: FactId(id.into()),
        content: text.into(),
        entities: vec![],
        source: Some(EpisodeId(format!("episode:{at}"))),
        replaces: None,
        extraction: None,
        created_at: Timestamp(at),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    }
}

fn root(id: &str, place: &str, status: IndexStatus) -> IndexedRoot {
    IndexedRoot {
        id: id.into(),
        path: place.into(),
        status,
        progress: IndexProgress {
            indexed: 100,
            reused: 28,
            ..IndexProgress::default()
        },
        issues: vec![],
        completed_at: Some(1_800_000_000),
        auto_refresh: true,
        scan_options: ScanOptions::default(),
        train_ok: false,
    }
}

fn mia() -> Person {
    Person {
        id: "person-1".into(),
        name: "Mia Ito".into(),
        handles: vec![
            Handle {
                reach: Reach::WhatsApp,
                key: "447700900123".into(),
                label: "+44 7700 900123".into(),
            },
            Handle {
                reach: Reach::Email,
                key: "mia@example.com".into(),
                label: "mia@example.com".into(),
            },
        ],
    }
}

fn links() -> GraphPage {
    serde_json::from_value(json!({
        "entities": [
            {"id": "entity-1-0", "kind": "person", "label": "Mia", "evidence": [7], "created_at": 1},
            {"id": "entity-1-1", "kind": "organization", "label": "The Print Room", "evidence": [7], "created_at": 1}
        ],
        "relations": [{
            "id": "relation-1-0",
            "subject": {"kind": "entity", "id": "entity-1-0"},
            "relation": {"property": {
                "id": "people:works_at", "subject": "person", "object": "organization"
            }},
            "object": {"kind": "entity", "id": "entity-1-1"},
            "statement": "Mia works at The Print Room",
            "evidence": [7],
            "basis": {"tier": "model_inference", "recorded_at": 1_800_000_000_u64},
            "proposal_id": 1,
            "replaces": null,
            "expired_at": null,
            "sources_current": true
        }],
        "sources": [{
            "id": 7,
            "reference": {"root_id": "root-1", "file_id": "f", "version_id": "v", "ordinal": 0},
            "path": "people/contacts.md", "start_line": 1, "end_line": 2, "current": true
        }],
        "truncated": false
    }))
    .unwrap()
}

fn question(id: u64, folder: &str) -> KnowledgeProposal {
    serde_json::from_value(json!({
        "id": id,
        "state": "pending",
        "created_at": 1,
        "origin": {"session_id": "s", "invocation_id": "i", "agent": "helper"},
        "draft": {
            "title": "Where Mia works",
            "evidence": [{"root_id": folder, "file_id": "f", "version_id": "v", "ordinal": 0}],
            "entities": [],
            "relations": [{
                "subject": {"kind": "source", "id": 0},
                "relation": "about",
                "object": {"kind": "source", "id": 0},
                "statement": "Mia works at The Print Room",
                "evidence": [0]
            }]
        },
        "sources": [{
            "reference": {"root_id": folder, "file_id": "f", "version_id": "v", "ordinal": 0},
            "path": "people/contacts.md",
            "text": "Source: people/contacts.md\n\nMia Ito, The Print Room, since May.",
            "start_line": 1, "end_line": 2, "mime_type": "text/markdown",
            "note": null, "observed_at": 1, "modified_at": null
        }],
        "existing_entities": [],
        "replaced_relations": [],
        "required_roots": [folder]
    }))
    .unwrap()
}

#[test]
fn the_requests_both_phones_send_match_their_examples() {
    let cases = [
        ("knowledge-home-request.json", DataQuery::Knowledge {}),
        (
            "knowledge-list-request.json",
            DataQuery::KnowledgeList {
                part: KnowledgePart::AboutYou,
                query: Some("birthday".into()),
                after: Some("1799000000000:fact:b".into()),
                past: true,
            },
        ),
        (
            "knowledge-list-people-request.json",
            list_of(KnowledgePart::People),
        ),
        (
            "knowledge-item-request.json",
            DataQuery::KnowledgeItem {
                part: KnowledgePart::AboutYou,
                id: "fact:c".into(),
            },
        ),
        (
            "knowledge-search-request.json",
            DataQuery::KnowledgeSearch {
                query: "Mia birthday".into(),
            },
        ),
        (
            "knowledge-change-remember-request.json",
            change(PhoneKnowledgeChange::Remember {
                text: "I do not eat nuts.".into(),
            }),
        ),
        (
            "knowledge-change-correct-request.json",
            change(PhoneKnowledgeChange::Correct {
                id: "fact:c".into(),
                text: "Mia's birthday is 5 May".into(),
            }),
        ),
        (
            "knowledge-change-remove-request.json",
            change(PhoneKnowledgeChange::Remove {
                id: "fact:c".into(),
            }),
        ),
        (
            "knowledge-change-remembering-request.json",
            change(PhoneKnowledgeChange::Remembering { on: false }),
        ),
        (
            "knowledge-change-decide-request.json",
            change(PhoneKnowledgeChange::Decide {
                id: "4".into(),
                yes: true,
            }),
        ),
        (
            "knowledge-change-read-again-request.json",
            change(PhoneKnowledgeChange::ReadAgain {
                id: "root-1".into(),
            }),
        ),
        (
            "knowledge-change-stop-reading-request.json",
            change(PhoneKnowledgeChange::StopReading {
                id: "root-1".into(),
            }),
        ),
    ];
    for (sequence, (file, query)) in (40..).zip(cases) {
        query.validate().unwrap();
        let made = request(sequence, query);
        let value = serde_json::to_value(&made).unwrap();
        is_the_example(file, &value);
        assert_eq!(
            serde_json::from_value::<RemoteRequest>(value).unwrap(),
            made,
            "{file}"
        );
    }
}

#[test]
fn a_phone_has_no_words_for_what_it_may_never_do() {
    let read = |value: Value| serde_json::from_value::<DataQuery>(value);
    for forbidden in [
        json!({"do": "add_folder", "path": "/home/mia"}),
        json!({"do": "remove_folder", "id": "root-1"}),
        json!({"do": "keep_up", "id": "root-1", "on": true}),
        json!({"do": "choose_search_helper", "id": "helper"}),
        json!({"do": "choose_ai", "id": "model"}),
        json!({"do": "train_ok", "id": "root-1", "on": true}),
        json!({"do": "join_people", "a": "person-1", "b": "person-2"}),
        json!({"do": "send_message", "person": "person-1", "text": "hello"}),
        // A known change does not take more than its own fields.
        json!({"do": "read_again", "id": "root-1", "path": "/home/mia"}),
        json!({"do": "remembering", "on": true, "train_ok": true}),
        json!({"do": "remember", "text": "hello", "to": "person-1"}),
    ] {
        assert!(
            read(json!({"kind": "knowledge_change", "change": forbidden.clone()})).is_err(),
            "{forbidden}"
        );
    }
    for forbidden in [
        json!({"kind": "knowledge", "path": "/home/mia"}),
        json!({"kind": "knowledge_item", "part": "folders", "id": "r", "path": "/etc/passwd"}),
        json!({"kind": "knowledge_list", "part": "training"}),
        json!({"kind": "knowledge_search", "query": "x", "roots": ["root-1"]}),
    ] {
        assert!(read(forbidden.clone()).is_err(), "{forbidden}");
    }
    // Everything a phone can change. A new one has to be written down here, and
    // that is the moment to ask whether a phone should have it.
    for allowed in [
        PhoneKnowledgeChange::Remember { text: "a".into() },
        PhoneKnowledgeChange::Correct {
            id: "a".into(),
            text: "a".into(),
        },
        PhoneKnowledgeChange::Remove { id: "a".into() },
        PhoneKnowledgeChange::Remembering { on: true },
        PhoneKnowledgeChange::Decide {
            id: "1".into(),
            yes: true,
        },
        PhoneKnowledgeChange::ReadAgain { id: "a".into() },
        PhoneKnowledgeChange::StopReading { id: "a".into() },
    ] {
        match allowed {
            PhoneKnowledgeChange::Remember { .. }
            | PhoneKnowledgeChange::Correct { .. }
            | PhoneKnowledgeChange::Remove { .. }
            | PhoneKnowledgeChange::Remembering { .. }
            | PhoneKnowledgeChange::Decide { .. }
            | PhoneKnowledgeChange::ReadAgain { .. }
            | PhoneKnowledgeChange::StopReading { .. } => allowed.validate().unwrap(),
        }
    }
}

#[test]
fn every_length_is_bounded() {
    let refused = |query: DataQuery| assert!(query.validate().is_err(), "{query:?}");
    let search = |query: String| DataQuery::KnowledgeSearch { query };
    search("茶".repeat(MAX_QUERY_CHARS)).validate().unwrap();
    refused(search("a".repeat(MAX_QUERY_CHARS + 1)));
    refused(search(String::new()));
    refused(search("   ".into()));
    refused(search("two\nlines".into()));

    let remember = |text: String| change(PhoneKnowledgeChange::Remember { text });
    remember("a".repeat(MAX_DETAIL_BYTES)).validate().unwrap();
    remember("first line\nsecond line".into())
        .validate()
        .unwrap();
    refused(remember("a".repeat(MAX_DETAIL_BYTES + 1)));
    refused(remember(" \n ".into()));
    refused(remember("a\0b".into()));
    refused(change(PhoneKnowledgeChange::Correct {
        id: String::new(),
        text: "a".into(),
    }));
    refused(change(PhoneKnowledgeChange::Remove {
        id: "a".repeat(MAX_ID_BYTES + 1),
    }));
    refused(change(PhoneKnowledgeChange::ReadAgain {
        id: "root\n1".into(),
    }));

    let list = |part, query: Option<&str>, after: Option<String>, past| DataQuery::KnowledgeList {
        part,
        query: query.map(str::to_owned),
        after,
        past,
    };
    list(KnowledgePart::AboutYou, Some(""), None, true)
        .validate()
        .unwrap();
    refused(list(KnowledgePart::People, None, None, true));
    refused(list(
        KnowledgePart::People,
        None,
        Some(String::new()),
        false,
    ));
    refused(list(
        KnowledgePart::People,
        None,
        Some("a".repeat(MAX_AFTER_BYTES + 1)),
        false,
    ));
    refused(list(
        KnowledgePart::People,
        Some(&"a".repeat(MAX_QUERY_CHARS + 1)),
        None,
        false,
    ));
    for part in [KnowledgePart::Links, KnowledgePart::Waiting] {
        refused(DataQuery::KnowledgeItem {
            part,
            id: "1".into(),
        });
    }
}

#[test]
fn a_search_is_cut_between_letters_to_what_a_store_takes() {
    assert_eq!(within_bytes("  tea ", 512), "tea");
    let long = "茶".repeat(MAX_QUERY_CHARS);
    let short = within_bytes(&long, 240);
    assert_eq!(short.len(), 240);
    assert!(long.starts_with(short));
    assert_eq!(within_bytes(&long, 241).len(), 240);
}

#[test]
fn the_home_page_matches_its_example() {
    let roots = [
        root("root-1", "/home/mia/Recipes", IndexStatus::Ready),
        root("root-2", "/home/mia/Old", IndexStatus::Failed),
    ];
    let page = MemoryPage {
        facts: vec![fact("fact:c", "Mia's birthday is 4 May", 1_800_000_000_000)],
        chats: vec![MemoryFactChat {
            fact: FactId("fact:c".into()),
            session: "chat-1".into(),
            title: "Birthday plans".into(),
        }],
        ..MemoryPage::default()
    };
    let home = |about_you| Home {
        remembering: Remembering {
            status: MemoryStatus::Ready,
            can_change: true,
        },
        waiting: Some(1),
        about_you,
        folders: Ok((
            Some(2),
            first_to_look_at(&roots)
                .into_iter()
                .map(|root| folder(root, false))
                .collect(),
        )),
        people: Ok((Some(1), vec![person(&mia())])),
        links: Ok(Some(41)),
    };
    let whole = home(Ok((Some(1), details(&page)))).page();
    assert_eq!(
        whole["folders"]["items"][0]["name"], "Old",
        "what needs the person comes first"
    );
    is_the_example("knowledge-home-response.json", &whole);

    let problem = home(Err(
        "Sovra could not read your saved details just now. Try again.".into(),
    ))
    .page();
    assert_eq!(problem["about_you"]["total"], Value::Null);
    assert_eq!(
        problem["folders"], whole["folders"],
        "the others still come"
    );
    is_the_example("knowledge-home-problem-response.json", &problem);
}

#[test]
fn what_is_not_known_is_null_and_never_nought() {
    let page = Home {
        remembering: Remembering {
            status: MemoryStatus::Unavailable,
            can_change: false,
        },
        waiting: None,
        about_you: Err("x".into()),
        folders: Err("y".into()),
        people: Ok((Some(0), vec![])),
        links: Ok(None),
    }
    .page();
    assert_eq!(page["waiting"], Value::Null);
    assert_eq!(page["links"], json!({ "total": null }));
    assert_eq!(page["people"], json!({ "total": 0, "items": [] }));
    assert_eq!(page["remembering"]["on"], false);
}

#[test]
fn the_switch_is_on_while_it_waits_for_an_ai() {
    let on = |status| {
        Remembering {
            status,
            can_change: true,
        }
        .is_on()
    };
    assert!(on(MemoryStatus::WaitingForModel));
    assert!(on(MemoryStatus::Ready));
    assert!(!on(MemoryStatus::Paused));
    assert!(!on(MemoryStatus::Loading));
}

#[test]
fn the_lists_match_their_examples() {
    let mut removed = fact("fact:a", "I live in Lisbon", 1_798_000_000_000);
    removed.stopped_at = Some(Timestamp(1_799_000_000_000));
    let page = MemoryPage {
        facts: vec![
            fact("fact:c", "Mia's birthday is 4 May", 1_800_000_000_000),
            removed,
        ],
        ..MemoryPage::default()
    };
    is_the_example(
        "knowledge-list-about-you-response.json",
        &list(
            KnowledgePart::AboutYou,
            None,
            details(&page),
            Some(after_detail(&MemoryCursor {
                created_at: Timestamp(1_798_000_000_000),
                id: FactId("fact:a".into()),
            })),
        ),
    );
    is_the_example(
        "knowledge-list-folders-response.json",
        &list(
            KnowledgePart::Folders,
            Some(1),
            vec![folder(
                &root("root-1", "/home/mia/Recipes", IndexStatus::Ready),
                false,
            )],
            None,
        ),
    );
    is_the_example(
        "knowledge-list-people-response.json",
        &list(KnowledgePart::People, Some(1), vec![person(&mia())], None),
    );
    let links = links();
    let row = link(&links.relations[0], &links);
    assert_eq!(
        row,
        json!({
            "id": "relation-1-0", "from": "Mia", "words": "works at",
            "to": "The Print Room", "where": "contacts.md"
        })
    );
    is_the_example(
        "knowledge-list-links-response.json",
        &list(KnowledgePart::Links, Some(1), vec![row], None),
    );
    is_the_example(
        "knowledge-list-waiting-response.json",
        &list(
            KnowledgePart::Waiting,
            Some(1),
            vec![waiting(&question(4, "root-1"))],
            None,
        ),
    );
}

#[test]
fn the_opened_things_match_their_examples() {
    let now = fact("fact:c", "Mia's birthday is 4 May", 1_800_000_000_000);
    let mut before = fact("fact:b", "Mia's birthday is 3 May", 1_799_000_000_000);
    before.expired_at = Some(Timestamp(1_800_000_000_000));
    let said = Original {
        words: "By the way, Mia turns 30 on 4 May.".into(),
        at: Timestamp(1_799_999_000_000),
    };
    let chat = FromChat {
        id: "chat-1".into(),
        title: "Birthday plans".into(),
        project: None,
    };
    let opened = opened_detail(
        &now,
        Some(&said),
        std::slice::from_ref(&before),
        Some(&chat),
        // Nothing stands in for what is current itself.
        Some(&FactId("fact:z".into())),
    );
    assert_eq!(opened["now"], Value::Null);
    assert_eq!(opened["can_change"], true);
    assert_eq!(opened["earlier"][0]["current"], false);
    is_the_example("knowledge-item-about-you-response.json", &opened);

    let said_before = Original {
        words: "I think Mia's birthday is 3 May.".into(),
        at: Timestamp(1_798_999_000_000),
    };
    let in_a_project = FromChat {
        id: "chat-2".into(),
        title: "Garden party".into(),
        project: Some("garden".into()),
    };
    let old = opened_detail(
        &before,
        Some(&said_before),
        &[],
        Some(&in_a_project),
        Some(&now.id),
    );
    assert_eq!(old["id"], "fact:b", "still the one that was asked for");
    assert_eq!(old["can_change"], false, "only the newest can be changed");
    assert_eq!(old["now"], "fact:c");
    is_the_example("knowledge-item-corrected-response.json", &old);

    let bare = opened_detail(&before, None, &[], None, None);
    for unknown in ["source", "chat", "now"] {
        assert_eq!(bare[unknown], Value::Null, "{unknown}");
    }

    let mut stopped = root("root-2", "/home/mia/Old", IndexStatus::Interrupted);
    stopped.issues = vec!["letters.pdf: this file is locked with a password".into()];
    let opened = opened_folder(&stopped, false);
    assert_eq!(opened["files_read"], Value::Null, "nobody knows how many");
    assert_eq!(opened["last_read_ms"], 1_800_000_000_000_u64);
    is_the_example("knowledge-item-folder-response.json", &opened);

    let mut other = mia();
    other.id = "person-2".into();
    other.name = "Mia I.".into();
    let (mia, same) = (mia(), mia());
    let opened = opened_person(&mia, &[&other, &same]);
    assert_eq!(
        opened["maybe_same"].as_array().unwrap().len(),
        1,
        "nobody is the same as themselves"
    );
    is_the_example("knowledge-item-person-response.json", &opened);
}

#[test]
fn a_chat_is_opened_through_its_project_while_that_is_there() {
    let now = Timestamp(1);
    let mut book = ProjectBook::default();
    book.create("garden", "Garden", now).unwrap();
    book.add_chat("garden", "chat-2", now).unwrap();
    assert_eq!(project_of_chat(&book, "chat-2").as_deref(), Some("garden"));
    assert_eq!(project_of_chat(&book, "chat-1"), None, "an ordinary chat");
    book.delete("garden", now).unwrap();
    assert_eq!(project_of_chat(&book, "chat-2"), None, "it was put away");
}

#[test]
fn something_said_opens_by_an_id_of_its_own_and_cannot_be_changed() {
    let record = EpisodeId("episode:9".into());
    let id = record_id(&record);
    assert_eq!(record_of(&id), Some(record));
    assert_eq!(record_of("fact:c"), None);
    assert_eq!(record_of("said:"), None);
    let said = Original {
        words: " We are going to Porto in June. ".into(),
        at: Timestamp(-5),
    };
    let opened = opened_record(&id, &said, None, &[]);
    assert_eq!(opened["id"], id.as_str(), "the id that was asked for");
    assert_eq!(opened["text"], "We are going to Porto in June.");
    assert_eq!(opened["saved_ms"], 0, "a phone takes no time before 1970");
    assert_eq!(opened["current"], true);
    assert_eq!(opened["can_change"], false);
    assert_eq!(opened["now"], Value::Null);
    let mut gone = fact("fact:z", "Porto in June", 5);
    gone.stopped_at = Some(Timestamp(6));
    assert_eq!(
        opened_record(&id, &said, None, &[gone])["current"],
        false,
        "what came of it was removed"
    );
}

#[test]
fn a_folder_says_how_it_stands_in_everyday_words() {
    let told = |status, auto_refresh, queued| {
        let mut root = root("r", "/home/mia/Recipes", status);
        root.auto_refresh = auto_refresh;
        let row = folder(&root, queued);
        (
            row["state"].as_str().unwrap().to_owned(),
            row["words"].as_str().unwrap().to_owned(),
            row["needs_you"].as_bool().unwrap(),
        )
    };
    let says = |state: &str, words: &str, needs: bool| (state.to_owned(), words.to_owned(), needs);
    assert_eq!(
        told(IndexStatus::Ready, true, false),
        says("read", "128 files read", false)
    );
    assert_eq!(
        told(IndexStatus::Pending, true, false),
        says("waiting", "Waiting to be read", false)
    );
    assert_eq!(
        told(IndexStatus::Pending, false, false),
        says("paused", "Paused", false)
    );
    assert_eq!(
        told(IndexStatus::Interrupted, true, false),
        says("stopped", "Reading stopped", true)
    );
    assert_eq!(
        told(IndexStatus::Cancelled, false, false),
        says("stopped", "Reading stopped", true)
    );
    assert_eq!(
        told(IndexStatus::Failed, true, false),
        says("failed", "Could not be read", true)
    );
    assert_eq!(
        told(IndexStatus::Failed, true, true),
        says("waiting", "Waiting to be read", false),
        "it was asked for again"
    );
    assert_eq!(told(IndexStatus::Scanning, true, true).0, "reading");

    let mut one = root("r", "/", IndexStatus::Ready);
    one.progress.indexed = 1;
    one.progress.reused = 0;
    let row = folder(&one, false);
    assert_eq!(row["words"], "1 file read");
    assert_eq!(row["name"], "/", "a name is never empty");
    one.progress.indexed = 0;
    assert_eq!(folder(&one, false)["words"], "Read");
}

#[test]
fn folders_are_found_by_every_word_of_their_place() {
    let roots = [
        root("1", "/home/mia/Recipes/Cakes", IndexStatus::Ready),
        root("2", "/home/mia/Letters", IndexStatus::Ready),
    ];
    let found = |query| {
        folders_matching(&roots, query)
            .into_iter()
            .map(|root| root.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(found("cakes RECIPES"), ["1"]);
    assert_eq!(found(""), ["1", "2"]);
    assert_eq!(found("tax"), Vec::<&str>::new());
}

#[test]
fn a_list_goes_on_after_the_last_row_and_says_when_that_row_is_gone() {
    let people: Vec<Person> = (0..MAX_ROWS + 5)
        .map(|n| Person {
            id: format!("person-{n}"),
            ..mia()
        })
        .collect();
    let rows: Vec<&Person> = people.iter().collect();
    let (first, next) = page_of(&rows, None, |person| person.id.as_str()).unwrap();
    assert_eq!(first.len(), MAX_ROWS);
    let (rest, end) = page_of(&rows, next.as_deref(), |person| person.id.as_str()).unwrap();
    assert_eq!(rest.len(), 5);
    assert_eq!(rest[0].id, format!("person-{MAX_ROWS}"));
    assert_eq!(end, None);
    assert!(page_of(&rows, Some("person-gone"), |person| person.id.as_str()).is_none());
}

#[test]
fn the_place_a_page_ended_comes_back_as_it_was() {
    let detail = MemoryCursor {
        created_at: Timestamp(1_800),
        id: FactId("fact:a:b".into()),
    };
    assert_eq!(detail_cursor(&after_detail(&detail)), Some(detail));
    let link = GraphCursor {
        recorded_at: 7,
        id: "relation-1-0".into(),
    };
    assert_eq!(link_cursor(&after_link(&link)), Some(link));
    for wrong in ["", "7", "7:", "x:fact:a", "/etc/passwd"] {
        assert_eq!(detail_cursor(wrong), None, "{wrong}");
        assert_eq!(link_cursor(wrong), None, "{wrong}");
    }
}

#[test]
fn every_sentence_a_yes_saves_is_shown_with_what_it_replaces() {
    let mut asked = question(4, "root-1");
    let mut second = asked.draft.relations[0].clone();
    second.statement = "Mia lives in Porto".into();
    second.replaces = Some("relation-0-0".into());
    asked.draft.relations.push(second);
    let mut earlier = links().relations.remove(0);
    earlier.id = "relation-0-0".into();
    earlier.statement = "Mia lives in Lisbon".into();
    asked.replaced_relations = vec![earlier];
    let row = waiting(&asked);
    assert_eq!(
        row["sentence"],
        "Mia works at The Print Room\nMia lives in Porto (instead of: Mia lives in Lisbon)"
    );
    assert_eq!(row["where"], "contacts.md");
    assert_eq!(
        row["wording"], "Mia Ito, The Print Room, since May.",
        "the file's own words, without the line that names it"
    );
}

#[test]
fn nothing_waits_from_a_folder_that_was_removed() {
    let roots = [root("root-1", "/home/mia/Recipes", IndexStatus::Ready)];
    let mut answered = question(1, "root-1");
    answered.state = ProposalState::Accepted;
    let mut quotes_a_removed_one = question(3, "root-1");
    quotes_a_removed_one.sources[0].reference.root_id = "root-gone".into();
    let asked = [
        answered,
        question(2, "root-gone"),
        quotes_a_removed_one,
        question(4, "root-1"),
    ];
    let ids: Vec<_> = still_waiting(&asked, &roots)
        .into_iter()
        .map(waiting_id)
        .collect();
    assert_eq!(ids, ["4"]);
}

#[test]
fn a_search_matches_its_example_and_every_result_leads_somewhere() {
    let found_at = |group, [title, place, words]: [&str; 3], at| Found {
        group,
        title: title.into(),
        place: place.into(),
        words: words.into(),
        at,
        reading: None,
    };
    let record = || FoundAt::Record(EpisodeId("episode:9".into()));
    let said = ["You said", "About you", "Mia turns 30 on 4 May."];
    let passage = PassageRef {
        root_id: "root-1".into(),
        file_id: "f".into(),
        version_id: "v".into(),
        ordinal: 0,
    };
    let garden = [
        "Garden party",
        "Projects",
        "Mia brings the cake for the birthday.",
    ];
    let items = [
        hit(
            &found_at(FoundGroup::AboutYou, said, record()),
            Some("fact:c"),
        ),
        hit(
            &found_at(
                FoundGroup::Files,
                ["cakes.md", "Recipes", "Lemon cake for Mia's birthday."],
                FoundAt::File(passage),
            ),
            None,
        ),
        hit(
            &found_at(
                FoundGroup::People,
                ["Mia Ito", "People", "mia@example.com"],
                FoundAt::Person("person-1".into()),
            ),
            None,
        ),
        hit(
            &found_at(
                FoundGroup::Projects,
                garden,
                FoundAt::Project("garden".into()),
            ),
            None,
        ),
        hit(
            &found_at(
                FoundGroup::SavedWork,
                ["Birthday card", "Saved work", "Dear Mia, happy birthday!"],
                FoundAt::SavedWork {
                    id: "artifact-1".into(),
                    updated: Timestamp(1_800_000_000_000),
                },
            ),
            None,
        ),
        hit(&found_at(FoundGroup::AboutYou, said, record()), None),
    ];
    assert_eq!(
        items[0]["open"],
        json!({"part": "about_you", "id": "fact:c"})
    );
    assert_eq!(items[1]["open"], json!({"part": "folders", "id": "root-1"}));
    assert_eq!(
        items[5]["open"],
        json!({"part": "about_you", "id": "said:episode:9"})
    );
    is_the_example(
        "knowledge-search-response.json",
        &found(
            "Mia birthday",
            &items,
            Some("Some folders are not fully read, so something may be missing."),
        ),
    );
}

#[test]
fn wording_never_takes_more_than_it_may() {
    let long = Found {
        group: FoundGroup::Files,
        title: " ".into(),
        place: "Files".into(),
        words: format!("{}…", "茶".repeat(WORDS)),
        at: FoundAt::Project("p".into()),
        reading: None,
    };
    let row = hit(&long, None);
    assert_eq!(row["words"].as_str().unwrap().chars().count(), WORDS);
    assert!(row["words"].as_str().unwrap().ends_with('…'));
    assert_eq!(row["title"], "Something", "a title is never empty");
}

#[test]
fn one_message_opens_the_detail_that_was_searched_for() {
    let mut old = fact("fact:old", "Mia has a dog called Rex", 1);
    old.expired_at = Some(Timestamp(2));
    let details = [
        fact("fact:home", "Mia lives in Porto", 3),
        fact("fact:dog", "Mia has a dog", 2),
        old,
    ];
    let best = |query| best_detail(query, &details).map(|fact| fact.id.0.as_str());
    assert_eq!(best("dog"), Some("fact:dog"), "the corrected one is not it");
    assert_eq!(best("Porto"), Some("fact:home"));
    assert_eq!(best("anything"), Some("fact:home"), "else the newest");
    assert_eq!(best_detail("dog", &details[2..]), None);
}

#[test]
fn a_note_says_what_was_not_searched_in_plain_words() {
    let ready = [root("1", "/home/mia/Recipes", IndexStatus::Ready)];
    let half = [root("1", "/home/mia/Recipes", IndexStatus::Interrupted)];
    assert_eq!(search_note(&[], &ready, true), None);
    assert_eq!(
        search_note(
            &["Keyword results only; vector search is off.".into()],
            &ready,
            true
        ),
        None,
        "how the search works is not a thing that is missing"
    );
    assert_eq!(
        search_note(&[], &half, false).unwrap(),
        "Some folders are not fully read, so something may be missing. \
         Remembering is off, so your saved details were not searched."
    );
    let failed = search_note(
        &[
            "Folders · database disk image is malformed".into(),
            "About you · memory query failed: x".into(),
            "Artifacts · y".into(),
        ],
        &ready,
        true,
    )
    .unwrap();
    assert!(!failed.contains("malformed") && !failed.contains("memory"));
    assert_eq!(failed.matches("could not be searched").count(), 3);
}

#[test]
fn a_change_answers_like_its_examples() {
    is_the_example(
        "knowledge-change-response.json",
        &changed("Saved as a new version.", Some("fact:d")),
    );
    is_the_example(
        "knowledge-change-done-response.json",
        &changed(
            "Sovra no longer uses this. The words and the chat stay on your computer.",
            None,
        ),
    );
}

#[test]
fn a_whole_list_is_counted_with_the_past_only_when_it_is_shown() {
    let overview = MemoryOverview {
        current: 14,
        history: 3,
        stopped: 2,
        ..MemoryOverview::default()
    };
    assert_eq!(detail_total(&overview, false), 14);
    assert_eq!(detail_total(&overview, true), 19);
}
