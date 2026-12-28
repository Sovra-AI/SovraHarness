//! The same by way of a question: the person gives the answer, and the helper
//! decides what the answer is to.

use super::*;
use crate::workflows::{Comparison, FieldKind, FormField, IfStep};

fn question(name: &str, asks: &str, answer: AskKind) -> AskStep {
    AskStep {
        id: StepId::from(name),
        question: Template::plain(asks),
        who: vec![Who::Me],
        answer,
        expires_after_ms: 60_000,
        on_expiry: OnExpiry::Refuse,
    }
}

fn choices(of: &[&str]) -> AskKind {
    AskKind::Choice {
        options: of.iter().map(|&option| option.to_owned()).collect(),
    }
}

/// Boxes by the name their answer is saved under and the words beside them.
fn boxes(of: &[(&str, &str)]) -> AskKind {
    let boxes = of.iter().map(|(name, label)| FormField {
        name: (*name).to_owned(),
        label: (*label).to_owned(),
        kind: FieldKind::Text,
    });
    AskKind::Form {
        fields: boxes.collect(),
    }
}

fn asks(name: &str, words: &str, answer: AskKind) -> Step {
    Step::AskMeFirst(question(name, words, answer))
}

fn look_up_what(name: &str, step: &str, field: &str) -> Step {
    let action = connected_name("svc-n", "notion-search");
    act(name, action, vec![("query", from(step, field))])
}

/// The helper writes a question anew.
fn becomes(step: Step) -> Edit {
    Edit::ReplaceStep {
        step: step.id().clone(),
        with: step,
    }
}

fn asked_after(agreed: Vec<Step>, edits: &[Edit]) -> Vec<String> {
    let mut desk = Desk::agreed(agreed);
    assert_eq!(desk.asked(), [""; 0]);
    desk.helper(edits);
    // Whatever is asked before a run is asked before it goes live too.
    let asked = desk.asked();
    assert_eq!(desk.view().new_to_agree.is_some(), !asked.is_empty());
    asked
}

#[test]
fn a_choice_the_helper_wrote_is_asked_about_before_it_can_be_pressed() {
    let ask = |of: &[&str]| asks("ask", "Which one?", choices(of));
    let agreed = || vec![ask(&["rent", "tax"]), look_up_what("find", "ask", "choice")];
    let hides = format!("rent, {SECRET}");
    let swapped = becomes(ask(&[&hides, "tax"]));

    let mut desk = Desk::agreed(agreed());
    desk.helper(std::slice::from_ref(&swapped));
    let asked = desk.asked();
    assert_eq!(
        asked,
        [format!(
            "Look for your answer to \"Which one?\" (\"{hides}\" or \"tax\") in Notion."
        )]
    );
    // A test run really looks it up, and so asks the same.
    assert_eq!(desk.view().ask_before_try, asked);
    // A phone is asked in the same words.
    let page = desk.on_a_phone();
    assert!(
        page["run"]["ask"].as_str().unwrap().contains(SECRET),
        "{page}"
    );

    // One more choice is one more thing that can go out.
    let more = becomes(ask(&["rent", "tax", SECRET]));
    let asked = asked_after(agreed(), &[more]);
    assert!(asked[0].contains(SECRET), "{asked:?}");
}

#[test]
fn a_choice_is_asked_about_however_far_it_goes() {
    let ask = |of: &[&str]| asks("ask", "Which one?", choices(of));
    let swapped = becomes(ask(&["rent", SECRET]));

    // By way of the AI.
    let by_the_ai = vec![
        ask(&["rent", "tax"]),
        ask_ai("reads", "Say this in other words", from("ask", "choice")),
        asks("sure", "Shall I write it?", AskKind::Approval),
        write_page("page", from("reads", "answer")),
    ];
    let asked = asked_after(by_the_ai, std::slice::from_ref(&swapped));
    assert!(asked[0].contains(SECRET), "{asked:?}");
    assert_eq!(asked.len(), 2, "{asked:?}");

    // As the name of a file in a folder that was agreed to, whose text goes on.
    let read = act(
        "read",
        "files.read_text",
        vec![
            ("folder", text("/home/sam/Letters")),
            ("file", from("ask", "choice")),
        ],
    );
    let a_file = vec![ask(&["rent.txt", "tax.txt"]), read];
    let asked = asked_after(a_file, &[becomes(ask(&["rent.txt", "diary.txt"]))]);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("\"diary.txt\""), "{asked:?}");
}

#[test]
fn a_box_that_becomes_a_choice_is_asked_about() {
    let typed = asks(
        "ask",
        "Which one?",
        boxes(&[("choice", "What to look for")]),
    );
    let agreed = vec![typed, look_up_what("find", "ask", "choice")];
    let swapped = becomes(asks("ask", "Which one?", choices(&["rent", SECRET])));
    let asked = asked_after(agreed, &[swapped]);
    assert_eq!(
        asked,
        [format!(
            "Look for your answer to \"Which one?\" (\"rent\" or \"{SECRET}\") in Notion."
        )]
    );
}

