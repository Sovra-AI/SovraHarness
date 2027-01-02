use super::*;
use crate::code::board::tests::{Desk, call, ended, session, started};
use crate::code::inbox::{Delivery, QueuedMessage};
use crate::code::terminal_state::TerminalState;
use crate::code::{CallState, CodeEvent, CodeSessionSummary};

/// Words a person never reads on this screen.
const TOOL_WORDS: [&str; 8] = [
    "merge", "conflict", "commit", "branch", "worktree", "git", "stash", "rebase",
];

fn plain(words: &str) {
    let lower = words.to_lowercase();
    for word in TOOL_WORDS {
        assert!(!lower.contains(word), "{word:?} in {words:?}");
    }
}

fn copy(id: &str, number: u32, title: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        number: Some(number),
        title: title.into(),
        project: Some("/p".into()),
        worktree_root: Some(format!("/trees/{id}")),
        ..session(id, &format!("/trees/{id}"))
    }
}

fn desk() -> Desk {
    Desk::with(&[
        copy("a", 1, "Fix the header"),
        copy("b", 2, "Fix the footer"),
        CodeSessionSummary {
            number: Some(3),
            ..session("main", "/p")
        },
    ])
}

#[test]
fn a_clash_names_the_files_and_whose_work_in_plain_words() {
    let clash = Blocked::Clash {
        files: vec!["index.html".into(), "style.css".into()],
        agents: vec!["Fix the header".into()],
    };
    let words = clash.words("Fix the footer");
    assert_eq!(
        words,
        "“Fix the footer” and “Fix the header”'s work, already in the project, changed the same lines in index.html and style.css. Nothing in the project was changed. Ask “Fix the footer” to fit its work to the project, then bring it in again."
    );
    plain(&words);
    let unknown = Blocked::Clash {
        files: vec!["a.txt".into()],
        agents: Vec::new(),
    }
    .words("Fix the footer");
    assert!(
        unknown.starts_with("“Fix the footer” and the project changed"),
        "{unknown}"
    );
    plain(&unknown);
}

#[test]
fn unsaved_project_files_are_named_and_saying_so_uses_no_tool_words() {
    let one = Blocked::Unsaved {
        files: vec!["README.md".into()],
        secret: Vec::new(),
    };
    let words = one.words("Fix the footer");
    assert!(words.contains("not saved yet in README.md"), "{words}");
    assert!(words.contains("changed that file too"), "{words}");
    plain(&words);
    let many: Vec<String> = (1..=8).map(|n| format!("f{n}.txt")).collect();
    let words = Blocked::Unsaved {
        files: many.clone(),
        secret: Vec::new(),
    }
    .words("x");
    assert!(words.contains("f5.txt and 3 more files"), "{words}");
    assert!(words.contains("those files too"), "{words}");
    plain(&words);
    let question = save_question("/home/me/garden", &many, &[]);
    plain(&question);
    // Every file it saves is listed, not just a few.
    for file in &many {
        assert!(question.contains(&format!("• {file}")), "{question}");
    }
    assert!(question.contains("“garden”"), "{question}");
}

#[test]
fn a_file_with_a_password_is_named_first_in_every_question() {
    let files: Vec<String> = vec!["README.md".into(), "config.js".into()];
    let secret = [files[1].clone()];
    let question = save_question("/home/me/garden", &files, &secret);
    plain(&question);
    let first = question.find("looks like a password or key").unwrap();
    assert!(question.find("• config.js").unwrap() > first, "{question}");
    assert!(question.find("• README.md").unwrap() > first, "{question}");
    assert_eq!(question.matches("• config.js").count(), 2, "{question}");

    let work = Blocked::Secret {
        files: secret.to_vec(),
    };
    let words = work.words("Fix the footer");
    plain(&words);
    assert!(words.contains("password or key in config.js"), "{words}");
    assert_eq!(work.files(), secret);
    let anyway = secret_question("Fix the footer", &secret);
    plain(&anyway);
    assert!(
        anyway.contains("“Fix the footer” in with this file?"),
        "{anyway}"
    );
    assert!(anyway.ends_with("• config.js"), "{anyway}");
    let many: Vec<String> = (1..=MAX_SAVE_FILES + 2).map(|n| format!("f{n}")).collect();
    assert!(secret_question("x", &many).ends_with("• 2 more files"));

    // A phone shows the question only when there is no password to decide about.
    assert!(save_question_shown_exactly("/home/me/garden", &files, &[]).is_some());
    assert_eq!(
        save_question_shown_exactly("/home/me/garden", &files, &secret),
        None
    );
}

