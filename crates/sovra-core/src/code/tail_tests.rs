use super::{
    LiveTail, MAX_TAIL_ENTRIES, MAX_TAIL_ENTRY_BYTES, MAX_TAIL_LINE_BYTES, StepState, TailKind,
    pane_markdown, plain_markdown,
};
use crate::code::board::tests::{call, ended, session, started};
use crate::code::question::QuestionPrompt;
use crate::code::{CallState, CodeEntry, CodeEvent, CodeState, CodeTranscript};

fn desk() -> CodeState {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a", "/p"), session("b", "/q")],
        sandboxed: false,
    });
    state
}

fn says(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

fn kinds(tail: &LiveTail) -> Vec<(TailKind, &str)> {
    tail.entries()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect()
}

fn asks(text: &str) -> Vec<QuestionPrompt> {
    vec![QuestionPrompt {
        question: text.into(),
        header: "Pick".into(),
        options: Vec::new(),
        multiple: false,
    }]
}

#[test]
fn every_agent_gets_a_tail_not_only_the_open_one() {
    let mut state = desk();
    assert_eq!(state.active.as_deref(), Some("a"));
    state.apply(&started("b"));
    state.apply(&says("b", "Looking"));
    state.apply(&says("b", " at it."));
    state.apply(&started("a"));

    assert_eq!(
        kinds(&state.tails["b"]),
        [
            (TailKind::Message, "Go"),
            (TailKind::Reply, "Looking at it.")
        ]
    );
    assert_eq!(kinds(&state.tails["a"]), [(TailKind::Message, "Go")]);
    // Watching another agent write never changes which one is open.
    assert_eq!(state.active.as_deref(), Some("a"));
}

#[test]
fn a_streamed_reply_is_one_entry_per_message_and_thinking_stays_out() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&CodeEvent::Delta {
        session_id: "a".into(),
        thinking: true,
        text: "hmm".into(),
    });
    state.apply(&says("a", "\n\nFirst"));
    state.apply(&says("a", " part."));
    let before = state.tails["a"].revision();
    state.apply(&call("a", "1", CallState::Running, None));
    state.apply(&says("a", "Second."));
    state.apply(&ended("a", None));
    state.apply(&says("a", "Third."));

    let tail = &state.tails["a"];
    assert_eq!(
        kinds(tail),
        [
            (TailKind::Message, "Go"),
            (TailKind::Reply, "First part."),
            (TailKind::Step(StepState::Failed), "Running a command"),
            (TailKind::Reply, "Second."),
            (TailKind::Reply, "Third."),
        ]
    );
    assert!(tail.revision() > before);
}

#[test]
fn a_step_is_one_line_for_its_whole_life() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&call("a", "1", CallState::Asking, None));
    assert_eq!(
        state.tails["a"].entries().last().unwrap().kind,
        TailKind::Step(StepState::Waiting)
    );
    state.apply(&call("a", "1", CallState::Running, None));
    state.apply(&call("a", "2", CallState::Running, None));
    state.apply(&call("a", "1", CallState::Done, None));
    // A late "running" for a finished step changes nothing.
    state.apply(&call("a", "1", CallState::Running, None));
    state.apply(&call("a", "2", CallState::Failed, None));
    state.apply(&call("a", "3", CallState::Declined, None));

    let tail = &state.tails["a"];
    assert_eq!(
        kinds(tail),
        [
            (TailKind::Message, "Go"),
            (TailKind::Step(StepState::Done), "Ran a command"),
            (TailKind::Step(StepState::Failed), "Run 2"),
            (TailKind::Step(StepState::NotRun), "Run 3"),
        ]
    );
    let done = tail.entries().nth(1).unwrap();
    assert_eq!(done.detail.as_deref(), Some("exit 0"));
    assert_eq!(StepState::Done.label(), "Done");
    assert_eq!(StepState::NotRun.label(), "Not run");
    assert!(!StepState::Waiting.settled() && StepState::NotRun.settled());
}

