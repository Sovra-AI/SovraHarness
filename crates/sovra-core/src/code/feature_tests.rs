use super::*;
use crate::code::CallState;
use crate::code::CodeEvent;
use crate::code::board::tests::{Desk, call, ended, session, started};

fn feature(id: &str, goal: &str) -> Feature {
    Feature {
        id: id.into(),
        goal: goal.into(),
    }
}

fn agent(id: &str, number: u32, feature: Option<Feature>) -> CodeSessionSummary {
    CodeSessionSummary {
        number: Some(number),
        feature,
        ..session(id, "/p")
    }
}

#[test]
fn a_goal_is_kept_clean_and_bounded_and_nothing_typed_is_no_feature() {
    assert_eq!(Feature::new("   \n "), None);
    let kept = Feature::new("  Photo page\u{202E} for the club \n").expect("a goal");
    assert_eq!(kept.goal, "Photo page for the club");
    assert_eq!(kept.id, "");
    let long = Feature::new(&"word ".repeat(1_000)).expect("a goal");
    assert!(long.goal.chars().count() <= MAX_GOAL_CHARS);
    // Only an id Sovra could have made is kept.
    assert_eq!(
        feature("a b/../c", "x").cleaned().map(|f| f.id),
        Some(String::new())
    );
    assert_eq!(
        feature(" f-1_A ", "x").cleaned().map(|f| f.id),
        Some("f-1_A".to_owned())
    );
}

#[test]
fn the_heading_is_the_first_line_of_the_goal_cut_short() {
    assert_eq!(
        feature("f", "\n  Photo page for the club\nwith upload").heading(),
        "Photo page for the club"
    );
    let heading = feature("f", &"a".repeat(200)).heading();
    assert_eq!(heading.chars().count(), MAX_HEADING_CHARS + 1);
    assert!(heading.ends_with('…'));
}

#[test]
fn a_session_saved_before_features_still_opens_and_one_with_a_feature_round_trips() {
    let old = serde_json::to_value(session("a", "/p")).expect("json");
    assert!(old.get("feature").is_none(), "nothing is written for none");
    let read: CodeSessionSummary = serde_json::from_value(old).expect("an old file reads");
    assert_eq!(read.feature, None);
    let with = agent("a", 1, Some(feature("f1", "Photo page")));
    let read: CodeSessionSummary =
        serde_json::from_value(serde_json::to_value(&with).expect("json")).expect("reads");
    assert_eq!(read, with);
}

#[test]
fn a_new_agent_joins_the_feature_with_the_same_goal_in_its_project_only() {
    let mut elsewhere = agent("c", 3, Some(feature("f9", "Photo page")));
    elsewhere.folder = "/other".into();
    let mut archived = agent("d", 4, Some(feature("f7", "Gallery")));
    archived.archived = true;
    let sessions = [
        agent("a", 1, Some(feature("f1", "Photo page for the club"))),
        agent("b", 2, None),
        elsewhere,
        archived,
    ];
    let joined = |project: &str, goal: &str| joins(&sessions, project, goal).map(|f| f.id.clone());
    assert_eq!(
        joined("/p", "photo  page for the CLUB"),
        Some("f1".to_owned())
    );
    assert_eq!(joined("/p", "Photo page"), None);
    assert_eq!(joined("/other", "Photo page"), Some("f9".to_owned()));
    assert_eq!(
        joined("/p", "Gallery"),
        None,
        "an archived session's feature is over"
    );
}

