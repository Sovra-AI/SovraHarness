//! The Map of Knowledge: the links as sentences, what Sovra noticed and what it
//! can recognise stay readable and can be worked at every supported size.
#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]
use super::knowledge_profile::{reveal, settle};
use crate::knowledge_support;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Role, ScrollDelta, TestAppContext, Window,
    point, px, size,
};
use sovra_core::{
    Command, Event, NavTab,
    file_index::{graph::*, *},
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn page() -> GraphPage {
    GraphPage {
        entities: vec![GraphEntity {
            id: "entity:orchid".into(),
            kind: EntityKind::Project,
            label: "Orchid garden project with an unusually long descriptive name".into(),
            evidence: vec![1],
            created_at: 1,
        }],
        relations: vec![GraphRelation {
            id: "relation:orchid".into(),
            subject: GraphEndpoint::Entity("entity:orchid".into()),
            object: GraphEndpoint::Source(1),
            relation: RelationKind::GroundedIn,
            statement: "The Orchid garden project is described in the shared project brief.".into(),
            evidence: vec![1],
            basis: EvidenceBasis {
                tier: EvidenceTier::ModelInference,
                confidence: None,
                activity_id: None,
                recorded_at: 1,
                observed_at: None,
                valid_time: None,
            },
            proposal_id: 1,
            origin: None,
            replaces: None,
            expired_at: None,
            sources_current: true,
        }],
        sources: vec![GraphSource {
            id: 1,
            reference: PassageRef {
                root_id: "root".into(),
                file_id: "file".into(),
                version_id: "version".into(),
                ordinal: 0,
            },
            path: "Garden planning and maintenance/project brief with a long readable name.txt"
                .into(),
            start_line: 1,
            end_line: 30,
            current: true,
        }],
        truncated: true,
        next: Some(GraphCursor {
            recorded_at: 1,
            id: "relation:orchid".into(),
        }),
    }
}
fn request(commands: &async_channel::Receiver<Command>) -> IndexCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::FileIndex(command) => Some(command),
            _ => None,
        })
        .expect("file knowledge request")
}
fn response(command: &IndexCommand, page: GraphPage) -> Event {
    let IndexCommand::BrowseKnowledge { request_id, .. } = command else {
        panic!("browse")
    };
    Event::FileIndex(IndexEvent::KnowledgeBrowsed {
        request_id: *request_id,
        result: Ok(page),
    })
}

/// The Map place, open in a window.
struct Place {
    window: AnyWindowHandle,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

impl Place {
    fn new(width: f32, height: f32, scale: u16, mode: ThemeMode, cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(mode, None, cx);
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(scale),
                cx,
            );
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Knowledge, cx);
                shell
            });
            Root::new(shell, window, cx)
        });
        let place = Self {
            window: window.into(),
            commands,
            events,
        };
        settle(cx);
        place.on_screen(cx, |window, cx| {
            knowledge_support::open(window, "knowledge-relationships", cx);
        });
        place
    }
    fn on_screen<T>(
        &self,
        cx: &mut TestAppContext,
        does: impl FnOnce(&mut Window, &mut App) -> T,
    ) -> T {
        let result = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                let result = does(window, cx);
                window.render_frame(cx);
                result
            })
            .unwrap();
        settle(cx);
        result
    }
    fn press(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.on_screen(cx, |window, cx| {
            reveal(window, id.clone(), cx);
            window.click(id, cx);
        });
    }
    fn hears(&self, event: IndexEvent, cx: &mut TestAppContext) {
        self.events.send_blocking(Event::FileIndex(event)).unwrap();
        settle(cx);
    }
    fn links(&self, page: GraphPage, cx: &mut TestAppContext) -> GraphQuery {
        let browse = request(&self.commands);
        self.events.send_blocking(response(&browse, page)).unwrap();
        settle(cx);
        match browse {
            IndexCommand::BrowseKnowledge { query, .. } => query,
            _ => unreachable!("response() takes nothing else"),
        }
    }
}

fn no_links() -> GraphPage {
    GraphPage {
        entities: vec![],
        relations: vec![],
        sources: vec![],
        next: None,
        truncated: false,
    }
}

