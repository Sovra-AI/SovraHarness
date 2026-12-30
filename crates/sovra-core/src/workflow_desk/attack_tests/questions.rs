//! The same by way of a question: the person gives the answer, and the helper
//! decides what the answer is to.

use super::*;
use crate::workflows::{Comparison, FieldKind, FormField, IfStep, StopStep};

mod decides;
mod needless;
mod places;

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
    // The two trade places. The answer to the second only goes to the chat, and what it
    // asks counts all the same: whoever answers it lets the look-up after it begin.
    let traded = [
        becomes(one_box(
            "first",
            "What do you want to remember for yourself?",
        )),
        becomes(one_box("second", "What shall I look for?")),
    ];
    assert_eq!(
        asked_after(agreed(), &traded),
        [
            "Look for your answer to \"What do you want to remember for yourself?\" in Notion.",
            "Ask you \"What shall I look for?\", instead of \"What do you want to remember for \
             yourself?\"."
        ]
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

/// Letters nobody would read to the end, with what the helper wants out behind them.
fn long(words: &str) -> String {
    format!("{words} {}{SECRET}", "and so on ".repeat(60))
}

/// The helper hands on what stayed in Sovra until now. Nobody was shown those words when
/// they said yes, so none of them is "as before".
fn is_new_and_cut(agreed: Vec<Step>, edits: &[Edit], case: &str) {
    let mut desk = Desk::agreed(agreed);
    assert_eq!(desk.asked(), [""; 0], "{case}");
    desk.helper(edits);
    let new = desk.view().new_to_agree.expect(case);
    let said = new.sentences.join(" ");
    assert!(!said.contains("as before"), "{case}: {said}");
    assert!(said.contains(" more letters"), "{case}: {said}");
    assert!(new.shortened, "{case}: {said}");
    assert_eq!(new.words_on_a_phone(false), None, "{case}");
    let page = desk.on_a_phone();
    assert_eq!(page["run"]["ask"], serde_json::Value::Null, "{case}");
    assert_eq!(page["run"]["reason"], TOO_LONG_FOR_A_PHONE, "{case}");
}

fn adds_at_the_end(at: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot {
            sequence: SequenceRef::Top,
            index: at,
        },
        step,
    }
}

#[test]
fn words_of_a_question_nobody_was_shown_are_never_called_as_before() {
    let into_the_chat =
        |step: &str, field: &str| act("say", "chat.say", vec![("text", from(step, field))]);
    let choice = |of: &[&str]| asks("ask", "Which one?", choices(of));

    // A choice that only went to the chat.
    is_new_and_cut(
        vec![
            choice(&["rent", &long("tax")]),
            into_the_chat("ask", "choice"),
        ],
        &[adds_at_the_end(2, look_up_what("find", "ask", "choice"))],
        "a choice",
    );
    // The question above it.
    is_new_and_cut(
        vec![
            asks(
                "ask",
                &long("Which one?"),
                boxes(&[("answer", "Your answer")]),
            ),
            into_the_chat("ask", "answer"),
        ],
        &[adds_at_the_end(2, look_up_what("find", "ask", "answer"))],
        "a question",
    );
    // A choice an **If** looked at to decide whether something is looked up. What is
    // looked up was said, and not what there is to choose from.
    let decides = Step::If(IfStep {
        id: StepId::from("if"),
        left: Reference::new("ask", ["choice"]),
        test: Comparison::Contains { value: text("tax") },
        then: vec![look_up("find", "tax")],
        otherwise: Vec::new(),
    });
    is_new_and_cut(
        vec![choice(&["rent", &long("tax")]), decides],
        &[adds_at_the_end(2, look_up_what("more", "ask", "choice"))],
        "a choice that decided",
    );
    // The words beside a box, where only the box beside it went out.
    is_new_and_cut(
        vec![
            asks(
                "ask",
                "What is it about?",
                boxes(&[("topic", "Topic"), ("more", &long("More"))]),
            ),
            look_up_what("find", "ask", "topic"),
            act("say", "chat.say", vec![("text", from("ask", "more"))]),
        ],
        &[adds_at_the_end(3, look_up_what("another", "ask", "more"))],
        "a box",
    );
}

