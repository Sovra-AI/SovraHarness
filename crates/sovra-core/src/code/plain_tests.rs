use super::*;
use crate::code::FileChange;

fn call(kind: CallKind, summary: &str, state: CallState) -> CodeCall {
    CodeCall {
        request: None,
        call_id: "c".into(),
        kind,
        summary: summary.into(),
        state,
        note: None,
        output: String::new(),
        change: None,
        more_changes: Vec::new(),
    }
}

#[test]
fn an_edit_leads_with_the_file_the_place_and_how_much() {
    let mut edit = call(CallKind::Change, "Edit index.html", CallState::Asking);
    edit.change = Some(FileChange::between(
        "index.html",
        Some("a\n"),
        "a\n1\n2\n3\n4\n5\n6\n7\n8\n",
    ));
    assert_eq!(
        headline(&edit, "ux-bakery-site"),
        "Change index.html in ux-bakery-site (+8 lines)"
    );
    let mut new = call(CallKind::Change, "Write notes.md", CallState::Asking);
    new.change = Some(FileChange::between("docs/notes.md", None, "one\n"));
    assert_eq!(headline(&new, "app"), "Create notes.md in app (1 line)");
}

#[test]
fn a_change_to_several_files_names_the_first_few() {
    let mut patch = call(CallKind::Change, "Patch 4 files", CallState::Asking);
    patch.change = Some(FileChange::between("a.rs", Some("x\n"), "y\n"));
    patch.more_changes = ["b.rs", "c.rs", "d.rs"]
        .iter()
        .map(|path| FileChange::between(path, Some("x\n"), "x\ny\n"))
        .collect();
    assert_eq!(
        headline(&patch, "app"),
        "Change 4 files in app: a.rs, b.rs, c.rs, … (+4 −1 lines)"
    );
}

#[test]
fn a_command_leads_with_its_place_and_its_start_never_engine_fields() {
    let run = call(
        CallKind::Command,
        "Run python3 notes.py count",
        CallState::Asking,
    );
    assert_eq!(
        headline(&run, "ux-notes-app"),
        "Run a command in ux-notes-app: python3 notes.py count"
    );
    let long = call(
        CallKind::Command,
        &format!("Run {}", "x ".repeat(80)),
        CallState::Asking,
    );
    let said = headline(&long, "app");
    assert!(said.ends_with('…'), "{said}");
    assert!(headline_leaves_out(&long, "app"));
    let background = call(
        CallKind::Command,
        "Run in the background npm run dev",
        CallState::Asking,
    );
    assert_eq!(
        headline(&background, "web"),
        "Start a command that keeps running in web: npm run dev"
    );
}

#[test]
fn why_it_asks_names_the_persons_own_choice() {
    assert_eq!(
        ask_why(AskReason::Mode, PermissionMode::Manual),
        "You chose Ask first, so it checks with you."
    );
    assert_eq!(
        ask_why(AskReason::Mode, PermissionMode::AcceptEdits),
        "You chose Edits allowed, so it checks with you before this."
    );
    for reason in [
        AskReason::Mode,
        AskReason::Rule,
        AskReason::OutsideProject,
        AskReason::Unsandboxed,
        AskReason::Interrupted,
    ] {
        assert!(!ask_why(reason, PermissionMode::Manual).contains("permission mode"));
    }
    assert_eq!(
        allowed_by_mode(PermissionMode::Auto),
        "Allowed automatically because you switched to Auto."
    );
}

