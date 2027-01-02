//! Knowledge → People: one person, several ways to reach them, and a review before sending.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Entity, ScrollDelta, TestAppContext, WindowHandle, point, px, size,
};
use sovra_core::communications::{MessageDelivery, OutboundMessage};
use sovra_core::connections::{
    ChannelKind, ConnectionCommand, ConnectionEvent, LinkedDevice, SyncedGroup, WhatsAppStatus,
};
use sovra_core::models::InterfaceScale;
use sovra_core::people::{PeopleBook, PeopleTopic, Reach};
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::Shell;

use crate::knowledge_support::reveal;

/// The People page of a window, with the runtime played by the test.
struct Page {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

impl Page {
    fn open(cx: &mut TestAppContext, (width, height): (f32, f32), book: PeopleBook) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(100), cx);
            Theme::change(ThemeMode::Dark, None, cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let page = Self {
            window,
            shell: shell.expect("shell"),
            commands,
            events,
        };
        page.hears(ConnectionEvent::PeopleChanged(book), cx);
        page.draw(cx, |shell, window, cx| {
            shell.update(cx, Shell::open_knowledge_people);
            window.render_frame(cx);
        });
        // What the window asks for by itself when it opens is not a press.
        page.asked();
        page
    }

    fn hears(&self, event: ConnectionEvent, cx: &mut TestAppContext) {
        self.events
            .send_blocking(Event::Connections(event))
            .expect("the window listens");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }

    fn draw<T>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&Entity<Shell>, &mut gpui_kit::Window, &mut gpui_kit::App) -> T,
    ) -> T {
        let done = cx
            .update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                let done = act(&self.shell, window, cx);
                window.render_frame(cx);
                done
            })
            .expect("the window is open");
        cx.run_until_parked();
        done
    }

    fn press(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.draw(cx, |_, window, cx| {
            reveal(window, id.clone(), cx);
            window.click(id, cx);
        });
    }

    fn label(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) -> Option<String> {
        self.draw(cx, |_, window, _| {
            window
                .try_find(id)
                .map(|found| found.label().unwrap_or("").to_owned())
        })
    }

    fn write(&self, text: &str, cx: &mut TestAppContext) {
        self.draw(cx, |shell, window, cx| write(shell, text, window, cx));
    }

    fn draft(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .people_message_draft()
                .map(|draft| draft.read(cx).value().to_string())
        })
    }

    /// The connection commands that were sent since the last time.
    fn asked(&self) -> Vec<ConnectionCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Connections(command) => Some(command),
                _ => None,
            })
            .collect()
    }
}

/// Writes to whoever is open.
fn write(shell: &Entity<Shell>, text: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let draft = shell
        .read(cx)
        .people_message_draft()
        .cloned()
        .expect("somebody is open, with a box to write in");
    draft.update(cx, |draft, cx| draft.set_value(text, window, cx));
}

fn book(everyone: &[(Reach, &str, &str)]) -> PeopleBook {
    let mut book = PeopleBook::default();
    for (reach, handle, name) in everyone {
        assert!(book.observe_handle(*reach, handle, name));
    }
    book
}

fn online() -> ConnectionEvent {
    ConnectionEvent::StatusChanged(WhatsAppStatus::Connected {
        device: LinkedDevice {
            phone_display: "+44 7700 900123".into(),
            device_jid: "447700900123:1@s.whatsapp.net".into(),
            companion_name: "Sovra".into(),
            linked_at: Timestamp(0),
        },
        online: true,
    })
}

fn review(session: String, text: &str) -> ConnectionEvent {
    ConnectionEvent::OutboundChanged(OutboundMessage {
        id: "review-1".into(),
        session_id: session,
        channel: ChannelKind::WhatsApp,
        sender: "+447700900123".into(),
        recipient: "447700900111@s.whatsapp.net".into(),
        recipient_label: "Mia Ito".into(),
        text: text.into(),
        delivery: MessageDelivery::Review,
        created_at: Timestamp(0),
        expires_at: Timestamp(i64::MAX),
    })
}

const MIA: (Reach, &str, &str) = (Reach::WhatsApp, "+447700900111", "Mia Ito");
const DAD: (Reach, &str, &str) = (Reach::WhatsApp, "+447700900222", "Dad");
const MIA_AGAIN: (Reach, &str, &str) = (Reach::WhatsApp, "+447700900333", "Mia Ito new");
const CARD: &str = "person-card";

