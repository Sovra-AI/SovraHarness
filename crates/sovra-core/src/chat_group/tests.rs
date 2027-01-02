use super::*;
use crate::group::Space;
use crate::projects::SharedPlace;
use crate::{
    ChatMessage, ChatThread, Command, ConversationContext, Event, Timestamp, WorkspaceState,
};

const FAMILY: GroupId = GroupId([1; 32]);
const WORK: GroupId = GroupId([2; 32]);

fn place(group: GroupId, uid: &str) -> SharedPlace {
    SharedPlace::new(group, Space::Group, uid)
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

/// A project from before the rule that a project is for one group.
fn in_both() -> ProjectBook {
    let mut project = book(&[FAMILY]).all()[0].clone();
    project.for_group = None;
    project.shared_places.push(place(WORK, "two"));
    ProjectBook::new(vec![project])
}

fn all_of(group: GroupId) -> FromGroup {
    FromGroup {
        group,
        seen_by: SeenBy::Everyone,
    }
}

fn department(n: u8) -> Space {
    Space::Department {
        id: crate::group::OpHash([n; 32]),
    }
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

/// What a turn for `turn` is given of it.
fn read_for(context: &ConversationContext, turn: Option<FromGroup>) -> ConversationContext {
    (context.clone()).only_with(|mark| may_read(turn, Some(mark)))
}

fn words(context: &ConversationContext) -> Vec<String> {
    (context.messages().iter())
        .map(|message| message.text().into_owned())
        .collect()
}

#[test]
fn a_chat_is_for_one_group_at_most_and_never_for_a_guess() {
    let private = book(&[]);
    let family = book(&[FAMILY]);
    let both = in_both();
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
    assert_eq!(ChatFor::JustMe.group(Some(&project(&family))), None);

    // A project is for one group, and no chat in it is for another.
    assert_eq!(ChatFor::Group(WORK).group(Some(&project(&family))), None);
    assert_eq!(
        ChatFor::Group(WORK).group(Some(&project(&private))),
        Some(WORK)
    );
    // A chat in it used Family's notes: that is enough, and it stays after sharing ends.
    let mut used = book(&[]);
    used.set_for_group("p", FAMILY, Timestamp(3)).unwrap();
    assert_eq!(ChatFor::Group(WORK).group(Some(&project(&used))), None);
    assert_eq!(
        ChatFor::Group(FAMILY).group(Some(&project(&used))),
        Some(FAMILY)
    );
    assert_eq!(ChatFor::Unchosen.group(Some(&project(&used))), None);
    let mut ended = family.clone();
    ended
        .forget_shared_group("p", FAMILY, Timestamp(3))
        .unwrap();
    assert_eq!(ChatFor::Group(WORK).group(Some(&project(&ended))), None);
    // One that an older Sovra shared with two groups is for neither.
    for choice in [
        ChatFor::Unchosen,
        ChatFor::Group(FAMILY),
        ChatFor::Group(WORK),
    ] {
        assert_eq!(choice.group(Some(&project(&both))), None, "{choice:?}");
    }

    // It came from a group, and nothing says which.
    let mut joined = project(&private);
    joined.joined = Some(crate::projects::JoinedProject {
        shared: "abc".into(),
        by: "Dad".into(),
        note: "/tmp/note.md".into(),
        written: String::new(),
    });
    assert_eq!(ChatFor::Group(WORK).group(Some(&joined)), None);
    assert!(FromGroup::of_project(&joined).is_some());

    // A project in the bin gives its chats nothing by itself.
    let mut binned = project(&family);
    binned.deleted_at = Some(Timestamp(9));
    assert_eq!(ChatFor::Unchosen.group(Some(&binned)), None);
}

#[test]
fn a_chat_is_handed_only_to_the_computer_its_choice_names() {
    let family = book(&[FAMILY]);
    assert_eq!(ChatFor::Group(WORK).lender(None), Lender::Group(WORK));
    assert_eq!(ChatFor::JustMe.lender(None), Lender::OnlyOne);
    assert_eq!(ChatFor::Unchosen.lender(None), Lender::OnlyOne);
    for choice in [ChatFor::Unchosen, ChatFor::JustMe, ChatFor::Group(WORK)] {
        assert_eq!(choice.lender(family.get("p")), Lender::Nobody);
    }
    // A phone does not show the choice, so its notes are not used. It is still the
    // chat's, and decides who may be handed the chat.
    let context = ConversationContext::default()
        .for_chat(ChatFor::Group(WORK))
        .from_where_it_is_not_seen(true);
    assert_eq!(context.chat_for(), ChatFor::Unchosen);
    assert_eq!(context.chosen_for(), ChatFor::Group(WORK));
}

#[test]
fn words_for_fewer_than_the_group_are_handed_to_none_of_its_computers() {
    let few = FromGroup {
        group: FAMILY,
        seen_by: SeenBy::Only(department(7)),
    };
    let (family, work) = (Lender::Group(FAMILY), Lender::Group(WORK));
    assert_eq!(family.for_words_of(all_of(FAMILY)), family);
    for (lender, from) in [
        (family, few),
        (family, few.read_by_the_person()),
        (family, all_of(WORK)),
        (work, all_of(FAMILY)),
        (Lender::OnlyOne, all_of(FAMILY)),
        (family, FromGroup::unknown("a chat of two groups")),
    ] {
        assert_eq!(lender.for_words_of(from), Lender::Withheld, "{from:?}");
    }
    assert_eq!(Lender::Nobody.for_words_of(all_of(FAMILY)), Lender::Nobody);
}

#[test]
fn a_live_projects_chats_read_only_what_everyone_it_is_shared_with_sees() {
    let (legal, sales) = (department(7), department(8));
    let reads = |spaces: &[Space]| {
        let mut book = book(&[]);
        for (n, space) in spaces.iter().enumerate() {
            let place = SharedPlace::new(WORK, *space, n.to_string());
            book.add_shared_place("p", place, Timestamp(2)).unwrap();
        }
        let project = book.get("p").unwrap();
        let turn = FromGroup::for_chat_in(Some(project), WORK);
        assert_eq!(
            FromGroup::of_project(project),
            (!spaces.is_empty()).then_some(turn)
        );
        [Space::Group, legal, sales].map(|space| turn.reads(space))
    };
    // What its chats write goes nowhere, so they read all that its person sees.
    assert_eq!(reads(&[]), [true, true, true]);
    assert_eq!(reads(&[Space::Group]), [true, false, false]);
    assert_eq!(reads(&[legal]), [true, true, false]);
    assert_eq!(reads(&[legal, sales]), [true, false, false]);
    assert_eq!(reads(&[Space::Group, legal]), [true, false, false]);
}

#[test]
fn what_an_ai_wrote_is_read_only_by_a_turn_for_the_same_group() {
    let from = |group, seen_by| Some(FromGroup { group, seen_by });
    let mine = from(WORK, SeenBy::Me);
    let everyone = from(WORK, SeenBy::Everyone);
    let only = from(WORK, SeenBy::Only(department(7)));
    for turn in [None, mine, everyone, only, from(FAMILY, SeenBy::Me)] {
        assert!(may_read(turn, None), "nobody's words: {turn:?}");
    }
    for mark in [mine, everyone, only] {
        assert!(!may_read(None, mark));
        assert!(!may_read(from(FAMILY, SeenBy::Me), mark));
        assert!(may_read(mine, mark));
    }
    // What others read is not written from an answer that used the notes of a few.
    assert!(may_read(everyone, everyone) && may_read(only, everyone) && may_read(only, only));
    assert!(!may_read(everyone, mine) && !may_read(everyone, only) && !may_read(only, mine));
    assert!(!may_read(from(WORK, SeenBy::Only(department(8))), only));

    for mark in [mine, everyone, only].into_iter().flatten() {
        let json = serde_json::to_string(&mark).unwrap();
        assert_eq!(serde_json::from_str::<FromGroup>(&json).unwrap(), mark);
        // Saved without saying who saw the notes, it is read by the fewest.
        assert_eq!(json.contains("seen_by"), mark.seen_by != SeenBy::Me);
    }
}

#[test]
fn every_answer_in_a_groups_project_is_marked_even_when_the_group_has_no_name() {
    let of = |book: &ProjectBook| FromGroup::of_project(book.get("p").unwrap());
    assert_eq!(of(&book(&[])), None);
    assert_eq!(of(&book(&[FAMILY])), Some(all_of(FAMILY)));
    let mut used = book(&[]);
    used.set_for_group("p", FAMILY, Timestamp(3)).unwrap();
    assert_eq!(of(&used).map(|from| from.group), Some(FAMILY));
    // Nobody knows which of two it is: the mark fits no group's turn, only its own.
    let unknown = of(&in_both()).unwrap();
    assert!(![FAMILY, WORK].contains(&unknown.group));
    assert!(may_read(Some(unknown), Some(unknown)));
}

#[test]
fn a_project_that_became_a_groups_is_closed_to_an_answer_begun_before() {
    let me = |group| {
        Some(FromGroup {
            group,
            seen_by: SeenBy::Me,
        })
    };
    let fits = |turn, book: &ProjectBook| fits_project(turn, book.get("p").unwrap());
    let mut project = book(&[]);
    assert!(fits(None, &project));
    assert!(!fits(me(FAMILY), &project), "it was not written down");
    project.set_for_group("p", FAMILY, Timestamp(3)).unwrap();
    assert!(!fits(None, &project));
    assert!(!fits(Some(all_of(WORK)), &project));
    assert!(fits(me(FAMILY), &project) && fits(Some(all_of(FAMILY)), &project));
    // Live with everyone, it takes nothing written with the notes of a few.
    (project.add_shared_place("p", place(FAMILY, "one"), Timestamp(4))).unwrap();
    assert!(!fits(me(FAMILY), &project));
    assert!(fits(Some(all_of(FAMILY)), &project));
}

#[test]
fn a_coding_folder_has_a_group_only_when_every_project_agrees() {
    let mut book = book(&[FAMILY]);
    assert_eq!(group_of_folder(&book, "/code/site"), None);
    book.set_code_link("p", "/code/site", true, Timestamp(3))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), Some(all_of(FAMILY)));
    assert_eq!(group_of_folder(&book, "/code/other"), None);
    book.create("q", "Second", Timestamp(4)).unwrap();
    book.set_code_link("q", "/code/site", true, Timestamp(5))
        .unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), None, "one is private");
    book.set_for_group("q", FAMILY, Timestamp(5)).unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), None, "it still is");
    let few = SharedPlace::new(FAMILY, department(7), "two");
    book.add_shared_place("q", few, Timestamp(6)).unwrap();
    assert_eq!(group_of_folder(&book, "/code/site"), Some(all_of(FAMILY)));

    // Neither project takes a second group, and a third project brings none in.
    let second = book.add_shared_place("q", place(WORK, "two"), Timestamp(7));
    assert!(second.is_err());
    assert_eq!(group_of_folder(&book, "/code/site"), Some(all_of(FAMILY)));
    book.create("r", "Third", Timestamp(8)).unwrap();
    book.set_code_link("r", "/code/site", true, Timestamp(9))
        .unwrap();
    book.add_shared_place("r", place(WORK, "three"), Timestamp(10))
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
    assert_eq!(state.chat_project_is_for(), Some("Family"));
    assert!(state.choose_chat_group(None));
    assert_eq!(state.chat_group(), None);
}