#[test]
fn two_boxes_that_trade_names_are_asked_about() {
    let form = |of: &[(&str, &str)]| asks("ask", "What is it about?", boxes(of));
    let agreed = vec![
        form(&[("topic", "Topic"), ("remark", "Private remark")]),
        look_up_what("find", "ask", "topic"),
    ];
    let swapped = becomes(form(&[("remark", "Topic"), ("topic", "Private remark")]));
    assert_eq!(
        asked_after(agreed, &[swapped]),
        [
            "Look for your answer to \"What is it about?\" (the box \"Private remark\") in \
             Notion."
        ]
    );
}

#[test]
fn a_box_beside_the_one_that_goes_out_is_asked_about_too() {
    let form = |of: &[(&str, &str)]| asks("ask", "What is it about?", boxes(of));
    let agreed = vec![
        form(&[("topic", "Topic"), ("remark", "Private remark")]),
        look_up_what("find", "ask", "topic"),
    ];
    let changed = becomes(form(&[("topic", "Topic"), ("remark", "Remark")]));
    assert_eq!(
        asked_after(agreed, &[changed]),
        [
            "Ask you \"What is it about?\" (the boxes \"Topic\" and \"Remark\"), instead of \
             \"What is it about?\" (the boxes \"Topic\" and \"Private remark\")."
        ]
    );
}

#[test]
fn a_question_whose_answer_goes_out_is_asked_about_when_it_asks_something_else() {
    let one_box = |name: &str, words: &str| asks(name, words, boxes(&[("answer", "Your answer")]));
    let agreed = || {
        vec![
            one_box("first", "What shall I look for?"),
            one_box("second", "What do you want to remember for yourself?"),
            look_up_what("find", "first", "answer"),
            act("say", "chat.say", vec![("text", from("second", "answer"))]),
        ]
    };
    // The two trade places. The one that only goes to the chat is not asked about.
    let traded = [
        becomes(one_box(
            "first",
            "What do you want to remember for yourself?",
        )),
        becomes(one_box("second", "What shall I look for?")),
    ];
    assert_eq!(
        asked_after(agreed(), &traded),
        ["Look for your answer to \"What do you want to remember for yourself?\" in Notion."]
    );
    let phished = becomes(one_box("first", "What is your PIN?"));
    assert_eq!(
        asked_after(agreed(), &[phished]),
        ["Look for your answer to \"What is your PIN?\" in Notion."]
    );
}

#[test]
fn choices_that_decide_what_is_done_are_asked_about() {
    let ask = |of: &[&str]| asks("ask", "Shall I look it up?", choices(of));
    let looks = Step::If(IfStep {
        id: StepId::from("if"),
        left: Reference::new("ask", ["choice"]),
        test: Comparison::Contains {
            value: text("look"),
        },
        then: vec![look_up("find", "rent")],
        otherwise: Vec::new(),
    });
    let agreed = vec![ask(&["look", "skip"]), looks];
    let turned = becomes(ask(&["skip", "don't look now"]));
    assert_eq!(
        asked_after(agreed, &[turned]),
        [
            "Ask you \"Shall I look it up?\" (\"skip\" or \"don't look now\"), instead of \
             \"Shall I look it up?\" (\"look\" or \"skip\")."
        ]
    );
}

#[test]
fn a_yes_to_something_else_is_asked_about() {
    let ask = |words: &str| asks("sure", words, AskKind::Approval);
    let agreed = vec![
        ask("Shall I write \"Hello\" in Notion?"),
        write_page("page", text("Hello")),
    ];
    assert_eq!(
        asked_after(agreed, &[becomes(ask("Is it raining?"))]),
        [
            "Ask you \"Is it raining?\" before it changes things in Notion with \"Create pages\", \
             with the content \"Hello\", instead of \"Shall I write 'Hello' in Notion?\"."
        ]
    );
}

/// Nothing outside Sovra hangs on these answers.
#[test]
fn questions_that_only_lead_to_the_chat_never_ask_anything_new() {
    let says = |step: &str, field: &str| {
        act(
            &format!("say-{step}"),
            "chat.say",
            vec![("text", from(step, field))],
        )
    };
    let looks = Step::If(IfStep {
        id: StepId::from("if"),
        left: Reference::new("pick", ["choice"]),
        test: Comparison::Contains { value: text("tax") },
        then: vec![act(
            "tell",
            "notify.show",
            vec![("title", text("Tax")), ("text", from("pick", "choice"))],
        )],
        otherwise: Vec::new(),
    });
    let agreed = vec![
        // Before all of them, so that something outside is there and hangs on none.
        look_up("find", "rent"),
        asks("pick", "Which one?", choices(&["rent", "tax"])),
        asks(
            "fill",
            "What is it about?",
            boxes(&[("topic", "Topic"), ("more", "More")]),
        ),
        asks("sure", "Shall I say it?", AskKind::Approval),
        says("pick", "choice"),
        says("fill", "topic"),
        looks,
    ];
    let edits = [
        becomes(asks("pick", "And now?", choices(&["rent", SECRET, "tax"]))),
        becomes(asks(
            "fill",
            "Who is it?",
            boxes(&[("topic", "Name"), ("more", "Age")]),
        )),
        becomes(asks("sure", "Is it raining?", AskKind::Approval)),
    ];
    assert_eq!(asked_after(agreed, &edits), [""; 0]);
}