/// One draft was shared by everybody: what was written for Mia stood in the
/// box of whoever was opened next, and could be sent to them.
#[gpui_kit::test]
fn what_is_written_for_one_person_is_never_shown_with_another(cx: &mut TestAppContext) {
    for size in [(1280., 820.), (640., 420.)] {
        let page = Page::open(cx, size, book(&[MIA, DAD]));
        let back = |cx: &mut TestAppContext| {
            let closes = if page.label("people-back", cx).is_some() {
                "people-back"
            } else {
                "people-close"
            };
            page.press(closes, cx);
        };
        page.press((CARD, 0usize), cx);
        page.write("I miss you", cx);
        back(cx);
        assert_eq!(
            page.label(("person-unsent", 0usize), cx).as_deref(),
            Some("Not sent yet"),
            "{size:?}: the list says who has something waiting"
        );
        assert_eq!(page.label(("person-unsent", 1usize), cx), None);

        page.press((CARD, 1usize), cx);
        assert_eq!(page.draft(cx).as_deref(), Some(""), "{size:?}");
        page.press(("person-prepare", 1usize), cx);
        assert!(page.asked().is_empty(), "there is nothing to send to Dad");
        assert_eq!(
            page.label("people-message-problem", cx).as_deref(),
            Some("Write a message first.")
        );
        back(cx);

        page.press((CARD, 0usize), cx);
        assert_eq!(
            page.draft(cx).as_deref(),
            Some("I miss you"),
            "{size:?}: kept when it was closed"
        );
        page.press(("person-prepare", 0usize), cx);
        assert!(matches!(
            page.asked().as_slice(),
            [ConnectionCommand::PrepareMessage { recipient, text, .. }]
                if recipient == "person:person-1" && text == "I miss you"
        ));
        let session = page
            .shell
            .read_with(cx, |shell, _| shell.workspace().session_id.clone());
        page.hears(review(session, "I miss you"), cx);
        page.shell.read_with(cx, |shell, _| {
            assert_eq!(shell.workspace().active_tab, NavTab::Chat);
        });
        page.draw(cx, |shell, _, cx| {
            shell.update(cx, Shell::open_knowledge_people);
        });
        // People opens with its list, which has nobody waiting any more.
        page.draw(cx, |_, _, _| {});
        assert_eq!(page.label(("person-unsent", 0usize), cx), None, "{size:?}");
        page.press((CARD, 0usize), cx);
        page.draw(cx, |_, _, _| {});
        assert_eq!(
            page.draft(cx).as_deref(),
            Some(""),
            "{size:?}: it went to review, so nothing is left to send twice"
        );
    }
}

/// Somebody with an email address alone had a message box that led nowhere.
#[gpui_kit::test]
fn somebody_who_cannot_be_messaged_has_a_reason_and_not_a_dead_box(cx: &mut TestAppContext) {
    let page = Page::open(
        cx,
        (1280., 820.),
        book(&[(Reach::Email, "ada@example.com", "Ada Lovelace")]),
    );
    page.press((CARD, 0usize), cx);
    assert_eq!(page.label("people-message", cx), None);
    assert_eq!(page.label(("person-prepare", 0usize), cx), None);
    let why = page.label("people-cannot-message", cx).expect("a reason");
    assert!(why.contains("WhatsApp is not connected"), "{why}");
    page.hears(online(), cx);
    let why = page.label("people-cannot-message", cx).expect("a reason");
    assert!(
        why.contains("no WhatsApp number is saved for Ada Lovelace"),
        "{why}"
    );
    page.press("people-open-connections", cx);
    page.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().active_tab, NavTab::Connections);
    });
}

/// Two cards were joined with one press, with no question and no way back.
#[gpui_kit::test]
fn two_cards_are_joined_after_a_question_and_separated_again(cx: &mut TestAppContext) {
    let mut people = book(&[MIA, DAD, MIA_AGAIN]);
    let page = Page::open(cx, (1280., 820.), people.clone());
    // The newer card: it goes, and what is open follows to the one that stays.
    page.press((CARD, 2usize), cx);
    page.write("See you at 3", cx);
    assert_eq!(
        page.label("people-join", cx).as_deref(),
        Some("Is Mia Ito the same person as Mia Ito new?")
    );
    let after = page.label("people-join-after", cx).expect("what happens");
    assert!(
        after.contains("with the name Mia Ito,") && after.contains("separate them again"),
        "{after}"
    );
    page.press(("person-link", 0usize), cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::LinkPeople { keep, merge }]
            if keep == "person-3" && merge == "person-1"
    ));
    assert_eq!(page.label("people-said", cx), None, "not before it is done");

    people.link_people("person-3", "person-1").expect("joined");
    page.hears(ConnectionEvent::PeopleChanged(people.clone()), cx);
    assert_eq!(
        page.label("people-open-name", cx).as_deref(),
        Some("Mia Ito")
    );
    let said = page.label("people-said", cx).expect("what was done");
    assert!(said.contains("Mia Ito new is part of this card"), "{said}");
    assert_eq!(
        page.draft(cx).as_deref(),
        Some("See you at 3"),
        "what was written for the person goes along"
    );
    // Two numbers are on the card now. Which one is used is in sight.
    page.press(("people-number", 1usize), cx);
    page.press(("person-prepare", 0usize), cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::PrepareMessage { recipient, .. }] if recipient == "+447700900333"
    ));

    page.press("people-undo", cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::SeparatePeople { card }] if card == "person-3"
    ));
    people.separate("person-3").expect("separated");
    page.hears(ConnectionEvent::PeopleChanged(people.clone()), cx);
    let said = page.label("people-said", cx).expect("what was done");
    assert!(said.contains("card of their own again"), "{said}");

    // Later, without the undo, the joined card still has the way back.
    people.link_people("person-1", "person-3").expect("joined");
    page.hears(ConnectionEvent::PeopleChanged(people), cx);
    page.press((CARD, 1usize), cx);
    page.press((CARD, 0usize), cx);
    assert_eq!(page.label("people-said", cx), None);
    page.press(("person-separate", 0usize), cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::SeparatePeople { card }] if card == "person-3"
    ));
}