#[test]
fn a_choice_made_before_the_first_message_in_a_project_holds_for_it() {
    for choice in [None, Some(FAMILY)] {
        let (mut state, _) = asked("Hello");
        state.projects.book = book(&[FAMILY]);
        assert!(state.visit_project_chat("p"));
        assert!(state.choose_chat_group(choice));
        let chat = state.session_id.clone();
        // The first message makes the chat one of the project's.
        let started = state.start_project_chat("p").expect("there is room");
        assert_eq!(started.id, chat);
        assert_eq!(state.chat_group().map(|group| group.group), choice);
    }
}

#[test]
fn a_chat_moved_into_another_groups_project_is_for_neither() {
    let (mut state, _) = asked("Hello");
    assert!(state.choose_chat_group(Some(WORK)));
    let chat = state.session_id.clone();
    let mut with_chat = |groups: &[GroupId]| {
        let mut book = book(groups);
        book.add_chat("p", &chat, Timestamp(9)).unwrap();
        state.projects.book = book;
        (
            state.chat_group().map(|group| group.name.clone()),
            state.chat_project_is_for().map(str::to_owned),
            state.chat_group_choices().count(),
        )
    };
    assert_eq!(with_chat(&[FAMILY]), (None, Some("Family".into()), 1));
    // Nothing is kept out of a project that is for nobody yet.
    assert_eq!(with_chat(&[]), (Some("Work".into()), None, 2));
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
        from: all_of(FAMILY),
    }));
    state.apply_event(&Event::AgentChunk {
        session_id,
        text: "On 12 March.".into(),
    });
    state.apply_event(&done(&state));
    state.submit_prompt("And the car?").unwrap();
    let context = sent(&state, "And the car?");
    let everything = ["When is the boiler serviced?", "On 12 March."];
    assert_eq!(words(&read_for(&context, Some(all_of(FAMILY)))), everything);
    for other in [None, Some(all_of(WORK))] {
        let kept = read_for(&context, other);
        assert_eq!(words(&kept), ["When is the boiler serviced?"]);
        assert!(kept.shortened(), "the AI is told that something is missing");
        assert_eq!(kept.team_history().len(), 2, "the note and the question");
    }
    // It survives a restart, because the message is saved with it.
    let saved = serde_json::to_string(&state.messages).unwrap();
    let back: Vec<ChatMessage> = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        words(&read_for(
            &ConversationContext::before_current_turn(&back),
            None
        )),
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
fn what_was_not_asked_is_said_of_the_latest_question_only() {
    let (mut state, first) = asked("And the boiler?");
    let not_asked = |state: &WorkspaceState, message: Option<String>, group| {
        Event::ChatGroup(ChatGroupEvent::NotAsked {
            session_id: state.session_id.clone(),
            message,
            group,
        })
    };
    let event = not_asked(&state, Some(first), FAMILY);
    state.apply_event(&event);
    let said = state.group_not_asked().expect("it is said");
    assert!(
        said.contains("computers in Family were not asked"),
        "{said}"
    );
    state.close_group_not_asked();
    assert_eq!(state.group_not_asked(), None);

    state.apply_event(&event);
    state.apply_event(&done(&state));
    state.submit_prompt("And the car?").expect("it is sent");
    assert_eq!(state.group_not_asked(), None, "over with the next question");
    state.apply_event(&event);
    assert_eq!(state.group_not_asked(), None, "it is about the one before");
    // Not a word about a group that this computer has left.
    let left = not_asked(&state, None, GroupId([9; 32]));
    state.apply_event(&left);
    assert_eq!(state.group_not_asked(), None);
    let event = not_asked(&state, None, FAMILY);
    state.apply_event(&event);
    state.start_new_chat();
    assert_eq!(state.group_not_asked(), None, "another chat");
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

/// A window in two groups with one task, which an AI wrote for `from`.
fn with_task(from: Option<FromGroup>) -> (WorkspaceState, String) {
    let mut state = WorkspaceState::new(1);
    state.set_my_groups(mine());
    let task = state
        .create_schedule("Boiler", "every day at 9", "Say: on 12 March")
        .expect("a plain daily task is accepted");
    state.schedules[0].from_group = from;
    (state, task.id)
}

#[test]
fn what_a_run_asks_goes_on_only_for_the_group_it_was_written_for() {
    let (mut state, id) = with_task(Some(all_of(FAMILY)));
    state.apply_event(&Event::Schedule(crate::ScheduleEvent::Fired {
        schedule_id: id,
        session_id: "sched-1-now-1".into(),
        name: "Boiler".into(),
    }));
    assert!(state.select_thread("sched-1-now-1"));
    // The person sees whose it is, and can go on with it.
    assert_eq!(state.chat_group().unwrap().name, "Family");
    assert_eq!(state.from_group_at(0), Some(all_of(FAMILY)));
    state.is_generating = false;
    state.typing(true);
    state.submit_prompt("Move it to April").unwrap();
    let asked = "[Schedule: Boiler] Say: on 12 March";
    let context = sent(&state, "Move it to April");
    let typed = context.current().unwrap();
    assert_eq!(typed.from, None, "the person wrote this one");
    assert!(state.messages[0].words_of_group && !state.messages[0].typed);
    assert_eq!(words(&read_for(&context, Some(all_of(FAMILY)))), [asked]);
    for other in [None, Some(all_of(WORK))] {
        let kept = read_for(&context, other);
        assert_eq!(words(&kept), [] as [String; 0]);
        assert!(kept.shortened() && !kept.team_history().is_empty());
    }
    // The same after a restart. Chats from before say nothing about it.
    let saved = serde_json::to_string(&state.messages).unwrap();
    assert_eq!(saved.matches("words_of_group").count(), 1);
    let back: Vec<ChatMessage> = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, state.messages);
    let first = ConversationContext::before_current_turn(&back[..1]);
    let asked = first.current().unwrap().from.as_deref();
    assert_eq!(asked, Some(&all_of(FAMILY)));
}

