//! The company records page stays reachable, bounded and readable at every required
//! size, keeps a failed draft, and holds new work until its clashes are read.
use super::decisions::{reveal_in, settle};
use super::*;
use gpui_kit::test::TestQueryExt as _;
use sovra_core::decisions::{DecisionDraft, DecisionEvidence, DecisionPerson, DecisionRecord};
use sovra_core::records::{
    Clash, CompanyRecord, Finding, KINDS, LinkKind, LinkLive, LinkSeen, Prepared, RecordCommand,
    RecordDraft, RecordEvent, RecordKind, RecordLink, RecordSettings, Section, Stamp,
};
use sovra_core::{Command, Event, NavTab, Timestamp};

const PANE: &str = "sovra-records-view";

fn reveal(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    reveal_in(PANE, window, |window| window.find(id.clone()), cx);
}

/// Types into a single-line input by its own ID.
fn fill(window: &mut gpui_kit::Window, id: &'static str, value: &str, cx: &mut gpui_kit::App) {
    reveal(window, id, cx);
    window.click(id, cx);
    window.input(value, cx);
}

/// Types into the input a label names. Native inputs share their leaf ID; their
/// owning view is unique.
fn write(window: &mut gpui_kit::Window, label: &str, value: &str, cx: &mut gpui_kit::App) {
    reveal_in(PANE, window, |window| window.find_by_label(label), cx);
    let target = window.find_by_label(label);
    let (id, parents) = target.path().split_last().expect("input has a native ID");
    let owner = parents.last().expect("input has an owning view");
    window.within(owner.clone()).click(id.clone(), cx);
    window.input(value, cx);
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
            text: "Written by the company.".into(),
            beside: String::new(),
        })
        .collect()
}

fn party() -> CompanyRecord {
    CompanyRecord::create(
        RecordKind::Party,
        "acme".into(),
        RecordDraft {
            title: "Acme Couriers".into(),
            type_label: "Vendor".into(),
            sections: sections(RecordKind::Party),
            date: "2099-01-01".into(),
            ..RecordDraft::default()
        },
        person("writer"),
        Timestamp(1),
        Stamp::default(),
    )
    .expect("record test operation succeeds")
}

fn decision() -> DecisionRecord {
    DecisionRecord::create(
        "courier".into(),
        DecisionDraft {
            question: "Which courier do we use?".into(),
            decision: "Acme Couriers for one year.".into(),
            criteria: "Next-day delivery.".into(),
            evidence: vec![DecisionEvidence {
                reference: "Acme contract, lines 3–9".into(),
                passage: "Delivery the next working day.".into(),
            }],
            review_on: "2099-01-01".into(),
            ends_when: "Acme stops trading.".into(),
            ..DecisionDraft::default()
        },
        person("decider"),
        Timestamp(1),
    )
    .expect("record test operation succeeds")
    .accept(
        1,
        person("accepter"),
        Timestamp(2),
        &sovra_core::LocalZone::utc(),
    )
    .expect("record test operation succeeds")
}

fn seen(record: &DecisionRecord) -> LinkSeen {
    LinkSeen::of_decision(record, Timestamp(3), &sovra_core::LocalZone::utc())
        .expect("record test operation succeeds")
}

fn live(record: &DecisionRecord) -> Vec<LinkLive> {
    vec![LinkLive {
        to: LinkKind::Decision,
        id: record.id.clone(),
        now: Some(seen(record)),
    }]
}

fn plan(decision: &DecisionRecord) -> CompanyRecord {
    CompanyRecord::create(
        RecordKind::Plan,
        "plan".into(),
        RecordDraft {
            title: "If our courier stops trading".into(),
            type_label: "Recovery plan".into(),
            sections: sections(RecordKind::Plan),
            date: "2099-01-01".into(),
            links: vec![RecordLink {
                to: LinkKind::Decision,
                id: decision.id.clone(),
                seen: Some(seen(decision)),
            }],
            ..RecordDraft::default()
        },
        person("writer"),
        Timestamp(3),
        Stamp::default(),
    )
    .expect("record test operation succeeds")
}

fn prepared(kind: RecordKind, people: &[&str]) -> Event {
    Event::Records(RecordEvent::Prepared(Box::new(Prepared {
        kind,
        settings: RecordSettings::default(),
        choices: vec![],
        people: people.iter().map(|id| person(id)).collect(),
    })))
}

fn listed(kind: RecordKind) -> Event {
    Event::Records(RecordEvent::Listed {
        kind,
        records: vec![],
        offset: 0,
        more: false,
    })
}