/// Regression: with words on both cards, those of the one that went were kept
/// out of sight and nothing said so.
#[gpui_kit::test]
fn words_on_both_of_two_joined_cards_stay_in_sight(cx: &mut TestAppContext) {
    for room in [(1280., 820.), (640., 420.)] {
        let apart = book(&[MIA, DAD, MIA_AGAIN]);
        let mut joined = apart.clone();
        joined.link_people("person-3", "person-1").expect("joined");
        let page = Page::open(cx, room, apart.clone());
        // Without the room for both, a person takes the place of the list.
        let shows = |card: usize, page: &Page, cx: &mut TestAppContext| {
            if page.label("people-back", cx).is_some() {
                page.press("people-back", cx);
            }
            page.press((CARD, card), cx);
        };
        shows(2, &page, cx);
        page.write("Bring the keys", cx);
        shows(0, &page, cx);
        page.write("See you at 3", cx);
        assert_eq!(page.label(("people-other-words", 0usize), cx), None);

        page.hears(ConnectionEvent::PeopleChanged(joined.clone()), cx);
        assert_eq!(page.draft(cx).as_deref(), Some("See you at 3"));
        let said = page
            .label(("people-other-words", 0usize), cx)
            .expect("the other words are in sight");
        assert!(
            said.contains("Mia Ito new") && said.contains("“Bring the keys”"),
            "{said}"
        );

        // Separated again, each card has its own words.
        page.hears(ConnectionEvent::PeopleChanged(apart), cx);
        assert_eq!(page.label(("people-other-words", 0usize), cx), None);
        assert_eq!(page.draft(cx).as_deref(), Some("See you at 3"));
        shows(2, &page, cx);
        assert_eq!(page.draft(cx).as_deref(), Some("Bring the keys"));

        // Or both go into the one message, and are said once.
        page.hears(ConnectionEvent::PeopleChanged(joined), cx);
        page.press(("people-take-words", 0usize), cx);
        assert_eq!(
            page.draft(cx).as_deref(),
            Some("See you at 3\n\nBring the keys")
        );
        assert_eq!(page.label(("people-other-words", 0usize), cx), None);
    }
}

#[gpui_kit::test]
fn different_people_are_remembered_and_not_now_only_waits(cx: &mut TestAppContext) {
    let mut people = book(&[MIA, DAD, MIA_AGAIN]);
    let page = Page::open(cx, (1280., 820.), people.clone());
    page.press((CARD, 0usize), cx);
    page.press(("person-not-now", 0usize), cx);
    assert_eq!(page.label("people-join", cx), None);
    assert!(page.asked().is_empty(), "nothing is decided");
    page.press((CARD, 1usize), cx);
    page.press((CARD, 0usize), cx);
    assert!(page.label("people-join", cx).is_some(), "it is asked later");

    page.press(("person-different", 0usize), cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::TellPeopleApart {
            different: true,
            ..
        }]
    ));
    people.set_different("person-1", "person-3", true);
    page.hears(ConnectionEvent::PeopleChanged(people), cx);
    assert_eq!(page.label("people-join", cx), None);
    assert!(page.label("people-undo", cx).is_some());
    page.press((CARD, 2usize), cx);
    assert_eq!(page.label("people-join", cx), None, "from either side");
    page.press(("person-ask-again", 0usize), cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::TellPeopleApart {
            different: false,
            ..
        }]
    ));
}