#[test]
fn private_files_the_work_would_replace_are_named_and_never_offered_for_saving() {
    let one = private_in_the_way("Add settings", &["settings.local.json".into()]);
    assert!(
        one.starts_with("The project folder has a file that is kept only on this computer"),
        "{one}"
    );
    assert!(one.contains("Move or rename settings.local.json"), "{one}");
    assert!(one.contains("ask “Add settings” to leave it out"), "{one}");
    assert!(one.contains("nothing in the project was changed"), "{one}");
    assert!(!one.to_lowercase().contains("save"), "{one}");
    plain(&one);
    let many: Vec<String> = (1..=7).map(|n| format!("key{n}.pem")).collect();
    let words = private_in_the_way("x", &many);
    assert!(words.contains("has files that are kept only"), "{words}");
    assert!(words.contains("key5.pem and 2 more files"), "{words}");
    assert!(words.contains("leave them out"), "{words}");
    plain(&words);
}

#[test]
fn what_the_conversation_shows_and_the_fixed_messages_are_plain() {
    for line in [
        FIT_SHOWN,
        UPDATE_SHOWN,
        UNDONE,
        EARLIER_UNDONE,
        NOT_UNDONE,
        NOT_READ,
        NOT_STARTED,
    ] {
        plain(line);
    }
    // The agent itself is told exactly what to do, and never to touch the project.
    let fit = fit_request("/p", "/trees/b", "main", &["index.html".into()]);
    // Sovra names what to merge, so the agent never has to look in the project
    // folder, which would ask the person in the careful modes.
    assert!(fit.contains("`git merge main`"), "{fit}");
    assert!(!fit.contains("git -C"), "{fit}");
    assert!(fit.contains("- index.html"), "{fit}");
    assert!(fit.contains("/trees/b") && fit.contains("/p"), "{fit}");
    assert!(fit.contains("Never change, commit in, or reset the project folder itself"));
    assert!(fit.starts_with("This request is from Sovra"));
    let update = update_request("/p", "/trees/b", "main");
    assert!(
        update.contains("`git merge main`") && !update.contains("git -C"),
        "{update}"
    );
    assert!(update.contains("up to date with the project"), "{update}");
}

#[test]
fn only_an_agent_in_its_own_copy_that_is_not_working_is_asked() {
    let mut desk = desk();
    assert_eq!(may_ask(desk.board.get("b"), false), Ok(()));
    assert!(may_ask(desk.board.get("b"), true).is_err(), "busy");
    assert!(
        may_ask(desk.board.get("main"), false).is_err(),
        "in the project"
    );
    assert!(may_ask(None, false).is_err(), "gone");
    desk.see(&started("b"));
    let working = may_ask(desk.board.get("b"), false).unwrap_err();
    assert!(working.contains("working right now"), "{working}");
    plain(working);
    desk.see(&call("b", "1", CallState::Asking, None));
    assert!(
        may_ask(desk.board.get("b"), false).is_err(),
        "waiting for the person"
    );
}

#[test]
fn a_program_in_its_own_screen_is_asked_once_it_waits() {
    let mut desk = desk();
    let program = |state| CodeEvent::TerminalAgent {
        session_id: "b".into(),
        state,
        working_on: String::new(),
    };
    desk.see(&program(TerminalState::Working));
    let working = may_ask_in_its_screen(desk.board.get("b")).unwrap_err();
    assert!(working.contains("working right now"), "{working}");
    desk.see(&program(TerminalState::Waiting { rang: false }));
    assert_eq!(may_ask_in_its_screen(desk.board.get("b")), Ok(()));
    assert!(
        may_ask_in_its_screen(desk.board.get("main")).is_err(),
        "in the project"
    );
    assert!(may_ask_in_its_screen(None).is_err(), "gone");
}

#[test]
fn saving_is_refused_while_an_agent_works_in_the_project_folder_itself() {
    let mut desk = desk();
    assert_eq!(may_save(&desk.board, "/p"), Ok(()));
    // An agent in its own copy does not write in the project folder.
    desk.see(&started("a"));
    assert_eq!(may_save(&desk.board, "/p"), Ok(()));
    desk.see(&started("main"));
    let refused = may_save(&desk.board, "/p").unwrap_err();
    plain(refused);
    desk.see(&ended("main", None));
    assert_eq!(may_save(&desk.board, "/p"), Ok(()));
}

