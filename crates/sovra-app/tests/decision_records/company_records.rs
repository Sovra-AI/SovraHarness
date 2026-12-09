//! The other company records through the same real Client, accounts and disk:
//! the wall around a piece of work, the check before new work starts, a plan tied
//! to live records, and a pack that shows the working.

use super::Driver;
use sovra_core::decisions::{DecisionCommand, DecisionDraft, DecisionEvent, DecisionEvidence};
use sovra_core::records::{
    CompanyRecord, LinkKind, LinkLive, LinkStanding, RecordCommand, RecordDraft, RecordEvent,
    RecordKind, RecordLink, RecordSettings, Section, links,
};
use sovra_core::{AuthCommand, AuthEvent, Command, Event, LocalZone};
use std::time::{SystemTime, UNIX_EPOCH};

fn records(driver: &Driver, command: RecordCommand) -> RecordEvent {
    driver.send(Command::Records(command));
    match driver.wait(|event| matches!(event, Event::Records(_))) {
        Event::Records(event) => event,
        _ => unreachable!(),
    }
}

fn saved(event: RecordEvent) -> (CompanyRecord, Vec<LinkLive>) {
    match event {
        RecordEvent::Saved { record, live } => (*record, live),
        other => panic!("expected committed save: {other:?}"),
    }
}

fn refused(event: &RecordEvent) -> bool {
    matches!(event, RecordEvent::Error(_))
}

fn switch(driver: &Driver, account: &str) {
    driver.send(Command::Auth(AuthCommand::ContinueLocalProfile {
        account_id: account.into(),
    }));
    driver.wait(|event| {
        matches!(event, Event::Auth(AuthEvent::SignedIn { session, .. }) if session.account_id == account)
    });
}

fn sections(headings: &[String]) -> Vec<Section> {
    headings
        .iter()
        .map(|heading| Section {
            heading: heading.clone(),
            text: "Written by the company.".into(),
            beside: String::new(),
        })
        .collect()
}

fn draft(kind: RecordKind, title: &str) -> RecordDraft {
    let spec = kind.spec();
    let headings: Vec<String> = spec
        .headings
        .iter()
        .map(|heading| (*heading).into())
        .collect();
    RecordDraft {
        title: title.into(),
        type_label: spec.types[0].into(),
        sections: sections(&headings),
        date: if spec.date.is_some() {
            "2099-01-01".into()
        } else {
            String::new()
        },
        ..RecordDraft::default()
    }
}

fn work(title: &str, acting_for: &[&str], other_side: &[&str]) -> RecordDraft {
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    RecordDraft {
        lists: vec![names(acting_for), names(other_side), vec![], vec![]],
        ..draft(RecordKind::Work, title)
    }
}

fn tie(to: LinkKind, id: &str) -> RecordLink {
    RecordLink {
        to,
        id: id.into(),
        seen: None,
    }
}

fn save(kind: RecordKind, id: Option<&str>, expected: u64, draft: &RecordDraft) -> RecordCommand {
    RecordCommand::Save {
        kind,
        id: id.map(str::to_owned),
        expected_revision: expected,
        draft: Box::new(draft.clone()),
        acknowledged: false,
    }
}

