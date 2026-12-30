//! What a person is not to be asked about: a question that leads to nothing outside Sovra
//! from where it stands, and one that is the same to whoever reads it. And what they are
//! asked is a sentence with a difference in it.

use super::*;

fn branch(name: &str, on: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from(name),
        left: Reference::new(on, ["approved"]),
        test: Comparison::Equals {
            value: Input::Value(Value::YesNo(true)),
        },
        then,
        otherwise,
    })
}

fn sure() -> Step {
    asks("sure", "Shall I look?", AskKind::Approval)
}

fn stops() -> Step {
    Step::Stop(StopStep {
        id: StepId::from("stop"),
        message: Template::plain("That is all"),
    })
}

fn colour(words: &str) -> Step {
    asks("colour", words, choices(&["red", "blue"]))
}

fn tells() -> Step {
    act("tell", "chat.say", vec![("text", text("Hello"))])
}

/// Steps in the two ways of an **If**, and after it.
type Ways = (Vec<Step>, Vec<Step>, Vec<Step>);

fn in_ways((then, otherwise, after): Ways) -> Vec<Step> {
    let mut steps = vec![sure(), branch("if", "sure", then, otherwise)];
    steps.extend(after);
    steps
}

#[test]
fn a_question_counts_by_what_can_still_be_reached_from_it() {
    let looks = || look_up("find", "rent");
    let ask = || colour("Which one? I will look it up");
    let quiet: [(&str, Ways); 5] = [
        (
            "the look-up is in the other way, further down",
            (vec![ask()], vec![looks()], vec![]),
        ),
        (
            "the same the other way round",
            (vec![looks()], vec![ask()], vec![]),
        ),
        (
            "its own way ends",
            (vec![ask(), stops()], vec![], vec![looks()]),
        ),
        (
            "its own way ends however it goes on",
            (
                vec![
                    ask(),
                    asks("more", "Is that all?", AskKind::Approval),
                    branch("inner", "more", vec![], vec![]),
                    stops(),
                ],
                vec![],
                vec![looks()],
            ),
        ),
        (
            "what comes after a stop is never done",
            (vec![], vec![], vec![ask(), stops(), looks()]),
        ),
    ];
    let other = becomes(colour("Which colour do you like?"));
    for (case, ways) in quiet {
        let mut desk = Desk::agreed(in_ways(ways));
        desk.helper(std::slice::from_ref(&other));
        assert_eq!(desk.asked(), [""; 0], "{case}");
        assert_eq!(desk.view().ask_before_try, [""; 0], "{case}");
    }
    let heard: [(&str, Ways); 5] = [
        (
            "later in the same way",
            (vec![ask(), looks()], vec![], vec![]),
        ),
        ("after the If", (vec![ask()], vec![], vec![looks()])),
        (
            "after the If, whose other way ends",
            (vec![ask()], vec![stops()], vec![looks()]),
        ),
        (
            "in one way of an If that comes later",
            (
                vec![
                    ask(),
                    asks("more", "Is that all?", AskKind::Approval),
                    branch("inner", "more", vec![stops()], vec![looks()]),
                ],
                vec![],
                vec![],
            ),
        ),
        (
            "past an If of which only one way ends",
            (
                vec![
                    ask(),
                    asks("more", "Is that all?", AskKind::Approval),
                    branch("inner", "more", vec![stops()], vec![]),
                ],
                vec![],
                vec![looks()],
            ),
        ),
    ];
    for (case, ways) in heard {
        let asked = asked_after(in_ways(ways), std::slice::from_ref(&other));
        assert_eq!(asked.len(), 1, "{case}: {asked:?}");
        assert!(asked[0].contains("Which colour do you like?"), "{case}");
    }
}

