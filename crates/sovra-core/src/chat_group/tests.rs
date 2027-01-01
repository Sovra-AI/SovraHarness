use super::*;
use crate::group::Space;
use crate::projects::SharedPlace;
use crate::{
    ChatMessage, ChatThread, Command, ConversationContext, Event, Timestamp, WorkspaceState,
};

const FAMILY: GroupId = GroupId([1; 32]);
const WORK: GroupId = GroupId([2; 32]);

fn place(group: GroupId, uid: &str) -> SharedPlace {
    SharedPlace {
        group,
        space: Space::Group,
        project_uid: uid.into(),
    }
}

fn book(places: &[GroupId]) -> ProjectBook {
    let mut book = ProjectBook::default();
    book.create("p", "Kitchen", Timestamp(1)).unwrap();
    for group in places {
        book.add_shared_place("p", place(*group, "uid"), Timestamp(2))
            .unwrap();
    }
    book
}

fn mine() -> Vec<NamedGroup> {
    vec![
        NamedGroup {
            group: FAMILY,
            name: "Family".into(),
        },
        NamedGroup {
            group: WORK,
            name: "Work".into(),
        },
    ]
}

/// A window in two groups, with an AI, and one question sent in an ordinary chat.
fn asked(question: &str) -> (WorkspaceState, String) {
    let mut state = WorkspaceState::new(1);
    assert_eq!(state.set_my_groups(mine()), Vec::<String>::new());
    state.submit_prompt(question).expect("it is sent");
    let id = state.messages.last().unwrap().id.clone();
    (state, id)
}

fn found(state: &WorkspaceState, message: &str, groups: &[GroupId]) -> Event {
    Event::ChatGroup(ChatGroupEvent::Found {
        session_id: state.session_id.clone(),
        message: Some(message.into()),
        groups: groups.to_vec(),
    })
}

fn done(state: &WorkspaceState) -> Event {
    Event::AgentCompleted {
        session_id: state.session_id.clone(),
    }
}

fn sent(state: &WorkspaceState, prompt: &str) -> ConversationContext {
    match state.prompt_command(prompt) {
        Command::RunPrompt { context, .. } => context.expect("a window sends what was said"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_chat_is_for_one_group_at_most_and_never_for_a_guess() {
    let private = book(&[]);
    let family = book(&[FAMILY]);
    let both = book(&[FAMILY, WORK]);
    let project = |book: &ProjectBook| book.get("p").unwrap().clone();

    // An ordinary chat is Just me until the person chooses.
    assert_eq!(ChatFor::Unchosen.group(None), None);
    assert_eq!(ChatFor::JustMe.group(None), None);
    assert_eq!(ChatFor::Group(WORK).group(None), Some(WORK));

    // A project chat follows the one group the project is shared with.
    assert_eq!(ChatFor::Unchosen.group(Some(&project(&private))), None);
    assert_eq!(
        ChatFor::Unchosen.group(Some(&project(&family))),
        Some(FAMILY)
    );
    assert_eq!(ChatFor::Unchosen.group(Some(&project(&both))), None);
    assert_eq!(ChatFor::JustMe.group(Some(&project(&family))), None);

    // What a shared project's chats write can reach its groups, so no other fits.
    assert_eq!(ChatFor::Group(WORK).group(Some(&project(&family))), None);
    assert_eq!(
        ChatFor::Group(WORK).group(Some(&project(&both))),
        Some(WORK)
    );
    assert_eq!(
        ChatFor::Group(WORK).group(Some(&project(&private))),
        Some(WORK)
    );

    // It came from a group, and nothing says which.
    let mut joined = project(&private);
    joined.joined = Some(crate::projects::JoinedProject {
        shared: "abc".into(),
        by: "Dad".into(),
        note: "/tmp/note.md".into(),
        written: String::new(),
    });
    assert_eq!(ChatFor::Group(WORK).group(Some(&joined)), None);

    // A project in the bin gives its chats nothing by itself.
    let mut binned = project(&family);
    binned.deleted_at = Some(Timestamp(9));
    assert_eq!(ChatFor::Unchosen.group(Some(&binned)), None);
}

#[test]
fn a_coding_folder_has_a_group_only_when_every_project_agrees() {
    let mut book = book(&[FAMILY]);
    assert_eq!(group_of_folder(&book, "/code/site"), None);
    book.set_code_link("p", "/code/site", true, Timestamp(3))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), Some(FAMILY));
    assert_eq!(group_of_folder(&book, "/code/other"), None);
    book.create("q", "Second", Timestamp(4)).unwrap();
    book.set_code_link("q", "/code/site", true, Timestamp(5))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), None, "one is private");
    book.add_shared_place("q", place(FAMILY, "two"), Timestamp(6))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), Some(FAMILY));
    book.add_shared_place("q", place(WORK, "two"), Timestamp(7))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), None);
}