#[test]
fn company_records_keep_walls_check_new_work_and_stay_tied_across_a_restart() {
    let path = std::env::temp_dir().join(format!(
        "sovra-records-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("record test operation succeeds")
            .as_nanos()
    ));
    let driver = Driver::start(&path);
    assert!(refused(&records(
        &driver,
        RecordCommand::Load {
            kind: RecordKind::Party,
            offset: 0
        }
    )));
    let writer = driver.create_account("Records test writer");

    // The company's own choices are stamped into every record saved after them.
    let chosen = RecordSettings {
        language: "English".into(),
        second_language: "Arabic".into(),
        computer: "Front office Mac".into(),
        ..RecordSettings::default()
    };
    let settings = match records(
        &driver,
        RecordCommand::SaveSettings {
            expected_revision: 0,
            settings: Box::new(chosen.clone()),
        },
    ) {
        RecordEvent::Settings(settings) => *settings,
        other => panic!("settings are saved: {other:?}"),
    };
    assert_eq!(settings.revision, 1);
    let party_draft = draft(RecordKind::Party, "Acme Couriers");
    let (party, _) = saved(records(
        &driver,
        save(RecordKind::Party, None, 0, &party_draft),
    ));
    assert_eq!(party.versions[0].saved_by.account_id, writer);
    assert_eq!(party.versions[0].languages.record, "English");
    assert_eq!(party.versions[0].languages.second, "Arabic");

    let decision = match driver.decision(DecisionCommand::Save {
        id: None,
        expected_revision: 0,
        draft: Box::new(DecisionDraft {
            question: "Which courier do we use?".into(),
            decision: "Acme Couriers for one year.".into(),
            criteria: "Next-day delivery.".into(),
            review_on: "2099-01-01".into(),
            ends_when: "Acme stops trading.".into(),
            evidence: vec![DecisionEvidence {
                reference: "Acme contract, lines 3–9".into(),
                passage: "Delivery the next working day.".into(),
            }],
            ..DecisionDraft::default()
        }),
    }) {
        DecisionEvent::Saved(record) => *record,
        other => panic!("decision is saved: {other:?}"),
    };

    // A plan is tied to the decision and the outside party as they stand now.
    let plan_draft = RecordDraft {
        links: vec![
            tie(LinkKind::Decision, &decision.id),
            tie(LinkKind::Party, &party.id),
        ],
        ..draft(RecordKind::Plan, "If our courier stops trading")
    };
    let (plan, _) = saved(records(
        &driver,
        save(RecordKind::Plan, None, 0, &plan_draft),
    ));
    assert!(
        plan.versions[0]
            .draft
            .links
            .iter()
            .all(|link| link.seen.is_some())
    );
    let accept = |expected| RecordCommand::Accept {
        kind: RecordKind::Plan,
        id: plan.id.clone(),
        expected_revision: expected,
    };
    assert!(
        refused(&records(&driver, accept(1))),
        "its writer cannot accept it"
    );
    let reviewer = driver.create_account("Records test reviewer");
    assert!(
        refused(&records(&driver, accept(1))),
        "a plan tied to an unaccepted decision is not accepted"
    );
    assert!(matches!(
        driver.decision(DecisionCommand::Accept {
            id: decision.id.clone(),
            expected_revision: 1
        }),
        DecisionEvent::Saved(_)
    ));
    assert!(
        refused(&records(&driver, accept(1))),
        "the decision changed after the plan was saved"
    );
    switch(&driver, &writer);
    let (resaved, _) = saved(records(
        &driver,
        save(RecordKind::Plan, Some(&plan.id), 1, &plan_draft),
    ));
    switch(&driver, &reviewer);
    let (accepted, live) = saved(records(&driver, accept(resaved.revision)));
    let current = accepted.current().expect("record test operation succeeds");
    assert_eq!(
        current
            .accepted
            .as_ref()
            .expect("record test operation succeeds")
            .by
            .account_id,
        reviewer
    );
    assert!(!links::needs_another_look(&current.draft, &live));
    assert_eq!(accepted.versions[0], plan.versions[0]);

    // The outside party's page is edited: the plan is told the next time it opens.
    let (edited_party, _) = saved(records(
        &driver,
        save(RecordKind::Party, Some(&party.id), 1, &party_draft),
    ));
    match records(
        &driver,
        RecordCommand::Open {
            kind: RecordKind::Plan,
            id: plan.id.clone(),
        },
    ) {
        RecordEvent::Opened { record, live } => {
            let draft = &record
                .current()
                .expect("record test operation succeeds")
                .draft;
            assert_eq!(links::standing(&draft.links[0], &live), LinkStanding::Same);
            assert_eq!(
                links::standing(&draft.links[1], &live),
                LinkStanding::Changed
            );
        }
        other => panic!("the plan opens: {other:?}"),
    }

    // A piece of work is open only to the people on it.
    let ours = work("Acme supply", &["Acme"], &["Bolt"]);
    let (walled, _) = saved(records(&driver, save(RecordKind::Work, None, 0, &ours)));
    let walled_version = walled.current().expect("record test operation succeeds");
    assert_eq!(walled_version.draft.members.len(), 1);
    assert_eq!(walled_version.draft.members[0].account_id, reviewer);
    let first_check = walled_version
        .check
        .as_ref()
        .expect("every piece of work is checked before it is saved");
    assert_eq!((first_check.works, first_check.findings.len()), (0, 0));
    switch(&driver, &writer);
    match records(
        &driver,
        RecordCommand::Load {
            kind: RecordKind::Work,
            offset: 0,
        },
    ) {
        RecordEvent::Listed { records, .. } => {
            assert_eq!(records.len(), 1);
            assert!(records[0].hidden);
            assert!(!records[0].title.contains("Acme"));
            assert_eq!(records[0].lists, Vec::<Vec<String>>::new());
        }
        other => panic!("work is listed: {other:?}"),
    }
    assert!(refused(&records(
        &driver,
        RecordCommand::Open {
            kind: RecordKind::Work,
            id: walled.id.clone()
        }
    )));
    assert!(refused(&records(
        &driver,
        save(RecordKind::Work, Some(&walled.id), 1, &ours)
    )));

    // New work for the other side is held until the person has read the clash.
    let theirs = work("Bolt purchase", &["Bolt"], &[]);
    match records(&driver, save(RecordKind::Work, None, 0, &theirs)) {
        RecordEvent::Checked {
            findings,
            works: 1,
            held: true,
        } => {
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].work, None);
            assert!(!findings[0].words.contains("Acme supply"));
            assert!(findings[0].words.contains("Records test reviewer"));
        }
        other => panic!("the save is held for the clash: {other:?}"),
    }
    match records(
        &driver,
        RecordCommand::Check {
            id: None,
            draft: Box::new(theirs.clone()),
        },
    ) {
        RecordEvent::Checked {
            findings,
            held: false,
            ..
        } => assert_eq!(findings.len(), 1),
        other => panic!("the check answers without saving: {other:?}"),
    }
    match records(
        &driver,
        RecordCommand::Load {
            kind: RecordKind::Work,
            offset: 0,
        },
    ) {
        RecordEvent::Listed { records, .. } => assert_eq!(records.len(), 1, "nothing was saved"),
        other => panic!("work is listed: {other:?}"),
    }
    let (started, _) = saved(records(
        &driver,
        RecordCommand::Save {
            kind: RecordKind::Work,
            id: None,
            expected_revision: 0,
            draft: Box::new(theirs),
            acknowledged: true,
        },
    ));
    let kept = started
        .current()
        .expect("record test operation succeeds")
        .check
        .as_ref()
        .expect("the record keeps what the check said");
    assert_eq!((kept.works, kept.findings.len()), (1, 1));

    // A pack shows the computer, the documents and who accepted the answer.
    let pack_draft = RecordDraft {
        title: "Courier choice".into(),
        type_label: "Insurer".into(),
        sections: sections(&settings.headings()),
        links: vec![tie(LinkKind::Decision, &decision.id)],
        passages: vec![DecisionEvidence {
            reference: "File: contract.md, lines 3–9. Read on 14 November 2026.".into(),
            passage: "Delivery the next working day.".into(),
        }],
        ..RecordDraft::default()
    };
    let (pack, live) = saved(records(
        &driver,
        save(RecordKind::Pack, None, 0, &pack_draft),
    ));
    let made = pack.current().expect("record test operation succeeds");
    assert_eq!(made.computer, "Front office Mac");
    let text = pack.text(made.saved_at, &LocalZone::utc(), &live);
    for expected in [
        "Computer: Front office Mac",
        "Language of record: English. Arabic sits beside it and is not the record.",
        "Accepted by Records test reviewer",
        "Document cited: Acme contract, lines 3–9",
        "Written by a person. No AI reply is attached.",
        "Wording relied on: Delivery the next working day.",
        "Unchanged since this was saved. Its history is still kept.",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    // The company changes its pack headings: a form opened before that is refused.
    assert!(matches!(
        records(
            &driver,
            RecordCommand::SaveSettings {
                expected_revision: 1,
                settings: Box::new(RecordSettings {
                    pack_headings: vec!["What we answered".into()],
                    ..chosen
                }),
            },
        ),
        RecordEvent::Settings(_)
    ));
    assert!(refused(&records(
        &driver,
        save(RecordKind::Pack, Some(&pack.id), 1, &pack_draft)
    )));
    drop(driver);

    let driver = Driver::start(&path);
    driver.send(Command::Auth(AuthCommand::Load));
    driver.wait(|event| matches!(event, Event::Auth(AuthEvent::Loaded { .. })));
    driver.send(Command::Auth(AuthCommand::ContinueLocalProfile {
        account_id: writer,
    }));
    match records(
        &driver,
        RecordCommand::Open {
            kind: RecordKind::Pack,
            id: pack.id.clone(),
        },
    ) {
        RecordEvent::Opened { record, .. } => assert_eq!(*record, pack),
        other => panic!("a saved pack must reopen: {other:?}"),
    }
    let (ended, _) = saved(records(
        &driver,
        RecordCommand::Close {
            kind: RecordKind::Party,
            id: party.id.clone(),
            expected_revision: edited_party.revision,
            reason: "The contract ended.".into(),
        },
    ));
    assert_eq!(ended.versions.len(), 2);
    assert_eq!(ended.versions[0], party.versions[0]);
    assert!(
        ended
            .current()
            .expect("record test operation succeeds")
            .closed
            .is_some()
    );
    drop(driver);
    std::fs::remove_dir_all(path).expect("record test operation succeeds");
}