/// Opens the one control for what is listed and presses something in it.
fn choose(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    reveal(window, "knowledge-saved-kinds", cx);
    window.click("knowledge-saved-kinds", cx);
    for _ in 0..20 {
        window.render_frame(cx);
        let sheet = window.find("knowledge-saved-types").bounds();
        let at = window.find(id.clone()).bounds();
        if at.top() >= sheet.top() && at.bottom() <= sheet.bottom() {
            break;
        }
        window.scroll(
            "knowledge-saved-types",
            ScrollDelta::Pixels(point(px(0.), sheet.center().y - at.center().y)),
            cx,
        );
    }
    window.click(id, cx);
    window.render_frame(cx);
    if window.try_find("knowledge-saved-types").is_some() {
        window.press("escape", cx);
        window.render_frame(cx);
    }
    assert!(window.try_find("knowledge-saved-types").is_none());
}

#[gpui_kit::test]
fn saved_file_relationships_search_page_follow_subjects_and_read_evidence_at_every_size(
    cx: &mut TestAppContext,
) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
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
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                knowledge_support::open(window, "knowledge-relationships", cx);
            })
            .unwrap();
            let browse = request(&commands);
            assert!(
                matches!(&browse,IndexCommand::BrowseKnowledge { query, .. } if *query == GraphQuery::default())
            );
            events.send_blocking(response(&browse, page())).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-saved-next", cx);
                window.click("knowledge-saved-next", cx);
                window.render_frame(cx);
                let looking = window.find("knowledge-saved-loading");
                assert_eq!(looking.role(), Some(Role::Status));
                assert_eq!(looking.label(), Some("Looking up the links…"));
            })
            .unwrap();
            let next = request(&commands);
            assert!(
                matches!(&next,IndexCommand::BrowseKnowledge { query, .. } if query.before == page().next)
            );
            events.send_blocking(response(&next, page())).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("knowledge-saved-open", 0usize), cx);
                window.click(("knowledge-saved-open", 0usize), cx);
                window.render_frame(cx);
                reveal(window, "knowledge-relationship-status", cx);
                assert_eq!(
                    window.find("knowledge-relationship-status").label(),
                    Some("A helper’s reading, not checked.")
                );
                reveal(window, ("knowledge-read-evidence", 0usize), cx);
                window.click(("knowledge-read-evidence", 0usize), cx);
            })
            .unwrap();
            let IndexCommand::KnowledgeEvidence { request_id, id } = request(&commands) else {
                panic!("read evidence")
            };
            assert_eq!(id, 1);
            events
                .send_blocking(Event::FileIndex(IndexEvent::KnowledgeEvidence {
                    request_id,
                    result: Err(IndexError("Source temporarily unavailable".into())),
                }))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-evidence-error", cx);
                assert_eq!(
                    window.find("knowledge-evidence-error").role(),
                    Some(Role::Alert)
                );
                reveal(window, "knowledge-evidence-retry", cx);
                window.click("knowledge-evidence-retry", cx);
            })
            .unwrap();
            let IndexCommand::KnowledgeEvidence { request_id, .. } = request(&commands) else {
                panic!()
            };
            let source = page().sources.remove(0);
            let text = "The garden project uses locally grown plants. 茶 ".repeat(25);
            events
                .send_blocking(Event::FileIndex(IndexEvent::KnowledgeEvidence {
                    request_id,
                    result: Ok(Box::new(GraphEvidence {
                        passage: IndexPassage {
                            reference: source.reference.clone(),
                            path: source.path.clone(),
                            text: text.clone(),
                            start_line: 1,
                            end_line: 30,
                            mime_type: "text/plain".into(),
                            note: Some("Only the saved passage is shown.".into()),
                            observed_at: 1,
                            modified_at: None,
                        },
                        source,
                    })),
                }))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-evidence-text", cx);
                assert_eq!(
                    window.find("knowledge-evidence-text").label(),
                    Some(text.as_str())
                );
                // The press that showed the wording hides it again.
                reveal(window, ("knowledge-read-evidence", 0usize), cx);
                window.click(("knowledge-read-evidence", 0usize), cx);
                window.render_frame(cx);
                assert!(window.try_find("knowledge-evidence-text").is_none());
                reveal(window, ("knowledge-follow-subject", 0usize), cx);
                window.click(("knowledge-follow-subject", 0usize), cx);
            })
            .unwrap();
            let follow = request(&commands);
            assert!(
                matches!(&follow,IndexCommand::BrowseKnowledge { query, .. } if query.entity_id.as_deref()==Some("entity:orchid") && query.before.is_none())
            );
            events.send_blocking(response(&follow, page())).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                choose(window, "knowledge-saved-stale", cx);
            })
            .unwrap();
            let stale = request(&commands);
            assert!(
                matches!(&stale,IndexCommand::BrowseKnowledge { query, .. } if query.include_stale)
            );
            let mut old = page();
            old.relations[0].sources_current = false;
            events.send_blocking(response(&stale, old)).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                choose(window, "knowledge-saved-history", cx);
            })
            .unwrap();
            let history = request(&commands);
            assert!(
                matches!(&history, IndexCommand::BrowseKnowledge { query, .. } if query.include_superseded && query.include_stale)
            );
            let mut old = page();
            old.relations[0].sources_current = false;
            old.relations[0].expired_at = Some(2);
            events.send_blocking(response(&history, old)).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("knowledge-saved-open", 0usize), cx);
                window.click(("knowledge-saved-open", 0usize), cx);
                window.render_frame(cx);
                reveal(window, "knowledge-relationship-status", cx);
                assert_eq!(
                    window.find("knowledge-relationship-status").label(),
                    Some(
                        "A helper’s reading, not checked. It was replaced since. The file has changed since."
                    )
                );
                reveal(window, "knowledge-relationship-back", cx);
                window.click("knowledge-relationship-back", cx);
                window.render_frame(cx);
                reveal(window, "knowledge-saved-back", cx);
                window.click("knowledge-saved-back", cx);
            })
            .unwrap();
            let back = request(&commands);
            assert!(
                matches!(&back, IndexCommand::BrowseKnowledge { query, .. } if !query.include_superseded && query.include_stale)
            );
            let IndexCommand::BrowseKnowledge { request_id, .. } = back else {
                panic!()
            };
            events
                .send_blocking(Event::FileIndex(IndexEvent::KnowledgeBrowsed {
                    request_id,
                    result: Err(IndexError(
                        "The saved view is temporarily unavailable".into(),
                    )),
                }))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-saved-error", cx);
                assert_eq!(
                    window.find("knowledge-saved-error").role(),
                    Some(Role::Alert)
                );
                reveal(window, "knowledge-saved-retry", cx);
                window.click("knowledge-saved-retry", cx);
            })
            .unwrap();
            events
                .send_blocking(response(&request(&commands), page()))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-saved-search", cx);
                window.click("knowledge-saved-search", cx);
                window.input("missing", cx);
                window.press("enter", cx);
            })
            .unwrap();
            settle(cx);
            let search = request(&commands);
            assert!(
                matches!(&search,IndexCommand::BrowseKnowledge { query, .. } if query.text.as_deref()==Some("missing") && query.entity_id.is_none() && query.before.is_none())
            );
            events.send_blocking(response(&search, no_links())).unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "knowledge-saved-empty", cx);
                reveal(window, "knowledge-saved-reset", cx);
                window.click("knowledge-saved-reset", cx);
            })
            .unwrap();
            events
                .send_blocking(response(&request(&commands), no_links()))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, _| {
                assert!(window.try_find("knowledge-saved-empty").is_some());
                assert!(window.try_find("knowledge-find-helper").is_none());
            })
            .unwrap();
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

