use sovra_core::decisions::DecisionPerson;
use sovra_core::records::{
    CompanyRecord, RECORD_PAGE_SIZE, RecordDraft, RecordKind, RecordSettings, RecordSummary,
    SETTINGS_KEY, Section, Stamp, from_json,
};
use sovra_core::{MemoryStore, Timestamp};

fn person(id: &str) -> DecisionPerson {
    DecisionPerson {
        account_id: id.into(),
        name: id.into(),
    }
}

fn draft(kind: RecordKind, title: &str) -> RecordDraft {
    let spec = kind.spec();
    RecordDraft {
        title: title.into(),
        type_label: spec.types[0].into(),
        sections: spec
            .headings
            .iter()
            .map(|heading| Section {
                heading: (*heading).into(),
                text: "Written by the company.".into(),
                beside: String::new(),
            })
            .collect(),
        lists: spec
            .lists
            .iter()
            .enumerate()
            .map(|(index, _)| {
                if index == 0 {
                    vec!["Acme".into()]
                } else {
                    vec![]
                }
            })
            .collect(),
        ..RecordDraft::default()
    }
}

fn record(kind: RecordKind, id: &str, title: &str) -> CompanyRecord {
    CompanyRecord::create(
        kind,
        id.into(),
        draft(kind, title),
        person("writer"),
        Timestamp(1),
        Stamp::default(),
    )
    .expect("record test operation succeeds")
}

async fn titles(store: &dyn MemoryStore, kind: RecordKind, offset: usize) -> Vec<String> {
    store
        .list_records(kind.spec().slug, offset, RECORD_PAGE_SIZE + 1)
        .await
        .expect("record test operation succeeds")
        .iter()
        .map(|json| {
            from_json::<RecordSummary>(json)
                .expect("record test operation succeeds")
                .title
        })
        .collect()
}

#[tokio::test]
async fn records_round_trip_by_kind_keep_history_and_refuse_stale_writes() {
    let store = super::open_store().await;
    let party = RecordKind::Party.spec().slug;
    assert_eq!(
        store
            .record(party, "one")
            .await
            .expect("record test operation succeeds"),
        None
    );
    assert_eq!(
        titles(&store, RecordKind::Party, 0).await,
        Vec::<String>::new()
    );
    let original = record(RecordKind::Party, "one", "Zed Couriers");
    let row = original.row().expect("record test operation succeeds");
    store
        .save_record(&row, 0)
        .await
        .expect("record test operation succeeds");
    assert!(
        store.save_record(&row, 0).await.is_err(),
        "a second first save must not replace the record"
    );
    // The same ID under another kind is another record.
    let work = record(RecordKind::Work, "one", "Acme sale");
    store
        .save_record(&work.row().expect("record test operation succeeds"), 0)
        .await
        .expect("record test operation succeeds");
    let edited = original
        .edit(
            1,
            draft(RecordKind::Party, "Acme Couriers"),
            person("editor"),
            Timestamp(2),
            Stamp::default(),
        )
        .expect("record test operation succeeds");
    store
        .save_record(&edited.row().expect("record test operation succeeds"), 1)
        .await
        .expect("record test operation succeeds");
    let stale = original
        .close(1, "Too late.".into(), person("writer"), Timestamp(3))
        .expect("record test operation succeeds");
    assert!(
        store
            .save_record(&stale.row().expect("record test operation succeeds"), 1)
            .await
            .is_err()
    );
    let mut skipped = edited.row().expect("record test operation succeeds");
    skipped.revision = 9;
    assert!(store.save_record(&skipped, 2).await.is_err());
    let read = store
        .record(party, "one")
        .await
        .expect("record test operation succeeds")
        .expect("record test operation succeeds");
    assert_eq!(
        from_json::<CompanyRecord>(&read).expect("record test operation succeeds"),
        edited
    );
    assert_eq!(edited.versions[0], original.versions[0]);
    store
        .save_record(
            &record(RecordKind::Party, "two", "Bolt Tools")
                .row()
                .expect("record test operation succeeds"),
            0,
        )
        .await
        .expect("record test operation succeeds");
    // Read in name order, one kind at a time.
    assert_eq!(
        titles(&store, RecordKind::Party, 0).await,
        ["Acme Couriers", "Bolt Tools"]
    );
    assert_eq!(titles(&store, RecordKind::Party, 1).await, ["Bolt Tools"]);
    assert_eq!(titles(&store, RecordKind::Work, 0).await, ["Acme sale"]);
    assert_eq!(
        titles(&store, RecordKind::Plan, 0).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn record_settings_are_one_revision_checked_row() {
    let store = super::open_store().await;
    assert_eq!(
        store
            .record(SETTINGS_KEY, SETTINGS_KEY)
            .await
            .expect("record test operation succeeds"),
        None
    );
    let first = RecordSettings::default()
        .save(
            0,
            RecordSettings {
                language: "English".into(),
                computer: "Front office Mac".into(),
                ..RecordSettings::default()
            },
            person("writer"),
            Timestamp(1),
        )
        .expect("record test operation succeeds");
    store
        .save_record(&first.row().expect("record test operation succeeds"), 0)
        .await
        .expect("record test operation succeeds");
    let second = first
        .save(
            1,
            RecordSettings {
                language: "English".into(),
                second_language: "Arabic".into(),
                computer: "Front office Mac".into(),
                ..RecordSettings::default()
            },
            person("writer"),
            Timestamp(2),
        )
        .expect("record test operation succeeds");
    store
        .save_record(&second.row().expect("record test operation succeeds"), 1)
        .await
        .expect("record test operation succeeds");
    assert!(
        store
            .save_record(&second.row().expect("record test operation succeeds"), 1)
            .await
            .is_err()
    );
    let read = store
        .record(SETTINGS_KEY, SETTINGS_KEY)
        .await
        .expect("record test operation succeeds")
        .expect("record test operation succeeds");
    assert_eq!(
        from_json::<RecordSettings>(&read).expect("record test operation succeeds"),
        second
    );
    // Settings never appear in a list of records.
    for kind in sovra_core::records::KINDS {
        assert_eq!(titles(&store, kind.kind, 0).await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn record_lists_are_bounded_with_a_look_ahead_row() {
    let store = super::open_store().await;
    for index in 0..103 {
        store
            .save_record(
                &record(
                    RecordKind::Party,
                    &format!("party-{index:03}"),
                    &format!("Supplier {index:03}"),
                )
                .row()
                .expect("record test operation succeeds"),
                0,
            )
            .await
            .expect("record test operation succeeds");
    }
    let first = titles(&store, RecordKind::Party, 0).await;
    assert_eq!(first.len(), RECORD_PAGE_SIZE + 1);
    assert_eq!(first[0], "Supplier 000");
    let last = titles(&store, RecordKind::Party, RECORD_PAGE_SIZE).await;
    assert_eq!(last.len(), 3);
    assert_eq!(last[0], "Supplier 100");
}