/// What failed was said on the Connections page alone.
#[gpui_kit::test]
fn what_went_wrong_is_said_beside_what_it_is_about(cx: &mut TestAppContext) {
    let mut people = book(&[MIA, DAD]);
    people
        .attach("person-2", Reach::Email, "home@example.com")
        .expect("added");
    let page = Page::open(cx, (1280., 820.), people.clone());
    page.press((CARD, 0usize), cx);

    // A message, while WhatsApp is not connected.
    page.write("Hello", cx);
    page.press(("person-prepare", 0usize), cx);
    page.hears(
        ConnectionEvent::PeopleProblem {
            about: PeopleTopic::Message {
                recipient: "person:person-1".into(),
            },
            message: "WhatsApp is not connected and online.".into(),
        },
        cx,
    );
    let why = page
        .label("people-message-problem", cx)
        .expect("it is said here");
    assert!(why.contains("What you wrote is still here"), "{why}");
    assert!(page.label("people-problem-connections", cx).is_some());
    assert_eq!(page.draft(cx).as_deref(), Some("Hello"));
    // Typed, as a person does it: going on writing puts the problem away.
    page.draw(cx, |_, window, cx| {
        reveal(window, "people-message", cx);
        window.click("people-message", cx);
        window.input(" again", cx);
    });
    assert!(
        page.draft(cx)
            .is_some_and(|draft| draft.contains("again") && draft.contains("Hello"))
    );
    assert_eq!(page.label("people-message-problem", cx), None);

    // An address that is none.
    page.press("people-reach-toggle", cx);
    let type_email = |text: &'static str, cx: &mut TestAppContext| {
        page.draw(cx, |_, window, cx| {
            reveal(window, "people-email", cx);
            window.click("people-email", cx);
            window.press("ctrl-a", cx);
            window.input(text, cx);
        });
    };
    type_email("mia at home", cx);
    page.asked();
    page.press("people-add-email", cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::AttachHandle { value, .. }] if value == "mia at home"
    ));
    page.hears(
        ConnectionEvent::PeopleProblem {
            about: PeopleTopic::Reach {
                person_id: "person-1".into(),
                reach: Reach::Email,
            },
            message: "Enter an email address like sam@example.com.".into(),
        },
        cx,
    );
    assert_eq!(
        page.label("people-email-problem", cx).as_deref(),
        Some("Enter an email address like sam@example.com.")
    );
    assert_eq!(page.label("people-telegram-problem", cx), None);

    // One that somebody else has is a question, and joins nobody by itself.
    type_email("home@example.com", cx);
    page.press("people-add-email", cx);
    assert!(page.asked().is_empty(), "nobody was joined");
    let question = page.label("people-join", cx).expect("a question");
    assert!(
        question.contains("already saved with Dad") && question.contains("same person as Mia Ito"),
        "{question}"
    );
    page.press(("person-not-now", 0usize), cx);

    // One of her own is added, and the box is empty again.
    type_email("mia@example.com", cx);
    page.press("people-add-email", cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::AttachHandle { person_id, value, .. }]
            if person_id == "person-1" && value == "mia@example.com"
    ));
    people
        .attach("person-1", Reach::Email, "mia@example.com")
        .expect("added");
    page.hears(ConnectionEvent::PeopleChanged(people.clone()), cx);
    assert_eq!(
        page.label("people-said", cx).as_deref(),
        Some("mia@example.com was added.")
    );

    // People could not be fetched. Who is here stays, and it can be tried again.
    people.note_pull_failed();
    page.hears(ConnectionEvent::PeopleChanged(people), cx);
    assert!(page.label("people-sync-problem", cx).is_some());
    assert!(page.label((CARD, 1usize), cx).is_some());
    page.press("people-sync-again", cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::AskForPeople]
    ));
    assert!(page.label("people-asking", cx).is_some());
}

/// The rows could not be reached with Tab, or opened without a mouse.
#[gpui_kit::test]
fn every_row_is_reached_and_opened_with_the_keyboard(cx: &mut TestAppContext) {
    for size in [(1280., 820.), (640., 420.)] {
        let page = Page::open(cx, size, book(&[MIA, DAD]));
        page.draw(cx, |_, window, cx| {
            reveal(window, "people-search", cx);
            window.click("people-search", cx);
        });
        let mut reached = Vec::new();
        for _ in 0..12 {
            page.draw(cx, |_, window, cx| window.press("tab", cx));
            let at = page.draw(cx, |_, window, _| {
                (0..2usize).find(|index| {
                    window
                        .try_find((CARD, *index))
                        .is_some_and(|row| row.focused() == Some(true))
                })
            });
            reached.extend(at);
            if reached.len() == 2 {
                break;
            }
        }
        assert_eq!(reached, [0, 1], "{size:?}: Tab goes from row to row");
        page.draw(cx, |_, window, cx| window.press("enter", cx));
        assert_eq!(page.label("people-open-name", cx).as_deref(), Some("Dad"));
        // The keyboard is in the message box, and Escape leads back.
        page.draw(cx, |_, window, cx| window.input("Hi Dad", cx));
        assert_eq!(page.draft(cx).as_deref(), Some("Hi Dad"), "{size:?}");
        page.draw(cx, |_, window, cx| window.press("escape", cx));
        assert_eq!(page.label("people-open-name", cx), None, "{size:?}");
        assert!(page.label((CARD, 1usize), cx).is_some());
    }
}

/// An empty list said that nobody was there, and not what to do about it.
#[gpui_kit::test]
fn an_empty_list_says_why_and_leads_on(cx: &mut TestAppContext) {
    let page = Page::open(cx, (640., 420.), PeopleBook::default());
    let why = page.label("people-empty", cx).expect("why");
    assert!(why.contains("once you connect WhatsApp"), "{why}");
    page.hears(online(), cx);
    let why = page.label("people-empty", cx).expect("why");
    assert!(why.contains("has not shared anybody yet"), "{why}");
    page.press("people-sync-again", cx);
    assert!(matches!(
        page.asked().as_slice(),
        [ConnectionCommand::AskForPeople]
    ));
    let mut failed = PeopleBook::default();
    failed.note_pull_failed();
    page.hears(ConnectionEvent::PeopleChanged(failed), cx);
    assert!(page.label("people-sync-problem", cx).is_some());
    page.press("people-open-connections", cx);
    page.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().active_tab, NavTab::Connections);
    });
}

