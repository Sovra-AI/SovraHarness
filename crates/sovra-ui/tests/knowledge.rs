//! Knowledge tab: the explanation is on screen, and the chat transcript is not.

use crate::{knowledge_support, nav};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::{NavTab, memory_explanation};
use sovra_runtime::Client;
use sovra_ui::Shell;

#[gpui_kit::test]
fn knowledge_shows_a_little_of_everything_and_a_page_for_each_part(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-knowledge", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(window.find("explore-query").visible());
        for id in [
            "knowledge-home-about",
            "knowledge-home-folders",
            "knowledge-home-people",
            "knowledge-home-map",
        ] {
            assert!(window.try_find(id).is_some(), "{id} keeps its place");
        }
        // Nothing waits, so nothing asks for attention.
        assert!(window.try_find("knowledge-waiting").is_none());
        assert!(window.try_find("knowledge-overview").is_none());
        for (button, place, title) in [
            ("knowledge-memories", "knowledge-about-you", "About you"),
            ("knowledge-files", "file-index-panel", "Folders"),
            ("knowledge-people", "people-list", "People"),
            ("knowledge-relationships", "knowledge-saved-browser", "Map"),
            (
                "knowledge-happened",
                "knowledge-what-happened",
                "What has happened",
            ),
            ("knowledge-help", "knowledge-intro", "How remembering works"),
        ] {
            knowledge_support::open(window, button, cx);
            assert!(window.try_find(place).is_some(), "{button} opens {place}");
            assert_eq!(window.find("knowledge-title").label(), Some(title));
            assert!(
                window.try_find("knowledge-home").is_none(),
                "one place shows at a time"
            );
            let back = window.find("knowledge-overview");
            assert!(back.visible());
            assert_eq!(back.label(), Some("Back to Knowledge"));
        }
        window.click("knowledge-overview", cx);
        window.render_frame(cx);
        assert!(window.try_find("knowledge-home").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn knowledge_opens_where_it_was_left_and_a_second_press_goes_home(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-knowledge", cx);
        knowledge_support::open(window, "knowledge-people", cx);
        nav::click_in_sidebar(window, "nav-projects", cx);
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-knowledge", cx);
        window.render_frame(cx);
        assert_eq!(window.find("knowledge-title").label(), Some("People"));
        nav::click_in_sidebar(window, "nav-knowledge", cx);
        window.render_frame(cx);
        assert_eq!(window.find("knowledge-title").label(), Some("Knowledge"));
    })
    .unwrap();
}