fn record_commands(commands: &async_channel::Receiver<Command>) -> Vec<RecordCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Records(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// Artifacts → Company records opens Decisions; the row at the top of that page
/// leads to every other kind.
fn open_page(window: &mut gpui_kit::Window, kind: RecordKind, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    window.click("saved-work-decisions", cx);
    window.render_frame(cx);
    reveal_in(
        "sovra-decisions-view",
        window,
        |window| window.find(kind_tab(kind)),
        cx,
    );
    window.click(kind_tab(kind), cx);
}

fn kind_tab(kind: RecordKind) -> (&'static str, usize) {
    (
        "record-kind",
        KINDS
            .iter()
            .position(|spec| spec.kind == kind)
            .expect("every kind has a tab"),
    )
}

#[gpui_kit::test]
fn record_pages_fit_at_every_size_and_keep_failed_drafts(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("record test operation succeeds");
            let send = |event: Event| {
                events
                    .send_blocking(event)
                    .expect("record test operation succeeds");
            };
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                open_page(window, RecordKind::Party, cx);
            })
            .expect("record test operation succeeds");
            assert_eq!(
                record_commands(&commands),
                [RecordCommand::Load {
                    kind: RecordKind::Party,
                    offset: 0
                }]
            );
            send(listed(RecordKind::Party));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-page-decisions", cx);
                for (index, _) in KINDS.iter().enumerate() {
                    reveal(window, ("record-kind", index), cx);
                }
                reveal(window, "record-kind-settings", cx);
                reveal(window, "record-new", cx);
                window.click("record-new", cx);
            })
            .expect("record test operation succeeds");
            assert_eq!(
                record_commands(&commands),
                [RecordCommand::Prepare {
                    kind: RecordKind::Party
                }]
            );
            send(prepared(RecordKind::Party, &[]));
            settle(cx);
            // An empty form is refused on the page and sends nothing.
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-save", cx);
                window.click("record-save", cx);
                reveal(window, "record-error", cx);
            })
            .expect("record test operation succeeds");
            assert_eq!(record_commands(&commands), []);
            cx.update_window(window.into(), |_, window, cx| {
                fill(window, "record-title", "Acme Couriers", cx);
                for heading in RecordKind::Party.spec().headings {
                    write(window, heading, "Written by the company.", cx);
                }
                reveal(window, ("record-type", 2usize), cx);
                window.click(("record-type", 2usize), cx);
                fill(window, "record-date", "2099-01-01", cx);
                reveal(window, "record-save", cx);
                window.click("record-save", cx);
            })
            .expect("record test operation succeeds");
            let first = record_commands(&commands);
            let [
                RecordCommand::Save {
                    kind: RecordKind::Party,
                    id: None,
                    expected_revision: 0,
                    draft,
                    acknowledged: false,
                },
            ] = first.as_slice()
            else {
                panic!("a valid page sends one save: {first:?}");
            };
            assert_eq!(draft.title, "Acme Couriers");
            assert_eq!(draft.type_label, "Tool");
            assert_eq!(draft.date, "2099-01-01");
            assert_eq!(draft.sections, sections(RecordKind::Party));
            send(Event::Records(RecordEvent::Error("Test disk full".into())));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-error", cx);
                reveal(window, "record-save", cx);
                window.click("record-save", cx);
            })
            .expect("record test operation succeeds");
            assert_eq!(
                record_commands(&commands),
                first,
                "a failed save keeps every field"
            );
            send(Event::Records(RecordEvent::Saved {
                record: Box::new(party()),
                live: vec![],
            }));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-status", cx);
                assert_eq!(window.find("record-status").label(), Some("In use"));
                assert!(window.try_find("record-save").is_none());
                assert!(
                    window.try_find("record-accept").is_none(),
                    "a living page needs no acceptance"
                );
                reveal(window, "record-copy", cx);
                reveal(window, "record-close", cx);
                reveal(window, "record-history", cx);
                window.click("record-history", cx);
                window.render_frame(cx);
                reveal(window, "record-back", cx);
                window.click("record-back", cx);
            })
            .expect("record test operation succeeds");
            send(listed(RecordKind::Party));
            settle(cx);
            // A plan shows what it is tied to and asks for a second person.
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, kind_tab(RecordKind::Plan), cx);
                window.click(kind_tab(RecordKind::Plan), cx);
            })
            .expect("record test operation succeeds");
            send(listed(RecordKind::Plan));
            let decided = decision();
            send(Event::Records(RecordEvent::Opened {
                record: Box::new(plan(&decided)),
                live: live(&decided),
            }));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-status", cx);
                assert_eq!(
                    window.find("record-status").label(),
                    Some("Needs a second person's acceptance")
                );
                reveal(window, "record-accept", cx);
                reveal(window, "record-back", cx);
                window.click("record-back", cx);
            })
            .expect("record test operation succeeds");
            send(listed(RecordKind::Plan));
            settle(cx);
            // The company's own choices have their own page.
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "record-kind-settings", cx);
                window.click("record-kind-settings", cx);
            })
            .expect("record test operation succeeds");
            send(Event::Records(RecordEvent::Settings(Box::new(
                RecordSettings {
                    revision: 3,
                    language: "English".into(),
                    ..RecordSettings::default()
                },
            ))));
            settle(cx);
            let _ = record_commands(&commands);
            cx.update_window(window.into(), |_, window, cx| {
                write(window, "Second language (optional)", "Arabic", cx);
                write(
                    window,
                    "This computer's name in your records",
                    "Front office Mac",
                    cx,
                );
                reveal_in(
                    PANE,
                    window,
                    |window| window.find_by_label("Pack headings — one on each line"),
                    cx,
                );
                reveal(window, "record-settings-save", cx);
                window.click("record-settings-save", cx);
            })
            .expect("record test operation succeeds");
            assert_eq!(
                record_commands(&commands),
                [RecordCommand::SaveSettings {
                    expected_revision: 3,
                    settings: Box::new(RecordSettings {
                        language: "English".into(),
                        second_language: "Arabic".into(),
                        computer: "Front office Mac".into(),
                        ..RecordSettings::default()
                    })
                }]
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .expect("record test operation succeeds");
        }
    }
}