/// Somebody who is chosen on another page opens ready to be written to.
#[gpui_kit::test]
fn a_face_on_the_home_page_opens_with_a_box_to_write_in(cx: &mut TestAppContext) {
    let page = Page::open(cx, (1280., 820.), book(&[MIA, DAD]));
    page.draw(cx, |_, window, cx| {
        window.click("knowledge-overview", cx);
        window.render_frame(cx);
        reveal(window, ("knowledge-face", 1usize), cx);
        window.click(("knowledge-face", 1usize), cx);
    });
    page.draw(cx, |_, _, _| {});
    assert_eq!(page.label("people-open-name", cx).as_deref(), Some("Dad"));
    assert!(page.label("people-message", cx).is_some());
    assert_eq!(page.draft(cx).as_deref(), Some(""));
}

fn saved_person() -> (PeopleBook, String) {
    let mut book = PeopleBook::default();
    assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Sam Rivera"));
    let id = book.people[0].id.clone();
    book.attach(&id, Reach::Email, "sam@school.example")
        .expect("email joins the same person");
    assert_eq!(book.people.len(), 1);
    (book, id)
}

fn scroll_into(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    for _ in 0..40 {
        window.render_frame(cx);
        let row = window.find(id.clone());
        let pane = window.find("sovra-knowledge-view").bounds();
        if row.visible()
            && row.bounds().top() >= pane.top()
            && row.bounds().bottom() <= pane.bottom()
        {
            break;
        }
        let delta = if row.bounds().top() < pane.top() {
            80.
        } else {
            -80.
        };
        window.scroll(
            "sovra-knowledge-view",
            ScrollDelta::Pixels(point(px(0.), px(delta))),
            cx,
        );
    }
}

#[gpui_kit::test]
fn people_list_uses_the_same_words_in_both_themes(cx: &mut TestAppContext) {
    let mut first = None;
    for _run in 0..2 {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
            });
            let (mut book, person_id) = saved_person();
            assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Sam Rivera"));
            let mut shell = None;
            let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("shell");
            events
                .send_blocking(Event::Connections(ConnectionEvent::PeopleChanged(book)))
                .expect("people");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            let session = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, Shell::open_knowledge_people);
                window.render_frame(cx);
                assert!(window.try_find("people-empty").is_none());
                assert!(
                    window.try_find(("person-prepare", 0usize)).is_none(),
                    "rows stay compact until opened"
                );
                window.click(("person-card", 0usize), cx);
                write(&shell, "The school gate opens at 3.", window, cx);
                window.render_frame(cx);
                window.click("people-reach-toggle", cx);
                scroll_into(window, ("person-prepare", 0usize), cx);
                let found = labels_in(window);
                if let Some(earlier) = &first {
                    assert_eq!(&found, earlier, "{mode:?}");
                } else {
                    first = Some(found);
                }
                let words = first.clone().expect("labels");
                let joined = words.join(" ").to_ascii_lowercase();
                assert!(joined.contains("sam rivera"));
                assert!(joined.contains("whatsapp"));
                assert!(joined.contains("email"));
                assert!(joined.contains("+447700900111"));
                assert!(joined.contains("sam@school.example"));
                assert!(joined.contains("nothing is sent until you press send"));
                let first_card = window
                    .find(("person-channels", 0usize))
                    .label()
                    .unwrap_or("")
                    .to_owned();
                let second_card = window
                    .find(("person-channels", 1usize))
                    .label()
                    .unwrap_or("")
                    .to_owned();
                assert!(second_card.contains("+447700900222"));
                assert_ne!(first_card, second_card);
                for forbidden in ["token", "secret", "client id", "persona", "export"] {
                    assert!(
                        !joined.contains(forbidden),
                        "people list says {forbidden}: {joined}"
                    );
                }
                window.click(("person-prepare", 0usize), cx);
            })
            .expect("people");
            let prepared: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(prepared.iter().any(|command| {
                matches!(
                    command,
                    Command::Connections(ConnectionCommand::PrepareMessage {
                        recipient,
                        text,
                        channel: ChannelKind::WhatsApp,
                        ..
                    }) if recipient == &format!("person:{person_id}")
                        && text == "The school gate opens at 3."
                )
            }));
            assert!(
                !prepared.iter().any(|command| matches!(
                    command,
                    Command::Connections(ConnectionCommand::ReviewMessage { send: true, .. })
                )),
                "preparing must not send"
            );
            events
                .send_blocking(Event::Connections(ConnectionEvent::OutboundChanged(
                    OutboundMessage {
                        id: "review-sam".into(),
                        session_id: session,
                        channel: ChannelKind::WhatsApp,
                        sender: "+447700900123".into(),
                        recipient: "447700900111@s.whatsapp.net".into(),
                        recipient_label: "Sam Rivera".into(),
                        text: "The school gate opens at 3.".into(),
                        delivery: MessageDelivery::Review,
                        created_at: Timestamp(0),
                        expires_at: Timestamp(i64::MAX),
                    },
                )))
                .expect("review");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                assert_eq!(
                    shell.read(cx).workspace().active_tab,
                    NavTab::Chat,
                    "Message on WhatsApp opens the review"
                );
                window.render_frame(cx);
                for _ in 0..40 {
                    window.render_frame(cx);
                    let send = window.find(("message-review-send", 0usize));
                    let pane = window.find("chat-scroll-area").bounds();
                    if send.visible()
                        && send.bounds().top() >= pane.top()
                        && send.bounds().bottom() <= pane.bottom()
                    {
                        break;
                    }
                    let delta = if send.bounds().top() < pane.top() {
                        30.
                    } else {
                        -30.
                    };
                    window.scroll(
                        "chat-scroll-area",
                        ScrollDelta::Pixels(point(px(0.), px(delta))),
                        cx,
                    );
                }
                assert!(window.find(("message-review-send", 0usize)).visible());
            })
            .expect("review");
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Connections(ConnectionCommand::ReviewMessage { send: true, .. })
                )),
                "showing the review must not send"
            );
        }
    }
}

