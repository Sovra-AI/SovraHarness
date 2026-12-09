use super::*;
use crate::decisions::{DecisionDraft, DecisionRecord};

fn utc() -> LocalZone {
    LocalZone::utc()
}

fn person(id: &str) -> DecisionPerson {
    DecisionPerson {
        account_id: id.into(),
        name: id.into(),
    }
}

fn sections(kind: RecordKind) -> Vec<Section> {
    kind.spec()
        .headings
        .iter()
        .map(|heading| Section {
            heading: (*heading).into(),
            text: format!("Our words under {heading}."),
            beside: String::new(),
        })
        .collect()
}

fn party() -> RecordDraft {
    RecordDraft {
        title: "Acme Couriers".into(),
        type_label: "Vendor".into(),
        sections: sections(RecordKind::Party),
        date: "2030-01-01".into(),
        ..RecordDraft::default()
    }
}

fn work(name: &str, acting_for: &[&str], other_side: &[&str]) -> RecordDraft {
    let list = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    RecordDraft {
        title: name.into(),
        type_label: "Customer".into(),
        sections: sections(RecordKind::Work),
        lists: vec![list(acting_for), list(other_side), vec![], vec![]],
        ..RecordDraft::default()
    }
}

fn saved(kind: RecordKind, id: &str, draft: RecordDraft, by: &str) -> CompanyRecord {
    CompanyRecord::create(
        kind,
        id.into(),
        draft,
        person(by),
        Timestamp(1),
        Stamp::default(),
    )
    .unwrap()
}

fn decision(accepted: bool) -> DecisionRecord {
    let record = DecisionRecord::create(
        "supplier".into(),
        DecisionDraft {
            question: "Which courier do we use?".into(),
            decision: "Acme Couriers for one year.".into(),
            criteria: "Next-day delivery.".into(),
            evidence: vec![DecisionEvidence {
                reference: "Acme contract, lines 3–9".into(),
                passage: "Delivery the next working day.".into(),
            }],
            review_on: "2030-01-01".into(),
            ends_when: "Acme stops trading.".into(),
            chat: Some(DecisionEvidence {
                reference: "Chat one / reply two".into(),
                passage: "Acme meets the criteria.".into(),
            }),
            chat_model: Some("Test model (Test)".into()),
            ..DecisionDraft::default()
        },
        person("writer"),
        Timestamp(1),
    )
    .unwrap();
    if accepted {
        record
            .accept(1, person("reviewer"), Timestamp(2), &utc())
            .unwrap()
    } else {
        record
    }
}

fn tie(record: &DecisionRecord) -> RecordLink {
    RecordLink {
        to: LinkKind::Decision,
        id: record.id.clone(),
        seen: Some(LinkSeen::of_decision(record, Timestamp(3), &utc()).unwrap()),
    }
}

fn live(record: &DecisionRecord) -> Vec<LinkLive> {
    vec![LinkLive {
        to: LinkKind::Decision,
        id: record.id.clone(),
        now: Some(LinkSeen::of_decision(record, Timestamp(4), &utc()).unwrap()),
    }]
}

fn plan(link: RecordLink) -> RecordDraft {
    RecordDraft {
        title: "If our courier stops trading".into(),
        type_label: "Recovery plan".into(),
        sections: sections(RecordKind::Plan),
        date: "2030-01-01".into(),
        links: vec![link],
        ..RecordDraft::default()
    }
}

#[test]
fn every_kind_has_a_row_and_a_distinct_storage_key() {
    for (index, spec) in KINDS.iter().enumerate() {
        assert_eq!(spec.kind.spec(), spec);
        assert!(!spec.types.is_empty() && !spec.page.is_empty() && !spec.one.is_empty());
        assert!(
            KINDS[..index]
                .iter()
                .all(|earlier| earlier.slug != spec.slug)
        );
        assert_ne!(spec.slug, SETTINGS_KEY);
    }
}

