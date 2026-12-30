use super::super::{all_that_reaches_outside, widenings, widenings_and_words};
use super::*;
use crate::workflows::builtin_actions;
use crate::workflows::connected::{connected_name, tests::services, with_connected};
use crate::workflows::definition::{OnExpiry, WorkflowId};
use crate::workflows::effects::ActionName;

fn catalogue() -> ActionCatalogue {
    with_connected(builtin_actions(), &services())
}

fn act(id: &str, action: impl Into<ActionName>, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id.into(),
        action: action.into(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn template(parts: &[Part]) -> Input {
    Input::Template(Template(parts.to_vec()))
}

fn search(id: &str, query: Input) -> Step {
    act(
        id,
        connected_name("svc-n", "notion-search"),
        &[("query", query)],
    )
}

fn write_page(id: &str, words: Input) -> Step {
    act(
        id,
        connected_name("svc-n", "notion-create-pages"),
        &[("pages.content", words)],
    )
}

fn read(id: &str, folder: &str) -> Step {
    act(
        id,
        "files.read_text",
        &[("folder", text(folder)), ("file", text("today.txt"))],
    )
}

fn moves(id: &str, file: Input, into: &str) -> Step {
    act(
        id,
        "files.move",
        &[
            ("from", text("/home/sam/Downloads")),
            ("file", file),
            ("into", text(into)),
        ],
    )
}

fn asks(id: &str, question: &str, answer: AskKind) -> Step {
    Step::AskMeFirst(AskStep {
        id: id.into(),
        question: Template::plain(question),
        who: vec![Who::Me],
        answer,
        expires_after_ms: 60_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn workflow(steps: &[Step]) -> Definition {
    let mut definition = Definition::draft(WorkflowId::from("w"), "Test");
    definition.steps = steps.to_vec();
    definition
}

/// What a person is asked before these steps run for the first time.
fn at_first(steps: &[Step]) -> Vec<String> {
    all_that_reaches_outside(&workflow(steps), &catalogue()).sentences
}

/// What the picture says of the step `id` when it is new.
fn of(id: &str, steps: &[Step]) -> String {
    let (without, with) = (workflow(&[]), workflow(steps));
    let found = widenings(&without, &with, &catalogue());
    let about = |one: &&super::super::Widening| one.steps.contains(&StepId::from(id));
    let mut about = found.iter().filter(about);
    let words = about.next().expect("it is new").words.clone();
    assert_eq!(about.next(), None, "one sentence for one step");
    words
}

#[test]
fn what_an_app_is_given_is_part_of_the_one_sentence_about_it() {
    assert_eq!(
        at_first(&[search("find", text("Tasks due this week"))]),
        ["Look for \"Tasks due this week\" in Notion."]
    );
    let limited = act(
        "find",
        connected_name("svc-n", "notion-search"),
        &[
            ("query", text("rent")),
            ("page_size", Input::Value(Value::number(5))),
        ],
    );
    assert_eq!(
        of("find", &[limited]),
        "Look for \"rent\" in Notion, at most 5."
    );
    // What only looks without words to look for is said as the app calls it.
    let fetch = act(
        "page",
        connected_name("svc-n", "notion-fetch"),
        &[("id", text("p-1"))],
    );
    assert!(of("page", &[fetch]).ends_with("in Notion, with the ID \"p-1\"."));
    let changes = of("make", &[write_page("make", text("Buy milk"))]);
    assert!(
        changes.starts_with("Change things in Notion with \""),
        "{changes}"
    );
    assert!(
        changes.ends_with(", with the content \"Buy milk\"."),
        "{changes}"
    );
}

/// The name of an app is what somebody typed, so an address Sovra does not
/// know for that app is said too.
#[test]
fn an_app_at_an_address_nobody_checked_has_the_address_beside_its_name() {
    let there = act(
        "find",
        connected_name("svc-o", "find"),
        &[("text", text("rent"))],
    );
    let said = of("find", &[there]);
    assert!(
        said.contains("in Letters (at letters.example.org)"),
        "{said}"
    );
    assert!(said.contains("\"rent\""), "{said}");
}

#[test]
fn what_goes_to_the_ai_is_named_and_so_is_the_ai() {
    let ask = |id: &str, about: Input| {
        act(
            id,
            "ai.answer",
            &[("question", text("What is due?")), ("text", about)],
        )
    };
    let found = search("find", text("tasks"));
    assert_eq!(
        at_first(&[found.clone(), ask("ai", from("find", "answer"))]),
        [
            "Look for \"tasks\" in Notion.",
            "Give what it found in Notion to the AI you chose for your chats.",
        ]
    );
    // Everything it is given, and also what comes to it through a step between.
    let both = template(&[
        Part::From(Reference::new("ai", ["answer"])),
        Part::Text(" and ".to_owned()),
        Part::From(Reference::new("read", ["text"])),
    ]);
    let steps = [
        found,
        ask("ai", from("find", "answer")),
        read("read", "/home/sam/Letters"),
        ask("more", both),
    ];
    assert_eq!(
        of("more", &steps),
        "Give what it found in Notion and the text of \"today.txt\" in \"/home/sam/Letters\" to \
         the AI you chose for your chats."
    );
    // Words the person typed are nothing it read.
    assert_eq!(
        of("ai", &[ask("ai", text("Milk, bread"))]),
        "Ask the AI you chose for your chats \"What is due?\" about \"Milk, bread\"."
    );
}

#[test]
fn what_an_earlier_step_gave_is_named_without_its_number() {
    let steps = [
        search("find", text("tasks")),
        act(
            "ai",
            "ai.answer",
            &[
                ("question", text("What is due?")),
                ("text", from("find", "answer")),
            ],
        ),
        write_page("page", from("ai", "answer")),
        act("say", "chat.say", &[("text", from("ai", "answer"))]),
        asks("why", "Why?", AskKind::Approval),
        act("say2", "chat.say", &[("text", from("why", "approved"))]),
        act(
            "note",
            "note.save",
            &[
                ("title", text("Due")),
                (
                    "text",
                    template(&[
                        Part::Text("This week: ".to_owned()),
                        Part::From(Reference::new("ai", ["answer"])),
                    ]),
                ),
            ],
        ),
        act(
            "copy",
            "files.copy",
            &[
                ("file", text("a.pdf")),
                ("from", text("/home/sam/Downloads")),
                ("into", text("/home/sam/Paid")),
                ("name", text("b.pdf")),
            ],
        ),
        moves("move", from("copy", "file"), "/home/sam/Paid"),
    ];
    assert!(of("page", &steps).ends_with("with the content (the AI's answer)."));
    assert_eq!(of("say", &steps), "Say the AI's answer in a chat.");
    assert_eq!(of("say2", &steps), "Say your answer to \"Why?\" in a chat.");
    assert_eq!(
        of("note", &steps),
        "Save a note called \"Due\" with the text \"This week: [the AI's answer]\"."
    );
    assert_eq!(
        of("move", &steps),
        "Move the copy from \"/home/sam/Downloads\" into \"/home/sam/Paid\"."
    );
}

/// A person has to judge what is there, so nothing ends in "…": a place is said
/// whole, and of a long text and a long list it is said how much more there is.
#[test]
fn nothing_that_has_to_be_judged_is_cut_without_saying_so() {
    let deep = format!("/home/sam/{}", "a long name/".repeat(60));
    let said = of("move", &[moves("move", text("a.pdf"), &deep)]);
    assert!(said.contains(&format!("\"{deep}\"")), "{said}");

    let long = "word ".repeat(200);
    let said = of("page", &[write_page("page", text(&long))]);
    assert!(!said.contains('…'), "{said}");
    assert!(said.ends_with(" more letters."), "{said}");
    let kept = said.matches("word").count();
    assert!(kept >= 60, "{said}");
    let left: usize = said
        .rsplit(" and ")
        .next()
        .and_then(|rest| rest.split(' ').next())
        .and_then(|number| number.parse().ok())
        .expect("it says how many");
    assert_eq!(left, long.chars().count() - (kept * 5 - 1), "{said}");

    let people = |count: usize| {
        let names = (0..count).map(|at| Value::text(format!("person {at}")));
        act(
            "find",
            connected_name("svc-n", "notion-search"),
            &[
                ("query", text("tasks")),
                (
                    "filters.created_by",
                    Input::Value(Value::List(names.collect())),
                ),
            ],
        )
    };
    let said = of("find", &[people(30)]);
    assert!(said.contains("\"person 9\" and 20 more"), "{said}");
    assert!(!said.contains("person 10"), "{said}");
    let said = of("find", &[people(11)]);
    assert!(said.contains("\"person 10\""), "one more fits: {said}");
}

/// What the picture says of the step "find" when what it looks for was another text.
fn now_looks_for(before: Input, now: Input) -> (String, bool) {
    let (before, now) = (
        workflow(&[search("find", before)]),
        workflow(&[search("find", now)]),
    );
    let (found, cut) = widenings_and_words(&before, &now, &catalogue());
    let [one] = found.as_slice() else {
        panic!("one thing is new: {found:?}");
    };
    (one.words.clone(), cut)
}

/// A long text that changed is said from where it is another one on. Only what is new
/// and is left out counts as cut.
#[test]
fn what_is_new_in_a_long_text_is_what_is_said_of_it() {
    let long = "word ".repeat(200);
    let at = |from: usize, new: &str| format!("{}{new}{}", &long[..from], &long[from..]);

    let (said, cut) = now_looks_for(text(&long), text(&at(500, "SECRET ")));
    assert!(
        said.starts_with("Look for 460 letters as before, \"word word"),
        "{said}"
    );
    assert!(said.contains(" SECRET word"), "{said}");
    assert!(
        said.ends_with(" more letters as before in Notion."),
        "{said}"
    );
    assert!(!cut, "{said}");

    // The same letter for letter behind a new end.
    let (said, cut) = now_looks_for(text(&long), text(&format!("{long}SECRET")));
    assert!(said.ends_with("word SECRET\" in Notion."), "{said}");
    assert!(!cut, "{said}");

    // More that is new than fits.
    let (said, cut) = now_looks_for(text(&long), text(&at(500, &"new ".repeat(150))));
    assert!(said.contains(" as before, \"word"), "{said}");
    assert!(said.ends_with(" more letters in Notion."), "{said}");
    assert!(cut, "{said}");

    // Whatever an earlier step gives has its place in it.
    let result = |step: &str| Part::From(Reference::new(step, ["text"]));
    let with = |step: &str| template(&[Part::Text(long.clone()), result(step)]);
    let (said, cut) = now_looks_for(with("a"), with("b"));
    assert!(said.starts_with("Look for 960 letters as before"), "{said}");
    assert!(!cut, "{said}");
    // A short one is said whole.
    let (said, cut) = now_looks_for(text("rent"), text("rent in May"));
    assert_eq!(said, "Look for \"rent in May\" in Notion.");
    assert!(!cut);
}

#[test]
fn the_parts_of_a_group_are_said_one_by_one() {
    let details = |parts: &[(&str, Value)]| {
        let parts = parts.iter().cloned();
        let parts = parts.map(|(name, value)| (name.to_owned(), value));
        Input::Value(Value::Record(parts.collect()))
    };
    let page = |of: Input| {
        act(
            "page",
            connected_name("svc-n", "notion-create-pages"),
            &[("pages.content", text("Hello")), ("pages.properties", of)],
        )
    };
    let two = details(&[
        ("Paid", Value::YesNo(true)),
        ("Title", Value::text("An \"invoice\"")),
    ]);
    assert_eq!(
        of("page", &[page(two)]),
        "Change things in Notion with \"Create pages\", with the content \"Hello\", with the \
         properties (\"Paid\": yes, \"Title\": \"An 'invoice'\")."
    );
}

/// Nobody has said what it does, so everything it is given is said.
#[test]
fn an_action_nobody_described_is_said_with_all_it_is_given() {
    let odd = act("odd", "robot.wave", &[("a", text("x")), ("b", text("y"))]);
    assert_eq!(
        of("odd", &[odd]),
        "Use \"robot.wave\", which this Sovra does not have, giving it \"a\": \"x\", \"b\": \
         \"y\"."
    );
}
