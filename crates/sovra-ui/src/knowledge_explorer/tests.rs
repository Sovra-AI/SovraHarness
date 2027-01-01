//! What a person sees and presses while they search, with the answers scripted.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use super::*;
use gpui_kit::component::Root;
use gpui_kit::{
    ElementId, Pixels, ScrollDelta, TestAppContext, WindowHandle, point, px, size,
    test::TestWindowExt as _,
};
use sovra_core::{
    EpisodeId, MemoryReviewEvent, NavTab, Timestamp,
    connections::ConnectionEvent,
    file_index::{IndexCommand, IndexProgress, PassageRef, ScanOptions},
    knowledge_analysis::Excerpt,
    people::Person,
    projects::Project,
};
use sovra_runtime::Client;

struct Page {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

impl Page {
    fn open(cx: &mut TestAppContext) -> Self {
        Self::sized(1280., 820., cx)
    }

    fn sized(width: f32, height: f32, cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(
            size(Pixels::from(width), Pixels::from(height)),
            |window, cx| {
                let view = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell
                });
                shell = Some(view.clone());
                Root::new(view, window, cx)
            },
        );
        let page = Self {
            window,
            shell: shell.unwrap(),
            commands,
            events,
        };
        page.draw(cx);
        page
    }

    fn on<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window.into(), |_, window, cx| act(window, cx))
            .unwrap()
    }

    /// Two frames: what is measured in the first is used in the second.
    fn draw(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        self.on(cx, |window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        });
        cx.run_until_parked();
    }

    fn wait(&self, milliseconds: u64, cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        self.draw(cx);
    }

    fn write(&self, words: &str, cx: &mut TestAppContext) {
        self.on(cx, |window, cx| {
            window.click("explore-query", cx);
            window.input(words, cx);
        });
        self.draw(cx);
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.on(cx, |window, cx| window.press(key, cx));
        self.draw(cx);
    }

    /// Presses a control where it stands on the page.
    fn click(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.reach(id.clone(), cx);
        self.on(cx, |window, cx| window.click(id, cx));
        self.draw(cx);
    }

    fn reach(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        for _ in 0..40 {
            self.draw(cx);
            let there = self.on(cx, |window, cx| {
                let target = window.find(id.clone()).bounds().center();
                let page = window.find("sovra-knowledge-view").bounds();
                let bar = window
                    .try_find("knowledge-search-bar")
                    .map(|bar| bar.bounds());
                if bar.is_some_and(|bar| bar.contains(&target)) {
                    // Part of the bar, or hidden under it: only the first is pressed.
                    let on_bar: [ElementId; 2] =
                        ["explore-query".into(), "explore-settings".into()];
                    if on_bar.contains(&id) {
                        return true;
                    }
                }
                let top = bar.map_or(page.top(), |bar| bar.bottom().max(page.top()));
                if target.y > top && target.y < page.bottom() {
                    return true;
                }
                window.scroll(
                    "sovra-knowledge-view",
                    ScrollDelta::Pixels(point(px(0.), page.center().y - target.y)),
                    cx,
                );
                false
            });
            if there {
                return;
            }
        }
        panic!("{id:?} cannot be reached");
    }

    fn there(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> bool {
        let id = id.into();
        self.on(cx, |window, _| window.try_find(id).is_some())
    }

    fn label(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> String {
        let id = id.into();
        self.on(cx, |window, _| {
            window.find(id).label().unwrap_or_default().to_owned()
        })
    }

    /// Every search that was sent since the last time.
    fn sent(&self) -> Vec<ExploreRequest> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Explore(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    fn one_sent(&self) -> ExploreRequest {
        let mut sent = self.sent();
        assert_eq!(sent.len(), 1, "{sent:?}");
        sent.remove(0)
    }

    fn tell(&self, event: Event, cx: &mut TestAppContext) {
        self.events.send_blocking(event).unwrap();
        self.draw(cx);
    }

    fn answer(&self, id: u64, excerpts: Vec<Excerpt>, cx: &mut TestAppContext) {
        let report = Exploration::from_excerpts(
            excerpts,
            &AnalysisOptions::default(),
            &sovra_core::LocalZone::utc(),
            vec![],
        )
        .unwrap();
        self.tell(
            Event::Explored {
                request_id: id,
                result: Ok(report),
            },
            cx,
        );
    }

    fn fail(&self, id: u64, why: &str, cx: &mut TestAppContext) {
        self.tell(
            Event::Explored {
                request_id: id,
                result: Err(why.into()),
            },
            cx,
        );
    }

    /// Searches and answers, the way most tests start.
    fn search(&self, words: &str, excerpts: Vec<Excerpt>, cx: &mut TestAppContext) {
        self.write(words, cx);
        self.press("enter", cx);
        let id = self.one_sent().id;
        self.answer(id, excerpts, cx);
    }

    /// The names of the results on screen, as they are read out.
    fn names(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.on(cx, |window, _| {
            (0..40usize)
                .filter_map(|place| window.try_find(("explore-source", place)))
                .filter_map(|line| Some(line.label()?.split(". ").next()?.to_owned()))
                .collect()
        })
    }
}

fn file(path: &str, wording: &str) -> Excerpt {
    Excerpt {
        mask: None,
        citation: Citation::File {
            reference: PassageRef {
                root_id: "recipes".into(),
                file_id: path.into(),
                version_id: "v".into(),
                ordinal: 0,
            },
            observed: 1,
        },
        title: path.into(),
        provenance: "Indexed file · lines 1–2".into(),
        wording: wording.into(),
        first_line: 1,
    }
}

fn said(wording: &str) -> Excerpt {
    Excerpt {
        mask: None,
        citation: Citation::User {
            source_id: EpisodeId("episode:1".into()),
            citation: String::new(),
            recorded: Timestamp(1),
        },
        title: "Your statement".into(),
        provenance: "Original statement · mem:1".into(),
        wording: wording.into(),
        first_line: 1,
    }
}

fn project(name: &str, wording: &str) -> Excerpt {
    Excerpt {
        mask: None,
        citation: Citation::Project {
            id: "garden".into(),
            node: format!("project:{name}"),
            updated: Timestamp(1),
        },
        title: name.into(),
        provenance: format!("{name} · Project"),
        wording: wording.into(),
        first_line: 1,
    }
}

fn saved(name: &str, wording: &str) -> Excerpt {
    Excerpt::artifact(name.into(), Timestamp(1), name.into(), wording, 0)
}

fn folder(status: IndexStatus, completed_at: Option<u64>) -> IndexedRoot {
    IndexedRoot {
        id: "recipes".into(),
        path: "/home/person/Recipes".into(),
        status,
        progress: IndexProgress::default(),
        issues: vec![],
        completed_at,
        auto_refresh: true,
        scan_options: ScanOptions::default(),
        train_ok: false,
    }
}

fn folders(status: IndexStatus, completed_at: Option<u64>) -> Event {
    Event::FileIndex(IndexEvent::Roots(vec![folder(status, completed_at)]))
}

fn projects_changed() -> Event {
    let garden: Project = serde_json::from_str(
        r#"{"id":"garden","revision":1,"name":"Garden party","created_at":0,"updated_at":0}"#,
    )
    .unwrap();
    Event::Projects(ProjectEvent::Loaded(vec![garden]))
}

fn mixed() -> Vec<Excerpt> {
    vec![
        file("cakes/lemon.txt", "Mia likes lemon cake"),
        file("cakes/plum.txt", "Plum cake for Mia"),
        said("Mia's birthday is 4 May"),
        project("Garden party", "Ask Mia about the cake"),
        saved("Invitation", "Dear Mia"),
    ]
}

#[gpui_kit::test]
fn typing_waits_for_the_last_letter_and_sends_one_search(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.write("j", cx);
    page.wait(200, cx);
    page.write("u", cx);
    page.wait(200, cx);
    page.write("niper", cx);
    page.wait(200, cx);
    assert!(page.sent().is_empty(), "still typing");
    assert!(page.there("knowledge-home", cx), "the page has not moved");
    page.wait(120, cx);
    let first = page.one_sent();
    assert_eq!(first.query, "juniper");
    // Enter does not wait, and the wait it makes useless sends nothing more.
    page.write(" cake", cx);
    page.press("enter", cx);
    let second = page.one_sent();
    assert_eq!(second.query, "juniper cake");
    page.press("enter", cx);
    assert!(
        page.sent().is_empty(),
        "the same search is not started over"
    );
    assert_ne!(first.id, second.id);
    page.wait(2_000, cx);
    assert_eq!(page.sent(), []);
}

#[gpui_kit::test]
fn a_late_answer_to_older_words_is_dropped(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.write("lemon", cx);
    page.wait(310, cx);
    let old = page.one_sent();
    page.write(" cake", cx);
    // Dropped already while nothing newer has been sent.
    page.answer(old.id, vec![file("old.txt", "lemon")], cx);
    assert_eq!(page.names(cx), [] as [String; 0]);
    page.wait(310, cx);
    let new = page.one_sent();
    page.answer(old.id, vec![file("old.txt", "lemon")], cx);
    assert_eq!(page.names(cx), [] as [String; 0]);
    page.answer(new.id, vec![file("new.txt", "lemon cake")], cx);
    assert_eq!(page.names(cx), ["new.txt"]);
    page.fail(old.id, "Too late.", cx);
    assert!(!page.there("explore-problem", cx));
}

#[gpui_kit::test]
fn old_results_stay_until_the_new_ones_are_there(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("lemon", vec![file("lemon.txt", "lemon")], cx);
    assert!(!page.there("explore-renewing", cx));
    assert_eq!(
        page.label("explore-status", cx),
        "1 thing found for “lemon”"
    );
    page.write(" cake", cx);
    for _ in 0..4 {
        assert_eq!(page.names(cx), ["lemon.txt"], "never an empty flash");
        assert!(page.there("explore-renewing", cx), "and it says so quietly");
        assert_eq!(
            page.label("explore-status", cx),
            "1 thing found for “lemon”",
            "the count is not read out again for a letter"
        );
        page.wait(200, cx);
    }
    let id = page.one_sent().id;
    page.answer(
        id,
        vec![file("a.txt", "lemon cake"), file("b.txt", "lemon cake")],
        cx,
    );
    assert_eq!(page.names(cx), ["a.txt", "b.txt"]);
    assert!(!page.there("explore-renewing", cx));
    assert_eq!(
        page.label("explore-status", cx),
        "2 things found for “lemon cake”"
    );
}

#[gpui_kit::test]
fn the_home_page_gives_way_once_and_is_back_with_an_empty_box(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.write("lemon", cx);
    page.wait(310, cx);
    assert!(page.there("knowledge-home", cx), "most answers come sooner");
    page.wait(510, cx);
    assert!(page.there("knowledge-results", cx));
    assert_eq!(
        page.label("explore-status", cx),
        "Searching everything Sovra knows…"
    );
    let id = page.one_sent().id;
    page.answer(id, vec![file("lemon.txt", "lemon")], cx);
    page.on(cx, |window, cx| {
        window.click("explore-query", cx);
        for _ in 0.."lemon".len() {
            window.press("backspace", cx);
        }
    });
    page.draw(cx);
    assert!(page.there("knowledge-home", cx), "at once");
    page.wait(2_000, cx);
    assert_eq!(page.sent(), []);
    assert!(page.there("knowledge-home", cx));
}

#[gpui_kit::test]
fn an_empty_search_keeps_the_results(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    // With nothing in the box nothing happens.
    page.on(cx, |window, cx| window.click("explore-query", cx));
    page.press("enter", cx);
    assert_eq!(page.sent(), []);
    assert!(page.there("knowledge-home", cx));
    page.search("lemon", vec![file("lemon.txt", "lemon")], cx);
    // A space asks for nothing new.
    page.write("  ", cx);
    page.wait(1_000, cx);
    assert_eq!(page.sent(), []);
    assert_eq!(page.names(cx), ["lemon.txt"]);
    assert!(!page.there("explore-renewing", cx));
}

/// Regression: what a helper is told about a search stood word for word under
/// what a person had searched for, also when no folder was ever added.
#[gpui_kit::test]
fn how_files_were_searched_is_said_plainly_and_only_with_a_folder(cx: &mut TestAppContext) {
    use sovra_core::file_index::semantic;
    let page = Page::open(cx);
    let notices = || {
        vec![
            semantic::vector_off_notice().to_owned(),
            semantic::empty_result_notice().to_owned(),
        ]
    };
    let search = |words: &str, excerpts: Vec<Excerpt>, cx: &mut TestAppContext| {
        page.write(words, cx);
        page.press("enter", cx);
        let id = page.one_sent().id;
        let result = Exploration::from_excerpts(
            excerpts,
            &AnalysisOptions::default(),
            &sovra_core::LocalZone::utc(),
            notices(),
        )
        .unwrap();
        page.tell(
            Event::Explored {
                request_id: id,
                result: Ok(result),
            },
            cx,
        );
    };
    search("mia", vec![], cx);
    assert!(page.there("explore-nothing", cx));
    assert!(!page.there(("explore-summary", 0usize), cx));

    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    search(" lemon", mixed(), cx);
    assert_eq!(
        page.label(("explore-summary", 0usize), cx),
        "Search by meaning is off for your folders. Your files were searched for the words alone."
    );
    assert!(!page.there(("explore-summary", 1usize), cx));
}

#[gpui_kit::test]
fn a_change_elsewhere_keeps_the_results_and_the_running_search(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    page.search("mia", mixed(), cx);
    let before = page.names(cx);
    assert!(!page.there("explore-changed", cx));
    // A folder that is only being looked through has changed nothing yet, and the
    // same reading told twice is no news.
    page.tell(folders(IndexStatus::Scanning, Some(1)), cx);
    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    assert!(!page.there("explore-changed", cx));
    page.tell(folders(IndexStatus::Ready, Some(2)), cx);
    assert_eq!(page.names(cx), before);
    assert_eq!(
        page.label("explore-changed", cx),
        "Something has changed since this search."
    );
    page.click("explore-again", cx);
    let running = page.one_sent();
    assert!(!page.there("explore-changed", cx), "it is being done");
    page.tell(projects_changed(), cx);
    assert!(page.sent().is_empty(), "the search goes on");
    page.answer(running.id, mixed(), cx);
    assert_eq!(page.names(cx), before);
    assert!(
        page.there("explore-changed", cx),
        "what it read may be older than the change"
    );
}

#[gpui_kit::test]
fn a_search_that_was_overtaken_is_asked_again_by_itself_once(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.write("mia", cx);
    page.press("enter", cx);
    let first = page.one_sent();
    let overtaken = "Projects changed during this search. Search again for current wording.";
    page.tell(projects_changed(), cx);
    page.fail(first.id, overtaken, cx);
    let second = page.one_sent();
    assert_eq!(second.query, "mia");
    assert!(!page.there("explore-problem", cx));
    page.tell(projects_changed(), cx);
    page.fail(second.id, overtaken, cx);
    assert!(page.sent().is_empty(), "not for ever");
    assert!(page.label("explore-problem", cx).contains("did not finish"));
    page.click("explore-retry", cx);
    let third = page.one_sent();
    page.answer(third.id, mixed(), cx);
    assert!(!page.there("explore-problem", cx));
}

#[gpui_kit::test]
fn what_is_about_you_leaves_at_once_when_it_may_not_be_shown(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("mia", mixed(), cx);
    let about = "Mia's birthday is 4 May".to_owned();
    assert!(page.names(cx).contains(&about));
    page.tell(projects_changed(), cx);
    assert!(page.names(cx).contains(&about), "that was no reason");
    page.click("explore-again", cx);
    let running = page.one_sent();
    page.tell(Event::Memory(MemoryEvent::Status(MemoryStatus::Paused)), cx);
    assert!(!page.names(cx).contains(&about));
    assert_eq!(page.names(cx).len(), 4, "the others stay");
    // The answer on its way was read while it still could be.
    page.answer(running.id, mixed(), cx);
    assert!(!page.names(cx).contains(&about));
    assert_eq!(page.names(cx).len(), 4);
}

#[gpui_kit::test]
fn a_removed_detail_leaves_and_the_open_file_stays_open(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("mia", mixed(), cx);
    let names = page.names(cx);
    let plum = names.iter().position(|name| name == "plum.txt").unwrap();
    page.click(("explore-source", plum), cx);
    page.tell(
        Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
            request_id: 77,
            result: Ok(MemoryReviewResult::SourceStopped(EpisodeId(
                "episode:1".into(),
            ))),
        })),
        cx,
    );
    assert!(
        !page
            .names(cx)
            .contains(&"Mia's birthday is 4 May".to_owned())
    );
    let place = page
        .names(cx)
        .iter()
        .position(|name| name == "plum.txt")
        .unwrap();
    assert_eq!(
        page.label(("explore-source-wording", place), cx),
        "Plum cake for Mia"
    );
}