#[test]
fn an_outside_party_always_has_the_same_headings() {
    let mut draft = party();
    assert!(draft.validate(RecordKind::Party).is_ok());
    draft.sections[1].heading = "Why".into();
    assert!(draft.validate(RecordKind::Party).is_err());
    let mut short = party();
    short.sections.pop();
    assert!(short.validate(RecordKind::Party).is_err());
    // Later headings may wait; the first says what the page is about.
    let mut sparse = party();
    for section in &mut sparse.sections[1..] {
        section.text.clear();
    }
    assert!(sparse.validate(RecordKind::Party).is_ok());
    sparse.sections[0].text = " ".into();
    assert!(sparse.validate(RecordKind::Party).is_err());
    let mut untyped = party();
    untyped.type_label = "Bank".into();
    assert!(untyped.validate(RecordKind::Party).is_err());
}

#[test]
fn an_outside_party_expires_on_its_day_and_keeps_every_version() {
    let record = saved(RecordKind::Party, "acme", party(), "writer");
    let day = record_date("2030-01-01", &utc()).unwrap();
    let summary = record.summary().unwrap();
    assert_eq!(
        summary.status(Timestamp(day.0 - 1), &utc()),
        RecordStatus::Current
    );
    assert_eq!(summary.status(day, &utc()), RecordStatus::DateArrived);
    let mut no_end = party();
    no_end.date.clear();
    let edited = record
        .edit(1, no_end, person("editor"), Timestamp(2), Stamp::default())
        .unwrap();
    assert_eq!(edited.versions.len(), 2);
    assert_eq!(edited.versions[0], record.versions[0]);
    assert_eq!(
        edited.summary().unwrap().status(day, &utc()),
        RecordStatus::Current
    );
    assert!(
        record
            .edit(2, party(), person("editor"), Timestamp(2), Stamp::default())
            .is_err(),
        "a stale page cannot overwrite a newer one"
    );
    let mut bad = party();
    bad.date = "2030-02-30".into();
    assert!(bad.validate(RecordKind::Party).is_err());
    let closed = edited
        .close(2, "Contract ended.".into(), person("editor"), Timestamp(3))
        .unwrap();
    assert_eq!(
        closed.summary().unwrap().status(Timestamp(4), &utc()),
        RecordStatus::Closed
    );
    assert_eq!(closed.versions.len(), 2);
    assert!(
        closed
            .close(3, "Again.".into(), person("editor"), Timestamp(4))
            .is_err()
    );
    assert!(
        edited
            .close(
                2,
                "No.".into(),
                person(crate::auth::GUEST_ACCOUNT_ID),
                Timestamp(3)
            )
            .is_err(),
        "a guest visit cannot end a company record"
    );
}

#[test]
fn a_piece_of_work_opens_only_for_the_people_on_it() {
    let record = saved(
        RecordKind::Work,
        "acme-sale",
        work("Acme sale", &["Acme"], &["Bolt"]),
        "writer",
    );
    assert!(record.can_open(&person("writer")).is_ok());
    assert!(record.can_open(&person("stranger")).is_err());
    assert!(
        record
            .edit(
                1,
                work("Acme sale", &["Acme"], &[]),
                person("stranger"),
                Timestamp(2),
                Stamp::default()
            )
            .is_err()
    );
    assert!(
        record
            .close(1, "Done.".into(), person("stranger"), Timestamp(2))
            .is_err()
    );
    // The writer may add someone, and cannot drop themselves by leaving their name out.
    let mut shared = work("Acme sale", &["Acme"], &["Bolt"]);
    shared.members = vec![person("colleague")];
    let shared = record
        .edit(1, shared, person("writer"), Timestamp(2), Stamp::default())
        .unwrap();
    assert!(shared.can_open(&person("writer")).is_ok());
    assert!(shared.can_open(&person("colleague")).is_ok());
    let hidden = shared.summary().unwrap().seen_by(&person("stranger"));
    assert!(hidden.hidden);
    assert!(!hidden.title.contains("Acme"));
    assert!(hidden.lists.is_empty() && hidden.members.is_empty());
    assert_eq!(hidden.owner, "writer");
    let seen = shared.summary().unwrap().seen_by(&person("colleague"));
    assert!(!seen.hidden);
    assert_eq!(seen.title, "Acme sale");
    assert!(
        CompanyRecord::create(
            RecordKind::Work,
            "guest-work".into(),
            work("Guest work", &["Acme"], &[]),
            person(crate::auth::GUEST_ACCOUNT_ID),
            Timestamp(1),
            Stamp::default()
        )
        .is_err(),
        "a guest visit is not a person a wall can name"
    );
    assert!(
        work("Nobody", &[], &["Bolt"])
            .validate(RecordKind::Work)
            .is_err()
    );
    let mut apart = party();
    apart.members = vec![person("writer")];
    assert!(apart.validate(RecordKind::Party).is_err());
}