/// What is saved, read and suggested shows on the page itself, each with the
/// press that leads to it.
#[gpui_kit::test]
fn with_nothing_saved_the_page_says_whether_sovra_takes_notes(cx: &mut TestAppContext) {
    use sovra_core::{
        Command, Event, MemoryEvent, MemoryPage, MemoryReviewEvent, MemoryReviewResult,
        MemoryStatus,
    };
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Knowledge, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let request_id = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Memory(command) => Some(command.request_id),
            _ => None,
        })
        .expect("the home page asks for the newest details");
    events
        .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
            request_id,
            result: Ok(MemoryReviewResult::Page(MemoryPage::default())),
        })))
        .unwrap();
    for (status, words) in [
        (MemoryStatus::Ready, "as you chat, or"),
        (MemoryStatus::Paused, "while remembering is off"),
        (MemoryStatus::WaitingForModel, "once you have chosen an AI"),
    ] {
        events
            .send_blocking(Event::Memory(MemoryEvent::Status(status)))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let none = window.find("knowledge-home-about-none");
            assert!(
                none.label().is_some_and(|label| label.contains(words)),
                "{none:?}"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn knowledge_lists_the_newest_details_folders_and_what_waits(cx: &mut TestAppContext) {
    use sovra_core::file_index::{
        IndexEvent, IndexProgress, IndexStatus, IndexedRoot, ScanOptions,
    };
    use sovra_core::{
        Command, Event, Fact, FactId, MemoryAction, MemoryEvent, MemoryPage, MemoryReviewEvent,
        MemoryReviewResult, Timestamp,
    };
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Knowledge, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    let asked = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Memory(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(asked.len(), 1, "the home page asks once: {asked:?}");
    let MemoryAction::List(query) = &asked[0].action else {
        panic!("the home page lists details");
    };
    assert_eq!(query.limit, 3, "and only for the few it shows");
    let fact = |id: &str, content: &str| Fact {
        id: FactId(id.into()),
        content: content.into(),
        entities: vec![],
        source: None,
        replaces: None,
        extraction: None,
        created_at: Timestamp(1),
        valid_at: None,
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    };
    events
        .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
            request_id: asked[0].request_id,
            result: Ok(MemoryReviewResult::Page(MemoryPage {
                facts: vec![
                    fact("fact:1", "Mia's birthday\nis 4 May"),
                    fact("fact:2", "You like short answers"),
                ],
                ..MemoryPage::default()
            })),
        })))
        .unwrap();
    let root = |id: &str, status| IndexedRoot {
        id: id.into(),
        path: format!("/home/person/{id}").into(),
        status,
        progress: IndexProgress::default(),
        issues: vec![],
        completed_at: Some(100),
        auto_refresh: true,
        scan_options: ScanOptions::default(),
        train_ok: false,
    };
    events
        .send_blocking(Event::FileIndex(IndexEvent::Roots(vec![
            IndexedRoot {
                progress: IndexProgress {
                    indexed: 62,
                    failed: 1,
                    ..IndexProgress::default()
                },
                ..root("Letters", IndexStatus::Ready)
            },
            root("Recipes", IndexStatus::Ready),
            root("Taxes", IndexStatus::Ready),
            root("Photos", IndexStatus::Failed),
        ])))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let detail = window.find(("knowledge-newest", 0usize));
        assert!(
            detail
                .label()
                .is_some_and(|label| label.starts_with("Mia's birthday")),
            "{detail:?}"
        );
        let broken = window.find(("knowledge-folder", 3usize));
        assert_eq!(
            broken.label(),
            Some("Photos. Could not be read to the end"),
            "the folder that needs a person comes first"
        );
        assert!(broken.bounds().top() < window.find(("knowledge-folder", 0usize)).bounds().top());
        assert_eq!(
            window.find(("knowledge-folder", 0usize)).label(),
            Some("Letters. Read, 62 files. 1 file could not be read"),
            "the home page says what the Folders page says"
        );
        assert!(
            window.try_find(("knowledge-folder", 2usize)).is_none(),
            "three folders, and See all for the rest"
        );
        assert_eq!(
            window.find("knowledge-files").label(),
            Some("See all 4 folders")
        );
        window.click(("knowledge-newest", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(window.find("knowledge-title").label(), Some("About you"));
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Memory(command)
                if command.action == MemoryAction::Inspect(FactId("fact:1".into()))
        )),
        "a detail opens at itself"
    );
}