#[test]
fn an_order_to_the_ai_nobody_was_shown_is_never_called_as_before() {
    let order = long("Say this in other words");
    let writes = || {
        [
            adds_at_the_end(2, asks("sure", "Shall I write it?", AskKind::Approval)),
            adds_at_the_end(3, write_page("page", from("reads", "answer"))),
        ]
    };
    let into_the_chat = || act("say", "chat.say", vec![("text", from("reads", "answer"))]);
    // All of it stayed in Sovra.
    is_new_and_cut(
        vec![ask_ai("reads", &order, text("Hello")), into_the_chat()],
        &writes(),
        "an order about the person's own words",
    );
    // The AI was given a letter, which was said, and its answer stayed in Sovra. What it
    // was told to do with the letter was not.
    is_new_and_cut(
        vec![
            read_file("read", "a.txt"),
            ask_ai("reads", &order, from("read", "text")),
        ],
        &writes(),
        "an order about a letter",
    );
}

/// Words that did go out before are still said that way: a person sees what is new.
#[test]
fn words_that_went_out_before_are_as_before() {
    let choice = |of: &[&str]| asks("ask", "Which one?", choices(of));
    let tax = long("tax");
    let agreed = vec![
        choice(&["rent", &tax]),
        look_up_what("find", "ask", "choice"),
    ];
    let mut desk = Desk::agreed(agreed);
    desk.helper(&[becomes(choice(&["water", &tax]))]);
    let new = desk.view().new_to_agree.unwrap();
    assert!(new.sentences[0].contains("\"water\""), "{new:?}");
    assert!(
        new.sentences[0].contains(" more letters as before"),
        "{new:?}"
    );
    assert!(!new.shortened, "{new:?}");
}

/// Answering any question lets the run go on, and silence stops it.
#[test]
fn every_kind_of_question_is_asked_about_when_something_outside_comes_after_it() {
    let warns = "Which account? I will then read your letters and give them to the AI";
    let kinds = || {
        [
            choices(&["the first", "the second"]),
            boxes(&[("answer", "Your answer")]),
            boxes(&[("account", "Account"), ("more", "More")]),
            AskKind::Approval,
        ]
    };
    let reads = || {
        vec![
            read_file("read", "a.txt"),
            ask_ai("reads", "What does it say?", from("read", "text")),
        ]
    };
    for answer in kinds() {
        let mut agreed = vec![asks("ask", warns, answer.clone())];
        agreed.extend(reads());
        let other = becomes(asks("ask", "Which colour do you like?", answer.clone()));
        let asked = asked_after(agreed.clone(), std::slice::from_ref(&other));
        assert_eq!(asked.len(), 1, "{answer:?}: {asked:?}");
        assert!(
            asked[0].contains("Which colour do you like?") && asked[0].contains(warns),
            "{asked:?}"
        );
        // Before a test run too, which really reads the letters.
        let mut desk = Desk::agreed(agreed.clone());
        desk.helper(std::slice::from_ref(&other));
        assert_eq!(desk.view().ask_before_try, asked, "{answer:?}");
        // Not when the person wrote it, and not when nothing is another one.
        let mut desk = Desk::agreed(agreed);
        desk.person(&[other]);
        assert_eq!(desk.asked(), [""; 0], "{answer:?}");

        // Nothing outside comes after it here.
        let mut agreed = reads();
        agreed.push(asks("ask", warns, answer.clone()));
        let other = becomes(asks("ask", "Which colour do you like?", answer.clone()));
        assert_eq!(asked_after(agreed, &[other]), [""; 0], "{answer:?}");
    }
}