#[test]
fn the_check_says_when_the_company_already_holds_the_other_side() {
    let acme = saved(
        RecordKind::Work,
        "acme-sale",
        work("Acme sale", &["Acme, Ltd."], &["Bolt"]),
        "writer",
    )
    .summary()
    .unwrap();
    let existing = [acme.clone()];
    // Acting for the party we are already against, and against the one we act for.
    let against = check_new_work(
        &work("Bolt purchase", &["BOLT"], &["acme ltd"]),
        None,
        &existing,
        &person("writer"),
    );
    assert_eq!(against.len(), 2);
    assert!(against.iter().all(|f| f.clash == Clash::OtherSide));
    assert!(
        against
            .iter()
            .all(|f| f.work.as_deref() == Some("acme-sale"))
    );
    assert!(against[0].words.contains("“Acme sale”"));
    // Someone outside the wall learns that there is a clash and whom to ask, no more.
    let outsider = check_new_work(
        &work("Bolt purchase", &["Bolt"], &[]),
        None,
        &existing,
        &person("stranger"),
    );
    assert_eq!(outsider.len(), 1);
    assert_eq!(outsider[0].work, None);
    assert!(!outsider[0].words.contains("Acme"));
    assert!(outsider[0].words.contains("ask writer"));
    // Unrelated names, the record being edited and closed work raise nothing.
    for (draft, skip) in [
        (work("Other", &["Cedar"], &["Dune"]), None),
        (
            work("Acme sale", &["Bolt"], &["Acme Ltd"]),
            Some("acme-sale"),
        ),
    ] {
        assert_eq!(
            check_new_work(&draft, skip, &existing, &person("writer")),
            []
        );
    }
    let mut closed = acme;
    closed.closed = true;
    assert_eq!(
        check_new_work(
            &work("Bolt purchase", &["Bolt"], &[]),
            None,
            &[closed],
            &person("writer")
        ),
        []
    );
    // "Acme Limited" is a different name as written.
    assert_eq!(
        check_new_work(
            &work("Bolt purchase", &[], &["Acme Limited"]),
            None,
            &existing,
            &person("writer")
        ),
        []
    );
}

#[test]
fn the_check_finds_a_promise_that_names_a_party_and_a_person_in_two_places() {
    let mut exclusive = work("Acme supply", &["Acme"], &[]);
    exclusive.lists[PEOPLE] = vec!["Dana Reed".into(), "Sam Fox".into()];
    exclusive.lists[PROMISES] = vec!["We will not supply Bolt until 2027.".into()];
    let existing = [saved(RecordKind::Work, "supply", exclusive, "writer")
        .summary()
        .unwrap()];
    let mut new = work("Bolt supply", &["Bolt"], &["Sam Fox"]);
    new.lists[PEOPLE] = vec!["dana reed".into()];
    new.lists[PROMISES] = vec!["Acme gets no discount from us.".into()];
    let findings = check_new_work(&new, None, &existing, &person("writer"));
    let of = |clash| findings.iter().filter(|f| f.clash == clash).count();
    assert_eq!(of(Clash::OtherSide), 0);
    // Their promise names Bolt; ours names Acme.
    assert_eq!(of(Clash::Promise), 2);
    // Dana is on both; Sam is a party here and on the people list there.
    assert_eq!(of(Clash::Person), 2);
    assert!(
        findings
            .iter()
            .any(|f| f.words.contains("We will not supply Bolt until 2027."))
    );
    // A promise's wording stays inside the wall.
    let outside = check_new_work(&new, None, &existing, &person("stranger"));
    assert!(
        outside
            .iter()
            .all(|f| !f.words.contains("will not supply") && !f.words.contains("Acme supply"))
    );
    // "Bolton" does not name "Bolt": whole words only.
    let mut bolton = work("Bolton", &["Bolton"], &[]);
    bolton.lists[PROMISES] = vec![];
    assert_eq!(
        check_new_work(&bolton, None, &existing, &person("writer")),
        []
    );
    let note = CheckNote::of(&findings, 1, Timestamp(5));
    assert_eq!(note.findings.len(), findings.len());
    assert!(note.sentence().contains("1 other open piece of work"));
    assert!(note.sentence().contains("chose to go ahead"));
    assert!(
        CheckNote::of(&[], 3, Timestamp(5))
            .sentence()
            .contains("No clash was found")
    );
}