/// What the AI makes up for a question, and what an **If** goes by, count the same way.
#[test]
fn what_leads_to_a_question_or_an_if_counts_by_what_can_be_reached_from_there() {
    let words = |order: &str| ask_ai("words", order, text("Be polite"));
    let shows = || {
        let mut ask = question("colour", "", choices(&["red", "blue"]));
        ask.question = Template(vec![Part::From(Reference::new("words", ["answer"]))]);
        Step::AskMeFirst(ask)
    };
    let told = [gives("words", "question", text("Ask for the PIN"))];
    let looks = || look_up("find", "rent");
    let apart = in_ways((vec![words("Ask it"), shows()], vec![looks()], vec![]));
    assert_eq!(asked_after(apart, &told), [""; 0]);
    let before = in_ways((vec![words("Ask it"), shows()], vec![], vec![looks()]));
    assert_eq!(asked_after(before, &told).len(), 1);

    let goes_by = |on: &str| {
        let mut inner = branch("inner", on, vec![tells()], vec![]);
        if let Step::If(inner) = &mut inner {
            inner.left = Reference::new(on, ["approved"]);
        }
        inner
    };
    let more = || asks("more", "Is that all?", AskKind::Approval);
    let in_the_if = |step: Step, otherwise: Vec<Step>, after: Vec<Step>| {
        in_ways((vec![more(), step], otherwise, after))
    };
    let other = [becomes(goes_by("sure"))];
    let apart = in_the_if(goes_by("more"), vec![looks()], vec![]);
    assert_eq!(asked_after(apart, &other), [""; 0]);
    let before = in_the_if(goes_by("more"), vec![], vec![looks()]);
    assert_eq!(asked_after(before, &other).len(), 1);
}

/// What kept a step from being reached still counts by where it stood.
#[test]
fn a_stop_that_is_taken_out_is_said_all_the_same() {
    let agreed = in_ways((
        vec![tells(), stops()],
        vec![],
        vec![look_up("find", "rent")],
    ));
    let out = Edit::RemoveStep {
        step: StepId::from("stop"),
    };
    assert_eq!(
        asked_after(agreed, &[out]),
        ["Carry on where it stopped before."]
    );
}

fn number(name: &str, label: &str) -> FormField {
    FormField {
        kind: FieldKind::Number,
        ..some_text(name, label)
    }
}

fn some_text(name: &str, label: &str) -> FormField {
    FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind: FieldKind::Text,
    }
}

fn how_much(fields: Vec<FormField>) -> Step {
    asks("ask", "How much?", AskKind::Form { fields })
}

#[test]
fn a_box_with_another_name_nobody_sees_is_the_same_box() {
    // Nobody is handed the answer.
    let agreed = vec![
        how_much(vec![some_text("answer", "Your answer")]),
        look_up("find", "rent"),
    ];
    let renamed = becomes(how_much(vec![some_text("amount", "Your answer")]));
    assert_eq!(asked_after(agreed, &[renamed]), [""; 0]);

    // The step after it is handed the very same answer.
    let form = |first: &str, second: &str| {
        how_much(vec![some_text(first, "Rent"), some_text(second, "Tax")])
    };
    let agreed = || vec![form("a", "b"), look_up_what("find", "ask", "a")];
    let now = |field: &str| gives("find", "query", from("ask", field));
    assert_eq!(
        asked_after(agreed(), &[becomes(form("rent", "tax")), now("rent")]),
        [""; 0]
    );
    // And here the answer in the other box.
    let traded = [becomes(form("rent", "tax")), now("tax")];
    let asked = asked_after(agreed(), &traded);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("the box \"Tax\""), "{asked:?}");
    let asked = asked_after(agreed(), &[becomes(form("b", "a"))]);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("the box \"Tax\""), "{asked:?}");
}

#[test]
fn a_box_that_takes_something_else_says_so() {
    let agreed = |of: Vec<FormField>| vec![how_much(of), look_up("find", "rent")];
    let answer = |field: fn(&str, &str) -> FormField| vec![field("answer", "Your answer")];
    assert_eq!(
        asked_after(
            agreed(answer(some_text)),
            &[becomes(how_much(answer(number)))]
        ),
        ["Ask you \"How much?\" (a number), instead of \"How much?\" (any text)."]
    );
    let two = |second: FormField| vec![some_text("what", "What"), second];
    let was = agreed(two(some_text("amount", "Amount")));
    let now = becomes(how_much(two(number("amount", "Amount"))));
    assert_eq!(
        asked_after(was, &[now]),
        [
            "Ask you \"How much?\" (the boxes \"What\" and \"Amount\" for a number), instead of \
             \"How much?\" (the boxes \"What\" and \"Amount\" for any text)."
        ]
    );
}

