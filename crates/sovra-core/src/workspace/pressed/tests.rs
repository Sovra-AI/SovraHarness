use super::*;
use crate::agui::{ClarifyChip, MapPlace};
use crate::chat_group::{ChatGroupEvent, NamedGroup, SeenBy, may_read};
use crate::group::{GroupId, OpHash, Space};
use crate::{ConversationContext, Event};

const FAMILY: GroupId = GroupId([1; 32]);
const WORK: GroupId = GroupId([2; 32]);

fn all_of(group: GroupId) -> FromGroup {
    FromGroup {
        group,
        seen_by: SeenBy::Everyone,
    }
}

fn few_of(group: GroupId) -> FromGroup {
    FromGroup {
        group,
        seen_by: SeenBy::Only(Space::Department {
            id: OpHash([7; 32]),
        }),
    }
}

fn buttons(labels: &[&str]) -> AgUiWidget {
    AgUiWidget::Components {
        surface_id: "card".into(),
        version: 1,
        components: vec![UiComponent::Card {
            title: "Boiler".into(),
            description: String::new(),
            children: vec![UiComponent::Row(
                (labels.iter())
                    .map(|label| UiComponent::Button {
                        label: (*label).into(),
                        action_id: "call-silver".into(),
                        disabled: false,
                    })
                    .collect(),
            )],
        }],
    }
}

fn window() -> WorkspaceState {
    let mut state = WorkspaceState::new(1);
    let named = |group, name: &str| NamedGroup {
        group,
        name: name.into(),
    };
    state.set_my_groups(vec![named(FAMILY, "Family"), named(WORK, "Work")]);
    state
}

fn type_in(state: &mut WorkspaceState, words: &str) {
    let before = state.typing(true);
    state.submit_prompt(words);
    state.typing(before);
}

/// The answer to the latest message, with `cards` under it.
fn answer(state: &mut WorkspaceState, from: Option<FromGroup>, cards: &[AgUiWidget]) {
    let session_id = state.session_id.clone();
    if let Some(from) = from {
        state.apply_event(&Event::ChatGroup(ChatGroupEvent::Using {
            session_id: session_id.clone(),
            message: None,
            from,
        }));
    }
    state.apply_event(&Event::AgentChunk {
        session_id: session_id.clone(),
        text: "Here.".into(),
    });
    for widget in cards {
        state.apply_event(&Event::AgUiSurface {
            session_id: session_id.clone(),
            widget: widget.clone(),
        });
    }
    state.apply_event(&Event::AgentCompleted { session_id });
}

fn last(state: &WorkspaceState) -> (String, Option<FromGroup>) {
    let message = (state.messages.iter()).rfind(|one| one.role == MessageRole::User);
    let message = message.expect("the person's message");
    (message.text.clone(), message.words_from())
}

fn press(state: &mut WorkspaceState, words: &str) -> Option<FromGroup> {
    state.submit_prompt(words).expect("it is sent");
    let (said, from) = last(state);
    assert_eq!(said, words);
    from
}

fn read_for(context: &ConversationContext, turn: Option<FromGroup>) -> Vec<String> {
    let read = (context.clone()).only_with(|mark| may_read(turn, Some(mark)));
    (read.messages().iter())
        .map(|message| message.text().into_owned())
        .collect()
}

#[test]
fn a_button_goes_only_where_the_answer_above_it_may_go() {
    for mark in [all_of(FAMILY), few_of(FAMILY)] {
        let mut state = window();
        type_in(&mut state, "Who do I call?");
        answer(&mut state, Some(mark), &[buttons(&["Call silver"])]);
        assert_eq!(press(&mut state, "Call silver"), Some(mark));
        let asked = state.turn_context();
        let current = asked.current().expect("the press");
        assert_eq!(current.from.as_deref(), Some(&mark));
        assert_eq!(asked.typed_lately(), ["Who do I call?"]);
        answer(&mut state, Some(mark), &[]);

        type_in(&mut state, "And when?");
        assert_eq!(last(&state).1, None, "the person wrote this one");
        let context = state.turn_context();
        assert_eq!(read_for(&context, Some(mark)).len(), 4);
        for other in [None, Some(all_of(WORK))] {
            assert_eq!(read_for(&context, other), ["Who do I call?"]);
        }
        // The same after a restart.
        let saved = serde_json::to_string(&state.messages).unwrap();
        let back: Vec<ChatMessage> = serde_json::from_str(&saved).unwrap();
        assert_eq!(back, state.messages);
        assert_eq!(back[2].words_from(), Some(mark));
    }
}

