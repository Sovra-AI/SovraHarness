//! The page in the shell, pressed and typed in as a person does.

use super::*;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, ElementId, ScrollDelta, TestAppContext, WindowHandle, point, size};
use sovra_core::{
    Episode, EpisodeKind, Event, Fact, MemoryCommand, MemoryConnection, MemoryConnectionReason,
    MemoryCursor, MemoryDetail, MemoryEvent, MemoryNeighborhood, MemoryOverview, MemoryPage,
    NavTab, Timestamp, models::InterfaceScale,
};
use sovra_runtime::Client;

const SMALL: (f32, f32) = (640., 420.);
const WIDE: (f32, f32) = (2560., 1440.);

fn settle(cx: &mut TestAppContext) {
    rest(16, cx);
}

fn rest(milliseconds: u64, cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(milliseconds));
    cx.run_until_parked();
}

fn saved(id: &str, words: &str) -> Fact {
    Fact {
        id: FactId(id.into()),
        content: words.into(),
        entities: vec![],
        source: Some(EpisodeId("episode:tea".into())),
        replaces: None,
        extraction: None,
        created_at: Timestamp(1),
        valid_at: Some(Timestamp(1)),
        invalid_at: None,
        expired_at: None,
        stopped_at: None,
    }
}

fn tea() -> Fact {
    saved("fact:tea", "I prefer tea")
}

fn opened(fact: Fact) -> MemoryReviewResult {
    opened_with(fact, vec![])
}

fn opened_with(fact: Fact, connections: Vec<MemoryConnection>) -> MemoryReviewResult {
    MemoryReviewResult::Detail(Box::new(MemoryDetail {
        neighborhood: MemoryNeighborhood {
            connections,
            has_more: false,
        },
        source: Some(Episode {
            id: EpisodeId("episode:tea".into()),
            session_id: "old-chat".into(),
            kind: EpisodeKind::UserMessage,
            content: "I prefer tea, if there is any".into(),
            occurred_at: Timestamp(1),
        }),
        fact,
    }))
}

fn page(facts: Vec<Fact>) -> MemoryPage {
    MemoryPage {
        facts,
        ..MemoryPage::default()
    }
}

fn listed(facts: Vec<Fact>) -> MemoryReviewResult {
    MemoryReviewResult::Page(page(facts))
}

fn job() -> sovra_core::MemoryJob {
    sovra_core::MemoryJob {
        episode_id: EpisodeId("episode:tea".into()),
        state: sovra_core::MemoryJobState::Complete,
        attempts: 1,
        error: None,
        fact_ids: vec![FactId("fact:tea".into())],
        candidates: vec![],
        extraction_model: Some("fixture".into()),
    }
}

fn captured() -> Event {
    Event::Memory(MemoryEvent::Processed(job()))
}

/// Scrolls the page until `id` is in sight.
fn reveal(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..100 {
        window.render_frame(cx);
        let item = window.find(id.clone());
        let bounds = item.bounds();
        let pane = window.find("sovra-knowledge-view").bounds();
        assert!(
            bounds.left() >= pane.left() && bounds.right() <= pane.right() + Pixels::from(1.),
            "{id:?} runs out of the page: {bounds:?} in {pane:?}"
        );
        let whole = bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom();
        let taller = bounds.size.height > pane.size.height
            && bounds.top() < pane.bottom()
            && bounds.bottom() > pane.top();
        if item.visible() && (whole || taller) {
            return;
        }
        let by = if bounds.top() < pane.top() {
            pane.top() - bounds.top() + Pixels::from(1.)
        } else {
            pane.bottom() - bounds.bottom() - Pixels::from(1.)
        };
        window.scroll(
            "sovra-knowledge-view",
            ScrollDelta::Pixels(point(Pixels::ZERO, by)),
            cx,
        );
    }
    panic!("{id:?} cannot be reached on the page");
}

/// **About you**, open in the shell.
struct Stand {
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    shell: Entity<crate::Shell>,
    window: WindowHandle<Root>,
}