#[test]
fn the_choice_is_saved_with_the_chat_and_old_chats_have_none() {
    for choice in [ChatFor::Unchosen, ChatFor::JustMe, ChatFor::Group(WORK)] {
        assert_eq!(ChatFor::from_saved(choice.saved().as_deref()), choice);
        let mut thread = ChatThread::new("chat", Timestamp(1));
        thread.chat_for = choice;
        let json = serde_json::to_string(&thread).unwrap();
        assert_eq!(json.contains("chat_for"), choice != ChatFor::Unchosen);
        assert_eq!(serde_json::from_str::<ChatThread>(&json).unwrap(), thread);
        assert_eq!(thread.is_untouched_draft(), choice == ChatFor::Unchosen);
    }
    assert_eq!(
        ChatFor::from_saved(Some("a choice of a newer Sovra")),
        ChatFor::JustMe
    );
    // Messages saved before this have neither mark, and get none.
    let message = ChatMessage::user("m", "Hello", "now");
    let json = serde_json::to_string(&message).unwrap();
    assert!(!json.contains("group") && !json.contains("from_phone"));
}

#[test]
fn a_chosen_group_goes_with_the_turn_and_can_be_changed_back() {
    let (mut state, _) = asked("When is the boiler serviced?");
    assert_eq!(state.chat_group(), None);
    assert!(sent(&state, "x").chat_for().is_unchosen());
    assert!(state.choose_chat_group(Some(FAMILY)));
    assert_eq!(state.chat_group().unwrap().name, "Family");
    assert_eq!(sent(&state, "x").chat_for(), ChatFor::Group(FAMILY));
    assert!(!state.choose_chat_group(Some(GroupId([9; 32]))));
    assert_eq!(state.chat_group().unwrap().name, "Family");

    // Another chat is not touched, and the first keeps its own.
    let first = state.session_id.clone();
    state.start_new_chat();
    assert_eq!(state.chat_group(), None);
    assert!(state.select_thread(&first));
    assert_eq!(state.chat_group().unwrap().name, "Family");

    assert!(state.choose_chat_group(None));
    assert_eq!(state.chat_group(), None);
    assert_eq!(sent(&state, "x").chat_for(), ChatFor::JustMe);
}

#[test]
fn leaving_the_group_makes_its_chats_just_me_again() {
    let (mut state, _) = asked("Hello");
    state.choose_chat_group(Some(FAMILY));
    let family = state.session_id.clone();
    state.start_new_chat();
    state.choose_chat_group(Some(WORK));
    let changed = state.set_my_groups(vec![mine().remove(1)]);
    assert_eq!(changed, std::slice::from_ref(&family));
    assert_eq!(state.chat_group().unwrap().name, "Work");
    assert!(state.select_thread(&family));
    assert_eq!(state.chat_group(), None);
    assert!(state.active_thread().unwrap().chat_for.is_unchosen());
    // Joining again does not bring the old choice back.
    state.set_my_groups(mine());
    assert_eq!(state.chat_group(), None);
}

#[test]
fn a_project_chat_follows_its_group_and_offers_no_other() {
    let (mut state, _) = asked("Hello");
    state.projects.book = book(&[FAMILY]);
    assert!(state.visit_project_chat("p"));
    assert_eq!(state.chat_group().unwrap().name, "Family");
    let names: Vec<&str> = state
        .chat_group_choices()
        .map(|group| group.name.as_str())
        .collect();
    assert_eq!(names, ["Family"]);
    assert!(!state.choose_chat_group(Some(WORK)));
    assert!(state.choose_chat_group(None));
    assert_eq!(state.chat_group(), None);
}

#[test]
fn a_phone_message_does_not_use_a_group_chosen_on_the_computer() {
    let (mut state, _) = asked("First");
    state.choose_chat_group(Some(FAMILY));
    // Queued while a reply is written, and sent later by the window itself.
    state.sending_from_phone(true);
    assert!(state.submit_prompt("From my phone").is_none());
    state.sending_from_phone(false);
    let next = state.apply_event(&done(&state));
    let Some(Command::RunPrompt {
        context: Some(context),
        prompt,
        ..
    }) = next
    else {
        panic!("{next:?}");
    };
    assert_eq!(prompt, "From my phone");
    assert!(context.chat_for().is_unchosen());
    state.apply_event(&done(&state));
    state.submit_prompt("At the computer").unwrap();
    assert_eq!(
        sent(&state, "At the computer").chat_for(),
        ChatFor::Group(FAMILY)
    );
    // Just me holds everywhere.
    state.apply_event(&done(&state));
    state.choose_chat_group(None);
    state.sending_from_phone(true);
    state.submit_prompt("Phone again").unwrap();
    assert_eq!(sent(&state, "Phone again").chat_for(), ChatFor::JustMe);
}