#[test]
fn the_end_of_a_turn_cuts_short_what_ran_but_not_a_background_command() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&call("a", "bg", CallState::Background, None));
    state.apply(&call("a", "bg", CallState::Running, None));
    state.apply(&call("a", "run", CallState::Running, None));
    state.apply(&call("a", "ask", CallState::Asking, None));
    state.apply(&ended("a", Some("The connection dropped.")));

    let tail = &state.tails["a"];
    assert_eq!(
        kinds(tail),
        [
            (TailKind::Message, "Go"),
            (TailKind::Step(StepState::Running), "Running a command"),
            (TailKind::Step(StepState::Failed), "Running a command"),
            (TailKind::Step(StepState::Failed), "Run ask"),
            (TailKind::Note { error: true }, "The connection dropped."),
        ]
    );
    assert_eq!(
        tail.entries().nth(2).unwrap().detail.as_deref(),
        Some("Stopped before it finished.")
    );
}

#[test]
fn questions_messages_and_notes_each_get_an_entry() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q".into(),
        questions: Some(asks("Which database?")),
    });
    assert_eq!(
        kinds(&state.tails["a"])[1],
        (TailKind::Question { waiting: true }, "Which database?")
    );
    state.apply(&CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q".into(),
        questions: None,
    });
    state.apply(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: "From Tidy CSS: I renamed the header class".into(),
    });
    state.apply(&CodeEvent::Notice {
        session_id: "a".into(),
        text: "Attempt 2 – retrying in 4s".into(),
    });
    state.apply(&CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q2".into(),
        questions: Some(asks("Carry on?")),
    });
    state.apply(&ended("a", None));

    assert_eq!(
        kinds(&state.tails["a"]),
        [
            (TailKind::Message, "Go"),
            (TailKind::Question { waiting: false }, "Which database?"),
            (
                TailKind::Message,
                "From Tidy CSS: I renamed the header class"
            ),
            (
                TailKind::Note { error: false },
                "Attempt 2 – retrying in 4s"
            ),
            (TailKind::Question { waiting: false }, "Carry on?"),
        ]
    );
}

#[test]
fn a_notice_sovra_repeats_is_shown_once() {
    let mut state = desk();
    state.apply(&started("a"));
    for _ in 0..3 {
        state.apply(&CodeEvent::Notice {
            session_id: "a".into(),
            text: "These settings have no effect in Code: share.".into(),
        });
    }
    assert_eq!(
        kinds(&state.tails["a"]),
        [
            (TailKind::Message, "Go"),
            (
                TailKind::Note { error: false },
                "These settings have no effect in Code: share."
            ),
        ]
    );
}

#[test]
fn the_unused_project_settings_note_is_not_an_agents_latest_words() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&says("a", "Done."));
    let text = crate::code::unused_settings_note(
        "opencode.json",
        false,
        &["autoupdate".into(), "enabled_providers".into()],
    );
    state.apply(&CodeEvent::Notice {
        session_id: "a".into(),
        text: text.clone(),
    });
    let tail = &state.tails["a"];
    assert_eq!(
        tail.entries().next_back().map(|entry| entry.text.as_str()),
        Some("Done.")
    );
    // A saved conversation that holds it opens without it in the tail too.
    let saved = CodeTranscript {
        entries: vec![
            CodeEntry::Prompt("Go".into()),
            CodeEntry::Notice { text, error: false },
        ],
        ..CodeTranscript::default()
    };
    assert_eq!(
        kinds(&LiveTail::from_transcript(&saved)),
        [(TailKind::Message, "Go")]
    );
}