impl Stand {
    fn shell(at: (f32, f32), scale: u16, cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            crate::init(client, cx);
        });
        let mut shell = None;
        let window = cx.open_window(
            size(Pixels::from(at.0), Pixels::from(at.1)),
            |window, cx| {
                let view = cx.new(|cx| crate::Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            },
        );
        let stand = Self {
            commands,
            events,
            shell: shell.unwrap(),
            window,
        };
        stand.tell(
            Event::Models(sovra_core::models::ModelEvent::Loaded {
                connections: vec![],
                preferences: sovra_core::models::ModelPreferences::default(),
            }),
            cx,
        );
        // The settings bring a text size of their own, so it is set after them.
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        let rem = stand.draw(cx, |window, _| window.rem_size());
        assert!((rem - Pixels::from(0.16 * f32::from(scale))).abs() < Pixels::from(0.5));
        stand
    }

    /// The page with `facts` in its list.
    fn with(at: (f32, f32), facts: Vec<Fact>, cx: &mut TestAppContext) -> Self {
        Self::with_page(at, 100, page(facts), cx)
    }

    fn with_page(at: (f32, f32), scale: u16, page: MemoryPage, cx: &mut TestAppContext) -> Self {
        let stand = Self::shell(at, scale, cx);
        stand.arrive(page, cx);
        stand
    }

    fn arrive(&self, page: MemoryPage, cx: &mut TestAppContext) {
        self.draw(cx, |_, _| ());
        self.go(cx);
        let load = self.list_request();
        self.answer(&load, MemoryReviewResult::Page(page), cx);
    }

    fn go(&self, cx: &mut TestAppContext) {
        self.shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Knowledge, cx);
            shell.open_knowledge(crate::knowledge_view::KnowledgePlace::AboutYou, cx);
        });
        settle(cx);
    }

    /// Back on the page after another one, with `facts` still in its list. It
    /// may have asked more than once on the way; the last time counts.
    fn again(&self, facts: &[Fact], cx: &mut TestAppContext) {
        self.sent();
        self.go(cx);
        let load = self.sent().pop().expect("the list is asked for again");
        assert!(matches!(load.action, MemoryAction::List(_)), "{load:?}");
        self.answer(&load, listed(facts.to_vec()), cx);
    }

    fn tell(&self, event: Event, cx: &mut TestAppContext) {
        self.events.send_blocking(event).unwrap();
        settle(cx);
    }

    /// What the page asked of the store since the last look. What the home
    /// page of Knowledge asks for itself is not part of it.
    fn sent(&self) -> Vec<MemoryCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Memory(command) if command.request_id < 1 << 62 => Some(command),
                _ => None,
            })
            .collect()
    }

    /// The one thing it asked for.
    fn request(&self) -> MemoryCommand {
        let mut sent = self.sent();
        assert_eq!(sent.len(), 1, "one request, not {sent:?}");
        sent.remove(0)
    }

    fn list_request(&self) -> MemoryCommand {
        let request = self.request();
        assert!(
            matches!(request.action, MemoryAction::List(_)),
            "{request:?}"
        );
        request
    }

    fn answer(&self, to: &MemoryCommand, result: MemoryReviewResult, cx: &mut TestAppContext) {
        self.say(to.request_id, Ok(result), cx);
    }

    fn refuse(&self, to: &MemoryCommand, why: &str, cx: &mut TestAppContext) {
        self.say(to.request_id, Err(why.into()), cx);
    }

    fn say(
        &self,
        request_id: u64,
        result: Result<MemoryReviewResult, String>,
        cx: &mut TestAppContext,
    ) {
        self.tell(
            Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                request_id,
                result,
            })),
            cx,
        );
    }

    /// Something a phone did.
    fn elsewhere(&self, result: MemoryReviewResult, cx: &mut TestAppContext) {
        self.say(u64::MAX, Ok(result), cx);
    }

    fn draw<R>(&self, cx: &mut TestAppContext, look: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            look(window, cx)
        })
        .unwrap()
    }

    fn press(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.draw(cx, |window, cx| {
            reveal(window, id.clone(), cx);
            window.click(id, cx);
        });
        settle(cx);
    }

    fn type_in(&self, id: &'static str, words: &str, cx: &mut TestAppContext) {
        self.draw(cx, |window, cx| {
            reveal(window, id, cx);
            window.click(id, cx);
            window.input(words, cx);
        });
    }

    fn key(&self, key: &str, cx: &mut TestAppContext) {
        self.draw(cx, |window, cx| window.press(key, cx));
        settle(cx);
    }

    fn there(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> bool {
        let id = id.into();
        self.draw(cx, |window, _| window.try_find(id).is_some())
    }

    fn label(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> String {
        let id = id.into();
        self.draw(cx, |window, _| {
            window
                .try_find(id.clone())
                .unwrap_or_else(|| panic!("{id:?} is not on the page"))
                .label()
                .unwrap_or_default()
                .to_owned()
        })
    }

    fn view(&self, cx: &mut TestAppContext) -> Entity<MemoryView> {
        cx.update(|cx| self.shell.read(cx).memory_view.clone())
    }

    fn note(&self, cx: &mut TestAppContext) -> String {
        let view = self.view(cx);
        self.draw(cx, |_, cx| view.read(cx).note.read(cx).value().to_string())
    }

    fn correction(&self, cx: &mut TestAppContext) -> String {
        let view = self.view(cx);
        self.draw(cx, |_, cx| {
            view.read(cx).correction.read(cx).value().to_string()
        })
    }

    /// Opens the detail in this line of the list.
    fn open(&self, line: usize, fact: Fact, cx: &mut TestAppContext) {
        self.press(("memory-open", line), cx);
        let inspect = self.request();
        assert_eq!(inspect.action, MemoryAction::Inspect(fact.id.clone()));
        self.answer(&inspect, opened(fact), cx);
    }

    /// Starts a correction and writes at the end of what is there.
    fn correct(&self, words: &str, cx: &mut TestAppContext) {
        self.press("memory-edit", cx);
        self.draw(cx, |window, cx| {
            reveal(window, "memory-correction-input", cx);
            window.click("memory-correction-input", cx);
            window.press("end", cx);
            window.input(words, cx);
        });
    }

    fn scrolled(&self, cx: &mut TestAppContext) -> Pixels {
        cx.update(|cx| self.shell.read(cx).knowledge_scroll.offset().y)
    }
}

// What was sent decides what is said.

#[gpui_kit::test]
fn correcting_or_removing_never_touches_the_note_being_written(cx: &mut TestAppContext) {
    for at in [SMALL, WIDE] {
        let stand = Stand::with(at, vec![tea()], cx);
        stand.type_in("memory-note-input", "I am learning Greek", cx);
        stand.open(0, tea(), cx);
        stand.correct(" with mint", cx);
        stand.press("memory-save", cx);
        let save = stand.request();
        assert_eq!(
            save.action,
            MemoryAction::Correct(MemoryCorrection {
                target: FactId("fact:tea".into()),
                text: "I prefer tea with mint".into(),
            })
        );
        stand.answer(
            &save,
            MemoryReviewResult::Changed(FactId("fact:mint".into())),
            cx,
        );
        // The detail shows as it is now, and the list follows.
        let sent = stand.sent();
        assert_eq!(sent.len(), 2, "{sent:?}");
        let new = saved("fact:mint", "I prefer tea with mint");
        for command in &sent {
            match &command.action {
                MemoryAction::Inspect(id) => {
                    assert_eq!(id.0, "fact:mint");
                    stand.answer(command, opened(new.clone()), cx);
                }
                MemoryAction::List(_) => stand.answer(command, listed(vec![new.clone()]), cx),
                other => panic!("nothing else is asked for: {other:?}"),
            }
        }
        assert_eq!(stand.note(cx), "I am learning Greek");
        assert_eq!(
            stand.label("memory-detail-text", cx),
            "I prefer tea with mint"
        );
        assert_eq!(
            stand.label("memory-action-notice", cx),
            "Saved. What it said before is kept further down."
        );
        assert!(!stand.there("memory-editor", cx));

        stand.press("memory-stop", cx);
        assert!(stand.sent().is_empty(), "it asks first");
        stand.press("memory-confirm-stop", cx);
        let remove = stand.request();
        assert_eq!(
            remove.action,
            MemoryAction::Remove(FactId("fact:mint".into()))
        );
        stand.answer(
            &remove,
            MemoryReviewResult::Changed(FactId("fact:mint".into())),
            cx,
        );
        let reload = stand.list_request();
        stand.answer(&reload, listed(vec![]), cx);
        assert_eq!(stand.note(cx), "I am learning Greek", "{at:?}");
        assert!(
            stand
                .label("memory-action-notice", cx)
                .starts_with("Removed.")
        );
    }
}

/// Regression: it said that Sovra forgets the detail. The store only stops
/// using it: the words stay, and can be read again.
#[gpui_kit::test]
fn removing_says_that_the_words_stay_and_where_to_see_them(cx: &mut TestAppContext) {
    for at in [SMALL, WIDE] {
        let stand = Stand::with(at, vec![tea()], cx);
        let mark = stand.label("memory-history", cx);
        assert_ne!(mark, "");
        stand.open(0, tea(), cx);
        stand.press("memory-stop", cx);
        let asked = stand.label("memory-remove-what", cx);
        stand.press("memory-confirm-stop", cx);
        let remove = stand.request();
        stand.answer(
            &remove,
            MemoryReviewResult::Changed(FactId("fact:tea".into())),
            cx,
        );
        let reload = stand.list_request();
        stand.answer(&reload, listed(vec![]), cx);
        let done = stand.label("memory-action-notice", cx);
        for words in [&asked, &done] {
            let low = words.to_lowercase();
            for untrue in ["forget", "erase", "delete", "gone"] {
                assert!(!low.contains(untrue), "{words}");
            }
            assert!(words.contains("learned from"), "{words}");
            assert!(words.contains("stay on this computer"), "{words}");
            assert!(words.contains(&format!("“{mark}”")), "{words}");
            assert!(words.contains("chats stay"), "{words}");
        }
        // That is where they are.
        stand.press("memory-history", cx);
        let all = stand.list_request();
        assert!(matches!(&all.action, MemoryAction::List(query) if query.include_history));
        let mut removed = tea();
        removed.invalid_at = Some(Timestamp(2));
        removed.expired_at = Some(Timestamp(2));
        removed.stopped_at = Some(Timestamp(2));
        stand.answer(&all, listed(vec![removed.clone()]), cx);
        stand.open(0, removed, cx);
        assert_eq!(stand.label("memory-detail-text", cx), "I prefer tea");

        // An empty correction leads to Remove, in the same words.
        let stand = Stand::with(at, vec![tea()], cx);
        stand.open(0, tea(), cx);
        stand.correct("", cx);
        let view = stand.view(cx);
        stand.draw(cx, |window, cx| {
            view.update(cx, |view, cx| {
                view.correction
                    .update(cx, |input, cx| input.set_value("", window, cx));
            });
        });
        stand.press("memory-save", cx);
        let empty = stand.label("memory-action-problem", cx);
        assert!(empty.contains("Remove"), "{empty}");
        assert!(!empty.contains("forget"), "{empty}");
    }
}

/// Regression: nothing said that Enter saves, and half a note was saved by
/// who wanted a new line.
#[gpui_kit::test]
fn both_boxes_say_what_enter_does(cx: &mut TestAppContext) {
    const KEYS: &str = "Enter saves. Shift+Enter starts a new line.";
    for (at, scale) in [(SMALL, 100), (SMALL, 200), (WIDE, 100)] {
        let stand = Stand::with_page(at, scale, page(vec![tea()]), cx);
        let stands_by =
            |line: &'static str, input: &'static str, form: &'static str, cx: &mut _| {
                stand.draw(cx, |window, cx| {
                    reveal(window, line, cx);
                    let hint = window.find(line);
                    assert_eq!(hint.label(), Some(KEYS));
                    let under = hint.bounds().top() - window.find(input).bounds().bottom();
                    // Right under the box, or under it and the button beside it.
                    assert!(
                        under >= Pixels::ZERO && under < window.rem_size() * 4.,
                        "{line} is {under:?} under its box at {at:?}"
                    );
                    // Said when the keyboard comes into the box, too.
                    assert_eq!(window.find(form).description(), Some(KEYS));
                });
            };
        stands_by(
            "memory-note-keys",
            "memory-note-input",
            "memory-note-form",
            cx,
        );
        stand.type_in("memory-note-input", "I like tea", cx);
        stand.key("shift-enter", cx);
        assert!(stand.sent().is_empty(), "a new line saves nothing");
        stand.draw(cx, |window, cx| window.input("and mint", cx));
        stand.key("enter", cx);
        assert_eq!(
            stand.request().action,
            MemoryAction::Remember(sovra_core::MemoryNote {
                text: "I like tea\nand mint".into()
            })
        );

        let stand = Stand::with_page(at, scale, page(vec![tea()]), cx);
        stand.open(0, tea(), cx);
        stand.correct(" with mint", cx);
        let stands_by = |cx: &mut _| {
            stand.draw(cx, |window, cx| {
                reveal(window, "memory-correction-keys", cx);
                assert_eq!(window.find("memory-correction-keys").label(), Some(KEYS));
                assert_eq!(window.find("memory-editor").description(), Some(KEYS));
            });
        };
        stands_by(cx);
        stand.type_in("memory-correction-input", "", cx);
        stand.key("enter", cx);
        assert!(matches!(stand.request().action, MemoryAction::Correct(_)));
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_note_is_saved_and_only_then_leaves_the_box(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![], cx);
    stand.press("memory-add-save", cx);
    assert_eq!(stand.sent(), []);
    assert!(
        stand
            .label("memory-action-problem", cx)
            .contains("Write something first")
    );
    stand.type_in("memory-note-input", "I prefer short answers", cx);
    assert!(
        !stand.there("memory-action-problem", cx),
        "typing answers it"
    );
    // Something is saved in the background; the words stay.
    stand.tell(captured(), cx);
    let list = stand.list_request();
    stand.answer(&list, listed(vec![]), cx);
    stand.press("memory-add-save", cx);
    let save = stand.request();
    assert!(
        matches!(&save.action, MemoryAction::Remember(note) if note.text == "I prefer short answers")
    );
    assert_eq!(stand.label("memory-add-save", cx), "Saving this detail…");
    stand.refuse(&save, "memory store unavailable: the disk is full", cx);
    assert_eq!(
        stand.label("memory-action-problem", cx),
        "That was not saved. The disk is full. Your words are still here."
    );
    assert_eq!(stand.note(cx), "I prefer short answers");
    stand.press("memory-add-save", cx);
    let save = stand.request();
    stand.answer(
        &save,
        MemoryReviewResult::Changed(FactId("fact:short".into())),
        cx,
    );
    assert_eq!(
        stand.label("memory-action-notice", cx),
        "Saved exactly as you wrote it."
    );
    assert_eq!(stand.note(cx), "");
    stand.list_request();
}

// The list.

#[gpui_kit::test]
fn a_search_with_no_match_never_says_that_nothing_is_saved(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![tea()], cx);
    stand.type_in("memory-search-input", "cof", cx);
    rest(100, cx);
    assert!(stand.sent().is_empty(), "it waits until the typing rests");
    stand.draw(cx, |window, cx| window.input("fee", cx));
    rest(320, cx);
    let search = stand.list_request();
    assert!(matches!(&search.action, MemoryAction::List(query) if query.search == "coffee"));
    stand.answer(&search, listed(vec![]), cx);
    let words = stand.label("memory-empty", cx);
    assert_eq!(words, "No match for “coffee”. The rest is still saved.");
    assert!(!stand.there(("memory-example", 0usize), cx));
    assert!(!stand.there("memory-count", cx));
    stand.press("memory-clear-search", cx);
    let all = stand.list_request();
    assert!(matches!(&all.action, MemoryAction::List(query) if query.search.is_empty()));
    stand.answer(&all, listed(vec![tea()]), cx);
    assert_eq!(stand.label("memory-count", cx), "1 detail, newest first");

    stand.press("memory-search-input", cx);
    stand.draw(cx, |window, cx| window.input("tea", cx));
    stand.key("enter", cx);
    let search = stand.list_request();
    stand.refuse(&search, "memory query failed: the file is damaged", cx);
    assert!(
        stand
            .label("memory-list-error", cx)
            .contains("The file is damaged.")
    );
    assert!(
        !stand.there("memory-empty", cx),
        "what could not be read is not empty"
    );
    stand.press("memory-list-retry", cx);
    let again = stand.list_request();
    assert_eq!(again.action, search.action);
}