#[test]
fn a_plan_a_task_asked_for_stays_with_its_group() {
    let mut task = ChatMessage::user("u", "Make a workflow that books Anna, 12 March", "");
    task.words_are_from(all_of(FAMILY));
    let chat = [
        task,
        ChatMessage::assistant("a", "Which folder holds the form?", "", vec![]),
        ChatMessage::user("now", "The one on my desk", ""),
    ];
    let context = ConversationContext::before_current_turn(&chat);
    let for_family = read_for(&context, Some(all_of(FAMILY)));
    assert!(for_family.open_ask().unwrap().said.contains("Anna"));
    for other in [None, Some(all_of(WORK))] {
        assert_eq!(read_for(&context, other).open_ask(), None);
    }
}

#[test]
fn run_in_chat_asks_a_task_only_where_its_words_may_be() {
    let asked = |state: &WorkspaceState| {
        let prompt = state.messages.last().unwrap().text.clone();
        let asked = sent(state, &prompt).current().unwrap().from.clone();
        asked.map(|from| *from)
    };
    let says = |state: &WorkspaceState| state.task_runs_in(&state.schedules[0]).in_words();

    // Nobody's words: the open chat, as long as that is for nobody.
    let (mut state, id) = with_task(None);
    state.submit_prompt("Hello").unwrap();
    state.is_generating = false;
    let open = state.session_id.clone();
    assert_eq!(says(&state), None);
    state.trigger_schedule(&id).expect("it is sent");
    assert_eq!((state.session_id.clone(), asked(&state)), (open, None));

    // The open chat is for Work, by choice or because its project is.
    for through_a_project in [false, true] {
        let (mut state, id) = with_task(None);
        state.submit_prompt("Hello").unwrap();
        state.is_generating = false;
        let open = state.session_id.clone();
        if through_a_project {
            let mut book = book(&[WORK]);
            book.add_chat("p", &open, Timestamp(5)).unwrap();
            state.projects.book = book;
            assert!(state.choose_chat_group(None), "Just me in Work's project");
        } else {
            assert!(state.choose_chat_group(Some(WORK)));
        }
        assert!(says(&state).unwrap().contains("a new chat"));
        state.trigger_schedule(&id).expect("it is sent");
        assert_ne!(state.session_id, open);
        assert_eq!((state.chat_group(), asked(&state)), (None, None));
        assert_eq!(state.chat_project(), None);
        assert_eq!(state.schedule_runs[0].session_id, state.session_id);
    }

    // Family's words: a new chat for Family, also when the open one is busy.
    let (mut state, id) = with_task(Some(all_of(FAMILY)));
    state.submit_prompt("Hello").unwrap();
    assert!(state.choose_chat_group(Some(WORK)));
    let open = state.session_id.clone();
    assert!(says(&state).unwrap().contains("a new chat for Family"));
    state.trigger_schedule(&id).expect("it is sent");
    assert_ne!(state.session_id, open);
    assert_eq!(state.chat_group().unwrap().name, "Family");
    assert_eq!(asked(&state), Some(all_of(FAMILY)));
    assert_eq!(state.active_thread().unwrap().title, "Boiler");

    // Also when Sovra was just told that the person types: they typed none of it.
    let (mut state, id) = with_task(Some(all_of(FAMILY)));
    state.typing(true);
    state.trigger_schedule(&id).expect("it is sent");
    assert!(!state.messages.last().unwrap().typed);

    // This computer left Family: Just me, and the words stay marked.
    let (mut state, id) = with_task(Some(all_of(FAMILY)));
    state.set_my_groups(vec![mine().remove(1)]);
    assert!(says(&state).unwrap().contains("a new chat for Just me"));
    assert!(!says(&state).unwrap().contains("Family"));
    state.trigger_schedule(&id).expect("it is sent");
    assert_eq!(state.active_thread().unwrap().chat_for, ChatFor::JustMe);
    assert_eq!(asked(&state), Some(all_of(FAMILY)));
}