#[test]
fn replies_made_with_one_group_stay_out_of_turns_for_anyone_else() {
    let (mut state, question) = asked("When is the boiler serviced?");
    state.choose_chat_group(Some(FAMILY));
    let session_id = state.session_id.clone();
    state.apply_event(&Event::ChatGroup(ChatGroupEvent::Using {
        session_id: session_id.clone(),
        message: Some(question),
        group: FAMILY,
    }));
    state.apply_event(&Event::AgentChunk {
        session_id,
        text: "On 12 March.".into(),
    });
    state.apply_event(&done(&state));
    state.submit_prompt("And the car?").unwrap();
    let context = sent(&state, "And the car?");
    let words = |context: &ConversationContext| -> Vec<String> {
        (context.messages().iter())
            .map(|message| message.text().into_owned())
            .collect()
    };
    let everything = ["When is the boiler serviced?", "On 12 March."];
    assert_eq!(words(&context.clone().only_with(Some(FAMILY))), everything);
    for other in [None, Some(WORK)] {
        let kept = context.clone().only_with(other);
        assert_eq!(words(&kept), ["When is the boiler serviced?"]);
        assert!(kept.shortened(), "the AI is told that something is missing");
        assert_eq!(kept.team_history().len(), 2, "the note and the question");
    }
    // It survives a restart, because the message is saved with it.
    let saved = serde_json::to_string(&state.messages).unwrap();
    let back: Vec<ChatMessage> = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        words(&ConversationContext::before_current_turn(&back).only_with(None)),
        ["When is the boiler serviced?"]
    );
}

#[test]
fn an_offer_is_taken_asked_again_or_refused_for_good() {
    let (mut state, question) = asked("When is the boiler serviced?");
    let offer = found(&state, &question, &[FAMILY]);
    state.apply_event(&offer);
    let shown = state.group_offer().unwrap();
    assert_eq!(shown.headline(), "Family has something about this.");
    assert_eq!(state.question_to_ask_again(), None, "it was not taken yet");

    // Using it sets the chat, and the question waits for the reply to end.
    assert!(state.choose_chat_group(Some(FAMILY)));
    assert_eq!(state.chat_group().unwrap().name, "Family");
    assert_eq!(
        state.question_to_ask_again(),
        None,
        "a reply is still coming"
    );
    state.apply_event(&done(&state));
    let again = state.question_to_ask_again().unwrap();
    assert_eq!(again, "When is the boiler serviced?");
    state.submit_prompt(&again).unwrap();
    assert_eq!(state.group_offer(), None);
    assert_eq!(sent(&state, &again).chat_for(), ChatFor::Group(FAMILY));

    // Refused, it holds for the chat and not for another one.
    let (mut state, question) = asked("When is the boiler serviced?");
    state.apply_event(&found(&state, &question, &[FAMILY, WORK]));
    assert_eq!(
        state.group_offer().unwrap().headline(),
        "Family and Work have something about this."
    );
    state.dismiss_group_offer();
    assert_eq!(state.group_offer(), None);
    assert_eq!(state.chat_group(), None);
    state.apply_event(&found(&state, &question, &[FAMILY]));
    assert_eq!(state.group_offer(), None);
}

#[test]
fn an_offer_that_is_late_or_not_for_this_chat_is_not_shown() {
    let (mut state, question) = asked("First");
    state.apply_event(&done(&state));
    state.submit_prompt("Second").unwrap();
    state.apply_event(&found(&state, &question, &[FAMILY]));
    assert_eq!(
        state.group_offer(),
        None,
        "the question is no longer the last"
    );

    let latest = state.messages.last().unwrap().id.clone();
    state.apply_event(&found(&state, &latest, &[GroupId([9; 32])]));
    assert_eq!(state.group_offer(), None, "not a group of this computer");

    state.apply_event(&found(&state, &latest, &[FAMILY]));
    assert!(state.group_offer().is_some());
    state.set_my_groups(vec![mine().remove(1)]);
    assert_eq!(state.group_offer(), None, "the group was left");

    // Putting the reminder away after taking a group does not undo the choice.
    state.apply_event(&found(&state, &latest, &[WORK]));
    state.choose_chat_group(Some(WORK));
    state.dismiss_group_offer();
    assert_eq!(state.chat_group().unwrap().name, "Work");
}

#[test]
fn the_shortcut_understands_just_me_and_a_group_that_only_one_has() {
    let named = |n: u8, name: &str| NamedGroup {
        group: GroupId([n; 32]),
        name: name.into(),
    };
    let mine = [named(1, "Family"), named(2, "Work"), named(3, "work")];
    assert_eq!(meant(" just ME ", mine.iter()), Some(ChatFor::JustMe));
    assert_eq!(
        meant("family", mine.iter()),
        Some(ChatFor::Group(GroupId([1; 32])))
    );
    // Two groups with one name: nobody can say which was meant.
    for words in ["work", "fam", "the neighbours", ""] {
        assert_eq!(meant(words, mine.iter()), None, "{words}");
    }
}