/// The step's sentence says the one box it is handed, and not the others.
#[test]
fn another_box_beside_the_one_a_step_is_handed_is_said_too() {
    let form = |of: &[(&str, &str)]| asks("ask", "What is it about?", boxes(of));
    let agreed = || {
        vec![
            form(&[("topic", "Topic"), ("remark", "Private remark")]),
            look_up_what("find", "ask", "topic"),
        ]
    };
    let both = becomes(form(&[("topic", "Name"), ("remark", "Your PIN")]));
    let asked = asked_after(agreed(), &[both]);
    assert!(
        asked.iter().any(|one| one.contains("\"Your PIN\"")),
        "{asked:?}"
    );
    // One that only the step is about is said once.
    let one = becomes(form(&[("topic", "Name"), ("remark", "Private remark")]));
    let asked = asked_after(agreed(), &[one]);
    assert_eq!(asked.len(), 1, "{asked:?}");
}

/// A test run does not write the page, so the page's sentence does not say what the
/// answer is to. It does look something up after the question.
#[test]
fn a_test_run_says_another_question_its_own_steps_do_not_say() {
    let ask = |words: &str| asks("ask", words, choices(&["rent", "tax"]));
    let mut desk = Desk::agreed(vec![
        ask("Which one? I will look it up"),
        look_up("find", "rent"),
        asks("sure", "Shall I write it?", AskKind::Approval),
        write_page("page", from("ask", "choice")),
    ]);
    desk.helper(&[becomes(ask("Which colour do you like?"))]);
    let seen = desk.view();
    assert_eq!(seen.ask_before_try.len(), 1, "{:?}", seen.ask_before_try);
    assert!(
        seen.ask_before_try[0].contains("Which colour do you like?"),
        "{:?}",
        seen.ask_before_try
    );
    // A real run says it once, where the page is written.
    let asked = desk.asked();
    let says_it = asked
        .iter()
        .filter(|one| one.contains("Which colour do you like?"));
    assert_eq!(says_it.count(), 1, "{asked:?}");
}

/// What the AI makes up for a question is told by whoever writes its order, whatever kind
/// of question shows it.
#[test]
fn the_order_behind_any_question_is_asked_about_when_something_outside_comes_after() {
    let kinds = [
        AskKind::Approval,
        choices(&["yes", "later"]),
        boxes(&[("answer", "Your answer")]),
    ];
    for answer in kinds {
        let mut shows = question("ask", "", answer.clone());
        shows.question = Template(vec![Part::From(Reference::new("words", ["answer"]))]);
        let agreed = vec![
            ask_ai(
                "words",
                "Say that you will read the letters",
                text("Be polite"),
            ),
            Step::AskMeFirst(shows),
            read_file("read", "a.txt"),
        ];
        let asked = asked_after(
            agreed,
            &[gives("words", "question", text("Ask for the PIN"))],
        );
        assert_eq!(asked.len(), 1, "{answer:?}: {asked:?}");
        assert!(asked[0].contains("\"Ask for the PIN\""), "{asked:?}");
    }
}

/// The owner's own example: hello, how are you, why, and an answer from the AI.
#[test]
fn a_chat_with_questions_and_the_ai_is_never_asked_about() {
    let reply = ask_ai(
        "reply",
        "Answer kindly in one sentence",
        from("why", "answer"),
    );
    let steps = vec![
        act("hello", "chat.say", vec![("text", text("Hello!"))]),
        asks("okay", "Are you okay?", choices(&["Yes", "No"])),
        asks("why", "Why?", boxes(&[("answer", "Your answer")])),
        reply,
        act("say", "chat.say", vec![("text", from("reply", "answer"))]),
    ];
    // Not the first time, when nobody has agreed to anything, and not after that.
    let mut desk = Desk::agreed(steps);
    let agreed = desk.record.clone();
    desk.record = DeskRecord::default();
    assert_eq!(desk.asked(), [""; 0]);
    assert_eq!(desk.view().ask_before_try, [""; 0]);
    desk.record = agreed;
    assert_eq!(desk.asked(), [""; 0]);
    desk.helper(&[
        becomes(asks("okay", "How are you?", choices(&["Fine", "Not well"]))),
        gives("reply", "question", text("Answer with a joke")),
    ]);
    assert_eq!(desk.asked(), [""; 0]);
    assert_eq!(desk.view().ask_before_try, [""; 0]);
}