#[gpui_kit::test]
fn the_best_match_comes_first_and_the_list_can_be_kept_to_one_group(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    let mut excerpts = vec![said("Mia's birthday is 4 May, and the cake is lemon")];
    excerpts.extend((0..6).map(|i| file(&format!("cake-{i}.txt"), "cake")));
    page.search("mia lemon cake", excerpts, cx);
    assert!(page.there("explore-best-title", cx));
    assert!(page.there("explore-files-title", cx));
    assert!(
        !page.there("explore-about-you-title", cx),
        "the one detail is the best match already"
    );
    assert_eq!(page.names(cx).len(), 4, "the best and three files");
    page.on(cx, |window, _| {
        let choice = |i: usize| window.find(("explore-filter", i));
        assert_eq!(choice(0).label(), Some("Everything, 7 found"));
        assert_eq!(choice(0).checked(), Some(true));
        assert_eq!(choice(1).label(), Some("About you, 1 found"));
        assert_eq!(choice(2).label(), Some("Files, 6 found"));
        for (i, name) in [(3, "People"), (4, "Projects"), (5, "Saved work")] {
            assert_eq!(
                choice(i).label(),
                Some(format!("{name}, nothing found").as_str())
            );
            assert_eq!(choice(i).disabled(), Some(true));
        }
    });
    page.click("explore-files-all", cx);
    assert_eq!(page.names(cx).len(), 6);
    page.on(cx, |window, _| {
        assert_eq!(
            window.find(("explore-filter", 2usize)).checked(),
            Some(true)
        );
    });
    assert!(page.sent().is_empty(), "choosing is not searching");
    // A choice with nothing in it this time hides nothing.
    page.write("s", cx);
    page.press("enter", cx);
    page.answer(page.one_sent().id, vec![said("Cakes")], cx);
    assert_eq!(page.names(cx), ["Cakes"]);
    page.write("s", cx);
    page.press("enter", cx);
    page.answer(
        page.one_sent().id,
        vec![said("Cakes"), file("cakess.txt", "x")],
        cx,
    );
    assert_eq!(page.names(cx), ["cakess.txt"], "and it is kept");
    page.click(("explore-filter", 0usize), cx);
    assert_eq!(page.names(cx).len(), 2);
}