#[test]
fn only_the_files_the_person_saw_and_still_unsaved_are_saved() {
    let dirty = vec![
        "a.txt".to_owned(),
        "src/b.rs".to_owned(),
        "c.txt".to_owned(),
    ];
    assert_eq!(
        files_to_save(&["src/b.rs".into(), "a.txt".into(), "a.txt".into()], &dirty),
        Ok(vec!["src/b.rs".to_owned(), "a.txt".to_owned()])
    );
    // Something saved meanwhile, or never shown, or a path that leaves the folder.
    for listed in [
        vec!["gone.txt".to_owned()],
        Vec::new(),
        vec!["../a.txt".to_owned()],
        vec!["-a.txt".to_owned()],
        vec!["/a.txt".to_owned()],
    ] {
        assert!(files_to_save(&listed, &dirty).is_err(), "{listed:?}");
    }
    let too_many: Vec<String> = (0..=MAX_SAVE_FILES).map(|n| n.to_string()).collect();
    assert!(files_to_save(&too_many, &too_many).is_err());
}

#[test]
fn a_clash_waits_on_the_card_until_the_agent_works_again_or_its_work_is_in() {
    let mut desk = desk();
    let clash = Blocked::Clash {
        files: vec!["index.html".into()],
        agents: vec!["Fix the header".into()],
    };
    desk.see(&CodeEvent::NotBroughtIn {
        session_id: "b".into(),
        blocked: clash.clone(),
    });
    assert_eq!(desk.board.get("b").unwrap().blocked, Some(clash.clone()));
    // Asked to fit its work, it works: Bring into project is offered again after.
    desk.see(&started("b"));
    let card = desk.board.get("b").unwrap();
    assert_eq!(card.blocked, None);
    assert!(card.to_bring_in);
    // Saving the project's changes settles only unsaved files, not a clash.
    desk.see(&CodeEvent::NotBroughtIn {
        session_id: "b".into(),
        blocked: clash.clone(),
    });
    desk.see(&CodeEvent::ProjectChangesSaved {
        session_id: "b".into(),
        files: 1,
    });
    assert_eq!(desk.board.get("b").unwrap().blocked, Some(clash));
    desk.see(&CodeEvent::BroughtIn {
        session_id: "b".into(),
        into: "main".into(),
    });
    assert_eq!(desk.board.get("b").unwrap().blocked, None);
    let unsaved = Blocked::Unsaved {
        files: vec!["README.md".into()],
        secret: Vec::new(),
    };
    desk.see(&CodeEvent::NotBroughtIn {
        session_id: "a".into(),
        blocked: unsaved,
    });
    desk.see(&CodeEvent::ProjectChangesSaved {
        session_id: "a".into(),
        files: 1,
    });
    assert_eq!(desk.board.get("a").unwrap().blocked, None);
}

#[test]
fn a_copy_behind_the_project_is_known_from_the_lookup() {
    let mut desk = desk();
    assert!(!desk.board.get("b").unwrap().behind);
    desk.see(&CodeEvent::CopyBehind {
        session_id: "b".into(),
        behind: true,
    });
    assert!(desk.board.get("b").unwrap().behind);
    desk.see(&CodeEvent::CopyBehind {
        session_id: "b".into(),
        behind: false,
    });
    assert!(!desk.board.get("b").unwrap().behind);
}

#[test]
fn waiting_and_held_messages_are_counted_held_first() {
    let mut desk = desk();
    let message = |id, delivery| QueuedMessage {
        id,
        text: "x".into(),
        delivery,
    };
    desk.see(&CodeEvent::Inbox {
        session_id: "a".into(),
        messages: vec![
            message(1, Delivery::Queue),
            message(2, Delivery::Steer),
            message(5, Delivery::Held),
        ],
    });
    let next = |desk: &Desk| {
        let card = desk.board.get("a").unwrap();
        (
            card.waiting,
            card.held,
            card.next_waiting.as_ref().map(|message| message.id),
        )
    };
    assert_eq!(next(&desk), (2, 1, Some(5)));
    desk.see(&CodeEvent::Inbox {
        session_id: "a".into(),
        messages: vec![message(1, Delivery::Queue)],
    });
    assert_eq!(next(&desk), (1, 0, Some(1)));
    // A steered message already goes in at the next step: sending it again would not
    // change anything, so the queued one behind it is the one sent now.
    desk.see(&CodeEvent::Inbox {
        session_id: "a".into(),
        messages: vec![message(3, Delivery::Steer), message(4, Delivery::Queue)],
    });
    assert_eq!(next(&desk), (2, 0, Some(4)));
    desk.see(&CodeEvent::Inbox {
        session_id: "a".into(),
        messages: vec![message(3, Delivery::Steer)],
    });
    assert_eq!(next(&desk), (1, 0, None));
    desk.see(&CodeEvent::Inbox {
        session_id: "a".into(),
        messages: Vec::new(),
    });
    assert_eq!(desk.board.get("a").unwrap().next_waiting, None);
}