#[gpui_kit::test]
fn new_work_is_held_until_its_clashes_are_read_and_walled_work_stays_closed(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("record test operation succeeds");
    cx.update_window(window.into(), |_, _, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
    })
    .expect("record test operation succeeds");
    let send = |event: Event| {
        events
            .send_blocking(event)
            .expect("record test operation succeeds");
    };
    cx.update_window(window.into(), |_, window, cx| {
        open_page(window, RecordKind::Work, cx);
    })
    .expect("record test operation succeeds");
    // Someone else's work is listed without its name and cannot be opened.
    let hidden = CompanyRecord::create(
        RecordKind::Work,
        "theirs".into(),
        RecordDraft {
            title: "Bolt takeover".into(),
            type_label: "Deal".into(),
            sections: sections(RecordKind::Work),
            lists: vec![vec!["Bolt".into()], vec!["Acme".into()], vec![], vec![]],
            ..RecordDraft::default()
        },
        person("owner"),
        Timestamp(1),
        Stamp::default(),
    )
    .expect("record test operation succeeds")
    .summary()
    .expect("record test operation succeeds")
    .seen_by(&person("me"));
    send(Event::Records(RecordEvent::Listed {
        kind: RecordKind::Work,
        records: vec![hidden],
        offset: 0,
        more: false,
    }));
    settle(cx);
    let _ = record_commands(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("record-open", 0usize)).is_none());
        reveal(window, "record-new", cx);
        window.click("record-new", cx);
    })
    .expect("record test operation succeeds");
    send(prepared(RecordKind::Work, &["me", "colleague"]));
    settle(cx);
    let _ = record_commands(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        fill(window, "record-title", "Acme supply", cx);
        write(
            window,
            "What this work is",
            "Supplying Acme for a year.",
            cx,
        );
        write(window, "Who we act for — one on each line", "Acme", cx);
        reveal(window, ("record-member", 1usize), cx);
        window.click(("record-member", 1usize), cx);
        reveal(window, "record-save", cx);
        window.click("record-save", cx);
    })
    .expect("record test operation succeeds");
    let first = record_commands(&commands);
    let [
        RecordCommand::Save {
            kind: RecordKind::Work,
            id: None,
            draft,
            acknowledged: false,
            ..
        },
    ] = first.as_slice()
    else {
        panic!("the work is sent to be checked and saved: {first:?}");
    };
    assert_eq!(draft.lists[0], ["Acme"]);
    assert_eq!(draft.members, [person("colleague")]);
    let draft = draft.clone();
    // The runtime found a clash: nothing is saved until the person has read it.
    send(Event::Records(RecordEvent::Checked {
        findings: vec![Finding {
            clash: Clash::OtherSide,
            name: "Acme".into(),
            words: "You would act for Acme. In a piece of work you are not on (ask owner) Acme is the other side.".into(),
            work: None,
        }],
        works: 1,
        held: true,
    }));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "record-findings", cx);
        assert!(
            window
                .find("record-findings")
                .label()
                .is_some_and(|label| label.contains("1 other open piece of work"))
        );
        reveal(window, "record-go-ahead", cx);
        window.click("record-go-ahead", cx);
    })
    .expect("record test operation succeeds");
    assert_eq!(
        record_commands(&commands),
        [RecordCommand::Save {
            kind: RecordKind::Work,
            id: None,
            expected_revision: 0,
            draft,
            acknowledged: true,
        }],
        "going ahead sends the same work, marked as read"
    );
}