#[gpui_kit::test]
fn a_result_opens_beside_the_list_or_under_its_line(cx: &mut TestAppContext) {
    for (width, beside) in [(1280., true), (700., false)] {
        let page = Page::sized(width, 820., cx);
        page.search("mia", mixed(), cx);
        page.click(("explore-source", 1usize), cx);
        assert_eq!(page.there("explore-beside", cx), beside, "{width}");
        assert_eq!(page.there(("explore-inside", 1usize), cx), !beside);
        assert!(page.there(("explore-source-wording", 1usize), cx));
        page.on(cx, |window, _| {
            assert_eq!(
                window.find(("explore-source", 1usize)).checked(),
                Some(true)
            );
        });
        page.click("explore-close", cx);
        assert!(!page.there(("explore-source-wording", 1usize), cx));
        // The same press closes it again.
        page.click(("explore-source", 1usize), cx);
        page.click(("explore-source", 1usize), cx);
        assert!(!page.there(("explore-source-wording", 1usize), cx));
    }
}

#[gpui_kit::test]
fn long_wording_opens_where_it_matches_and_all_of_it_is_one_press_away(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    let text = format!("{}\nThe lemon is here\nend", "filler\n".repeat(900));
    page.search("lemon", vec![file("long.txt", &text)], cx);
    page.click(("explore-source", 0usize), cx);
    let first = page.label(("explore-source-wording", 0usize), cx);
    assert!(first.starts_with("The lemon is here"), "{first}");
    page.click("explore-whole", cx);
    assert!(
        page.label(("explore-source-wording", 0usize), cx)
            .starts_with("filler")
    );
}

