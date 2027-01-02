use super::*;
use crate::ChatMessage;
use crate::chat_group::{FromGroup, SeenBy};
use crate::group::GroupId;

const SECRET: &str = "Mum is allergic to bees";

fn family() -> FromGroup {
    FromGroup {
        group: GroupId([1; 32]),
        seen_by: SeenBy::Everyone,
    }
}

fn offer(request: &str, board: Option<&str>) -> CodeOffer {
    CodeOffer {
        request: request.into(),
        board: board.map(str::to_owned),
    }
}

fn code() -> AgUiWidget {
    AgUiWidget::CodeWriting {
        language: "html".into(),
        content: "<p>Chores</p>".into(),
        artifact_id: None,
    }
}

/// A message, whether the person typed it, whose its answer is, and that answer.
type Said<'a> = (
    &'a str,
    bool,
    Option<FromGroup>,
    &'a str,
    Option<AgUiWidget>,
);

/// A chat of messages, each with its answer and what the answer can hold.
fn chat(said: &[Said<'_>]) -> WorkspaceState {
    let mut state = WorkspaceState::new(1);
    for (at, (words, typed, from, answer, card)) in said.iter().enumerate() {
        let mut message = ChatMessage::user(format!("u{at}"), *words, "now");
        message.typed = *typed;
        if let Some(from) = from {
            message.mark_from(*from);
        }
        let cards = card.iter().cloned().collect();
        let answer = ChatMessage::assistant(format!("a{at}"), *answer, "now", cards);
        state.messages.extend([message, answer]);
    }
    state
}

#[test]
fn what_an_answer_for_a_group_says_stays_in_the_chat() {
    let mut state = chat(&[
        ("Hello", true, None, "Hello.", None),
        ("Who can't have honey?", true, Some(family()), SECRET, None),
    ]);
    let earlier = state.earlier_for_code();
    assert_eq!(
        earlier.messages,
        ["Hello", "Hello.", "Who can't have honey?"]
    );
    assert!(earlier.left_out);

    // A button of that answer says what the answer does.
    let mut pressed = ChatMessage::user("u2", format!("Write down that {SECRET}"), "now");
    pressed.words_are_from(family());
    state.messages.push(pressed);
    assert_eq!(state.earlier_for_code().messages, earlier.messages);

    let state = chat(&[("Hello", true, None, "Hello.", None)]);
    assert!(!state.earlier_for_code().left_out);
    assert_eq!(
        WorkspaceState::new(1).earlier_for_code(),
        EarlierWords::default()
    );
}

#[test]
fn a_pi_card_names_its_board() {
    let card = |from| {
        let pi = AgUiWidget::RaspberryPi {
            service_id: "pi".into(),
            board_id: "pi-5".into(),
        };
        chat(&[("Is it on?", true, from, "Yes.", Some(pi))])
    };
    let named = card(None).earlier_for_code().messages;
    assert_eq!(named, ["Is it on?", "Yes.. Raspberry Pi 5"]);
    assert_eq!(
        card(Some(family())).earlier_for_code().messages,
        ["Is it on?"]
    );
}

#[test]
fn words_nobody_typed_go_along_only_where_no_group_is_in_them() {
    let of_family = chat(&[("Hello", true, Some(family()), SECRET, None)]);
    let plain = chat(&[("Hello", true, None, "Hello.", None)]);
    assert_eq!(
        of_family.words_for_code("!ls", true).as_deref(),
        Some("!ls")
    );
    assert_eq!(of_family.words_for_code("!ls", false), None);
    assert_eq!(plain.words_for_code("!ls", false).as_deref(), Some("`!ls`"));
}

#[test]
fn an_offer_for_a_group_starts_with_the_persons_question_and_the_board_on_the_card() {
    const ASKED: &str = "Could something water the plants?";
    let offered = offer(&format!("A plant timer. {SECRET}"), Some("raspberry-pi"));
    let card = || Some(AgUiWidget::CodeOffer(offered.clone()));

    let state = chat(&[(ASKED, true, None, "Yes.", card())]);
    assert_eq!(state.project_offered(&offered), offered.project());

    let state = chat(&[(ASKED, true, Some(family()), "Yes.", card())]);
    let project = state.project_offered(&offered);
    assert_eq!(project.request.as_deref(), Some(ASKED));
    assert_eq!(project.device.map(|board| board.id), Some("raspberry-pi"));
    assert!(project.left_out);
    assert!(
        !project.folder_name.contains("bees"),
        "{}",
        project.folder_name
    );

    // A yes says nothing of what to make, so the helper waits to be told.
    let state = chat(&[("Yes please, go ahead", true, Some(family()), "Yes.", card())]);
    let project = state.project_offered(&offered);
    assert_eq!((project.request, project.left_out), (None, true));
    assert_eq!(project.folder_name, "raspberry-pi-project");

    // A later answer for nobody's group does not make the offer before it free.
    let state = chat(&[
        (ASKED, true, Some(family()), "Yes.", card()),
        ("Thanks", true, None, "You are welcome.", None),
    ]);
    assert!(state.project_offered(&offered).left_out);

    // The card is gone, and the chat has words of a group.
    let state = chat(&[(ASKED, true, Some(family()), "Yes.", None)]);
    assert!(state.project_offered(&offered).left_out);
}

#[test]
fn an_offer_that_says_what_the_person_typed_leaves_nothing_out() {
    const ASKED: &str = "Make a page for the chores";
    for (words, left_out) in [(ASKED, false), ("", false), (SECRET, true)] {
        let offered = offer(words, None);
        let card = Some(AgUiWidget::CodeOffer(offered.clone()));
        let state = chat(&[(ASKED, true, Some(family()), "Yes.", card)]);
        let project = state.project_offered(&offered);
        assert_eq!(project.left_out, left_out, "{words}");
        let request = (!words.is_empty()).then_some(ASKED);
        assert_eq!(project.request.as_deref(), request);
    }
}

#[test]
fn code_goes_on_with_the_request_that_it_was_written_for() {
    let state = chat(&[
        (
            "Write me a snake game",
            true,
            None,
            "Here it is.",
            Some(code()),
        ),
        ("What does line 12 do?", true, None, "It moves.", None),
    ]);
    let project = state.project_of_shown_code().expect("a request");
    assert_eq!(project.request.as_deref(), Some("Write me a snake game"));
    assert!(!project.left_out);

    let mut state = chat(&[(SECRET, false, Some(family()), "Here.", Some(code()))]);
    state.messages[0].words_are_from(family());
    let project = state.project_of_shown_code().expect("a request");
    assert_eq!((project.request, project.left_out), (None, true));

    let state = chat(&[("Write it", true, None, "No code.", None)]);
    assert_eq!(state.project_of_shown_code(), None);
}
