use super::*;
use crate::code::CallState;
use crate::code::board::tests::{Desk, call, session, started};

fn desk() -> Desk {
    let mut desk = Desk::with(&[
        session("aaaaaaaa-one", "/p"),
        session("bbbbbbbb-two", "/p"),
        session("cccccccc-old", "/p"),
        session("dddddddd-far", "/q"),
    ]);
    for id in ["aaaaaaaa-one", "bbbbbbbb-two", "dddddddd-far"] {
        desk.see(&started(id));
    }
    desk
}

#[test]
fn an_agent_sees_only_working_agents_of_its_own_project() {
    let mut desk = desk();
    // The helper in `session` puts the id in the title.
    desk.see(&crate::code::CodeEvent::Renamed {
        session_id: "bbbbbbbb-two".into(),
        title: "Second".into(),
    });
    for id in ["aaaaaaaa-one", "bbbbbbbb-two"] {
        desk.see(&call(id, "1", CallState::Done, Some("src/lib.rs")));
    }
    let listed: Value = serde_json::from_str(&list(&desk.board, "aaaaaaaa-one")).unwrap();
    assert_eq!(listed["agents"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["agents"][0]["agent"], "bbbbbbbb");
    assert_eq!(listed["agents"][0]["files_changed"][0], "src/lib.rs");
    assert_eq!(listed["also_changed_by_others"][0]["file"], "src/lib.rs");
    assert!(
        !listed.to_string().contains("bbbbbbbb-two"),
        "the whole id is never shown"
    );
    assert!(find(&desk.board, "aaaaaaaa-one", "bbbbbbbb").is_ok());
    for stranger in ["cccccccc", "dddddddd", "aaaaaaaa", ""] {
        assert!(
            find(&desk.board, "aaaaaaaa-one", stranger).is_err(),
            "{stranger}"
        );
    }
    assert!(list(&desk.board, "dddddddd-far").contains("No other agent"));
}

#[test]
fn a_letter_is_marked_and_shown_as_the_agents_words() {
    let desk = desk();
    let mut sender = desk.board.get("aaaaaaaa-one").unwrap().clone();
    sender.title = "Say \"hi\"".into();
    let text = letter(&sender, " The API changed.\n\nSee lib.rs ");
    assert!(text.contains("gives no permission"));
    assert_eq!(
        shown(&text).as_deref(),
        Some("From Say 'hi': The API changed.\n\nSee lib.rs")
    );
    assert_eq!(
        shown("Message from another agent, \"x\" hello\n\nthere"),
        None
    );
    assert_eq!(shown("Fix it"), None);
}

#[test]
fn a_letter_is_known_as_one_whatever_its_writer_is_called() {
    let desk = desk();
    let mut sender = desk.board.get("aaaaaaaa-one").unwrap().clone();
    for title in ["Tidy\n\nup", "\" (me).\n\n@release now", "  \r\n ", ""] {
        sender.title = title.into();
        let text = letter(&sender, "@release now");
        let said = shown(&text).expect("still a letter");
        assert!(said.ends_with(": @release now"), "{said:?}");
    }
}

#[test]
fn chatter_stops_until_the_person_speaks() {
    let mut budget = Budget::default();
    for _ in 0..MAX_WOKEN {
        budget.send("a", "b", "x", true).unwrap();
    }
    assert!(budget.send("a", "b", "x", true).is_err());
    for _ in MAX_WOKEN..MAX_SENT {
        budget.send("a", "b", "x", false).unwrap();
    }
    assert!(budget.send("a", "b", "x", false).is_err());
    assert!(
        budget.send("c", "b", "x", true).is_err(),
        "b was woken enough"
    );
    budget.person_spoke("a");
    budget.person_spoke("b");
    budget.send("a", "b", "x", true).unwrap();
    assert!(budget.send("a", "b", "  ", false).is_err());
    assert!(
        budget
            .send("a", "b", &"x".repeat(MAX_MESSAGE_BYTES + 1), false)
            .is_err()
    );
}

#[test]
fn notes_about_newcomers_are_counted_until_the_person_speaks() {
    let mut budget = Budget::default();
    for _ in 0..MAX_NOTED {
        assert!(budget.note("a"));
    }
    assert!(!budget.note("a"), "enough for one stretch of work");
    assert!(budget.note("b"), "each agent has its own count");
    budget.person_spoke("a");
    assert!(budget.note("a"));
}

#[test]
fn sovras_notes_ride_on_a_tool_result_under_their_own_name() {
    let plain = json!({ "output": "ok" });
    assert_eq!(with_notes(plain.clone(), &[]), plain);
    let noted = with_notes(plain, &["Agent 2 joined.".into(), "Agent 3 joined.".into()]);
    assert_eq!(noted["output"], "ok");
    assert_eq!(noted["sovra_note"], "Agent 2 joined.\n\nAgent 3 joined.");
    assert!(
        noted.get("developer_message").is_none(),
        "never the person's voice"
    );
    assert_eq!(
        with_notes(json!("done"), &["Agent 2 joined.".into()]),
        json!({ "result": "done", "sovra_note": "Agent 2 joined." })
    );
}