#[gpui_kit::test]
fn what_was_found_is_still_there_on_the_way_back(cx: &mut TestAppContext) {
    let page = Page::sized(1280., 420., cx);
    page.tell(projects_changed(), cx);
    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    let mut people = PeopleBook::default();
    people.people.push(Person {
        id: "person-1".into(),
        name: "Mia Ito".into(),
        handles: vec![],
    });
    page.tell(
        Event::Connections(ConnectionEvent::PeopleChanged(people)),
        cx,
    );
    let mut excerpts = mixed();
    excerpts.extend((0..9).map(|i| file(&format!("mia-{i}.txt"), "Mia")));
    page.search("mia", excerpts, cx);
    page.click(("explore-filter", 2usize), cx);
    let place = page.on(cx, |window, _| {
        (0..40usize)
            .rev()
            .find(|place| window.try_find(("explore-source", *place)).is_some())
            .unwrap()
    });
    page.click(("explore-source", place), cx);
    let (names, line) = (
        page.names(cx),
        page.on(cx, |window, _| {
            window.find(("explore-source", place)).bounds().top()
        }),
    );
    let back_the_same = |page: &Page, cx: &mut TestAppContext| {
        assert!(page.sent().is_empty(), "nothing is searched again");
        assert_eq!(page.names(cx), names);
        assert!(page.there(("explore-source-wording", place), cx));
        page.on(cx, |window, _| {
            assert_eq!(
                window.find(("explore-filter", 2usize)).checked(),
                Some(true)
            );
            let now = window.find(("explore-source", place)).bounds().top();
            assert!(
                (now - line).abs() < Pixels::from(2.),
                "{now:?} was {line:?}"
            );
        });
    };
    // Another part of Sovra, and back.
    page.shell
        .update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
    page.draw(cx);
    page.shell
        .update(cx, |shell, cx| shell.select_tab(NavTab::Knowledge, cx));
    page.draw(cx);
    back_the_same(&page, cx);
    // The folder it is in, and back.
    page.click(("explore-folder", place), cx);
    assert!(!page.there("knowledge-results", cx));
    assert_eq!(
        page.label("knowledge-overview", cx),
        "Back to search results"
    );
    page.on(cx, |window, cx| window.click("knowledge-overview", cx));
    page.draw(cx);
    back_the_same(&page, cx);
}