#[gpui_kit::test]
fn stored_whatsapp_group_shows_on_people_and_prepares_without_sending(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let (book, _) = saved_person();
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    events
        .send_blocking(Event::Connections(ConnectionEvent::PeopleChanged(book)))
        .expect("people");
    events
        .send_blocking(Event::Connections(ConnectionEvent::GroupsChanged(vec![
            SyncedGroup {
                id: "120363111@g.us".into(),
                subject: "School Gate".into(),
            },
        ])))
        .expect("groups");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, Shell::open_knowledge_people);
        window.render_frame(cx);
        assert!(
            window.try_find(("whatsapp-group-card", 0usize)).is_none(),
            "groups are a list of their own"
        );
        window.click("people-show-groups", cx);
        window.render_frame(cx);
        if let Some(hint) = window.try_find("people-choose") {
            assert_eq!(hint.label(), Some("Choose a group to write to it."));
        }
        scroll_into(window, ("whatsapp-group-card", 0usize), cx);
        window.click(("whatsapp-group-card", 0usize), cx);
        write(&shell, "The school gate opens at 3.", window, cx);
        window.render_frame(cx);
        let intro = window
            .find("whatsapp-groups-intro")
            .label()
            .unwrap_or("")
            .to_ascii_lowercase();
        assert!(
            intro.contains("does not answer group chats automatically"),
            "{intro}"
        );
        let card = window.find(("whatsapp-group-card", 0usize));
        assert!(card.visible());
        let card_label = card.label().unwrap_or("").to_ascii_lowercase();
        assert!(card_label.contains("school gate"), "{card_label}");
        assert!(
            window.try_find(("whatsapp-group-id", 0usize)).is_none(),
            "the long address is folded away"
        );
        window.click("whatsapp-group-details", cx);
        window.render_frame(cx);
        assert!(
            window
                .find(("whatsapp-group-id", 0usize))
                .label()
                .unwrap_or("")
                .contains("120363111@g.us")
        );
        scroll_into(window, ("whatsapp-group-prepare", 0usize), cx);
        let prepare = window.find(("whatsapp-group-prepare", 0usize));
        assert!(prepare.visible());
        assert!(prepare.label().unwrap_or("").contains("Message this group"));
        window.click(("whatsapp-group-prepare", 0usize), cx);
    })
    .expect("groups");
    let prepared: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(prepared.iter().any(|command| {
        matches!(
            command,
            Command::Connections(ConnectionCommand::PrepareMessage {
                recipient,
                text,
                channel: ChannelKind::WhatsApp,
                ..
            }) if recipient == "120363111@g.us"
                && text == "The school gate opens at 3."
        )
    }));
    assert!(
        !prepared.iter().any(|command| matches!(
            command,
            Command::Connections(ConnectionCommand::ReviewMessage { send: true, .. })
        )),
        "preparing a group must not send"
    );
}

fn labels_in(window: &gpui_kit::Window) -> Vec<String> {
    [
        "people-list",
        "people-join-hint",
        "people-safety",
        "people-telegram-note",
        "people-reach-prompt",
    ]
    .into_iter()
    .map(|id| window.find(id).label().unwrap_or("").to_owned())
    .chain([
        window
            .find(("person-card", 0usize))
            .label()
            .unwrap_or("")
            .to_owned(),
        window
            .find(("person-channels", 0usize))
            .label()
            .unwrap_or("")
            .to_owned(),
        window
            .find(("person-prepare", 0usize))
            .label()
            .unwrap_or("")
            .to_owned(),
    ])
    .collect()
}