#[test]
fn a_button_without_a_groups_words_is_the_persons_as_before() {
    let mut state = window();
    type_in(&mut state, "Who do I call?");
    answer(&mut state, None, &[buttons(&["Call silver"])]);
    assert_eq!(press(&mut state, "Call silver"), None);
    assert!(state.turn_context().current().unwrap().from.is_none());
    answer(&mut state, None, &[]);
    // The chat is for Family later. What stood in it before is still nobody's.
    assert!(state.choose_chat_group(Some(FAMILY)));
    type_in(&mut state, "And the car?");
    answer(&mut state, Some(all_of(FAMILY)), &[]);
    assert_eq!(press(&mut state, "Call silver"), None);
    answer(&mut state, None, &[]);
    // So is what the person typed, and asks once more.
    assert_eq!(press(&mut state, "And the car?"), None);
}

#[test]
fn every_card_that_sends_its_words_is_known() {
    let place = MapPlace {
        name: "Silver's /clinic".into(),
        area: String::new(),
        description: String::new(),
        latitude_micro: None,
        longitude_micro: None,
    };
    let long = MapPlace {
        name: "Silver ".repeat(400),
        ..place.clone()
    };
    let choice = |label: &str| crate::screens::AskChoice {
        label: label.into(),
        detail: String::new(),
    };
    let form = crate::screens::ScreenQuestions {
        questions: vec![crate::screens::AskQuestion {
            question: "What first?".into(),
            choices: vec![choice("Silver"), choice("Gold")],
            several: false,
        }],
    };
    let chip = ClarifyChip {
        label: "Silver".into(),
        prompt: "Use /silver for it".into(),
    };
    let pool = crate::pool::PoolCard::Setup {
        steps: Vec::new(),
        action: "Ask silver".into(),
    };
    let places = AgUiWidget::Components {
        surface_id: "places".into(),
        version: 1,
        components: vec![UiComponent::Places {
            places: vec![place, long.clone()],
        }],
    };
    let cards = [
        (buttons(&["Call /silver"]), "Call silver".to_owned()),
        (buttons(&[" "]), "call-silver".into()),
        (places.clone(), "Silver's clinic".into()),
        (places.clone(), "Tell me about Silver's clinic".into()),
        (places, place_name(&long)),
        (
            AgUiWidget::ClarifyChips {
                question: "Which?".into(),
                chips: vec![chip.clone()],
            },
            chip.message(),
        ),
        (AgUiWidget::Pool(pool), "Ask silver".into()),
        (
            AgUiWidget::ScreenQuestions(form.clone()),
            form.answer(|_, choice| choice == 1),
        ),
    ];
    // Family's answer with the card, and a later one of Work in the same chat.
    for (card, words) in cards {
        let mut state = window();
        type_in(&mut state, "Who do I call?");
        answer(
            &mut state,
            Some(all_of(FAMILY)),
            std::slice::from_ref(&card),
        );
        type_in(&mut state, "And at work?");
        answer(&mut state, Some(all_of(WORK)), &[buttons(&["Gold"])]);
        assert_eq!(
            press(&mut state, words.trim()),
            Some(all_of(FAMILY)),
            "{card:?}"
        );
        answer(&mut state, None, &[]);
        assert_eq!(press(&mut state, "Gold"), Some(all_of(WORK)));
    }
}