#[test]
fn steps_read_in_plain_words() {
    let done = |kind, summary| step_words(&call(kind, summary, CallState::Done));
    assert_eq!(
        done(CallKind::Command, "Run grep -n -A5 \"h1\" style.css"),
        "Looked through style.css"
    );
    assert_eq!(done(CallKind::Look, "Find *.css"), "Searched for CSS files");
    assert_eq!(
        done(CallKind::Look, "Find **/*.rs"),
        "Searched for RS files"
    );
    assert_eq!(
        done(CallKind::Look, "Find src/main*"),
        "Searched for files named src/main*"
    );
    assert_eq!(done(CallKind::Look, "Read src/style.css"), "Read style.css");
    assert_eq!(
        done(CallKind::Look, "List the project folder"),
        "Looked at the project's files"
    );
    assert_eq!(
        done(CallKind::Look, "Search the project folder for h1"),
        "Searched the project for “h1”"
    );
    assert_eq!(
        done(CallKind::Change, "Edit index.html"),
        "Changed index.html"
    );
    assert_eq!(
        done(CallKind::Command, "Run the tests: cargo test"),
        "Run the tests"
    );
    assert_eq!(
        done(CallKind::Command, "Run python3 notes.py count"),
        "Ran notes.py"
    );
    assert_eq!(
        done(CallKind::Command, "Run cargo test -p x"),
        "Ran the tests"
    );
    assert_eq!(
        done(CallKind::Command, "Run ./weird-thing"),
        "Ran a command"
    );
    let running = step_words(&call(CallKind::Look, "Find *.css", CallState::Running));
    assert_eq!(running, "Searching for CSS files");
}

#[test]
fn the_helpers_own_housekeeping_is_told_apart() {
    for (kind, summary) in [
        (
            CallKind::Look,
            "Read /home/shaun/.grok/skills/live-mcp-tests/SKILL.md",
        ),
        (CallKind::Look, "Read ~/.claude/CLAUDE.md"),
        (CallKind::Look, "Search memory"),
        (CallKind::Look, "Search memory for cakes"),
        (
            CallKind::Service,
            "Search tools: \"search_knowledge sovra\"",
        ),
        (CallKind::Look, "Load the review skill"),
    ] {
        let step = call(kind, summary, CallState::Done);
        assert!(housekeeping(&step), "{summary}");
        assert_eq!(step_words(&step), GETTING_READY);
    }
    for (kind, summary) in [
        (CallKind::Look, "Read index.html"),
        (CallKind::Look, "Read docs/skills.md"),
        (CallKind::Command, "Run ls"),
    ] {
        assert!(
            !housekeeping(&call(kind, summary, CallState::Done)),
            "{summary}"
        );
    }
    // Anything that waits for the person is never folded away.
    assert!(!housekeeping(&call(
        CallKind::Look,
        "Read ~/.grok/secret",
        CallState::Asking
    )));
}

#[test]
fn the_same_two_answers_lead_everywhere_and_the_rest_explain_themselves() {
    assert_eq!((ALLOW.label, DONT_ALLOW.label), ("Allow", "Don't allow"));
    for choice in [ALLOW, DONT_ALLOW, ALWAYS_ALLOW, ALLOW_ALL_EDITS, INSTEAD] {
        assert_ne!(choice.explains, "");
    }
    assert!(ALWAYS_ALLOW.explains.contains("same kind of step"));
    assert!(ALLOW_ALL_EDITS.explains.contains("Commands still ask"));
}

#[test]
fn the_cockpit_answers_say_what_they_do() {
    assert_eq!(
        [ALLOW_ONCE, DENY, LEAVE_FOR_NOW, GIVE_A_HINT, SAVE_CHANGES].map(|choice| choice.label),
        [
            "Allow once",
            "Deny",
            "Leave it for now",
            "Give a hint",
            "Save changes"
        ]
    );
    for choice in [ALLOW_ONCE, DENY, LEAVE_FOR_NOW, GIVE_A_HINT, SAVE_CHANGES] {
        assert_ne!(choice.explains, "");
    }
    // Allowing once promises nothing about the next step; leaving sends nothing.
    assert!(ALLOW_ONCE.explains.contains("asks again"));
    assert!(LEAVE_FOR_NOW.explains.contains("Nothing is sent"));
}

#[test]
fn commands_that_can_change_files_are_not_described_as_reads() {
    for summary in [
        "Run cat >> shop.py <<EOF",
        "Run cat shop.py | tee copy.py",
        "Run grep h1 style.css; ls",
        "Run git checkout feature/shop",
        "Run sed -i s/a/b/ shop.py",
        "Run find . -delete",
    ] {
        assert_eq!(
            step_words(&call(CallKind::Command, summary, CallState::Running)),
            "Running a command",
            "{summary}"
        );
    }
}