#[gpui_kit::test]
fn the_way_back_from_a_record_leads_to_the_results(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("mia", mixed(), cx);
    let names = page.names(cx);
    let about = names
        .iter()
        .position(|name| name == "Mia's birthday is 4 May")
        .unwrap();
    page.click(("explore-source", about), cx);
    page.click(("explore-record", about), cx);
    assert_eq!(page.label("knowledge-title", cx), "About you");
    assert!(
        !page.there("memory-back-chat", cx),
        "the person did not come from a chat"
    );
    assert_eq!(
        page.label("knowledge-overview", cx),
        "Back to search results"
    );
    page.on(cx, |window, cx| window.click("knowledge-overview", cx));
    page.draw(cx);
    assert_eq!(page.label("knowledge-title", cx), "Knowledge");
    assert!(!page.there("sovra-memory-source-view", cx));
    assert_eq!(page.names(cx), names);
    assert!(page.there(("explore-opened", about), cx));
    assert!(page.sent().is_empty(), "nothing is searched again");
}

#[gpui_kit::test]
fn the_options_open_on_the_home_page_as_well(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.on(cx, |window, cx| window.click("explore-settings", cx));
    page.draw(cx);
    assert!(page.there("knowledge-home", cx));
    assert!(page.there("explore-options", cx));
    page.click(("explorer-language", 2usize), cx);
    assert!(page.sent().is_empty(), "there is nothing to search for yet");
    page.write("haus", cx);
    page.press("enter", cx);
    assert_eq!(page.one_sent().options.language, Language::German);
    // Escape closes the last thing that was opened.
    page.press("escape", cx);
    assert!(page.there("knowledge-home", cx));
    assert!(page.there("explore-options", cx));
    page.press("escape", cx);
    assert!(!page.there("explore-options", cx));
}