#[test]
fn a_tail_keeps_the_last_entries_only() {
    let mut state = desk();
    for n in 0..MAX_TAIL_ENTRIES + 25 {
        state.apply(&CodeEvent::Notice {
            session_id: "a".into(),
            text: format!("note {n}"),
        });
    }
    let tail = &state.tails["a"];
    assert_eq!(tail.len(), MAX_TAIL_ENTRIES);
    assert_eq!(tail.dropped(), 25);
    assert_eq!(tail.entries().next().unwrap().text, "note 25");
    assert_eq!(
        tail.entries().last().unwrap().text,
        format!("note {}", MAX_TAIL_ENTRIES + 24)
    );
}

#[test]
fn a_long_reply_keeps_its_end_and_anything_else_its_start() {
    let mut state = desk();
    state.apply(&CodeEvent::TurnStarted {
        session_id: "a".into(),
        prompt: format!("start{}", "é".repeat(MAX_TAIL_ENTRY_BYTES)),
    });
    // Two-byte characters, so a cut in the wrong place would split one.
    for _ in 0..400 {
        state.apply(&says("a", &"é".repeat(33)));
    }
    state.apply(&says("a", "THE END"));
    let long = format!("cargo test {}\nsecond line", "x".repeat(2_000));
    state.apply(&CodeEvent::Call {
        session_id: "a".into(),
        call: crate::code::CodeCall {
            request: None,
            call_id: "1".into(),
            kind: crate::code::CallKind::Command,
            summary: long,
            // A pending approval must retain the command, even for long input.
            state: CallState::Asking,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    });

    let tail = &state.tails["a"];
    let entries: Vec<_> = tail.entries().collect();
    assert_eq!(entries.len(), 3);
    for entry in &entries {
        assert!(entry.text.len() <= MAX_TAIL_ENTRY_BYTES);
        assert!(entry.clipped);
    }
    assert!(entries[0].text.starts_with("start"));
    assert!(entries[1].text.ends_with("THE END"));
    assert!(entries[1].text.len() >= MAX_TAIL_ENTRY_BYTES / 2);
    assert!(entries[2].text.starts_with("cargo test"));
    assert!(entries[2].text.len() <= MAX_TAIL_LINE_BYTES);
    assert!(!entries[2].text.contains('\n'));
}

fn saved() -> CodeTranscript {
    CodeTranscript {
        entries: vec![
            CodeEntry::Prompt("Fix the login".into()),
            CodeEntry::Reply {
                text: String::new(),
                thinking: "only a thought".into(),
            },
            CodeEntry::Reply {
                text: "It was the cookie.".into(),
                thinking: String::new(),
            },
            CodeEntry::Reply {
                text: "All done.".into(),
                thinking: String::new(),
            },
            CodeEntry::Notice {
                text: "Stopped.".into(),
                error: true,
            },
        ],
        ..CodeTranscript::default()
    }
}

#[test]
fn a_peek_fills_the_tail_and_the_conversation_without_opening_the_session() {
    let mut state = desk();
    assert!(state.wants_peek("b"));
    assert!(!state.wants_peek("nobody"));
    // Something said about the session before it was looked at stays, after
    // what was saved.
    state.apply(&CodeEvent::Notice {
        session_id: "b".into(),
        text: "The changes are in the project now, on main.".into(),
    });
    assert!(state.wants_peek("b"));
    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: Some(saved()),
        error: None,
    });

    assert_eq!(state.active.as_deref(), Some("a"));
    assert!(!state.wants_peek("b"));
    assert_eq!(state.transcripts["b"].entries.len(), 6);
    assert_eq!(
        kinds(&state.tails["b"]),
        [
            (TailKind::Message, "Fix the login"),
            (TailKind::Reply, "It was the cookie."),
            (TailKind::Reply, "All done."),
            (TailKind::Note { error: false }, "Stopped by you."),
            (
                TailKind::Note { error: false },
                "The changes are in the project now, on main."
            ),
        ]
    );
    assert_eq!(state.board.get("b").unwrap().last_words, "All done.");

    // A second answer never doubles what is there.
    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: Some(saved()),
        error: None,
    });
    assert_eq!(state.transcripts["b"].entries.len(), 6);
}