#[gpui_kit::test]
fn knowledge_places_stay_reachable_at_minimum_wide_and_double_text_sizes(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use sovra_core::file_index::{IndexEvent, automatic::DiscoveryOverview, ontology::FileKind};
    use sovra_core::models::InterfaceScale;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Knowledge, cx);
                shell
            });
            Root::new(shell, window, cx)
        });
        events
            .send_blocking(sovra_core::Event::FileIndex(IndexEvent::Discoveries(Ok(
                DiscoveryOverview {
                    kinds: vec![(FileKind::Document, 2)],
                    counts: vec![(sovra_core::knowledge_analysis::FindingKind::Relation, 5)],
                    ..Default::default()
                },
            ))))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                knowledge_support::reveal(window, "knowledge-open-map", cx);
                assert_eq!(
                    window.find("knowledge-open-map").label(),
                    Some("See how things connect. 5 links")
                );
                for (button, content) in [
                    ("knowledge-files", "index-folder"),
                    ("knowledge-relationships", "open-knowledge-map"),
                    ("knowledge-relationships", "knowledge-saved-browser"),
                    ("knowledge-memories", "knowledge-memory-toggle"),
                    ("knowledge-people", "people-empty"),
                    ("knowledge-happened", "knowledge-look-patterns"),
                    ("knowledge-help", "knowledge-intro"),
                ] {
                    knowledge_support::open(window, button, cx);
                    knowledge_support::reveal(window, content, cx);
                    let bounds = window.find(content).bounds();
                    assert!(
                        bounds.left() >= px(0.) && bounds.right() <= px(width),
                        "{content} at {scale}%: {bounds:?}"
                    );
                    assert!(
                        window.find("knowledge-overview").visible(),
                        "the way back stays in sight"
                    );
                }
                window.click("knowledge-overview", cx);
                knowledge_support::reveal(window, "explore-query", cx);
                let search = window.find("explore-query").bounds();
                assert!(search.left() >= px(0.) && search.right() <= px(width));
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn memory_search_consent_discloses_destination_and_fits_each_layout(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{ScrollDelta, point};
    use sovra_core::{
        Command, Event, MemoryAction, MemoryEvent, MemoryReviewEvent, MemoryReviewResult, models::*,
    };
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let mut connection = ModelConnection::new("search", ProviderKind::OpenAiCompatible);
            connection.base_url = "https://embedding.example/v1".into();
            connection.manual_models.push(ModelInfo {
                id: "embed-v1".into(),
                output_modalities: vec!["embeddings".into()],
                ..Default::default()
            });
            let target =
                ModelDestination::for_embeddings(&connection, &connection.manual_models[0])
                    .unwrap();
            events
                .send_blocking(Event::Models(ModelEvent::Loaded {
                    connections: vec![connection],
                    // The saved settings bring the text size with them.
                    preferences: ModelPreferences {
                        interface_scale: InterfaceScale::from_percent(scale),
                        ..ModelPreferences::default()
                    },
                }))
                .unwrap();
            cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Knowledge, cx)));
            while let Ok(command) = commands.try_recv() {
                if let Command::Memory(command) = command {
                    assert!(matches!(command.action, MemoryAction::List(_)));
                    events
                        .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                            request_id: command.request_id,
                            result: Ok(MemoryReviewResult::Page(sovra_core::MemoryPage::default())),
                        })))
                        .unwrap();
                }
            }
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                knowledge_support::open(window, "knowledge-memories", cx);
                knowledge_support::reveal(window, "memory-open-meaning", cx);
                window.click("memory-open-meaning", cx);
                window.render_frame(cx);
                for id in [gpui_kit::ElementId::from("memory-choose-semantic"), ("memory-enable-semantic", 0usize).into()] {
                    for _ in 0..100 {
                        let choice = window.find(id.clone());
                        if choice.visible() && choice.bounds().top() > px(60.) && choice.bounds().bottom() < px(height - 60.) { break; }
                        let dy = if choice.bounds().top() <= px(60.) { 80. } else { -80. };
                        window.scroll("sovra-knowledge-view", ScrollDelta::Pixels(point(px(0.), px(dy))), cx);
                    }
                    let choice = window.find(id.clone());
                    assert!(choice.visible(), "{width}@{scale}: {choice:?}");
                    let page = window.find("memory-browser").bounds();
                    assert!(choice.bounds().right() <= page.right());
                    if id == gpui_kit::ElementId::from(("memory-enable-semantic", 0usize)) {
                        let destination = window.find("memory-semantic-destination-0");
                        assert_eq!(destination.label(), Some(target.base_url.as_str()));
                        assert!(destination.bounds().right() <= page.right());
                        assert!(!std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Memory(command) if matches!(command.action, MemoryAction::ConfigureSemantic(_)))));
                    }
                    window.click(id, cx);
                    window.render_frame(cx);
                }
                let command = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command { Command::Memory(command) => Some(command), _ => None }).unwrap();
                assert_eq!(command.action, MemoryAction::ConfigureSemantic(Some(sovra_core::MemorySearchHelper::Service(target.clone()))));
            }).unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_built_in_search_helper_is_offered_first_and_shown_while_in_use(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{ScrollDelta, point};
    use sovra_core::{
        Command, Event, MemoryAction, MemoryEvent, MemoryReviewEvent, MemoryReviewResult,
        MemorySearchHelper, MemorySemanticPhase, MemorySemanticSetting, MemorySemanticState,
        MemorySemanticStatus, models::InterfaceScale,
    };
    let built_in = MemorySearchHelper::BuiltIn {
        model: "small@1".into(),
    };
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            // This copy of Sovra carries a helper, and search by meaning is off.
            events
                .send_blocking(Event::Memory(MemoryEvent::Semantic(MemorySemanticStatus {
                    state: MemorySemanticState {
                        generation: 1,
                        setting: None,
                    },
                    phase: MemorySemanticPhase::Disabled,
                    built_in: Some("small@1".into()),
                })))
                .unwrap();
            cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Knowledge, cx)));
            while let Ok(command) = commands.try_recv() {
                if let Command::Memory(command) = command {
                    assert!(matches!(command.action, MemoryAction::List(_)));
                    events
                        .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                            request_id: command.request_id,
                            result: Ok(MemoryReviewResult::Page(sovra_core::MemoryPage::default())),
                        })))
                        .unwrap();
                }
            }
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            // Scrolls a control into the part of the page that is not under a bar.
            let bring =
                |window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App| {
                    for _ in 0..100 {
                        let found = window.find(id);
                        if found.visible()
                            && found.bounds().top() > px(60.)
                            && found.bounds().bottom() < px(height - 60.)
                        {
                            break;
                        }
                        let dy = if found.bounds().top() <= px(60.) {
                            80.
                        } else {
                            -80.
                        };
                        window.scroll(
                            "sovra-knowledge-view",
                            ScrollDelta::Pixels(point(px(0.), px(dy))),
                            cx,
                        );
                    }
                    let found = window.find(id);
                    assert!(found.visible(), "{id} at {width}@{scale}: {found:?}");
                    let page = window.find("memory-browser").bounds();
                    assert!(
                        found.bounds().right() <= page.right(),
                        "{id} at {width}@{scale}"
                    );
                };
            let request_id = cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                knowledge_support::open(window, "knowledge-memories", cx);
                knowledge_support::reveal(window, "memory-open-meaning", cx);
                window.click("memory-open-meaning", cx);
                window.render_frame(cx);
                bring(window, "memory-choose-semantic", cx);
                window.click("memory-choose-semantic", cx);
                window.render_frame(cx);
                bring(window, "memory-enable-built-in", cx);
                let place = window.find("memory-semantic-built-in");
                assert!(
                    place
                        .label()
                        .is_some_and(|label| label.contains("Nothing is sent anywhere")),
                    "{width}@{scale}: {place:?}"
                );
                let page = window.find("memory-browser").bounds();
                assert!(place.bounds().right() <= page.right());
                assert!(!std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Memory(command) if matches!(command.action, MemoryAction::ConfigureSemantic(_)))));
                window.click("memory-enable-built-in", cx);
                window.render_frame(cx);
                let command = std::iter::from_fn(|| commands.try_recv().ok())
                    .find_map(|command| match command {
                        Command::Memory(command) => Some(command),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(
                    command.action,
                    MemoryAction::ConfigureSemantic(Some(built_in.clone()))
                );
                command.request_id
            })
            .unwrap();
            // In use: named as the current helper, and not offered a second time.
            let chosen = MemorySemanticState {
                generation: 2,
                setting: Some(MemorySemanticSetting {
                    generation: 2,
                    target: built_in.clone(),
                    dimension: None,
                }),
            };
            events
                .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                    request_id,
                    result: Ok(MemoryReviewResult::Semantics(chosen)),
                })))
                .unwrap();
            events
                .send_blocking(Event::Memory(MemoryEvent::Semantic(MemorySemanticStatus {
                    state: MemorySemanticState {
                        generation: 2,
                        setting: Some(MemorySemanticSetting {
                            generation: 2,
                            target: built_in.clone(),
                            dimension: Some(2),
                        }),
                    },
                    phase: MemorySemanticPhase::Ready,
                    built_in: Some("small@1".into()),
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                bring(window, "memory-disable-semantic", cx);
                let current = window.find("memory-current-destination");
                assert!(
                    current
                        .label()
                        .is_some_and(|label| label.contains("Runs on this computer")),
                    "{width}@{scale}: {current:?}"
                );
                bring(window, "memory-choose-semantic", cx);
                window.click("memory-choose-semantic", cx);
                window.render_frame(cx);
                assert!(window.try_find("memory-semantic-chooser").is_some());
                assert!(window.try_find("memory-enable-built-in").is_none());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn knowledge_tab_shows_the_memory_story_not_the_chat(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));

    let mut shell_entity = None;
    // Tall enough that the whole example, including the times, is on screen.
    let window = cx.open_window(size(px(1280.), px(2400.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell_entity.unwrap();
    let story = memory_explanation();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-knowledge", cx);
        window.render_frame(cx);
        knowledge_support::open(window, "knowledge-help", cx);
        window.render_frame(cx);

        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Knowledge);
        assert!(window.find("sovra-knowledge-view").visible());
        assert!(window.try_find("sovra-chat-main").is_none());
        assert!(window.try_find("chat-composer-input").is_none());
        assert!(window.try_find("chat-scroll-area").is_none());
        // What a person needs to know comes first, and the example is marked as one.
        for (index, topic) in story.topics.iter().enumerate() {
            let told = window.find(("knowledge-topic", index));
            assert!(told.visible(), "topic {index} is not visible");
            assert!(told.label().is_some_and(|label| label.contains(topic.body)));
        }
        assert!(window.find("knowledge-guide-about-you").visible());
        assert!(window.find("knowledge-guide-add-folder").visible());
        assert_eq!(
            window.find("knowledge-example-notice").label(),
            Some(story.example_notice)
        );

        let mut story_text = String::new();
        for (index, step) in story.steps.iter().enumerate() {
            let snapshot = window.find(("knowledge-step", index));
            assert!(snapshot.visible(), "step {index} is not visible");
            let label = snapshot.label().unwrap_or("");
            assert!(
                label.contains(step.heading),
                "step {index} label missing heading: {label}"
            );
            assert!(
                label.contains(step.body),
                "step {index} label missing body: {label}"
            );
            story_text.push_str(label);
            story_text.push(' ');
        }
        let story_text = story_text.to_ascii_lowercase();
        assert!(
            story_text.contains("record"),
            "lifecycle text missing record: {story_text}"
        );
        assert!(
            story_text.contains("sovra notes a detail"),
            "lifecycle text missing the noted detail: {story_text}"
        );
        assert!(
            story_text.contains("a new detail takes its place"),
            "lifecycle text missing the replacement: {story_text}"
        );
        assert!(
            story_text.contains("the earlier one is kept") && story_text.contains("as history"),
            "lifecycle text missing the kept history: {story_text}"
        );

        let about_snapshot = window.find("knowledge-about");
        let about = about_snapshot.label().unwrap_or("").to_owned();
        for belief in story.beliefs {
            for name in belief.about {
                assert!(about.contains(name), "about text missing {name}: {about}");
            }
        }
        let search_snapshot = window.find("knowledge-search");
        let search = search_snapshot.label().unwrap_or("").to_ascii_lowercase();
        assert!(search.contains("meaning"), "{search}");
        assert!(search.contains("word"), "{search}");

        assert!(window.try_find("knowledge-times").is_none());
        window.click("knowledge-times-toggle", cx);
        window.render_frame(cx);
        let times = window.find("knowledge-times");
        assert!(times.visible());
        let times_label = times.label().unwrap_or("");
        for note in story.times {
            assert!(
                times_label.contains(note.heading),
                "times missing {}: {times_label}",
                note.heading
            );
        }
        let finer = window.find("knowledge-finer");
        for point in story.finer {
            assert!(finer.label().is_some_and(|label| label.contains(point)));
        }
        window.click("knowledge-guide-about-you", cx);
        window.render_frame(cx);
        assert!(window.try_find("knowledge-guide").is_none());
        assert!(window.try_find("knowledge-about-you").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn semantic_folder_choice_discloses_the_destination_and_fits_each_layout(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{ScrollDelta, point};
    use sovra_core::{Command, Event, file_index::*, models::*};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let mut connection = ModelConnection::new("local", ProviderKind::Ollama);
        connection.manual_models.push(ModelInfo {
            id: "embed-v1".into(),
            output_modalities: vec!["embeddings".into()],
            ..ModelInfo::default()
        });
        let target =
            semantic::EmbeddingTarget::for_embeddings(&connection, &connection.manual_models[0])
                .unwrap();
        events
            .send_blocking(Event::Models(ModelEvent::Loaded {
                connections: vec![connection],
                preferences: ModelPreferences::default(),
            }))
            .unwrap();
        events
            .send_blocking(Event::FileIndex(IndexEvent::Roots(vec![IndexedRoot {
                id: "folder".into(),
                path: "/chosen/documents".into(),
                status: IndexStatus::Ready,
                progress: IndexProgress::default(),
                issues: vec![],
                completed_at: Some(1),
                auto_refresh: false,
                scan_options: ScanOptions::default(),
                train_ok: false,
            }])))
            .unwrap();
        events
            .send_blocking(Event::FileIndex(IndexEvent::SearchHelper(Some(
                "local@1".into(),
            ))))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Knowledge, cx));
                window.render_frame(cx);
                window.scroll(
                    "sovra-knowledge-view",
                    ScrollDelta::Pixels(point(px(0.), px(5000.))),
                    cx,
                );
                if window.try_find("file-index-panel").is_none() {
                    knowledge_support::open(window, "knowledge-files", cx);
                }
                window.render_frame(cx);
                // The choice is in the settings of the folder, once it is open.
                let choices = if window.try_find("choose-semantic-folder").is_some() {
                    vec!["choose-semantic-folder"]
                } else {
                    vec![
                        "browse-index-folder",
                        "index-details-folder",
                        "choose-semantic-folder",
                    ]
                };
                for id in choices {
                    for _ in 0..80 {
                        window.render_frame(cx);
                        let choice = window.find(id);
                        let viewport = window.find("sovra-knowledge-view").bounds();
                        if choice.visible()
                            && choice.bounds().bottom() < viewport.bottom()
                            && choice.bounds().top() > viewport.top()
                        {
                            break;
                        }
                        let dy = if choice.bounds().top() <= viewport.top() {
                            60.
                        } else {
                            -60.
                        };
                        window.scroll(
                            "sovra-knowledge-view",
                            ScrollDelta::Pixels(point(px(0.), px(dy))),
                            cx,
                        );
                    }
                    window.click(id, cx);
                }
                window.render_frame(cx);
                assert!(window.try_find("semantic-chooser").is_some());
                while let Ok(command) = commands.try_recv() {
                    assert!(!matches!(
                        command,
                        Command::FileIndex(IndexCommand::ConfigureSemantic { .. })
                    ));
                }
                for _ in 0..40 {
                    let choice = window.find(("enable-semantic", 0usize));
                    if choice.visible()
                        && choice.bounds().bottom() < px(height - 60.)
                        && choice.bounds().top() > px(60.)
                    {
                        break;
                    }
                    window.scroll(
                        "sovra-knowledge-view",
                        ScrollDelta::Pixels(point(px(0.), px(-80.))),
                        cx,
                    );
                }
                let choice = window.find(("enable-semantic", 0usize));
                assert!(choice.visible(), "{width}@{scale}: {choice:?}");
                let page = window.find("file-index-panel").bounds();
                assert!(choice.bounds().right() <= page.right());
                let destination = window.find("semantic-destination-0");
                assert_eq!(destination.label(), Some(target.base_url.as_str()));
                assert!(destination.bounds().right() <= page.right());
                window.click(("enable-semantic", 0usize), cx);
                let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
                assert!(
                    sent.contains(&Command::FileIndex(IndexCommand::ConfigureSemantic {
                        root_id: "folder".into(),
                        target: Some(target.clone().into())
                    }))
                );
                knowledge_support::reveal(window, "choose-semantic-folder", cx);
                window.click("choose-semantic-folder", cx);
                knowledge_support::reveal(window, "folder-enable-built-in", cx);
                window.click("folder-enable-built-in", cx);
                let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
                assert!(
                    sent.contains(&Command::FileIndex(IndexCommand::ConfigureSemantic {
                        root_id: "folder".into(),
                        target: Some(semantic::FolderSearchHelper::BuiltIn {
                            model: "local@1".into()
                        }),
                    })),
                    "the local choice works without a memory service"
                );
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn live_memory_status_and_service_disclosure_fit_all_layouts(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use sovra_core::{Event, MemoryEvent, MemoryStatus, models::InterfaceScale};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (client, _, events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            for (status, says) in [
                (MemoryStatus::Working, "is reading your last message"),
                (MemoryStatus::Paused, "Remembering is off"),
                (
                    MemoryStatus::Failed("Remembering could not save this result.".into()),
                    "could not read your last message",
                ),
            ] {
                events
                    .send_blocking(Event::Memory(MemoryEvent::Status(status.clone())))
                    .unwrap();
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Knowledge, cx));
                    window.render_frame(cx);
                    if window.try_find("conversation-memory-status").is_none() {
                        knowledge_support::open(window, "knowledge-memories", cx);
                    }
                    knowledge_support::reveal(window, "conversation-memory-status", cx);
                    window.render_frame(cx);
                    let card = window.find("memory-working-status");
                    assert!(card.visible());
                    assert!(card.label().unwrap().contains(says));
                    assert!(card.bounds().right() <= px(width));
                    let problem = window.try_find("memory-status-problem");
                    if let MemoryStatus::Failed(reason) = &status {
                        assert_eq!(problem.unwrap().label(), Some(reason.as_str()));
                    } else {
                        assert!(problem.is_none());
                    }
                    knowledge_support::reveal(window, "knowledge-memory-where", cx);
                    let place = window.find("knowledge-memory-where");
                    assert!(place.label().unwrap().contains("kept on this computer"));
                    assert!(place.label().unwrap().contains("AI service you chose"));
                    assert!(place.bounds().right() <= px(width));
                    assert_eq!(shell.read(cx).workspace().memory_status, status);
                })
                .unwrap();
            }
        }
    }
}