#[gpui_kit::test]
fn each_kind_of_result_goes_to_where_it_is(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.tell(projects_changed(), cx);
    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    let mut people = PeopleBook::default();
    people.people.push(Person {
        id: "person-1".into(),
        name: "Mia Ito".into(),
        handles: vec![],
    });
    page.tell(
        Event::Connections(ConnectionEvent::PeopleChanged(people)),
        cx,
    );
    page.search("mia", mixed(), cx);
    let found = page.shell.read_with(cx, |shell, _| {
        shell.explorer.shown.as_ref().unwrap().found.clone()
    });
    assert_eq!(found.len(), 6);
    for (place, one) in found.iter().enumerate() {
        page.click(("explore-source", place), cx);
        let button: ElementId = match one.at {
            FoundAt::Record(_) => ("explore-record", place).into(),
            FoundAt::File(_) => ("explore-folder", place).into(),
            FoundAt::Person(_) => ("explore-person", place).into(),
            FoundAt::Project(_) => ("explore-project", place).into(),
            FoundAt::SavedWork { .. } => ("explore-artifact", place).into(),
        };
        page.sent();
        page.click(button, cx);
        if matches!(one.at, FoundAt::File(_)) {
            let named = std::iter::from_fn(|| page.commands.try_recv().ok()).find_map(|command| {
                match command {
                    Command::FileIndex(IndexCommand::Browse { query, .. }) => {
                        query.filter.name_contains
                    }
                    _ => None,
                }
            });
            assert_eq!(
                named.as_ref(),
                Some(&one.title),
                "the list opens at the file"
            );
        }
        page.shell.update(cx, |shell, cx| {
            let tab = shell.state.active_tab;
            match &one.at {
                FoundAt::Record(_) => {
                    assert!(shell.knowledge.shows(KnowledgePlace::AboutYou));
                    assert!(shell.explorer.reading_personal_source);
                }
                FoundAt::File(_) => assert!(shell.knowledge.shows(KnowledgePlace::Folders)),
                FoundAt::Person(id) => {
                    assert!(shell.knowledge.shows(KnowledgePlace::People));
                    assert_eq!(shell.people_selected.as_ref(), Some(id));
                }
                FoundAt::Project(_) => assert_eq!(tab, NavTab::Projects),
                FoundAt::SavedWork { .. } => assert_ne!(tab, NavTab::Knowledge),
            }
            shell.select_tab(NavTab::Knowledge, cx);
            shell.open_knowledge(KnowledgePlace::Home, cx);
        });
        page.draw(cx);
        assert!(page.there("knowledge-results", cx), "{one:?}");
        assert!(page.there(("explore-opened", place), cx), "{one:?}");
    }
}