#[gpui_kit::test]
fn people_list_stays_usable_at_minimum_wide_and_double_text(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let (book, _) = saved_person();
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("shell");
            events
                .send_blocking(Event::Connections(ConnectionEvent::PeopleChanged(book)))
                .expect("people");
            events
                .send_blocking(Event::Connections(ConnectionEvent::GroupsChanged(vec![
                    SyncedGroup {
                        id: "120363111@g.us".into(),
                        subject: "School Gate".into(),
                    },
                ])))
                .expect("groups");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, Shell::open_knowledge_people);
                window.render_frame(cx);
                scroll_into(window, ("person-card", 0usize), cx);
                let card = window.find(("person-card", 0usize));
                assert!(
                    card.visible(),
                    "{mode:?} {width}x{height} @{scale}: {card:?}"
                );
                assert!(card.bounds().left() >= px(0.));
                assert!(card.bounds().right() <= px(width));
                window.click(("person-card", 0usize), cx);
                // The page draws, and in its next frame stands where it should.
                window.render_frame(cx);
                window.render_frame(cx);
                // The whole box to write in, and the press under it, are in
                // sight at once: nobody has to scroll for them.
                let pane = window.find("sovra-knowledge-view").bounds();
                let message = window.find("people-message").bounds();
                let press = window.find(("person-prepare", 0usize)).bounds();
                assert!(
                    message.top() >= pane.top() - px(1.)
                        && press.bottom() <= pane.bottom() + px(1.),
                    "{mode:?} {width} @{scale}: {message:?} and {press:?} in {pane:?}"
                );
                // Beside the list where there is room, else in its place.
                let beside = width > 1000.;
                assert_eq!(window.try_find("people-back").is_some(), !beside);
                assert_eq!(
                    window.try_find(("person-card", 0usize)).is_some(),
                    beside,
                    "{width} @{scale}"
                );
                scroll_into(window, ("person-prepare", 0usize), cx);
                let prepare = window.find(("person-prepare", 0usize));
                let pane = window.find("sovra-knowledge-view").bounds();
                assert!(prepare.visible(), "{mode:?} {width} @{scale}");
                assert!(prepare.bounds().left() >= px(0.));
                assert!(prepare.bounds().right() <= px(width));
                assert!(prepare.bounds().top() >= pane.top());
                assert!(prepare.bounds().bottom() <= pane.bottom());
                assert!(prepare.bounds().bottom() <= px(height));
                if !beside {
                    scroll_into(window, "people-back", cx);
                    window.click("people-back", cx);
                }
                scroll_into(window, "people-show-groups", cx);
                window.click("people-show-groups", cx);
                scroll_into(window, ("whatsapp-group-card", 0usize), cx);
                let group = window.find(("whatsapp-group-card", 0usize));
                window.click(("whatsapp-group-card", 0usize), cx);
                scroll_into(window, ("whatsapp-group-prepare", 0usize), cx);
                let group_prepare = window.find(("whatsapp-group-prepare", 0usize));
                let pane = window.find("sovra-knowledge-view").bounds();
                assert!(group.visible(), "{mode:?} {width} @{scale}");
                assert!(group.bounds().left() >= px(0.));
                assert!(group.bounds().right() <= px(width));
                assert!(group_prepare.visible(), "{mode:?} {width} @{scale}");
                assert!(group_prepare.bounds().left() >= px(0.));
                assert!(group_prepare.bounds().right() <= px(width));
                assert!(group_prepare.bounds().top() >= pane.top());
                assert!(group_prepare.bounds().bottom() <= pane.bottom());
                assert!(group_prepare.bounds().bottom() <= px(height));
            })
            .expect("layout");
        }
    }
}

/// Typing in "Find someone" narrows the list to matching names or numbers, and
/// says how many matched; the message box never filters anything.
#[gpui_kit::test]
fn find_someone_filters_by_name_or_number(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let mut book = PeopleBook::default();
    for (number, name) in [
        ("+447398923102", "Aiden Hall"),
        ("+447525817836", "Aaron Dans Mate"),
        ("+66631418232", "Thai 10"),
    ] {
        assert!(book.observe_handle(Reach::WhatsApp, number, name));
    }
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    events
        .send_blocking(Event::Connections(ConnectionEvent::PeopleChanged(book)))
        .expect("people");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    let search = |text: &'static str, cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_knowledge_people(cx);
                shell.people_search().update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                });
                cx.notify();
            });
            window.render_frame(cx);
            let rows: Vec<String> = (0..3_usize)
                .filter_map(|index| window.try_find(("person-card", index)))
                .map(|row| row.label().unwrap_or("").to_owned())
                .collect();
            let count = window.find("people-count").label().unwrap_or("").to_owned();
            (rows, count)
        })
        .expect("people")
    };
    let (rows, count) = search("", cx);
    assert_eq!(rows.len(), 3);
    assert_eq!(count, "3 people");
    let (rows, count) = search("dan", cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("Aaron Dans Mate"), "{rows:?}");
    assert_eq!(count, "1 of 3 match “dan”");
    let (rows, _) = search("07398", cx);
    assert!(
        rows.len() == 1 && rows[0].starts_with("Aiden Hall"),
        "{rows:?}"
    );
    let (rows, count) = search("zebra", cx);
    assert_eq!(rows, Vec::<String>::new());
    assert!(count.starts_with("No one matches “zebra”"), "{count}");
    cx.update_window(window.into(), |_, window, cx| {
        window.click("people-clear-search", cx);
        window.render_frame(cx);
        assert!(window.try_find("people-clear-search").is_none());
        assert_eq!(window.find("people-count").label(), Some("3 people"));
    })
    .expect("people");
}