fn findings() -> IndexEvent {
    use sovra_core::knowledge_analysis::FindingKind;
    IndexEvent::Discoveries(Ok(automatic::DiscoveryOverview {
        revision: 1,
        roots: vec!["root".into()],
        working: true,
        kinds: vec![(ontology::KINDS[0].kind, 3)],
        counts: vec![(FindingKind::Relation, 2), (FindingKind::Profile, 30)],
        predicates: vec![(RelationKind::GroundedIn, 2)],
        ..Default::default()
    }))
}

fn finding(id: i64) -> automatic::DiscoveredFinding {
    automatic::DiscoveredFinding {
        id,
        kind: sovra_core::knowledge_analysis::FindingKind::Profile,
        detail: format!("Finding number {id}"),
        path: "Garden planning and maintenance/brief.txt".into(),
        line: 4,
        reference: page().sources[0].reference.clone(),
    }
}

#[gpui_kit::test]
fn what_sovra_noticed_has_pages_the_wording_and_a_way_back(cx: &mut TestAppContext) {
    for (width, height, scale, mode) in [
        (640., 420., 100, ThemeMode::Dark),
        (640., 420., 200, ThemeMode::Light),
        (2560., 1440., 100, ThemeMode::Light),
    ] {
        let place = Place::new(width, height, scale, mode, cx);
        place.links(no_links(), cx);
        place.hears(findings(), cx);
        // What was found may have made new links, so the list is read again.
        place.links(no_links(), cx);
        place.press("knowledge-auto-noticed", cx);
        place.press(("knowledge-auto-kind", 1usize), cx);
        place.on_screen(cx, |window, cx| {
            reveal(window, "knowledge-auto-loading", cx);
            let looking = window.find("knowledge-auto-loading");
            assert_eq!(looking.role(), Some(Role::Status));
            assert_eq!(looking.label(), Some("Looking them up…"));
        });
        let asked = |result: Result<automatic::FindingPage, IndexError>,
                     cx: &mut TestAppContext| {
            let IndexCommand::BrowseFindings {
                request_id, before, ..
            } = request(&place.commands)
            else {
                panic!("findings")
            };
            place.hears(IndexEvent::Findings { request_id, result }, cx);
            before
        };
        assert_eq!(
            asked(Err(IndexError("The library is busy.".into())), cx),
            None
        );
        place.on_screen(cx, |window, cx| {
            reveal(window, "knowledge-auto-error", cx);
            assert_eq!(
                window.find("knowledge-auto-error").role(),
                Some(Role::Alert)
            );
        });
        place.press("knowledge-auto-retry", cx);
        let first = automatic::FindingPage {
            items: vec![finding(30)],
            next: Some(30),
        };
        assert_eq!(asked(Ok(first.clone()), cx), None);
        place.press("knowledge-auto-next", cx);
        let second = automatic::FindingPage {
            items: vec![finding(1)],
            next: None,
        };
        assert_eq!(asked(Ok(second), cx), Some(30));
        place.press("knowledge-auto-previous", cx);
        assert_eq!(asked(Ok(first), cx), None, "the page before is the first");

        // The wording opens under the finding, and the same press hides it.
        place.press(("knowledge-auto-source", 0usize), cx);
        place.on_screen(cx, |window, cx| {
            reveal(window, "knowledge-auto-wording-loading", cx);
        });
        place.press(("knowledge-auto-source", 0usize), cx);
        place.on_screen(cx, |window, _| {
            assert!(window.try_find("knowledge-auto-wording-loading").is_none());
        });

        place.press("knowledge-auto-back", cx);
        place.on_screen(cx, |window, cx| {
            assert!(window.try_find("knowledge-auto-kind-title").is_none());
            reveal(window, ("knowledge-auto-kind", 0usize), cx);
        });
        place.on_screen(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn choosing_a_way_things_are_linked_says_what_is_listed_and_folds_nothing(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200), (1440., 900., 100)] {
        let place = Place::new(width, height, scale, ThemeMode::Light, cx);
        place.links(page(), cx);
        place.press("knowledge-taxonomy", cx);
        place.press(("knowledge-predicate", 0usize), cx);
        let asked = place.links(page(), cx);
        assert_eq!(asked.relation.as_ref(), Some(&RelationKind::BUILT_INS[0]));
        place.on_screen(cx, |window, cx| {
            assert!(window.try_find("knowledge-recognise").is_some(), "open");
            reveal(window, "knowledge-current-predicate", cx);
            let said = window.find("knowledge-current-predicate");
            assert_eq!(said.role(), Some(Role::Status));
            assert!(
                said.label()
                    .is_some_and(|label| label.starts_with("Showing only links that say"))
            );
        });
        place.press("knowledge-saved-reset", cx);
        assert_eq!(place.links(page(), cx), GraphQuery::default());
        place.on_screen(cx, |window, _| {
            assert!(window.try_find("knowledge-current-predicate").is_none());
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn the_list_follows_what_is_typed_and_one_kind_is_chosen_from_one_menu(cx: &mut TestAppContext) {
    let place = Place::new(1280., 800., 100, ThemeMode::Dark, cx);
    place.links(page(), cx);
    place.hears(findings(), cx);
    place.on_screen(cx, |window, cx| {
        reveal(window, "knowledge-saved-loading", cx);
        // What is listed stays in sight while it is looked up again.
        reveal(window, ("knowledge-saved-open", 0usize), cx);
    });
    // What was found may have made new links, so the list is read again.
    place.links(page(), cx);
    place.on_screen(cx, |window, cx| {
        reveal(window, "knowledge-saved-search", cx);
        window.click("knowledge-saved-search", cx);
        window.input("orchid", cx);
    });
    assert!(
        !std::iter::from_fn(|| place.commands.try_recv().ok())
            .any(|command| matches!(command, Command::FileIndex(_))),
        "a person is still typing"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    settle(cx);
    let asked = place.links(page(), cx);
    assert_eq!(asked.text.as_deref(), Some("orchid"));
    place.on_screen(cx, |window, cx| {
        choose(window, ("knowledge-type", 0usize), cx);
    });
    let asked = place.links(page(), cx);
    assert_eq!(asked.relation, Some(RelationKind::GroundedIn));
    assert_eq!(asked.text.as_deref(), Some("orchid"), "the words stay");
}

/// Regression: each pause while typing began one more search. The runtime reads
/// a few things at a time and refuses the rest, which were the newest words.
#[gpui_kit::test]
fn one_search_runs_at_a_time_and_the_newest_words_come_next(cx: &mut TestAppContext) {
    let place = Place::new(1280., 800., 100, ThemeMode::Dark, cx);
    let first = request(&place.commands);
    let asked = |place: &Place| {
        std::iter::from_fn(|| place.commands.try_recv().ok())
            .filter(|command| {
                matches!(
                    command,
                    Command::FileIndex(IndexCommand::BrowseKnowledge { .. })
                )
            })
            .count()
    };
    place.on_screen(cx, |window, cx| {
        reveal(window, "knowledge-saved-search", cx);
        window.click("knowledge-saved-search", cx);
    });
    for letters in ["g", "ar", "den", " pl", "an"] {
        place.on_screen(cx, |window, cx| window.input(letters, cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        settle(cx);
        assert_eq!(
            asked(&place),
            0,
            "{letters}: the one before is not answered"
        );
    }
    place
        .events
        .send_blocking(response(&first, page()))
        .unwrap();
    settle(cx);
    let newest = request(&place.commands);
    assert!(
        matches!(&newest, IndexCommand::BrowseKnowledge { query, .. }
            if query.text.as_deref() == Some("garden plan")),
        "{newest:?}"
    );
    assert_eq!(asked(&place), 0, "the words in between are not looked for");
    place.on_screen(cx, |window, cx| {
        reveal(window, "knowledge-saved-loading", cx);
    });
    place
        .events
        .send_blocking(response(&newest, page()))
        .unwrap();
    settle(cx);
    assert_eq!(asked(&place), 0);
    place.on_screen(cx, |window, cx| {
        assert!(window.try_find("knowledge-saved-loading").is_none());
        reveal(window, ("knowledge-saved-open", 0usize), cx);
    });
}

/// Regression: of several files with one name, only the name was in sight.
#[gpui_kit::test]
fn the_folder_of_a_finding_is_in_sight_and_whole_under_read(cx: &mut TestAppContext) {
    let deep = "a folder with a long name/".repeat(8);
    for (width, height, scale, mode) in [
        (640., 420., 200, ThemeMode::Light),
        (640., 420., 100, ThemeMode::Dark),
        (2560., 1440., 100, ThemeMode::Dark),
    ] {
        let place = Place::new(width, height, scale, mode, cx);
        place.links(no_links(), cx);
        place.hears(
            IndexEvent::Roots(vec![IndexedRoot {
                id: "root".into(),
                path: "/home/mia/Work".into(),
                status: IndexStatus::Ready,
                progress: IndexProgress::default(),
                issues: vec![],
                completed_at: Some(1),
                auto_refresh: false,
                scan_options: ScanOptions::default(),
                train_ok: false,
            }]),
            cx,
        );
        place.hears(findings(), cx);
        place.press("knowledge-auto-noticed", cx);
        place.press(("knowledge-auto-kind", 1usize), cx);
        let request_id = std::iter::from_fn(|| place.commands.try_recv().ok())
            .find_map(|command| match command {
                Command::FileIndex(IndexCommand::BrowseFindings { request_id, .. }) => {
                    Some(request_id)
                }
                _ => None,
            })
            .expect("the findings are asked for");
        let at = |id: i64, path: String| {
            let mut finding = finding(id);
            finding.path = path;
            finding.reference.file_id = format!("file-{id}");
            finding
        };
        place.hears(
            IndexEvent::Findings {
                request_id,
                result: Ok(automatic::FindingPage {
                    items: vec![
                        at(3, "notes.md".into()),
                        at(2, "Garden/notes.md".into()),
                        at(1, format!("{deep}Kitchen/notes.md")),
                    ],
                    next: None,
                }),
            },
            cx,
        );
        place.on_screen(cx, |window, cx| {
            for (index, place) in ["Work", "Work › Garden", "Kitchen"].into_iter().enumerate() {
                reveal(window, ("knowledge-auto-location", index), cx);
                let said = window.find(("knowledge-auto-location", index));
                assert!(
                    said.label().is_some_and(|label| {
                        label.starts_with("notes.md, line 4, in Work") && label.ends_with(place)
                    }),
                    "{:?}",
                    said.label()
                );
                let folder = window.find(("knowledge-auto-folder", index)).bounds();
                assert!(folder.size.width > px(40.), "{folder:?}");
                assert!(folder.right() <= px(width), "{folder:?}");
            }
        });
        place.press(("knowledge-auto-source", 2usize), cx);
        let (request_id, reference) = std::iter::from_fn(|| place.commands.try_recv().ok())
            .find_map(|command| match command {
                Command::FileIndex(IndexCommand::Preview {
                    request_id,
                    reference,
                }) => Some((request_id, reference)),
                _ => None,
            })
            .expect("the wording is asked for");
        place.hears(
            IndexEvent::Previewed {
                request_id,
                result: Ok(IndexPassage {
                    reference,
                    path: format!("{deep}Kitchen/notes.md"),
                    text: "Plant the herbs.".into(),
                    start_line: 4,
                    end_line: 4,
                    mime_type: "text/plain".into(),
                    note: None,
                    observed_at: 1,
                    modified_at: None,
                }),
            },
            cx,
        );
        place.on_screen(cx, |window, cx| {
            reveal(window, "knowledge-auto-wording-place", cx);
            let whole = window.find("knowledge-auto-wording-place");
            assert!(whole.label().is_some_and(|label| {
                label.matches("a folder with a long name").count() == 8
                    && label.ends_with("Kitchen")
            }));
            assert!(whole.bounds().right() <= px(width));
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn a_link_opens_beside_the_list_where_there_is_room(cx: &mut TestAppContext) {
    for (width, height, beside) in [(1600., 900., true), (640., 420., false)] {
        let place = Place::new(width, height, 100, ThemeMode::Light, cx);
        place.links(page(), cx);
        place.press(("knowledge-saved-open", 0usize), cx);
        place.on_screen(cx, |window, cx| {
            assert!(window.try_find("knowledge-relationship").is_some());
            assert_eq!(window.try_find("knowledge-saved-list").is_some(), beside);
            assert_eq!(window.try_find("open-knowledge-map").is_some(), beside);
            reveal(window, "knowledge-relationship-back", cx);
            window.click("knowledge-relationship-back", cx);
        });
        place.on_screen(cx, |window, _| {
            assert!(window.try_find("knowledge-relationship").is_none());
            assert!(window.try_find("knowledge-saved-list").is_some());
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn the_first_time_leads_to_adding_a_folder(cx: &mut TestAppContext) {
    let place = Place::new(640., 420., 100, ThemeMode::Dark, cx);
    place.links(no_links(), cx);
    place.on_screen(cx, |window, cx| {
        reveal(window, "knowledge-saved-empty", cx);
        reveal(window, "knowledge-saved-add-folder", cx);
        reveal(window, "open-knowledge-map", cx);
    });
}