#[gpui_kit::test]
fn no_match_says_where_it_looked_and_what_helps(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("zebra crossing", vec![], cx);
    assert_eq!(
        page.label("explore-status", cx),
        "Nothing found for “zebra crossing”"
    );
    assert!(!page.there("explore-filters", cx));
    assert!(
        page.label("explore-nothing-where", cx)
            .contains("has not read a folder yet")
    );
    assert!(
        page.label("explore-nothing-help", cx)
            .contains("fewer words")
    );
    assert!(page.there("explore-add-folder", cx));
    assert!(!page.there("knowledge-folder-status", cx));
    page.tell(folders(IndexStatus::Scanning, None), cx);
    assert!(
        page.label("knowledge-folder-status", cx)
            .contains("More may turn up")
    );
    page.tell(Event::Memory(MemoryEvent::Status(MemoryStatus::Paused)), cx);
    let looked = page.label("explore-nothing-where", cx);
    assert!(looked.contains("Remembering is off"), "{looked}");
    page.tell(
        Event::Memory(MemoryEvent::Status(MemoryStatus::Unavailable)),
        cx,
    );
    let looked = page.label("explore-nothing-where", cx);
    assert!(looked.contains("could not look"), "{looked}");
    assert!(!looked.contains("Remembering is off"), "{looked}");
    page.tell(folders(IndexStatus::Ready, Some(1)), cx);
    assert!(!page.there("knowledge-folder-status", cx), "done is done");
}

#[gpui_kit::test]
fn a_failure_keeps_what_was_found_and_can_be_tried_again(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("lemon", vec![file("lemon.txt", "lemon")], cx);
    page.write(" cake", cx);
    page.press("enter", cx);
    page.fail(page.one_sent().id, "The saved index is busy.", cx);
    let problem = page.label("explore-problem", cx);
    assert!(problem.contains("The saved index is busy."), "{problem}");
    assert_eq!(page.names(cx), ["lemon.txt"]);
    page.click("explore-retry", cx);
    let again = page.one_sent();
    assert_eq!(again.query, "lemon cake");
    page.answer(again.id, vec![file("cake.txt", "lemon cake")], cx);
    assert_eq!(page.names(cx), ["cake.txt"]);
    assert!(!page.there("explore-problem", cx));
}

#[gpui_kit::test]
fn too_many_words_are_not_sent(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.on(cx, |window, cx| window.click("explore-query", cx));
    let query = page
        .shell
        .read_with(cx, |shell, _| shell.explorer.query.clone());
    page.on(cx, |window, cx| {
        query.update(cx, |query, cx| {
            query.set_value("lemon ".repeat(400), window, cx);
        });
    });
    page.press("enter", cx);
    assert_eq!(page.sent(), []);
    assert!(page.label("explore-problem", cx).contains("too long"));
}