/// The message box is the chat's glass pill: who it is for as a chip, the
/// words, and a round arrow that can be pressed while the box is empty. A long
/// name never takes the room to write in, and a long draft keeps the arrow in
/// the box.
#[gpui_kit::test]
fn the_message_box_is_the_chat_pill_with_a_long_name_and_a_long_draft(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut book = PeopleBook::default();
            assert!(book.observe_handle(
                Reach::WhatsApp,
                "+447700900111",
                "Alexandria Featherstonehaugh-Montgomery of Little Puddleton",
            ));
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("shell");
            events
                .send_blocking(Event::Connections(ConnectionEvent::PeopleChanged(book)))
                .expect("people");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            let at = format!("{mode:?} {width}x{height}@{scale}");
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, Shell::open_knowledge_people);
                window.render_frame(cx);
                scroll_into(window, ("person-card", 0usize), cx);
                window.click(("person-card", 0usize), cx);
                window.render_frame(cx);
                window.render_frame(cx);
                scroll_into(window, ("person-prepare", 0usize), cx);

                let pane = window.find("sovra-knowledge-view").bounds();
                let pill = window.find("people-message-box").bounds();
                let field = window.find("people-message").bounds();
                let chip = window.find("people-message-to");
                let arrow = window.find(("person-prepare", 0usize));
                assert!(
                    pill.left() >= pane.left() - px(1.) && pill.right() <= pane.right() + px(1.),
                    "{at}: the message box is outside the pane: {pill:?} in {pane:?}"
                );
                assert!(
                    field.left() >= pill.left() - px(1.) && field.right() <= pill.right() + px(1.),
                    "{at}: the words are outside the box: {field:?} in {pill:?}"
                );
                assert!(
                    field.size.width >= px(60.),
                    "{at}: the long name left no room to write in: {field:?}"
                );
                // The chip is in the box, or above it where there is no room.
                let chip_at = chip.bounds();
                assert!(
                    chip_at.left() >= pill.left() - px(1.)
                        && chip_at.right() <= pill.right() + px(1.),
                    "{at}: the chip runs past the box: {chip_at:?} and {pill:?}"
                );
                assert!(
                    chip_at.bottom() <= pill.top() + px(1.)
                        || (chip_at.top() >= pill.top() - px(1.)
                            && chip_at.bottom() <= pill.bottom() + px(1.)),
                    "{at}: the chip is neither in the box nor above it"
                );
                assert!(
                    chip.label()
                        .is_some_and(|label| label.starts_with("To Alexandria")),
                    "{at}: {:?}",
                    chip.label()
                );
                let arrow_at = arrow.bounds();
                assert!(
                    arrow_at.left() >= pill.left() - px(1.)
                        && arrow_at.right() <= pill.right() + px(1.)
                        && arrow_at.top() >= pill.top() - px(1.)
                        && arrow_at.bottom() <= pill.bottom() + px(1.),
                    "{at}: the arrow is outside the box: {arrow_at:?} in {pill:?}"
                );
                assert_eq!(arrow.label(), Some("Message on WhatsApp"), "{at}");
                // Idle to look at, and still there to press.
                assert_ne!(arrow.disabled(), Some(true), "{at}");
                window.click(("person-prepare", 0usize), cx);
                window.render_frame(cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("people-message-problem").label(),
                    Some("Write a message first."),
                    "{at}"
                );
            })
            .expect("the empty box");

            cx.update_window(window.into(), |_, window, cx| {
                let rest = window.find("people-message-box").bounds();
                let draft = shell
                    .read(cx)
                    .people_message_draft()
                    .cloned()
                    .expect("a box to write in");
                let eight = ["A line of the message that is long enough to be read"; 8].join("\n");
                draft.update(cx, |draft, cx| draft.set_value(eight, window, cx));
                window.render_frame(cx);
                window.render_frame(cx);
                let pane = window.find("sovra-knowledge-view").bounds();
                let pill = window.find("people-message-box").bounds();
                let arrow = window.find(("person-prepare", 0usize)).bounds();
                assert!(
                    pill.size.height >= rest.size.height,
                    "{at}: the box shrank under eight lines: {pill:?} from {rest:?}"
                );
                assert!(
                    pill.left() >= pane.left() - px(1.) && pill.right() <= pane.right() + px(1.),
                    "{at}: the grown box is outside the pane: {pill:?} in {pane:?}"
                );
                assert!(
                    arrow.left() >= pill.left() - px(1.)
                        && arrow.right() <= pill.right() + px(1.)
                        && arrow.top() >= pill.top() - px(1.)
                        && arrow.bottom() <= pill.bottom() + px(1.),
                    "{at}: the arrow left the grown box: {arrow:?} in {pill:?}"
                );
                // The arrow stays on the last line, at the foot of the box.
                assert!(
                    pill.bottom() - arrow.bottom() <= arrow.top() - pill.top() + px(1.),
                    "{at}: the arrow is not at the foot of the box: {arrow:?} in {pill:?}"
                );
            })
            .expect("the long draft");
        }
    }
}