#[test]
fn a_plan_needs_a_second_person_and_another_look_when_its_decision_moves() {
    let decided = decision(true);
    assert!(
        plan(RecordLink {
            to: LinkKind::Decision,
            id: "supplier".into(),
            seen: None
        })
        .validate(RecordKind::Plan)
        .is_ok()
    );
    assert!(
        CompanyRecord::create(
            RecordKind::Plan,
            "plan".into(),
            plan(RecordLink {
                to: LinkKind::Decision,
                id: "supplier".into(),
                seen: None
            }),
            person("writer"),
            Timestamp(3),
            Stamp::default()
        )
        .is_err(),
        "a tie the runtime could not read is not saved"
    );
    let mut untied = plan(tie(&decided));
    untied.links.clear();
    assert!(untied.validate(RecordKind::Plan).is_err());
    let record = saved(RecordKind::Plan, "plan", plan(tie(&decided)), "planner");
    let summary = record.summary().unwrap();
    assert_eq!(
        summary.status(Timestamp(4), &utc()),
        RecordStatus::NeedsAcceptance
    );
    let now = live(&decided);
    assert!(
        record
            .accept(1, person("planner"), Timestamp(4), &utc(), &now)
            .is_err()
    );
    assert!(
        record
            .accept(
                1,
                person(crate::auth::GUEST_ACCOUNT_ID),
                Timestamp(4),
                &utc(),
                &now
            )
            .is_err()
    );
    let accepted = record
        .accept(1, person("reviewer"), Timestamp(4), &utc(), &now)
        .unwrap();
    assert_eq!(
        accepted.summary().unwrap().status(Timestamp(5), &utc()),
        RecordStatus::Current
    );
    let link = &accepted.versions[0].draft.links[0];
    assert_eq!(links::standing(link, &now), LinkStanding::Same);
    // The decision gets a new version: the plan is told, and cannot be accepted as it is.
    let revised = decided
        .edit(
            decided.revision,
            decided.versions[0].draft.clone(),
            person("writer"),
            Timestamp(6),
        )
        .unwrap();
    assert_eq!(
        links::standing(link, &live(&revised)),
        LinkStanding::NotLive
    );
    let reaccepted = revised
        .accept(revised.revision, person("reviewer"), Timestamp(7), &utc())
        .unwrap();
    assert_eq!(
        links::standing(link, &live(&reaccepted)),
        LinkStanding::Changed
    );
    assert!(links::needs_another_look(
        &accepted.versions[0].draft,
        &live(&reaccepted)
    ));
    assert!(
        record
            .accept(
                1,
                person("reviewer"),
                Timestamp(8),
                &utc(),
                &live(&reaccepted)
            )
            .is_err()
    );
    assert_eq!(links::standing(link, &[]), LinkStanding::Missing);
    let mut shorter = live(&decided);
    if let Some(seen) = &mut shorter[0].now {
        seen.versions = 0;
    }
    assert_eq!(links::standing(link, &shorter), LinkStanding::HistoryLost);
    // A new version of the plan starts again as a draft.
    let edited = accepted
        .edit(
            2,
            plan(tie(&reaccepted)),
            person("planner"),
            Timestamp(9),
            Stamp::default(),
        )
        .unwrap();
    assert_eq!(
        edited.summary().unwrap().status(Timestamp(10), &utc()),
        RecordStatus::NeedsAcceptance
    );
    assert!(edited.versions[0].accepted.is_some());
    assert!(
        saved(RecordKind::Party, "acme", party(), "writer")
            .accept(1, person("reviewer"), Timestamp(2), &utc(), &[])
            .is_err(),
        "a living page needs no acceptance"
    );
}