#[gpui_kit::test]
fn search_options_search_again_and_rules_say_what_is_wrong_while_typing(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("lemon", vec![file("lemon.txt", "lemon")], cx);
    assert!(!page.there("explore-options", cx));
    page.click("explore-settings", cx);
    assert_eq!(
        page.label("explore-selected-language", cx),
        "Language of your files: English"
    );
    page.click(("explorer-language", 1usize), cx);
    let french = page.one_sent();
    assert_eq!(french.options.language, Language::French);
    assert_eq!(french.query, "lemon");
    page.click(("explorer-window", 1usize), cx);
    assert_eq!(page.one_sent().options.window_seconds, 3_600);
    page.click("explore-expert", cx);
    page.on(cx, |window, cx| window.click("explore-settings-json", cx));
    page.on(cx, |window, cx| window.input("{\"mask_radius\" 2}", cx));
    page.draw(cx);
    let told = page.label("explore-rules-told", cx);
    assert!(told.contains("not used yet"), "{told}");
    assert!(told.contains("line 1"), "{told}");
    page.wait(1_000, cx);
    assert!(
        page.sent().is_empty(),
        "rules with a fault are not searched with"
    );
    // Folded away they do not go unsaid, and the search box still works.
    page.click("explore-expert", cx);
    assert!(page.there("explore-rules-left-out", cx));
    page.write("s", cx);
    page.press("enter", cx);
    assert_eq!(
        page.one_sent().options.mask_radius,
        AnalysisOptions::default().mask_radius
    );
    page.click("explore-rules-open", cx);
    let rules = page
        .shell
        .read_with(cx, |shell, _| shell.explorer.rules.clone());
    page.on(cx, |window, cx| {
        rules.update(cx, |rules, cx| rules.set_value("", window, cx));
        window.click("explore-settings-json", cx);
        window.input("{\"mask_radius\": 2}", cx);
    });
    page.draw(cx);
    assert!(page.label("explore-rules-told", cx).contains("are used"));
    page.wait(310, cx);
    let with = page.one_sent().options;
    assert_eq!(
        (with.mask_radius, with.language, with.window_seconds),
        (2, Language::French, 3_600)
    );
}

#[gpui_kit::test]
fn the_keyboard_goes_into_the_results_and_escape_steps_back(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search("mia", mixed(), cx);
    page.press("down", cx);
    page.press("enter", cx);
    assert!(page.there(("explore-opened", 0usize), cx), "the first line");
    page.press("down", cx);
    page.press("enter", cx);
    assert!(
        !page.there(("explore-opened", 0usize), cx),
        "and the next one"
    );
    page.shell
        .read_with(cx, |shell, _| assert!(shell.explorer.opened.is_some()));
    page.press("escape", cx);
    page.shell
        .read_with(cx, |shell, _| assert_eq!(shell.explorer.opened, None));
    assert!(
        page.there("knowledge-results", cx),
        "the words are still there"
    );
    page.press("up", cx);
    page.press("up", cx);
    // Back in the box, where letters go.
    page.on(cx, |window, cx| window.input("x", cx));
    page.draw(cx);
    page.shell
        .read_with(cx, |shell, cx| assert_eq!(shell.explorer.words(cx), "miax"));
    page.press("escape", cx);
    page.shell
        .read_with(cx, |shell, cx| assert_eq!(shell.explorer.words(cx), ""));
    assert!(page.there("knowledge-home", cx));
}

#[gpui_kit::test]
fn where_the_matches_agree_follows_exact_lines_and_lists_every_place(cx: &mut TestAppContext) {
    let page = Page::open(cx);
    page.search(
        "juniper",
        vec![
            saved("Note", "Juniper\nJuniper weighs 0.5 kg."),
            saved("Table", "value,unit\n500,g"),
            saved("Other", "Juniper is green."),
        ],
        cx,
    );
    assert!(!page.there("explore-map-count", cx), "one level down");
    page.click("explore-analysis", cx);
    assert_eq!(
        page.label("explore-map-count", cx),
        "3 places were read, and 1 thing stands in more than one of them."
    );
    assert_eq!(
        page.label(("explore-connection", 0usize), cx),
        "The same amount: 500 g. On 2 lines"
    );
    for (i, quote) in ["Juniper weighs 0.5 kg.", "500,g"].into_iter().enumerate() {
        page.click(("explore-map-source", i), cx);
        assert_eq!(page.label("explore-line-wording", cx), quote);
    }
    assert!(
        page.label("explore-line-check", cx).contains("+00:00")
            || page.label("explore-line-check", cx).contains('Z'),
        "the time it was saved, with its offset"
    );
    page.click("explore-map-all", cx);
    assert!(!page.there("explore-line-wording", cx));
    page.click(("explore-map-source", 2usize), cx);
    assert_eq!(page.label("explore-line-wording", cx), "Juniper is green.");
    page.click("explore-map", cx);
    assert!(page.there(("explore-connection", 0usize), cx));
    page.click("explore-analysis", cx);
    assert!(!page.there("explore-map-count", cx));
}