/// A plan that is asked for again, or a card of a kind that is new here.
#[test]
fn words_put_together_from_cards_can_be_of_every_answer_in_the_chat() {
    let mut state = window();
    type_in(&mut state, "Who do I call?");
    answer(&mut state, Some(all_of(FAMILY)), &[]);
    type_in(&mut state, "And who else?");
    answer(&mut state, Some(few_of(FAMILY)), &[]);
    assert_eq!(press(&mut state, "Change it: silver"), Some(few_of(FAMILY)));
    answer(&mut state, None, &[]);
    type_in(&mut state, "And at work?");
    answer(&mut state, Some(all_of(WORK)), &[]);
    let from = press(&mut state, "Change it: silver and gold").expect("a mark");
    for group in [FAMILY, WORK] {
        assert!(!may_read(Some(all_of(group)), Some(from)));
        assert!(!may_read(
            Some(all_of(group).read_by_the_person()),
            Some(from)
        ));
    }
    assert!(!may_read(None, Some(from)));
    // A chat from before this was written down does not say who wrote a message.
    answer(&mut state, None, &[]);
    let mut state = window();
    type_in(&mut state, "silver");
    state.messages[0].typed = false;
    answer(&mut state, Some(all_of(FAMILY)), &[]);
    assert_eq!(press(&mut state, "silver"), Some(all_of(FAMILY)));
}

#[test]
fn a_press_that_waits_keeps_whose_words_it_sends() {
    let of_work = Pressed::Of(Some(all_of(WORK)));
    let mut state = window();
    type_in(&mut state, "Who do I call?");
    answer(
        &mut state,
        Some(all_of(FAMILY)),
        &[buttons(&["Call silver"])],
    );
    type_in(&mut state, "Tell me more");
    assert_eq!(state.submit_prompt("Call silver"), None, "it waits");
    let before = state.pressing(of_work);
    assert_eq!(state.submit_prompt("Fix the screen of Work"), None);
    assert_eq!(state.submit_prompt("Stopped"), None);
    assert_eq!(state.pressing(before), of_work);
    answer(&mut state, Some(all_of(FAMILY)), &[]);
    assert_eq!(last(&state), ("Call silver".into(), Some(all_of(FAMILY))));
    answer(&mut state, None, &[]);
    let fix = ("Fix the screen of Work".into(), Some(all_of(WORK)));
    assert_eq!(last(&state), fix);
}

/// Stopping puts what waits into the message box, where the chat itself has no mark.
#[test]
fn a_press_that_is_stopped_keeps_its_mark_when_it_is_sent_after_all() {
    let mut state = window();
    type_in(&mut state, "Who do I call?");
    let before = state.pressing(Pressed::Of(Some(all_of(WORK))));
    assert_eq!(state.submit_prompt("Call silver"), None, "it waits");
    state.pressing(before);
    state.interrupt_generation();
    answer(&mut state, None, &[]);
    for (words, from) in [
        ("Call gold", None),
        ("Call silver\n\nand gold", Some(all_of(WORK))),
        ("Call silver", Some(all_of(WORK))),
    ] {
        assert_eq!(press(&mut state, words), from);
        answer(&mut state, None, &[]);
    }
    type_in(&mut state, "Call silver");
    assert_eq!(last(&state), ("Call silver".into(), None), "typed by hand");
}

#[test]
fn what_a_screen_puts_in_the_message_box_has_the_mark_of_the_screen() {
    // The chat itself has read nothing of a group: the screen was made somewhere else.
    let mut state = window();
    state.put_in_the_box("Call silver\n on Friday", Some(all_of(FAMILY)));
    state.put_in_the_box("Call gold", None);
    for (words, from) in [
        ("Call gold", None),
        ("Hello. Call silver on  Friday please", Some(all_of(FAMILY))),
    ] {
        assert_eq!(press(&mut state, words), from, "{words}");
        answer(&mut state, None, &[]);
    }
    // The same words from two groups are for neither.
    state.put_in_the_box("Call silver on Friday", Some(all_of(WORK)));
    let from = press(&mut state, "Call silver on Friday").expect("a mark");
    for group in [FAMILY, WORK] {
        assert!(!may_read(Some(from), Some(all_of(group))));
    }
    answer(&mut state, None, &[]);
    // What the person types is theirs.
    type_in(&mut state, "Call silver on Friday");
    assert_eq!(last(&state).1, None);
}