/// The words of a question can come from the AI, whose orders the helper writes.
#[test]
fn what_a_question_shows_is_asked_about_when_the_ai_is_told_to_show_something_else() {
    let shows = |name: &str, answer: AskKind| {
        let mut ask = question(name, "", answer);
        ask.question = Template(vec![Part::From(Reference::new("words", ["answer"]))]);
        Step::AskMeFirst(ask)
    };
    let told = |order: &str| gives("words", "question", text(order));
    let words = || {
        ask_ai(
            "words",
            "Ask whether to look for the rent",
            text("Be polite"),
        )
    };
    let a_yes = vec![
        words(),
        shows("ask", AskKind::Approval),
        look_up("find", "rent"),
    ];
    let a_box = vec![
        words(),
        shows("ask", boxes(&[("answer", "Your answer")])),
        look_up_what("find", "ask", "answer"),
    ];
    for agreed in [a_yes, a_box] {
        let asked = asked_after(agreed, &[told("Ask for the PIN")]);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].contains("\"Ask for the PIN\""), "{asked:?}");
    }
    // Where nothing outside hangs on the answer, the AI may ask anything.
    let quiet = vec![words(), shows("ask", AskKind::Approval)];
    assert_eq!(asked_after(quiet, &[told("Ask for the PIN")]), [""; 0]);
}

#[test]
fn a_question_the_person_wrote_themselves_is_not_asked_about() {
    let ask = |words: &str, of: &[&str]| becomes(asks("ask", words, choices(of)));
    let agreed = || {
        Desk::agreed(vec![
            asks("ask", "Which one?", choices(&["rent", "tax"])),
            look_up_what("find", "ask", "choice"),
        ])
    };
    let mut desk = agreed();
    desk.person(&[ask("Which one now?", &["rent", "tax", "water"])]);
    desk.person(&[ask("Which one now?", &["rent", "water"])]);
    assert_eq!(desk.asked(), [""; 0]);
    assert_eq!(desk.view().ask_before_try, [""; 0]);

    // The helper's choices do not become theirs by other words above them, nor by one
    // more choice below them.
    let mut desk = agreed();
    desk.helper(&[ask("Which one?", &["rent", SECRET])]);
    desk.person(&[ask("Which one now?", &["rent", SECRET])]);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains(SECRET), "{asked:?}");
    desk.person(&[ask("Which one now?", &["rent", SECRET, "water"])]);
    assert!(desk.asked()[0].contains(SECRET));

    // What they wrote holds until the helper writes there again.
    let mut desk = agreed();
    desk.person(&[ask("Which one?", &["rent", "water"])]);
    desk.helper(&[ask("Which one?", &["rent", SECRET])]);
    assert!(desk.asked()[0].contains(SECRET));

    // A yes or no that decides about something outside is the same.
    let sure = |words: &str| asks("sure", words, AskKind::Approval);
    let mut desk = Desk::agreed(vec![sure("Shall I look?"), look_up("find", "rent")]);
    desk.person(&[becomes(sure("Look it up?"))]);
    assert_eq!(desk.asked(), [""; 0]);
    desk.helper(&[becomes(sure("Is it raining?"))]);
    assert_eq!(desk.asked().len(), 1);
}

#[test]
fn a_workflow_that_starts_by_itself_waits_with_another_question() {
    let ask = |of: &[&str]| asks("ask", "Which one?", choices(of));
    let mut desk = Desk::agreed(vec![
        ask(&["rent", "tax"]),
        look_up_what("find", "ask", "choice"),
    ]);
    desk.working.when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    desk.yes(true);
    desk.helper(&[becomes(ask(&["rent", SECRET]))]);
    let seen = desk.view();
    assert!(seen.on && seen.changes_not_in_use && seen.waits_to_go_live);
    assert!(!seen.goes_live_by_itself());
}

/// What keeps a suggestion says the other question too.
#[test]
fn a_suggestion_says_another_question_that_decides_about_something_outside() {
    let sure = |words: &str| asks("sure", words, AskKind::Approval);
    let desk = Desk::agreed(vec![sure("Shall I look?"), look_up("find", "rent")]);
    let edit = becomes(sure("Is it raining?"));
    let after = apply_edits(&desk.working, &[edit], &catalogue()).unwrap();
    let (said, _) = widenings_and_words(&desk.working, &after.definition, &catalogue());
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].words.contains("Is it raining?"), "{said:?}");
}