#[test]
fn agents_are_grouped_under_their_goal_in_number_order_and_the_rest_come_last() {
    let photo = feature("f1", "Photo page");
    let shop = feature("f2", "Shop");
    let desk = Desk::with(&[
        agent("a", 1, None),
        agent("b", 2, Some(shop.clone())),
        agent("c", 3, Some(photo)),
        agent("d", 4, Some(shop)),
    ]);
    let groups = groups(&desk.board);
    let shape: Vec<(String, Vec<&str>)> = groups
        .iter()
        .map(|group| {
            (
                group.heading(),
                group.agents.iter().map(|card| card.id.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("Shop".to_owned(), vec!["b", "d"]),
            ("Photo page".to_owned(), vec!["c"]),
            (NO_FEATURE_HEADING.to_owned(), vec!["a"]),
        ]
    );
    assert_eq!(
        desk.board
            .others_on_feature("b")
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        ["d"]
    );
    assert_eq!(desk.board.others_on_feature("a").count(), 0);
    // Without any feature there is one group and nothing to head it with.
    let flat = Desk::with(&[agent("a", 1, None), agent("b", 2, None)]);
    assert_eq!(super::groups(&flat.board).len(), 1);
}

/// Sovra's helper at work, Claude at work, Sovra's helper waiting for an answer,
/// one finished, one never started.
fn five() -> (Desk, Vec<CodeSessionSummary>) {
    let mut claude = agent("claude", 2, None);
    claude.engine = Some("claude".into());
    let mut free = agent("done", 4, None);
    free.mode = PermissionMode::Auto;
    let sessions = vec![
        agent("own", 1, None),
        claude,
        agent("asking", 3, None),
        free,
        agent("idle", 5, None),
    ];
    let mut desk = Desk::with(&sessions);
    for id in ["own", "claude", "asking", "done"] {
        desk.see(&started(id));
    }
    desk.see(&call("asking", "1", CallState::Asking, Some("a.rs")));
    desk.see(&ended("done", None));
    (desk, sessions)
}

#[test]
fn each_recipient_is_told_what_will_happen_before_anything_is_sent() {
    let (desk, sessions) = five();
    let list = recipients(&desk.board, &sessions, "/p");
    let shown: Vec<(&str, Reach, bool, bool)> = list
        .iter()
        .map(|one| {
            (
                one.session_id.as_str(),
                one.reach,
                one.working,
                one.changes_without_asking,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("own", Reach::Now, true, false),
            ("claude", Reach::AfterRequest, true, false),
            ("asking", Reach::AfterStep, true, false),
            ("done", Reach::StartsAgain, false, true),
            ("idle", Reach::StartsAgain, false, false),
        ]
    );
    assert_eq!(list[1].helper, "Claude");
    assert_eq!(recipients(&desk.board, &sessions, "/elsewhere"), []);
    assert_eq!(Reach::Now.label(), "Gets it now");
    assert_eq!(
        Reach::AfterStep.label(),
        "Gets it when its current step ends"
    );
    // Another company's tool takes nothing in until its whole request is over,
    // and the words must not promise sooner.
    assert_eq!(
        Reach::AfterRequest.label(),
        "Gets it as its next request, when it has finished what it is doing now"
    );
    // Not "finished": the agent may have been stopped, or could not finish.
    assert_eq!(Reach::StartsAgain.label(), "Starts this session again");
    // Said after the message went, beside who got it.
    assert_eq!(Reach::Now.outcome(), "Got it");
    assert_eq!(
        Reach::AfterStep.outcome(),
        "Reads it when its current step ends"
    );
    assert_eq!(
        Reach::AfterRequest.outcome(),
        "Waiting in its box until it has finished what it is doing now. If you stop it first, the message stays there unsent"
    );
    assert_eq!(Reach::StartsAgain.outcome(), "Started again with it");
}

#[test]
fn the_warning_says_what_starting_agents_costs_and_who_reads_it_late() {
    let (desk, sessions) = five();
    let list = recipients(&desk.board, &sessions, "/p");
    // The three at work, one of them Claude.
    assert_eq!(
        warnings(list.iter().filter(|one| one.working)),
        ["1 working session reads it only after it has finished what it is doing now."]
    );
    assert_eq!(warnings(&list[..1]), Vec::<String>::new());
    // That one of them changes files without asking is said beside it, not here.
    assert_eq!(
        warnings(&list[3..]),
        [
            "This starts 2 sessions that are not working now. That uses their AI service and may cost money."
        ]
    );
    assert_eq!(
        warnings(&list[4..]),
        [
            "This starts 1 session that is not working now. That uses its AI service and may cost money."
        ]
    );
    let mut two = vec![list[1].clone(), list[1].clone(), list[4].clone()];
    two[1].session_id = "other".into();
    assert_eq!(
        warnings(&two),
        [
            "This starts 1 session that is not working now. That uses its AI service and may cost money.",
            "2 working sessions read it only after they have finished what they are doing now."
        ]
    );
}

#[test]
fn an_agent_whose_mode_does_not_ask_first_is_marked_in_every_such_mode() {
    let modes = [
        (PermissionMode::Manual, false),
        (PermissionMode::Plan, false),
        (PermissionMode::AcceptEdits, true),
        (PermissionMode::Auto, true),
        (PermissionMode::Bypass, true),
    ];
    for (mode, free) in modes {
        let mut session = agent("a", 1, None);
        session.mode = mode;
        let desk = Desk::with(std::slice::from_ref(&session));
        let list = recipients(&desk.board, &[session], "/p");
        assert_eq!(list[0].changes_without_asking, free, "{mode:?}");
    }
    assert_eq!(
        CHANGES_WITHOUT_ASKING,
        "May change files without asking you first."
    );
}

#[test]
fn send_says_how_many_agents_get_it() {
    assert_eq!(send_label(0), "Send");
    assert_eq!(send_label(1), "Send to 1 session");
    assert_eq!(send_label(3), "Send to 3 sessions");
}

#[test]
fn recipients_stand_under_their_goals_and_nobody_is_ticked_for_the_person() {
    let photo = Feature {
        id: "f1".into(),
        goal: "Build the photo page".into(),
    };
    let sessions = vec![
        agent("a", 1, Some(photo.clone())),
        agent("b", 2, Some(photo.clone())),
        agent("c", 3, None),
        agent("d", 4, None),
    ];
    let mut desk = Desk::with(&sessions);
    for id in ["a", "b", "c", "d"] {
        desk.see(&started(id));
    }
    desk.see(&ended("b", None));
    // Who is at work is known, for "Everyone working in this project"; the list
    // itself has no ticks of its own.
    let working: Vec<String> = recipients(&desk.board, &sessions, "/p")
        .into_iter()
        .filter(|one| one.working)
        .map(|one| one.session_id)
        .collect();
    assert_eq!(working, ["a", "c", "d"]);
    let list = recipients(&desk.board, &sessions, "/p");
    assert_eq!(list[0].feature.as_ref(), Some(&photo));
    let groups = recipient_groups(&list);
    let shown: Vec<(String, Vec<&str>)> = groups
        .iter()
        .map(|group| {
            (
                group.heading(),
                group
                    .recipients
                    .iter()
                    .map(|one| one.session_id.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("Goal: Build the photo page".to_owned(), vec!["a", "b"]),
            ("Other sessions".to_owned(), vec!["c", "d"]),
        ]
    );
    // Without goals there are no headings to draw.
    assert_eq!(recipient_groups(&list[2..]), []);
}

#[test]
fn what_really_happened_overrides_what_the_card_expected() {
    let (desk, _) = five();
    let card = |id: &str| desk.board.get(id).expect("card");
    // The runtime knows whether the helper runs; the card may lag a moment.
    assert_eq!(Reach::of(card("own"), false), Reach::StartsAgain);
    assert_eq!(Reach::of(card("idle"), true), Reach::Now);
    assert_eq!(Reach::of(card("claude"), true), Reach::AfterRequest);
    assert_eq!(Reach::of(card("asking"), true), Reach::AfterStep);
}

#[test]
fn a_message_needs_words_and_somebody_and_no_agent_gets_it_twice() {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        check(&ids(&["a", "b", "a"]), "Use tabs"),
        Ok(ids(&["a", "b"]))
    );
    assert!(check(&ids(&["a"]), "  ").is_err());
    assert!(check(&[], "Use tabs").is_err());
    let many: Vec<String> = (0..=MAX_RECIPIENTS).map(|n| n.to_string()).collect();
    assert!(check(&many, "Use tabs").is_err());
    // A command is for one agent's own box, also after spaces.
    let command = "Write plain words here. Words starting with / or ! are commands for one session. Type them in that session's own box.";
    for words in ["/compact", "  /goal finish it", "!ls", " !rm -rf build"] {
        assert_eq!(
            check(&ids(&["a"]), words),
            Err(command.to_owned()),
            "{words}"
        );
    }
    // Inside the words they are ordinary characters.
    assert!(check(&ids(&["a"]), "Use src/app.rs now!").is_ok());
}

#[test]
fn the_summary_says_how_many_got_it_and_how_many_did_not() {
    let got = |id: &str| Reached {
        session_id: id.into(),
        result: Ok(Reach::Now),
    };
    let not = |id: &str| Reached {
        session_id: id.into(),
        result: Err("Resume this session before sending.".into()),
    };
    assert_eq!(summary(&[got("a"), got("b")]), "Sent to 2 sessions.");
    assert_eq!(
        summary(&[got("a"), not("b")]),
        "Sent to 1 session. Not sent to 1 session."
    );
    assert_eq!(summary(&[not("a")]), "Not sent to 1 session.");
}

#[test]
fn the_board_keeps_the_last_message_to_several_agents() {
    let mut state = crate::code::CodeState::default();
    let reached = vec![Reached {
        session_id: "a".into(),
        result: Ok(Reach::StartsAgain),
    }];
    state.apply(&CodeEvent::AgentsTold {
        message: "Use tabs".into(),
        reached: reached.clone(),
    });
    assert_eq!(state.told, Some(("Use tabs".to_owned(), reached)));
}