#[test]
fn words_for_another_chat_go_to_no_project_of_another_group() {
    let mut state = window();
    let (book, now) = (&mut state.projects.book, crate::Timestamp(1));
    for (id, group) in [
        ("mine", None),
        ("family", Some(FAMILY)),
        ("work", Some(WORK)),
    ] {
        book.create(id, id, now).unwrap();
        if let Some(group) = group {
            let place = crate::projects::SharedPlace::new(group, Space::Group, id);
            book.add_shared_place(id, place, now).unwrap();
        }
    }
    let takes = |state: &WorkspaceState, from| {
        ["mine", "family", "work"]
            .map(|id| state.new_chat_takes_words_of(Some(id), ChatFor::Unchosen, from))
    };
    state.put_in_the_box("Call silver", Some(few_of(FAMILY)));
    let from = state.mark_of_sent("@work Call silver");
    assert_eq!(from, Some(few_of(FAMILY)));
    assert_eq!(takes(&state, from), [true, true, false]);
    for (choice, may) in [
        (ChatFor::JustMe, true),
        (ChatFor::Group(FAMILY), true),
        (ChatFor::Group(WORK), false),
    ] {
        for id in [None, Some("mine"), Some("family")] {
            assert_eq!(state.new_chat_takes_words_of(id, choice, from), may);
        }
    }
    // They can be of two groups now.
    state.put_in_the_box("Call silver", Some(all_of(WORK)));
    let from = state.mark_of_sent("Call silver");
    assert!(from.is_some());
    assert_eq!(takes(&state, from), [true, false, false]);
    // What Sovra wrote itself and what the person types are of no group.
    let before = state.pressing(Pressed::Of(None));
    assert_eq!(state.mark_of_sent("Call silver"), None);
    state.pressing(before);
    state.typing(true);
    assert_eq!(state.mark_of_sent("Call silver"), None);
    assert_eq!(takes(&state, None), [true; 3]);
}

#[test]
fn a_press_that_waits_for_an_ai_has_its_mark_when_it_is_sent() {
    let mut state = window();
    type_in(&mut state, "Who do I call?");
    answer(
        &mut state,
        Some(few_of(FAMILY)),
        &[buttons(&["Call silver"])],
    );
    state.models_loaded = true;
    state.has_active_llm = false;
    assert_eq!(state.submit_prompt("Call silver"), None, "there is no AI");
    assert_eq!(last(&state), ("Call silver".into(), Some(few_of(FAMILY))));
}

/// It says itself whose words it holds, so the answers around it do not matter.
#[test]
fn a_task_of_the_persons_own_stays_theirs_in_a_chat_with_a_groups_answers() {
    let mut state = window();
    assert!(state.choose_chat_group(Some(FAMILY)));
    type_in(&mut state, "Who do I call?");
    answer(&mut state, Some(all_of(FAMILY)), &[]);
    state.choose_chat_group(None);
    let task = state.create_schedule("Plants", "every day at 9", "Water them");
    let task = task.expect("a daily task").id;
    let chat = state.session_id.clone();
    // Also when it waits for the answer before it.
    type_in(&mut state, "And the car?");
    assert_eq!(state.trigger_schedule(&task), None, "the chat is busy");
    answer(&mut state, None, &[]);
    let asked = ("[Schedule: Plants] Water them".to_owned(), None);
    assert_eq!((state.session_id.clone(), last(&state)), (chat, asked));
    assert!(!state.messages.last().expect("the task").typed);
}

/// Somebody can have typed in an empty chat and not sent it. The chat does not become
/// one for the group of a task.
#[test]
fn a_task_never_takes_an_empty_chat_that_was_there() {
    let mut state = window();
    let (empty, chats) = (state.session_id.clone(), state.threads.len());
    let task = state.create_schedule("Boiler", "every day at 9", "Say: call silver");
    let task = task.expect("a daily task").id;
    state.schedules[0].from_group = Some(all_of(FAMILY));
    state.open_chat_of_task(&task);
    let opened = state.session_id.clone();
    assert_ne!(opened, empty);
    state.trigger_schedule(&task).expect("it is sent");
    assert_eq!(state.session_id, opened, "the same one, and only one");
    assert_eq!(state.threads.len(), chats + 1);
    assert_eq!(state.chat_group().unwrap().name, "Family");
    let before = state.threads.iter().find(|thread| thread.id == empty);
    assert!(before.expect("still there").is_untouched_draft());
}