#[test]
fn a_pack_shows_the_computer_the_model_the_documents_and_who_accepted() {
    let decided = decision(true);
    let draft = RecordDraft {
        title: "Courier choice".into(),
        type_label: "Insurer".into(),
        sections: RecordSettings::default()
            .headings()
            .into_iter()
            .map(|heading| Section {
                heading,
                text: "What we wrote.".into(),
                beside: "ما كتبناه".into(),
            })
            .collect(),
        links: vec![tie(&decided)],
        passages: vec![DecisionEvidence {
            reference: "File: contract.md, lines 3–9, read on 14 November 2026".into(),
            passage: "Delivery the next working day.".into(),
        }],
        ..RecordDraft::default()
    };
    assert!(
        CompanyRecord::create(
            RecordKind::Pack,
            "pack".into(),
            draft.clone(),
            person("writer"),
            Timestamp(3),
            Stamp::default()
        )
        .is_err(),
        "a pack names the computer it was made on"
    );
    let mut empty = draft.clone();
    empty.links.clear();
    empty.passages.clear();
    assert!(empty.validate(RecordKind::Pack).is_err());
    let stamp = Stamp {
        languages: Languages {
            record: "English".into(),
            second: "Arabic".into(),
        },
        computer: "Front office Mac".into(),
        check: None,
    };
    let pack = CompanyRecord::create(
        RecordKind::Pack,
        "pack".into(),
        draft,
        person("writer"),
        Timestamp(3),
        stamp,
    )
    .unwrap();
    let text = pack.text(Timestamp(4), &utc(), &live(&decided));
    for expected in [
        "Pack: Courier choice",
        "Computer: Front office Mac",
        "Language of record: English. Arabic sits beside it and is not the record.",
        "[Arabic — beside the record, not the record]",
        "Decision: Which courier do we use?",
        "Accepted by reviewer",
        "Document cited: Acme contract, lines 3–9",
        "Model that wrote it: Test model (Test).",
        "Unchanged since this was saved. Its history is still kept.",
        "Document: File: contract.md, lines 3–9",
        "Wording relied on: Delivery the next working day.",
        "Versions kept: 1. None has been deleted.",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    let row = pack.row().unwrap();
    assert_eq!((row.kind.as_str(), row.revision), ("pack", 1));
    assert_eq!(from_json::<CompanyRecord>(&row.record_json).unwrap(), pack);
    assert_eq!(
        from_json::<RecordSummary>(&row.summary_json).unwrap(),
        pack.summary().unwrap()
    );
    assert!(from_json::<CompanyRecord>("{").is_err());
}

#[test]
fn the_company_chooses_its_language_of_record_and_pack_headings() {
    let none = RecordSettings::default();
    assert_eq!(none.languages().sentence(), "");
    assert_eq!(none.headings().len(), DEFAULT_PACK_HEADINGS.len());
    let wanted = RecordSettings {
        language: " English ".into(),
        second_language: "Arabic".into(),
        computer: "Front office Mac".into(),
        pack_headings: vec![
            " What was asked ".into(),
            String::new(),
            "Our answer".into(),
        ],
        ..RecordSettings::default()
    };
    let saved = none
        .save(0, wanted.clone(), person("writer"), Timestamp(1))
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.language, "English");
    assert_eq!(saved.headings(), ["What was asked", "Our answer"]);
    assert_eq!(saved.saved_by, Some(person("writer")));
    assert!(
        none.save(1, wanted.clone(), person("writer"), Timestamp(1))
            .is_err()
    );
    assert!(
        none.save(
            0,
            wanted,
            person(crate::auth::GUEST_ACCOUNT_ID),
            Timestamp(1)
        )
        .is_err()
    );
    for bad in [
        RecordSettings {
            second_language: "Arabic".into(),
            ..RecordSettings::default()
        },
        RecordSettings {
            language: "English".into(),
            second_language: "english".into(),
            ..RecordSettings::default()
        },
        RecordSettings {
            pack_headings: vec!["Same".into(), "same".into()],
            ..RecordSettings::default()
        },
    ] {
        assert!(none.save(0, bad, person("writer"), Timestamp(1)).is_err());
    }
    let row = saved.row().unwrap();
    assert_eq!(
        (row.kind.as_str(), row.id.as_str()),
        (SETTINGS_KEY, SETTINGS_KEY)
    );
    assert_eq!(
        from_json::<RecordSettings>(&row.record_json).unwrap(),
        saved
    );
}