#[gpui_kit::test]
fn a_plan_asks_for_another_look_when_its_decision_changes(cx: &mut TestAppContext) {
    use sovra_core::auth::{AuthEvent, AuthProvider, AuthSession};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("record test operation succeeds");
    cx.update_window(window.into(), |_, _, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
    })
    .expect("record test operation succeeds");
    let send = |event: Event| {
        events
            .send_blocking(event)
            .expect("record test operation succeeds");
    };
    send(Event::Auth(AuthEvent::Loaded {
        session: Some(AuthSession {
            account_id: "reviewer".into(),
            full_name: "reviewer".into(),
            email: String::new(),
            provider: AuthProvider::Password,
            signed_in_at: Timestamp(1),
        }),
        has_accounts: true,
        google_ready: false,
    }));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_page(window, RecordKind::Plan, cx);
    })
    .expect("record test operation succeeds");
    send(listed(RecordKind::Plan));
    let decided = decision();
    send(Event::Records(RecordEvent::Opened {
        record: Box::new(plan(&decided)),
        live: live(&decided),
    }));
    settle(cx);
    let _ = record_commands(&commands);
    // A second person may accept while the decision stands as the plan saw it.
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "record-accept", cx);
        assert_ne!(window.find("record-accept").disabled(), Some(true));
        window.click("record-accept", cx);
    })
    .expect("record test operation succeeds");
    assert_eq!(
        record_commands(&commands),
        [],
        "acceptance waits for a visible confirmation"
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "record-confirm", cx);
        window.click("record-confirm", cx);
    })
    .expect("record test operation succeeds");
    assert_eq!(
        record_commands(&commands),
        [RecordCommand::Accept {
            kind: RecordKind::Plan,
            id: "plan".into(),
            expected_revision: 1
        }]
    );
    // The decision is revised: the same plan now says so and cannot be accepted.
    let revised = decided
        .edit(
            decided.revision,
            decided.versions[0].draft.clone(),
            person("decider"),
            Timestamp(5),
        )
        .expect("record test operation succeeds");
    send(Event::Records(RecordEvent::Opened {
        record: Box::new(plan(&decided)),
        live: live(&revised),
    }));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "record-status", cx);
        assert!(
            window
                .find("record-status")
                .label()
                .is_some_and(|label| label.contains("Needs another look"))
        );
        reveal(window, "record-accept", cx);
        assert_eq!(window.find("record-accept").disabled(), Some(true));
    })
    .expect("record test operation succeeds");
}

#[gpui_kit::test]
fn each_records_shortcut_opens_its_page(cx: &mut TestAppContext) {
    for (shortcut, expected) in [
        (
            "/outside-parties",
            RecordCommand::Load {
                kind: RecordKind::Party,
                offset: 0,
            },
        ),
        (
            "/pieces-of-work",
            RecordCommand::Load {
                kind: RecordKind::Work,
                offset: 0,
            },
        ),
        (
            "/packs",
            RecordCommand::Load {
                kind: RecordKind::Pack,
                offset: 0,
            },
        ),
        (
            "/plans",
            RecordCommand::Load {
                kind: RecordKind::Plan,
                offset: 0,
            },
        ),
        ("/record-language", RecordCommand::LoadSettings),
    ] {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("chat-composer-input", cx);
            window.input(shortcut, cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
            window.render_frame(cx);
        })
        .expect("record test operation succeeds");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.find(PANE).visible(),
                "{shortcut} shows the company records page"
            );
        })
        .expect("record test operation succeeds");
        let sent = record_commands(&commands);
        assert!(sent.contains(&expected), "{shortcut} sent {sent:?}");
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .expect("record test operation succeeds");
    }
}