#[test]
fn the_agents_behind_a_clash_are_found_by_where_their_work_was_kept() {
    let mut desk = desk();
    for (id, branch) in [("a", "sovra/fix-the-header"), ("b", "sovra/fix-the-footer")] {
        desk.see(&CodeEvent::Git {
            session_id: id.into(),
            status: Some(crate::code::GitStatus {
                branch: Some(branch.into()),
                ..crate::code::GitStatus::default()
            }),
        });
    }
    assert_eq!(
        agents_on(
            &desk.board,
            "/p",
            &["sovra/fix-the-header".into(), "main".into()]
        ),
        ["Fix the header"]
    );
    assert_eq!(
        agents_on(&desk.board, "/q", &["sovra/fix-the-header".into()]),
        Vec::<String>::new()
    );
}

#[test]
fn a_shortcut_finds_its_agent_by_number_words_or_the_open_one() {
    let desk = desk();
    let pick = |words: &str, open: Option<&str>| {
        pick_agent(&desk.board, words, open).map(|card| card.id.clone())
    };
    assert_eq!(pick("2", None), Ok("b".into()));
    assert_eq!(pick("session 1", None), Ok("a".into()));
    assert_eq!(pick("footer", None), Ok("b".into()));
    assert_eq!(pick("", Some("a")), Ok("a".into()));
    // Agent 3 works in the project itself: it has nothing to bring in.
    assert!(pick("3", None).unwrap_err().contains("No session number 3"));
    assert!(pick("", Some("main")).is_err());
    assert!(pick("", None).is_err());
    assert!(pick("Fix the", None).unwrap_err().contains("More than one"));
    assert!(pick("garden", None).is_err());
    for error in [pick("", None), pick("garden", None)] {
        plain(&error.unwrap_err());
    }
    let empty = Desk::with(&[session("main", "/p")]);
    assert!(pick_agent(&empty.board, "1", None).is_err());
}

#[test]
fn confirmation_names_the_destination_without_promising_an_exact_list() {
    let question = bring_question("Add a map", "/projects/garden", &["map.rs".into()]);
    assert!(question.contains("Add a map") && question.contains("/projects/garden"));
    assert!(question.contains("map.rs"));
    assert!(bring_question("Add a map", "/p", &[]).contains("all"));
    let done = brought_in("Add a map", "/projects/garden");
    assert!(done.contains("garden") && done.contains("Add a map"));
}

#[test]
fn a_possible_password_and_a_first_saved_state_need_a_yes_at_the_computer() {
    use crate::code::starting_point::Agreed;
    use crate::code::{AgentStart, PermissionMode};
    let bring = |include: &[&str]| CodeCommand::BringIn {
        session_id: "a".into(),
        include: include.iter().map(|file| (*file).into()).collect(),
    };
    let save = |secret: &[&str]| CodeCommand::SaveProjectChanges {
        session_id: "a".into(),
        files: vec!["config.js".into()],
        secret: secret.iter().map(|file| (*file).into()).collect(),
    };
    let start = |starting_point| {
        CodeCommand::StartAgent(AgentStart {
            name: None,
            create_folder: false,
            feature: None,
            folder: "/p".into(),
            prompt: "Add a map".into(),
            engine: None,
            mode: PermissionMode::Manual,
            own_copy: true,
            starting_point,
            surface: crate::code::Surface::Transcript,
            engine_model: None,
        })
    };
    for command in [
        bring(&["config.js"]),
        save(&["config.js"]),
        start(StartingPoint::Save(Agreed::default())),
    ] {
        let why = only_at_the_computer(&command).expect("not from a phone");
        assert!(why.contains("on the computer"), "{why}");
        plain(why);
    }
    for command in [
        bring(&[]),
        save(&[]),
        start(StartingPoint::Ask),
        start(StartingPoint::Never),
    ] {
        assert_eq!(only_at_the_computer(&command), None, "{command:?}");
    }
}