#[test]
fn a_mark_names_those_who_have_seen_all_of_it() {
    let (legal, sales) = (department(7), department(8));
    let only = SeenBy::only;
    assert_eq!(only(Space::Group), SeenBy::Everyone);
    assert_eq!(only(legal), SeenBy::Only(legal));
    for (one, other, both) in [
        (SeenBy::Everyone, only(legal), only(legal)),
        (only(legal), only(legal), only(legal)),
        (only(legal), only(sales), SeenBy::Me),
        (SeenBy::Me, SeenBy::Everyone, SeenBy::Me),
    ] {
        assert_eq!((one.and(other), other.and(one)), (both, both));
    }

    // What others wrote in any project of the group counts, also when its sharing is over.
    let mut book = book(&[]);
    assert_eq!(book.others_seen_by(FAMILY), SeenBy::Everyone);
    for (at, space) in [(3, legal), (5, sales)] {
        let few = SharedPlace::new(FAMILY, space, "one");
        let before = book.get("p").unwrap().clone();
        book.add_shared_place("p", few.clone(), Timestamp(at))
            .unwrap();
        book.set_about("p", &format!("Written at {at}"), Timestamp(at))
            .unwrap();
        book.came_from("p", Some(&before), space, Timestamp(at))
            .unwrap();
        book.forget_shared_place("p", Some(&few), Timestamp(at + 1))
            .unwrap();
        assert_eq!(
            book.others_seen_by(FAMILY),
            only(space),
            "the later text is all there is"
        );
    }
    assert_eq!(book.others_seen_by(WORK), SeenBy::Everyone);
}

#[test]
fn an_ai_is_told_why_something_is_left_out_and_nothing_about_it() {
    let in_family = |group| group == FAMILY;
    let family = Some(all_of(FAMILY));
    let few = FromGroup {
        group: FAMILY,
        seen_by: SeenBy::Only(department(7)),
    };
    assert_eq!(why_left_out(None, all_of(FAMILY), in_family), LEFT_OUT);
    assert_eq!(why_left_out(family, few, in_family), LEFT_OUT_FOR_FEWER);
    for turn in [None, family] {
        let why = why_left_out(turn, all_of(WORK), in_family);
        assert_eq!(why, LEFT_OUT_FOR_GOOD);
        assert!(
            !why.contains("a chat for that group"),
            "there is none: {why}"
        );
    }
}