#[test]
fn a_peek_never_replaces_a_running_conversation_and_reports_a_file_it_cannot_read() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&says("a", "Working on it."));
    assert!(!state.wants_peek("a"));
    state.apply(&CodeEvent::Peeked {
        session_id: "a".into(),
        transcript: Some(saved()),
        error: None,
    });
    assert_eq!(state.transcripts["a"].entries.len(), 2);
    assert_eq!(state.tails["a"].len(), 2);

    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: None,
        error: Some("The saved conversation could not be read.".into()),
    });
    assert!(!state.wants_peek("b"));
    assert!(state.tails["b"].is_empty());
    assert_eq!(
        state.tails["b"].problem.as_deref(),
        Some("The saved conversation could not be read.")
    );
    assert!(state.transcripts.get("b").is_none());
    assert_eq!(state.error, None);
    assert_eq!(state.tails["b"].peeks, 1);

    // Asked again, the same problem is still an answer, and a read that works
    // is taken: the failure before it had taken nothing.
    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: None,
        error: Some("The saved conversation could not be read.".into()),
    });
    assert_eq!(state.tails["b"].peeks, 2);
    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: Some(saved()),
        error: None,
    });
    assert_eq!(state.tails["b"].peeks, 3);
    assert_eq!(state.tails["b"].problem, None);
    assert_eq!(state.tails["b"].len(), 4);
    assert!(!state.wants_peek("b"));
}

#[test]
fn opening_a_saved_session_rebuilds_its_tail_and_archiving_drops_it() {
    let mut state = desk();
    state.apply(&CodeEvent::ConversationRestored {
        session_id: "b".into(),
        transcript: saved(),
    });
    assert!(!state.wants_peek("b"));
    assert_eq!(state.tails["b"].len(), 4);
    state.apply(&CodeEvent::Archived {
        session_id: "b".into(),
    });
    assert!(!state.tails.contains_key("b"));
    assert!(!state.wants_peek("b"));
    // A peek for a session that is not open is ignored.
    state.apply(&CodeEvent::Peeked {
        session_id: "b".into(),
        transcript: Some(saved()),
        error: None,
    });
    assert!(!state.tails.contains_key("b"));
}

#[test]
fn a_long_saved_conversation_gives_only_its_end() {
    let transcript = CodeTranscript {
        entries: (0..MAX_TAIL_ENTRIES + 40)
            .map(|n| CodeEntry::Prompt(format!("message {n}")))
            .collect(),
        ..CodeTranscript::default()
    };
    let tail = LiveTail::from_transcript(&transcript);
    assert_eq!(tail.len(), MAX_TAIL_ENTRIES);
    assert_eq!(tail.entries().next().unwrap().text, "message 40");
}

fn step(id: &str, state: CallState, summary: &str) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: crate::code::CodeCall {
            request: None,
            call_id: "c1".into(),
            kind: crate::code::CallKind::Command,
            summary: summary.into(),
            state,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    }
}

#[test]
fn a_subagent_is_counted_once_when_running_saved_and_previewed() {
    let mut live = desk();
    live.apply(&started("a"));
    for progress in [CallState::Running, CallState::Done] {
        let mut event = step("a", progress, "Check shortcuts");
        if let CodeEvent::Call { call, .. } = &mut event {
            call.kind = crate::code::CallKind::Subagent;
        }
        live.apply(&event);
        assert_eq!(live.subagent_counts["a"], 1);
    }

    // Older session books have no saved count. A preview should populate it.
    let mut reopened = desk();
    reopened.apply(&CodeEvent::Peeked {
        session_id: "a".into(),
        transcript: Some(live.transcripts["a"].clone()),
        error: None,
    });
    assert_eq!(reopened.subagent_counts["a"], 1);
    reopened.apply(&CodeEvent::ConversationRestored {
        session_id: "a".into(),
        transcript: CodeTranscript::default(),
    });
    assert!(!reopened.subagent_counts.contains_key("a"));
}