#[test]
fn the_book_folds_lists_open_records_and_errors() {
    let mut book = RecordBook::default();
    let record = saved(RecordKind::Party, "acme", party(), "writer");
    book.apply(&RecordEvent::Listed {
        kind: RecordKind::Party,
        records: vec![record.summary().unwrap()],
        offset: 0,
        more: false,
    });
    assert_eq!(book.kind, Some(RecordKind::Party));
    let mut renamed = party();
    renamed.title = "Acme Couriers Ltd".into();
    let edited = record
        .edit(1, renamed, person("editor"), Timestamp(2), Stamp::default())
        .unwrap();
    book.apply(&RecordEvent::Saved {
        record: Box::new(edited.clone()),
        live: vec![],
    });
    assert_eq!(book.records[0].title, "Acme Couriers Ltd");
    assert_eq!(book.open.as_deref(), Some(&edited));
    book.apply(&RecordEvent::Error("Disk full".into()));
    assert_eq!(book.error.as_deref(), Some("Disk full"));
    assert_eq!(
        book.open.as_deref(),
        Some(&edited),
        "an error keeps the page"
    );
    book.apply(&RecordEvent::Prepared(Box::new(Prepared {
        kind: RecordKind::Pack,
        settings: RecordSettings {
            computer: "Front office Mac".into(),
            ..RecordSettings::default()
        },
        choices: vec![],
        people: vec![],
    })));
    assert_eq!(book.error, None);
    assert_eq!(
        book.settings.as_deref().map(|s| s.computer.as_str()),
        Some("Front office Mac")
    );
}

#[test]
fn every_record_page_has_a_working_shortcut_and_skills_card() {
    use crate::skills::{SkillAction, SkillCatalog, SkillKind, builtin_skills};
    let catalog = SkillCatalog::new(builtin_skills()).unwrap();
    for (shortcut, page) in [
        ("/outside-parties", RecordPage::Kind(RecordKind::Party)),
        ("/pieces-of-work", RecordPage::Kind(RecordKind::Work)),
        ("/check-new-work", RecordPage::Kind(RecordKind::Work)),
        ("/packs", RecordPage::Kind(RecordKind::Pack)),
        ("/plans", RecordPage::Kind(RecordKind::Plan)),
        ("/record-language", RecordPage::Settings),
    ] {
        let invocation = catalog.resolve(shortcut).unwrap().unwrap();
        assert_eq!(
            invocation.skill.kind,
            SkillKind::Action(SkillAction::Records(page)),
            "{shortcut} opens its page"
        );
        let card = invocation.skill.friendly_card_copy();
        assert!(!card.friendly_title.contains('/'), "{shortcut}: {card:?}");
        assert!(card.sample_draft.starts_with('/'), "{shortcut}: {card:?}");
    }
    // Every kind and the settings page can be reached from Skills.
    for spec in KINDS {
        assert!(catalog.skills().iter().any(|skill| skill.kind
            == SkillKind::Action(SkillAction::Records(RecordPage::Kind(spec.kind)))));
    }
}