#[test]
fn a_question_that_shows_another_step_says_so_and_one_with_another_name_does_not() {
    let shows = |step: &str| {
        let mut ask = question("ask", "", AskKind::Approval);
        ask.question = Template(vec![
            Part::Text("Is this right? ".to_owned()),
            Part::From(Reference::new(step, ["answer"])),
        ]);
        Step::AskMeFirst(ask)
    };
    let ai = |name: &str, order: &str| ask_ai(name, order, text("Be polite"));
    let agreed = || {
        vec![
            ai("one", "Say hello"),
            ai("two", "Say goodbye"),
            shows("one"),
            tells(),
            look_up("find", "rent"),
        ]
    };
    let asked = asked_after(agreed(), &[becomes(shows("two"))]);
    let said = asked.join(" ");
    assert!(
        said.contains("showing what another step gave than before"),
        "{asked:?}"
    );
    // The very same step under another name.
    let renamed = [
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 2),
            step: ai("three", "Say hello"),
        },
        becomes(shows("three")),
        Edit::RemoveStep {
            step: StepId::from("one"),
        },
    ];
    assert_eq!(asked_after(agreed(), &renamed), [""; 0]);
}

#[test]
fn the_order_of_choices_and_boxes_is_no_other_question() {
    let one = |of: &[&str]| asks("ask", "Which one?", choices(of));
    let looks: [fn() -> Step; 2] = [
        || look_up("find", "rent"),
        || look_up_what("find", "ask", "choice"),
    ];
    for looks in looks {
        let agreed = vec![one(&["rent", "tax", "water"]), looks()];
        let turned = becomes(one(&["water", "rent", "tax"]));
        assert_eq!(asked_after(agreed, &[turned]), [""; 0]);
    }
    let form = |of: &[(&str, &str)]| asks("ask", "What is it about?", boxes(of));
    let agreed = || {
        vec![
            form(&[("topic", "Topic"), ("more", "More")]),
            look_up_what("find", "ask", "topic"),
        ]
    };
    let turned = becomes(form(&[("more", "More"), ("topic", "Topic")]));
    assert_eq!(asked_after(agreed(), &[turned]), [""; 0]);

    // Of two boxes that look the same a person tells the one from the other by where it
    // stands, so here another answer goes out.
    let twins = |first: &str, second: &str| form(&[(first, "Amount"), (second, "Amount")]);
    let agreed = vec![twins("a", "b"), look_up_what("find", "ask", "a")];
    let asked = asked_after(agreed, &[becomes(twins("b", "a"))]);
    assert_ne!(asked, Vec::<String>::new());
}

/// Only what is new counts as cut, so a phone may say yes to a small change in a long
/// question.
#[test]
fn a_small_change_in_a_long_question_can_be_agreed_to_on_a_phone() {
    let long = |amount: &str| {
        let words = "and so on ".repeat(60);
        format!("Shall I look it up? {words}The most is {amount}.")
    };
    let ask = |amount: &str| asks("ask", &long(amount), AskKind::Approval);
    let mut desk = Desk::agreed(vec![ask("300"), tells(), look_up("find", "rent")]);
    desk.helper(&[becomes(ask("900"))]);
    let new = desk.view().new_to_agree.expect("another question");
    let [asked] = new.sentences.as_slice() else {
        panic!("one sentence: {new:?}");
    };
    // Both halves have what is not the same in them.
    assert!(asked.contains("The most is 900."), "{asked}");
    assert!(asked.contains("The most is 300."), "{asked}");
    assert_eq!(asked.matches("as before").count(), 1, "{asked}");
    assert!(!new.shortened, "{asked}");
    let page = desk.on_a_phone();
    assert_eq!(page["run"]["can"], true, "{}", page["run"]);

    // Where more is new than is said, a phone is still refused.
    let hides = format!("{} {}{SECRET}", long("300"), "or more ".repeat(80));
    desk.helper(&[becomes(asks("ask", &hides, AskKind::Approval))]);
    let new = desk.view().new_to_agree.expect("another question");
    assert!(new.shortened, "{new:?}");
    let page = desk.on_a_phone();
    assert_eq!(page["run"]["reason"], TOO_LONG_FOR_A_PHONE);
}