#[test]
fn an_entry_reads_as_plain_words_with_its_state() {
    let mut state = desk();
    state.apply(&started("a"));
    state.apply(&step("a", CallState::Running, "cargo test -p auth"));
    state.apply(&says("a", "The loop came from the cookie."));
    state.apply(&CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q1".into(),
        questions: Some(vec![QuestionPrompt {
            header: "Colour".into(),
            question: "Green or blue?".into(),
            options: Vec::new(),
            multiple: false,
        }]),
    });
    state.apply(&ended("a", Some("The connection dropped.")));
    let words: Vec<String> = state.tails["a"]
        .entries()
        .map(super::TailEntry::words)
        .collect();
    assert_eq!(
        words,
        [
            "Go",
            "Didn't work: Running the tests (Stopped before it finished.)",
            "The loop came from the cookie.",
            "Asked: Green or blue?",
            "Problem: The connection dropped.",
        ]
    );
}

#[test]
fn a_waiting_step_and_a_cut_entry_say_so() {
    let mut state = desk();
    state.apply(&started("a"));
    let long = "x".repeat(MAX_TAIL_LINE_BYTES + 10);
    state.apply(&step("a", CallState::Asking, &long));
    let entry = state.tails["a"].entries().last().expect("the step").words();
    assert!(entry.starts_with("Waiting for you: xxx"), "{entry}");
    assert!(entry.ends_with(" …"), "what was left out is marked");
    state.apply(&says("a", &"word ".repeat(MAX_TAIL_ENTRY_BYTES)));
    let reply = state.tails["a"]
        .entries()
        .last()
        .expect("the reply")
        .words();
    assert!(reply.starts_with("… "), "a long reply lost its start");
}

#[test]
fn plain_text_survives_a_markdown_renderer() {
    assert_eq!(plain_markdown("plain words"), "plain words");
    assert_eq!(
        plain_markdown("# not a heading\n1. not a list\n*not bold* `x` <b> a_b"),
        "\\# not a heading  \n1\\. not a list  \n\\*not bold\\* \\`x\\` \\<b\\> a\\_b"
    );
    // An indent is kept and never starts a code block.
    assert_eq!(
        plain_markdown("fn a() {\n    b();\n}"),
        "fn a\\(\\) \\{  \n\u{a0}\u{a0}\u{a0}\u{a0}b\\(\\)\\;  \n\\}"
    );
    assert_eq!(plain_markdown(""), "");
}

#[test]
fn what_agents_write_is_shown_as_markdown_and_steps_stay_plain() {
    let reply = "### Verified\n- **Build** succeeds\n| a | b |\n|---|---|\n| 1 | 2 |";
    assert_eq!(pane_markdown(TailKind::Reply, reply), reply);
    assert_eq!(
        pane_markdown(TailKind::Message, "**From A:** hi"),
        "**From A:** hi"
    );
    assert_eq!(
        pane_markdown(TailKind::Question { waiting: true }, "Use `vite`?"),
        "Use `vite`?"
    );
    assert_eq!(
        pane_markdown(
            TailKind::Step(StepState::Running),
            "python3 -m http.server *"
        ),
        plain_markdown("python3 -m http.server *")
    );
    assert_eq!(
        pane_markdown(TailKind::Note { error: true }, "# not a heading"),
        "\\# not a heading"
    );
}

#[test]
fn a_reply_cut_inside_a_code_block_does_not_turn_the_rest_into_code() {
    // The start was cut: the fence that opened the block is put back first.
    assert_eq!(
        pane_markdown(TailKind::Reply, "… b();\n```\nDone."),
        "… \n```\nb();\n```\nDone."
    );
    // The end was cut: the block is closed.
    assert_eq!(
        pane_markdown(TailKind::Reply, "Here:\n```rust\nfn a() {"),
        "Here:\n```rust\nfn a() {\n```"
    );
    assert_eq!(pane_markdown(TailKind::Reply, "```\nx\n```"), "```\nx\n```");
}