#[gpui_kit::test]
fn the_first_visit_says_what_is_noted_and_gives_two_examples(cx: &mut TestAppContext) {
    for (at, scale) in [(SMALL, 100), (WIDE, 100), (SMALL, 200)] {
        let stand = Stand::with_page(
            at,
            scale,
            MemoryPage {
                overview: Some(MemoryOverview::default()),
                ..MemoryPage::default()
            },
            cx,
        );
        assert!(
            stand
                .label("memory-working-status", cx)
                .starts_with("Nothing is saved about you yet.")
        );
        let words = stand.label("memory-empty", cx);
        assert!(words.starts_with("Nothing is saved yet."), "{words}");
        assert!(words.contains("what you like"), "{words}");
        stand.press(("memory-example", 1usize), cx);
        assert_eq!(stand.note(cx), "My sister’s name is Maya");
        stand.press(("memory-example", 0usize), cx);
        assert_eq!(
            stand.note(cx),
            "My sister’s name is Maya",
            "what is in the box stays"
        );
        assert_eq!(stand.sent(), []);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_way_back_returns_to_the_same_page_and_place_of_the_list(cx: &mut TestAppContext) {
    let stand = Stand::with_page(
        SMALL,
        100,
        MemoryPage {
            next: Some(MemoryCursor {
                created_at: Timestamp(20),
                id: FactId("fact:19".into()),
            }),
            ..page(
                (0..20)
                    .map(|n| saved(&format!("fact:{n}"), &format!("Detail {n}")))
                    .collect(),
            )
        },
        cx,
    );
    stand.press("memory-next", cx);
    let older = stand.list_request();
    assert!(matches!(&older.action, MemoryAction::List(query) if query.before.is_some()));
    let facts: Vec<Fact> = (20..40)
        .map(|n| saved(&format!("fact:{n}"), &format!("Detail {n}")))
        .collect();
    stand.answer(&older, listed(facts.clone()), cx);
    assert_eq!(
        stand.label("memory-count", cx),
        "20 details, newest first, page 2"
    );
    for id in ["memory-newer", "memory-next", "memory-newest"] {
        if stand.there(id, cx) {
            assert!(!stand.label(id, cx).starts_with("Back to"), "{id}");
        }
    }
    stand.draw(cx, |window, cx| {
        reveal(window, ("memory-open", 14usize), cx);
    });
    let was = stand.scrolled(cx);
    assert!(was < Pixels::ZERO);

    for way in ["memory-close", "escape"] {
        stand.open(14, facts[14].clone(), cx);
        assert!(!stand.there("memory-list", cx), "it takes the page here");
        if way == "escape" {
            stand.key("escape", cx);
        } else {
            assert_eq!(stand.label(way, cx), "Back to About you");
            stand.press(way, cx);
        }
        assert!(
            stand.sent().is_empty(),
            "nothing has to be asked again, {way}"
        );
        assert!(stand.there(("memory-open", 14usize), cx));
        assert_eq!(
            stand.label("memory-count", cx),
            "20 details, newest first, page 2"
        );
        assert_eq!(stand.scrolled(cx), was, "{way}");
    }
    stand.press("memory-newer", cx);
    let newer = stand.list_request();
    assert!(matches!(&newer.action, MemoryAction::List(query) if query.before.is_none()));
}

#[gpui_kit::test]
fn a_detail_opens_beside_the_list_where_there_is_room(cx: &mut TestAppContext) {
    for (at, scale, beside) in [
        (WIDE, 100, true),
        (SMALL, 100, false),
        (SMALL, 200, false),
        ((1280., 820.), 200, false),
    ] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let stand = Stand::with_page(at, scale, page(vec![tea()]), cx);
            cx.update(|cx| Theme::change(mode, None, cx));
            stand.open(0, tea(), cx);
            stand.draw(cx, |window, cx| {
                assert_eq!(
                    window.try_find("memory-list").is_some(),
                    beside,
                    "{at:?} at {scale}%"
                );
                if beside {
                    let list = window.find("memory-list").bounds();
                    let detail = window.find("memory-detail").bounds();
                    assert!(detail.left() >= list.right());
                    assert_eq!(window.find("memory-close").label(), Some("Close details"));
                }
                for id in [
                    "memory-close",
                    "memory-detail-text",
                    "memory-learned-date",
                    "memory-edit",
                    "memory-stop",
                    "memory-share-none",
                    "memory-source-kind",
                    "memory-source",
                    "memory-supporting-records",
                    "memory-more-about",
                ] {
                    reveal(window, id, cx);
                }
            });
            stand.press("memory-more-about", cx);
            stand.draw(cx, |window, cx| {
                reveal(window, "memory-read-by", cx);
                reveal(window, "memory-version", cx);
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// A correction.

#[gpui_kit::test]
fn a_correction_can_be_cancelled_and_asks_before_words_are_dropped(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![tea()], cx);
    stand.open(0, tea(), cx);
    stand.press("memory-edit", cx);
    assert_eq!(stand.correction(cx), "I prefer tea");
    stand.press("memory-cancel-edit", cx);
    assert!(
        !stand.there("memory-editor", cx),
        "nothing was typed, nothing is asked"
    );

    stand.correct(" with mint", cx);
    stand.press("memory-cancel-edit", cx);
    assert_eq!(
        stand.label("memory-drop-question", cx),
        "Drop the words you typed?"
    );
    stand.press("memory-keep-words", cx);
    assert_eq!(stand.correction(cx), "I prefer tea with mint");
    stand.press("memory-cancel-edit", cx);
    stand.press("memory-drop-words", cx);
    assert!(!stand.there("memory-editor", cx));
    stand.press("memory-edit", cx);
    assert_eq!(stand.correction(cx), "I prefer tea");
    assert_eq!(stand.sent(), []);
}

#[gpui_kit::test]
fn a_correction_survives_every_way_of_leaving_it(cx: &mut TestAppContext) {
    for at in [SMALL, WIDE] {
        let coffee = saved("fact:coffee", "I dislike coffee");
        let facts = vec![tea(), coffee.clone()];
        let stand = Stand::with(at, facts.clone(), cx);
        stand.open(0, tea(), cx);
        stand.correct(" with mint", cx);
        for way in [
            "close",
            "escape",
            "another detail",
            "search",
            "another part",
            "records behind it",
            "another page of Knowledge",
            "a source from a chat",
            "a detail saved meanwhile",
            "refused",
        ] {
            match way {
                "close" => stand.press("memory-close", cx),
                "escape" => {
                    stand.key("escape", cx);
                    assert!(stand.there("memory-detail", cx), "first only the writing");
                    stand.key("escape", cx);
                }
                "another detail" => {
                    if at == WIDE {
                        stand.open(1, coffee.clone(), cx);
                    }
                    stand.press("memory-close", cx);
                }
                "search" => {
                    if at == WIDE {
                        stand.type_in("memory-search-input", "I", cx);
                        rest(320, cx);
                        let search = stand.list_request();
                        stand.answer(&search, listed(facts.clone()), cx);
                    }
                    stand.press("memory-close", cx);
                }
                "another part" => {
                    if at == SMALL {
                        stand.press("memory-close", cx);
                    }
                    stand.press("memory-open-repeats", cx);
                    stand.press("memory-part-close", cx);
                }
                "records behind it" => {
                    stand.press("memory-supporting-records", cx);
                    stand.request();
                    stand.press("memory-sources-back-detail", cx);
                    let again = stand.request();
                    stand.answer(&again, opened(tea()), cx);
                    stand.press("memory-close", cx);
                }
                "another page of Knowledge" => {
                    stand.shell.update(cx, |shell, cx| {
                        shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Guide, cx);
                    });
                    settle(cx);
                    stand.again(&facts, cx);
                    // It is still open, as it was left.
                    assert_eq!(stand.correction(cx), "I prefer tea with mint");
                    stand.press("memory-close", cx);
                }
                "a source from a chat" => {
                    stand.shell.update(cx, |shell, cx| {
                        shell.open_memory_source(
                            MemoryAction::InspectSource(EpisodeId("episode:tea".into())),
                            cx,
                        );
                    });
                    settle(cx);
                    stand.again(&facts, cx);
                }
                "a detail saved meanwhile" => {
                    stand.tell(captured(), cx);
                    for command in stand.sent() {
                        assert!(matches!(command.action, MemoryAction::List(_)));
                        stand.answer(&command, listed(facts.clone()), cx);
                    }
                    assert_eq!(stand.correction(cx), "I prefer tea with mint");
                    stand.press("memory-close", cx);
                }
                _ => {
                    stand.press("memory-save", cx);
                    let save = stand.request();
                    stand.refuse(&save, "memory query failed: busy", cx);
                    assert!(
                        stand
                            .label("memory-action-problem", cx)
                            .contains("Your words are still here")
                    );
                    assert_eq!(stand.correction(cx), "I prefer tea with mint");
                    stand.press("memory-close", cx);
                }
            }
            stand.sent();
            let line = stand.label(("memory-open", 0usize), cx);
            assert!(line.contains("not saved yet"), "{way} at {at:?}: {line}");
            stand.open(0, tea(), cx);
            assert_eq!(
                stand.correction(cx),
                "I prefer tea with mint",
                "{way} at {at:?}"
            );
            assert_eq!(
                stand.label("memory-draft", cx),
                "You began this earlier. It is not saved yet.",
                "{way}"
            );
        }
    }
}

/// Regression: what was opened from a chat did not follow the keyboard, and
/// Tab went to buttons that were out of sight.
#[gpui_kit::test]
fn a_record_opened_from_a_chat_follows_the_keyboard(cx: &mut TestAppContext) {
    for scale in [100, 200] {
        let stand = Stand::shell(SMALL, scale, cx);
        stand.draw(cx, |_, _| ());
        stand.shell.update(cx, |shell, cx| {
            shell.open_memory_source(
                MemoryAction::InspectSource(EpisodeId("episode:tea".into())),
                cx,
            );
        });
        settle(cx);
        let ask = stand
            .sent()
            .into_iter()
            .find(|command| matches!(command.action, MemoryAction::InspectSource(_)))
            .expect("the record is asked for");
        let record = sovra_core::MemorySourceRecord {
            episode: Episode {
                id: EpisodeId("episode:tea".into()),
                session_id: "old-chat".into(),
                kind: EpisodeKind::UserMessage,
                content: "I prefer tea, if there is any. ".repeat(60),
                occurred_at: Timestamp(1),
            },
            metadata: sovra_core::MemorySourceMetadata {
                detail_count: Some(1),
                ..Default::default()
            },
        };
        stand.answer(&ask, MemoryReviewResult::Source(record), cx);
        stand.draw(cx, |window, cx| {
            let pane = window.find("sovra-memory-source-view").bounds();
            assert!(
                window.find("memory-stop-source").bounds().top() > pane.bottom(),
                "there is something out of sight"
            );
            for (key, id) in [
                ("tab", "memory-source-details"),
                ("tab", "memory-stop-source"),
                ("shift-tab", "memory-close-source"),
                ("shift-tab", "memory-back-chat"),
            ] {
                for _ in 0..100 {
                    window.press(key, cx);
                    window.render_frame(cx);
                    if window.find(id).focused() == Some(true) {
                        break;
                    }
                }
                window.render_frame(cx);
                let button = window.find(id);
                assert_eq!(button.focused(), Some(true), "{key} comes to {id}");
                let at = button.bounds();
                assert!(
                    button.visible() && at.top() >= pane.top() && at.bottom() <= pane.bottom(),
                    "{id} is out of sight at {scale}%: {at:?} in {pane:?}"
                );
            }
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// What does not open.

#[gpui_kit::test]
fn what_cannot_be_opened_has_a_way_back_and_another_try(cx: &mut TestAppContext) {
    for at in [SMALL, WIDE] {
        let stand = Stand::with(at, vec![tea()], cx);
        stand.press(("memory-open", 0usize), cx);
        let inspect = stand.request();
        stand.refuse(&inspect, "not found: fact:tea", cx);
        assert_eq!(
            stand.label("memory-error", cx),
            "This detail could not be opened. It is not saved here any more."
        );
        stand.press("memory-try-again", cx);
        let again = stand.request();
        assert_eq!(again.action, inspect.action);
        stand.answer(&again, opened(tea()), cx);
        assert!(!stand.there("memory-error", cx));
        stand.press("memory-close", cx);

        stand.press("memory-browse-sources", cx);
        let records = stand.request();
        stand.refuse(&records, "memory store unavailable: not ready", cx);
        stand.press("memory-try-again", cx);
        let again = stand.request();
        assert_eq!(again.action, records.action);
        let record = sovra_core::MemorySourceSummary {
            id: EpisodeId("episode:tea".into()),
            kind: EpisodeKind::UserMessage,
            occurred_at: Timestamp(1),
            excerpt: "I prefer tea".into(),
            shortened: false,
            metadata: sovra_core::MemorySourceMetadata::default(),
        };
        stand.answer(
            &again,
            MemoryReviewResult::Sources(sovra_core::MemorySourcePage {
                sources: vec![record],
                next: None,
            }),
            cx,
        );
        stand.press(("memory-source-open", 0usize), cx);
        let read = stand.request();
        stand.refuse(&read, "memory query failed: the file is damaged", cx);
        assert_eq!(
            stand.label("memory-error", cx),
            "This record could not be opened. The file is damaged."
        );
        assert!(!stand.there("memory-source", cx));
        stand.press("memory-try-again", cx);
        assert_eq!(stand.request().action, read.action);
        assert_eq!(
            stand.label("memory-close-source", cx),
            "Back to original records"
        );
        stand.press("memory-close-source", cx);
        assert!(stand.there(("memory-source-open", 0usize), cx));
        stand.press("memory-sources-close", cx);
        assert!(stand.there(("memory-open", 0usize), cx));
        assert_eq!(stand.sent(), []);
    }
}

// Changed on a phone, or elsewhere in Sovra.

#[gpui_kit::test]
fn a_change_made_somewhere_else_renews_the_open_list(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![tea()], cx);
    stand.elsewhere(MemoryReviewResult::Changed(FactId("fact:phone".into())), cx);
    let list = stand.list_request();
    stand.answer(
        &list,
        listed(vec![saved("fact:phone", "From my phone"), tea()]),
        cx,
    );
    assert!(
        stand
            .label(("memory-open", 0usize), cx)
            .starts_with("From my phone")
    );
    assert!(
        !stand.there("memory-action-notice", cx),
        "nobody pressed here"
    );
    stand.elsewhere(
        MemoryReviewResult::SourceStopped(EpisodeId("episode:tea".into())),
        cx,
    );
    stand.list_request();
}

#[gpui_kit::test]
fn a_change_made_somewhere_else_leaves_what_is_being_written_alone(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![tea()], cx);
    stand.type_in("memory-note-input", "I am learning Greek", cx);
    stand.elsewhere(MemoryReviewResult::Changed(FactId("fact:phone".into())), cx);
    let list = stand.list_request();
    stand.answer(&list, listed(vec![tea()]), cx);
    assert_eq!(stand.note(cx), "I am learning Greek");
    assert!(!stand.there("memory-action-notice", cx));
    assert!(!stand.there("memory-action-problem", cx));

    // While this page waits for its own answer, another's is not taken for it.
    stand.press("memory-add-save", cx);
    let save = stand.request();
    stand.elsewhere(
        MemoryReviewResult::Changed(FactId("fact:phone2".into())),
        cx,
    );
    assert_eq!(stand.note(cx), "I am learning Greek");
    assert!(!stand.there("memory-action-notice", cx));
    stand.list_request();
    stand.answer(
        &save,
        MemoryReviewResult::Changed(FactId("fact:greek".into())),
        cx,
    );
    assert_eq!(stand.note(cx), "");
    assert_eq!(
        stand.label("memory-action-notice", cx),
        "Saved exactly as you wrote it."
    );
}

#[gpui_kit::test]
fn a_change_made_somewhere_else_does_not_turn_an_older_page(cx: &mut TestAppContext) {
    let stand = Stand::with_page(
        SMALL,
        100,
        MemoryPage {
            next: Some(MemoryCursor {
                created_at: Timestamp(1),
                id: FactId("fact:tea".into()),
            }),
            ..page(vec![tea()])
        },
        cx,
    );
    stand.press("memory-next", cx);
    let older = stand.list_request();
    stand.answer(&older, listed(vec![saved("fact:old", "I had a dog")]), cx);
    stand.elsewhere(MemoryReviewResult::Changed(FactId("fact:phone".into())), cx);
    assert!(stand.sent().is_empty(), "the page does not turn by itself");
    assert_eq!(
        stand.label("memory-new-details", cx),
        "Something was changed somewhere else."
    );
    stand.press("memory-show-newest", cx);
    let newest = stand.list_request();
    assert!(matches!(&newest.action, MemoryAction::List(query) if query.before.is_none()));
}

#[gpui_kit::test]
fn an_open_detail_changed_somewhere_else_says_so_and_keeps_its_words(cx: &mut TestAppContext) {
    for at in [SMALL, WIDE] {
        let stand = Stand::with(at, vec![tea()], cx);
        stand.open(0, tea(), cx);
        stand.correct(" with mint", cx);
        // A correction is told under the number of the new wording.
        let newer = saved("fact:jasmine", "I prefer jasmine tea");
        stand.elsewhere(MemoryReviewResult::Changed(newer.id.clone()), cx);
        let sent = stand.sent();
        assert!(
            sent.iter()
                .any(|command| matches!(command.action, MemoryAction::List(_)))
        );
        assert!(
            !stand.there("memory-changed-elsewhere", cx),
            "it may have been another one"
        );
        let mut before = tea();
        before.invalid_at = Some(Timestamp(5));
        before.expired_at = Some(Timestamp(5));
        for command in &sent {
            if command.action == MemoryAction::Inspect(FactId("fact:tea".into())) {
                stand.answer(
                    command,
                    opened_with(
                        before.clone(),
                        vec![MemoryConnection {
                            fact: newer.clone(),
                            reason: MemoryConnectionReason::NewerVersion,
                        }],
                    ),
                    cx,
                );
            } else {
                stand.answer(command, listed(vec![newer.clone()]), cx);
            }
        }
        assert_eq!(
            stand.label("memory-changed-elsewhere", cx),
            "This was changed somewhere else."
        );
        assert_eq!(stand.label("memory-detail-text", cx), "I prefer tea");
        assert_eq!(stand.correction(cx), "I prefer tea with mint");
        assert!(!stand.there("memory-action-notice", cx));

        stand.press("memory-show-changed", cx);
        let show = stand.request();
        assert_eq!(show.action, MemoryAction::Inspect(newer.id.clone()));
        stand.answer(&show, opened(newer.clone()), cx);
        assert_eq!(
            stand.label("memory-detail-text", cx),
            "I prefer jasmine tea"
        );
        assert!(!stand.there("memory-changed-elsewhere", cx));
        assert_eq!(
            stand.correction(cx),
            "I prefer tea with mint",
            "what was typed came along"
        );
    }
}

#[gpui_kit::test]
fn a_detail_removed_somewhere_else_keeps_what_was_typed_for_it(cx: &mut TestAppContext) {
    let stand = Stand::with(SMALL, vec![tea()], cx);
    stand.open(0, tea(), cx);
    stand.correct(" with mint", cx);
    stand.elsewhere(MemoryReviewResult::Changed(FactId("fact:tea".into())), cx);
    assert!(
        stand.there("memory-changed-elsewhere", cx),
        "this one was meant"
    );
    let mut gone = tea();
    gone.stopped_at = Some(Timestamp(5));
    for command in stand.sent() {
        if matches!(command.action, MemoryAction::Inspect(_)) {
            stand.answer(&command, opened(gone.clone()), cx);
        } else {
            stand.answer(&command, listed(vec![]), cx);
        }
    }
    stand.press("memory-show-changed", cx);
    let show = stand.request();
    stand.answer(&show, opened(gone), cx);
    assert!(
        stand
            .label("memory-standing", cx)
            .starts_with("You removed this.")
    );
    assert!(!stand.there("memory-edit", cx));
    assert!(
        stand
            .label("memory-typed-too-late", cx)
            .contains("I prefer tea with mint")
    );
    stand.press("memory-typed-as-note", cx);
    assert_eq!(stand.note(cx), "I prefer tea with mint");
    assert!(stand.there("memory-list", cx));
}

// Repeats.

#[gpui_kit::test]
fn checking_for_repeats_says_what_it_does_before_and_after(cx: &mut TestAppContext) {
    let stand = Stand::with(
        SMALL,
        vec![
            saved("fact:new", "sam   likes mint tea!"),
            saved("fact:close", "Sam enjoys mint tea."),
            saved("fact:old", "Sam likes mint tea."),
        ],
        cx,
    );
    stand.press("memory-open-repeats", cx);
    let what = stand.label("memory-duplicate-what", cx);
    assert!(what.contains("joined at once"), "{what}");
    assert!(what.contains("Nothing is removed"), "{what}");
    assert!(stand.sent().is_empty(), "opening it changes nothing");
    assert_eq!(
        stand.label("memory-duplicate-check", cx),
        "Check these 3 details"
    );
    stand.press("memory-duplicate-check", cx);
    let join = stand.request();
    assert!(matches!(&join.action, MemoryAction::KeepSameDetails(links) if links.len() == 1));
    assert_eq!(
        stand.label("memory-duplicate-exact", cx),
        "These are being joined:"
    );
    stand.refuse(&join, "memory query failed: busy", cx);
    assert_eq!(
        stand.label("memory-action-problem", cx),
        "They were not joined. Busy."
    );
    assert_eq!(
        stand.label("memory-duplicate-exact", cx),
        "These have the same words and are not joined yet:"
    );
    stand.press("memory-duplicate-check", cx);
    let join = stand.request();
    stand.answer(&join, MemoryReviewResult::VersionLinked, cx);
    assert!(
        stand
            .label("memory-duplicate-exact", cx)
            .starts_with("These are joined.")
    );
    assert!(
        stand
            .label("memory-action-notice", cx)
            .contains("Both stay in your list")
    );
    // What is only close waits for the person, who can say no.
    assert!(
        stand
            .label("memory-duplicate-near-note", cx)
            .contains("Are they the same?")
    );
    stand.press(("memory-duplicate-keep", 0usize), cx);
    assert_eq!(stand.sent(), []);
    assert!(
        stand
            .label("memory-action-notice", cx)
            .contains("Kept as two details")
    );
}

// The whole page, at every size.

/// Each part is reachable, and nothing runs out of the page sideways.
#[gpui_kit::test]
fn every_part_of_the_page_fits_every_window(cx: &mut TestAppContext) {
    for (at, scale) in [(SMALL, 100), (WIDE, 100), (SMALL, 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let stand = Stand::with_page(
                at,
                scale,
                MemoryPage {
                    overview: Some(MemoryOverview {
                        current: 1,
                        subjects: vec![sovra_core::MemorySubject {
                            name: "user".into(),
                            details: 1,
                        }],
                        ..MemoryOverview::default()
                    }),
                    ..page(vec![tea()])
                },
                cx,
            );
            cx.update(|cx| Theme::change(mode, None, cx));
            stand.draw(cx, |window, cx| {
                for id in [
                    "memory-working-status",
                    "memory-note-input",
                    "memory-add-save",
                    "knowledge-memory-toggle",
                    "knowledge-memory-where",
                    "memory-search-input",
                    "memory-count",
                    "memory-browse-subjects",
                    "memory-browse-sources",
                    "memory-open-picture",
                    "memory-open-repeats",
                    "memory-activity-toggle",
                    "memory-open-meaning",
                    "knowledge-personal-train-ok",
                    "memory-history",
                ] {
                    reveal(window, id, cx);
                }
                assert_eq!(
                    window.find("memory-browse-subjects").label(),
                    Some("People, places and projects. You")
                );
            });
            for (line, title) in [
                ("memory-browse-subjects", "People, places and projects"),
                ("memory-browse-sources", "Original records"),
                ("memory-open-picture", "How these details go together"),
                ("memory-open-repeats", "Check for repeats"),
                ("memory-activity-toggle", "What was learned lately"),
                ("memory-open-meaning", "Search by meaning"),
            ] {
                stand.press(line, cx);
                stand.sent();
                assert_eq!(stand.label("memory-part-title", cx), title);
                assert!(!stand.there("memory-note-form", cx), "{title} has the page");
                let back = match line {
                    "memory-browse-subjects" => "memory-subjects-close",
                    "memory-browse-sources" => "memory-sources-close",
                    _ => "memory-part-close",
                };
                assert_eq!(stand.label(back, cx), "Back to About you");
                if line == "memory-open-repeats" {
                    stand.key("escape", cx);
                } else {
                    stand.press(back, cx);
                }
                assert!(stand.there("memory-note-form", cx), "back from {title}");
                assert!(stand.sent().is_empty(), "the list is still there");
            }
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn saved_memory_controls_work_through_the_shell_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::models::ModelCommand;
    for (at, scale) in [(SMALL, 100), (WIDE, 100), (SMALL, 200)] {
        let stand = Stand::with_page(at, scale, page(vec![tea()]), cx);
        let settings = |stand: &Stand| {
            std::iter::from_fn(|| stand.commands.try_recv().ok()).find_map(
                |command| match command {
                    Command::Models(ModelCommand::SetAgentSettings { settings }) => Some(settings),
                    _ => None,
                },
            )
        };
        stand.press("knowledge-memory-toggle", cx);
        assert!(!settings(&stand).unwrap().memory_enabled);
        // The training mark starts off and is one switch.
        assert_eq!(
            stand.label("knowledge-personal-train-ok", cx),
            crate::widgets::train_mark::LABEL
        );
        stand.press("knowledge-personal-train-ok", cx);
        let chosen = settings(&stand).unwrap();
        assert!(chosen.personal_train_ok && !chosen.memory_enabled);

        stand.press("memory-history", cx);
        let all = stand.list_request();
        assert!(matches!(&all.action, MemoryAction::List(query) if query.include_history));
        let mut previous = tea();
        previous.invalid_at = Some(Timestamp(2));
        previous.expired_at = Some(Timestamp(2));
        stand.answer(&all, listed(vec![previous.clone()]), cx);
        assert!(
            stand
                .label(("memory-open", 0usize), cx)
                .contains("Corrected since")
        );
        stand.open(0, previous, cx);
        assert!(
            !stand.there("memory-edit", cx),
            "only what is used is put right"
        );
        assert!(
            stand
                .label("memory-standing", cx)
                .contains("earlier wording")
        );
        stand.press("memory-stop", cx);
        assert!(stand.sent().is_empty(), "the question changes nothing");
        stand.press("memory-cancel-stop", cx);
        assert!(!stand.there("memory-confirm-stop", cx));
        stand.press("memory-stop", cx);
        stand.press("memory-confirm-stop", cx);
        assert_eq!(
            stand.request().action,
            MemoryAction::Remove(FactId("fact:tea".into()))
        );
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// What comes in by itself.

#[gpui_kit::test]
fn newly_captured_memories_refresh_the_open_list(cx: &mut TestAppContext) {
    let stand = Stand::with((1280., 820.), vec![], cx);
    stand.tell(captured(), cx);
    let refresh = stand.list_request();
    stand.tell(captured(), cx);
    assert!(stand.sent().is_empty(), "one at a time");
    stand.answer(&refresh, listed(vec![]), cx);
    let refresh = stand.list_request();
    stand.answer(&refresh, listed(vec![tea()]), cx);
    assert!(!stand.there("memory-empty", cx));
    assert!(stand.there(("memory-open", 0usize), cx));
    assert_eq!(stand.label("memory-count", cx), "1 detail, newest first");

    let top = |window: &Window| window.find("conversation-memory-status").bounds().top();
    let before = stand.draw(cx, |window, cx| {
        reveal(window, "memory-history", cx);
        top(window)
    });
    stand.tell(captured(), cx);
    let refresh = stand.list_request();
    stand.answer(&refresh, listed(vec![tea()]), cx);
    let after = stand.draw(cx, |window, _| top(window));
    assert_eq!(after, before, "a background save must not move the page");
}

#[gpui_kit::test]
fn capture_results_distinguish_empty_success_and_failure(cx: &mut TestAppContext) {
    let stand = Stand::with((1280., 820.), vec![], cx);
    stand.press("memory-activity-toggle", cx);
    assert!(!stand.there("memory-capture-result", cx));
    let mut job = job();
    for (state, saved, error, says) in [
        (
            sovra_core::MemoryJobState::Complete,
            vec![FactId("fact:tea".into())],
            None,
            "Last check finished. 1 saved detail is ready to review.",
        ),
        (
            sovra_core::MemoryJobState::Complete,
            vec![],
            None,
            "Last check finished. No new detail was saved.",
        ),
        (
            sovra_core::MemoryJobState::Failed,
            vec![],
            Some("The selected AI could not be reached."),
            "A message could not be remembered. The selected AI could not be reached.",
        ),
    ] {
        job.state = state;
        job.fact_ids = saved;
        job.error = error.map(str::to_owned);
        stand.tell(Event::Memory(MemoryEvent::Processed(job.clone())), cx);
        for list in stand.sent() {
            stand.answer(&list, listed(vec![]), cx);
        }
        stand.sent();
        assert_eq!(stand.label("memory-capture-result", cx), says);
    }
}

#[gpui_kit::test]
fn what_was_not_read_can_be_tried_again_or_says_why_not(cx: &mut TestAppContext) {
    let lately = |failed| MemoryPage {
        overview: Some(MemoryOverview {
            current: 3,
            waiting: 2,
            working: 1,
            failed,
            recent_activity: (0..8)
                .map(|index| sovra_core::MemoryActivity {
                    episode_id: EpisodeId(format!("episode:{index}")),
                    session_id: "fixture".into(),
                    created_at: Timestamp(index),
                    state: sovra_core::MemoryJobState::Complete,
                    saved: 0,
                    error: None,
                })
                .collect(),
            ..MemoryOverview::default()
        }),
        ..MemoryPage::default()
    };
    for (at, scale) in [(SMALL, 100), (WIDE, 100), (SMALL, 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let stand = Stand::with_page(at, scale, lately(1), cx);
            cx.update(|cx| Theme::change(mode, None, cx));
            assert!(
                stand
                    .label("memory-activity-toggle", cx)
                    .contains("1 message not read")
            );
            stand.press("memory-activity-toggle", cx);
            stand.draw(cx, |window, cx| {
                for (id, label) in [
                    ("memory-total-current", "3 details saved"),
                    (
                        "memory-total-pending",
                        "3 messages waiting to be read, or being read",
                    ),
                    ("memory-total-failed", "1 message could not be read"),
                ] {
                    reveal(window, id, cx);
                    assert_eq!(window.find(id).label(), Some(label));
                }
                for index in 0..8usize {
                    reveal(window, ("memory-activity-source", index), cx);
                    assert!(
                        window
                            .find(("memory-activity-source", index))
                            .label()
                            .unwrap()
                            .contains("nothing new in it")
                    );
                }
            });
            // Nothing can read it: the button rests, and the line says what to do.
            stand.tell(
                Event::Memory(MemoryEvent::Status(MemoryStatus::WaitingForModel)),
                cx,
            );
            stand.press("memory-retry-failed", cx);
            assert_eq!(stand.sent(), []);
            assert!(
                stand
                    .label("memory-capture-help", cx)
                    .contains("first choose the AI")
            );
            assert!(stand.there("memory-lately-models", cx));
            stand.tell(Event::Memory(MemoryEvent::Status(MemoryStatus::Ready)), cx);
            stand.press("memory-retry-failed", cx);
            let retry = stand.request();
            assert_eq!(retry.action, MemoryAction::RetryFailed);
            stand.answer(&retry, MemoryReviewResult::Retried(1), cx);
            assert!(
                stand
                    .label("memory-action-notice", cx)
                    .starts_with("1 message will be read again.")
            );
            let reload = stand.list_request();
            stand.answer(&reload, MemoryReviewResult::Page(lately(0)), cx);
            assert!(!stand.there("memory-retry-failed", cx));
            // One of them opens, and the way back is this part.
            stand.press(("memory-activity-source", 2usize), cx);
            assert_eq!(
                stand.request().action,
                MemoryAction::InspectSource(EpisodeId("episode:2".into()))
            );
            stand.press("memory-close-source", cx);
            assert!(stand.there("memory-totals", cx));
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// Sharing.

/// Mum's one-person group, folded for real with signatures waived.
fn mums_group() -> sovra_core::group::GroupState {
    use sovra_core::group::{
        DeviceId, GroupId, MembershipBody, PersonId, Signature, SignatureVerifier, UnsignedOp,
    };
    struct AcceptAll;
    impl SignatureVerifier for AcceptAll {
        fn verify(&self, _: &DeviceId, _: &[u8], _: &Signature) -> bool {
            true
        }
    }
    let mum = DeviceId([1; 32]);
    let group = GroupId::derive(&mum, &[9; 16]);
    let genesis = UnsignedOp {
        group,
        author: mum,
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(1),
        body: MembershipBody::Genesis {
            name: "Family".into(),
            nonce: [9; 16],
            founder: PersonId([10; 32]),
            founder_name: "Mum".into(),
            device_name: "Mum's laptop".into(),
        },
    }
    .sign(Signature([0; 64]));
    sovra_core::group::fold(group, [&genesis], &AcceptAll)
}

const FOR_THE_GROUP: &str = "Mum's dentist is Dr Patel";

/// A detail is open in Mum's group, and its words for the group are in the box.
fn about_to_share(
    at: (f32, f32),
    there_already: Vec<sovra_core::group::SharedDetail>,
    cx: &mut TestAppContext,
) -> Stand {
    let stand = Stand::shell(at, 100, cx);
    group_says(&stand, in_groups(&["Family"]), cx);
    group_says(
        &stand,
        sovra_core::group::GroupEvent::Loaded {
            this_computer: sovra_core::group::DeviceId([1; 32]),
            group: Some(mums_group()),
        },
        cx,
    );
    group_says(
        &stand,
        sovra_core::group::GroupEvent::Knowledge(there_already),
        cx,
    );
    let mut dentist = saved("fact:tea", "User's dentist is Dr Patel");
    dentist.entities = vec!["user".into(), "Dr Patel".into()];
    stand.arrive(page(vec![dentist.clone()]), cx);
    stand.open(0, dentist, cx);
    stand.press("memory-share", cx);
    stand
}

/// Family is the first, and the one on screen.
fn in_groups(names: &[&str]) -> sovra_core::group::GroupEvent {
    use sovra_core::group::{GroupEvent, GroupId, GroupSummary, Role};
    let summary = |(index, name): (usize, &&str)| GroupSummary {
        group: if index == 0 {
            mums_group().group
        } else {
            GroupId([7; 32])
        },
        name: (*name).into(),
        people: 2,
        you: "Mum".into(),
        shown: index == 0,
        new: 0,
        role: Role::Admin,
        can_share: true,
        can_borrow_ai: false,
        online_peers: 0,
        total_peers: 1,
        circles: Vec::new(),
        others: Vec::new(),
    };
    GroupEvent::Memberships(names.iter().enumerate().map(summary).collect())
}

fn group_says(stand: &Stand, event: sovra_core::group::GroupEvent, cx: &mut TestAppContext) {
    stand.tell(Event::Group(Box::new(event)), cx);
}

/// Mum shared this, and her computer saved it.
fn in_the_group(
    number: u8,
    status: sovra_core::group::DetailStatus,
) -> sovra_core::group::SharedDetail {
    use sovra_core::group::{DeviceId, OpHash, PersonId, SharedDetail, Space};
    SharedDetail {
        id: OpHash([number; 32]),
        text: FOR_THE_GROUP.into(),
        about: vec![],
        author: DeviceId([1; 32]),
        person: Some(PersonId([10; 32])),
        shared_by: "Mum".into(),
        computer: "Mum's laptop".into(),
        shared_at: Timestamp(2),
        valid_at: None,
        replaces: vec![],
        status,
        agreed_by: std::collections::BTreeSet::default(),
        from_former_member: false,
        space: Space::Group,
    }
}

/// What went to the group since the last look.
fn shares(stand: &Stand) -> Vec<(String, Vec<String>)> {
    use sovra_core::group::GroupCommand;
    std::iter::from_fn(|| stand.commands.try_recv().ok())
        .filter_map(|command| match command {
            // By name, and never to whichever group is on screen.
            Command::Group(GroupCommand::In { group, command }) => {
                assert_eq!(group, mums_group().group);
                match *command {
                    GroupCommand::Share { text, about, .. } => Some((text, about)),
                    other => panic!("{other:?}"),
                }
            }
            _ => None,
        })
        .collect()
}

fn words_to_share(stand: &Stand, cx: &mut TestAppContext) -> String {
    let view = stand.view(cx);
    cx.update(|cx| view.read(cx).share_draft.read(cx).value().to_string())
}

/// Regression: it said "Shared" as soon as the request had left the page.
#[gpui_kit::test]
fn a_saved_detail_can_be_reworded_and_shared_with_the_group(cx: &mut TestAppContext) {
    use sovra_core::group::{DetailStatus, GroupEvent};
    for at in [SMALL, (1280., 900.)] {
        let stand = about_to_share(at, vec![], cx);
        assert_eq!(
            words_to_share(&stand, cx),
            FOR_THE_GROUP,
            "reworded for the group"
        );
        assert!(
            stand
                .label("memory-share-who", cx)
                .starts_with("Everyone in Family will see this")
        );
        stand.press("memory-share-confirm", cx);
        assert_eq!(
            shares(&stand),
            [(
                FOR_THE_GROUP.to_owned(),
                vec!["Mum".to_owned(), "Dr Patel".to_owned()]
            )],
            "{at:?}"
        );
        // Not shared before the group has it, and not sent twice.
        assert!(!stand.there("memory-action-notice", cx));
        assert_eq!(
            stand.label("memory-share-confirm", cx),
            "Sharing with Family…"
        );
        stand.press("memory-share-confirm", cx);
        assert_eq!(shares(&stand), [] as [(String, Vec<String>); 0]);

        group_says(
            &stand,
            GroupEvent::Knowledge(vec![in_the_group(1, DetailStatus::Current)]),
            cx,
        );
        assert!(!stand.there("memory-share-group", cx));
        // It is said where it was pressed: in sight, without scrolling.
        stand.draw(cx, |window, _| {
            let said = window.find("memory-action-notice");
            assert_eq!(
                said.label(),
                Some("Shared with Family. Their computers get it as soon as they are connected.")
            );
            let pane = window.find("sovra-knowledge-view").bounds();
            assert!(said.visible());
            assert!(said.bounds().top() >= pane.top() && said.bounds().bottom() <= pane.bottom());
            let detail = window.find("memory-detail").bounds();
            assert!(said.bounds().top() >= detail.top());
        });
    }
}

/// Regression: **Share** was for the group that was looked at last.
#[gpui_kit::test]
fn with_two_groups_sharing_a_detail_asks_which_one(cx: &mut TestAppContext) {
    let stand = about_to_share((1280., 900.), vec![], cx);
    stand.press("memory-share-cancel", cx);
    group_says(&stand, in_groups(&["Family", "Work"]), cx);
    assert!(!stand.there("memory-share-sheet", cx), "one way is enough");
    stand.press("memory-share", cx);
    assert!(!stand.there("memory-share-confirm", cx));
    assert!(stand.there("share-sheet-choose-group", cx));
    assert!(!stand.there("share-sheet-details", cx));
    let press = |id: ElementId, cx: &mut TestAppContext| {
        stand.draw(cx, |window, cx| window.click(id, cx));
    };
    press("share-sheet-submit".into(), cx);
    assert_eq!(shares(&stand), [] as [(String, Vec<String>); 0]);
    press(("share-sheet-group", 0usize).into(), cx);
    press("share-sheet-submit".into(), cx);
    assert_eq!(
        shares(&stand),
        [(
            FOR_THE_GROUP.to_owned(),
            vec!["Mum".to_owned(), "Dr Patel".to_owned()]
        )]
    );
}

#[gpui_kit::test]
fn a_share_that_is_refused_says_why_and_keeps_its_words(cx: &mut TestAppContext) {
    use sovra_core::group::{DetailStatus, GroupEvent, GroupProblem};
    let refusal = || {
        GroupEvent::Problem(GroupProblem::Other(
            "Nothing was shared because this computer couldn't save it: the disk is full.".into(),
        ))
    };
    for at in [SMALL, WIDE] {
        let stand = about_to_share(at, vec![], cx);
        stand.press("memory-share-confirm", cx);
        assert_eq!(shares(&stand).len(), 1);
        group_says(&stand, refusal(), cx);
        let problem = stand.label("memory-action-problem", cx);
        assert!(problem.starts_with("That was not shared."), "{problem}");
        assert!(problem.contains("the disk is full"), "{problem}");
        assert!(!stand.there("memory-action-notice", cx));
        assert_eq!(words_to_share(&stand, cx), FOR_THE_GROUP);

        // The same refusal again is an answer of its own.
        stand.press("memory-share-confirm", cx);
        assert_eq!(shares(&stand).len(), 1);
        assert!(!stand.there("memory-action-problem", cx));
        group_says(&stand, refusal(), cx);
        assert!(
            stand
                .label("memory-action-problem", cx)
                .contains("the disk is full")
        );

        // Another try, and the page is left before the answer.
        stand.press("memory-share-confirm", cx);
        assert_eq!(shares(&stand).len(), 1);
        stand.press("memory-close", cx);
        group_says(
            &stand,
            GroupEvent::Knowledge(vec![in_the_group(1, DetailStatus::Current)]),
            cx,
        );
        assert!(
            stand
                .label("memory-action-notice", cx)
                .starts_with("Shared with Family.")
        );
    }
}

#[gpui_kit::test]
fn a_share_without_an_answer_is_never_called_shared(cx: &mut TestAppContext) {
    use sovra_core::group::{DetailStatus, GroupEvent};
    // The same words were shared once and taken back: that is not the answer.
    let earlier = || in_the_group(1, DetailStatus::Withdrawn);
    let stand = about_to_share(SMALL, vec![earlier()], cx);
    stand.press("memory-share-confirm", cx);
    assert_eq!(shares(&stand).len(), 1);
    group_says(&stand, GroupEvent::Knowledge(vec![earlier()]), cx);
    assert!(!stand.there("memory-action-notice", cx));
    rest(20_000, cx);
    assert!(!stand.there("memory-action-notice", cx));
    let unknown = stand.label("memory-action-problem", cx);
    assert!(unknown.contains("not known yet"), "{unknown}");
    assert!(unknown.contains("Groups"), "{unknown}");
    assert_eq!(words_to_share(&stand, cx), FOR_THE_GROUP);
    // It can still come later.
    group_says(
        &stand,
        GroupEvent::Knowledge(vec![in_the_group(2, DetailStatus::Current), earlier()]),
        cx,
    );
    assert!(
        stand
            .label("memory-action-notice", cx)
            .starts_with("Shared with Family.")
    );
    assert!(!stand.there("memory-share-group", cx));
}
