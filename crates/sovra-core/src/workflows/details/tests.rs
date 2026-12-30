use super::*;
use crate::workflows::builtin::builtin_actions;
use crate::workflows::check::{FindingKind, check};
use crate::workflows::definition::{AskKind, Comparison, IfStep, Reference, Step};
use crate::workflows::testing::{approval, one_step};

/// A workflow whose first step, `ask`, asks for `details`.
fn asking_for(details: Vec<FormField>) -> Definition {
    let mut definition = one_step("notify.show");
    let Step::AskMeFirst(mut question) = approval("ask") else {
        panic!("an approval is a question");
    };
    question.answer = AskKind::Form { fields: details };
    definition.steps.insert(0, Step::AskMeFirst(question));
    definition
}

fn field(name: &str, label: &str) -> FormField {
    FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind: FieldKind::Text,
    }
}

/// The name of the one detail of a question once a person wrote `words`.
fn named(details: &[FormField], at: usize, words: &str) -> String {
    let definition = asking_for(details.to_vec());
    let mut now = details.to_vec();
    definition.word_detail(&StepId::from("ask"), &mut now, at, words);
    assert_eq!(now[at].label, words, "the words are the person's own");
    now.swap_remove(at).name
}

#[test]
fn the_first_words_of_a_detail_name_it_and_later_ones_do_not() {
    let new = FormField::one_more(&[]);
    assert_eq!(new, field("detail_1", "Detail 1"));
    for (words, name) in [
        ("Who has them", "who_has_them"),
        ("How much was it?", "how_much_was_it"),
        ("  2nd   try -- really  ", "2nd_try_really"),
        ("Größe", "gr_e"),
        ("a_b", "a_b"),
        // The longest a name may be, cut at whole letters.
        (
            "The name of the person who sent the invoice last month",
            "the_name_of_the_person_who_sent_the_invo",
        ),
        // None of the letters a name can have: it keeps the one it was made
        // with, which nobody sees.
        ("请写下金额", "detail_1"),
        ("Кто их взял?", "detail_1"),
        ("من لديها؟", "detail_1"),
        ("🙂", "detail_1"),
        ("_", "detail_1"),
        ("", "detail_1"),
    ] {
        assert_eq!(
            named(std::slice::from_ref(&new), 0, words),
            name,
            "{words:?}"
        );
    }
    // Words that were changed once more name nothing again.
    assert_eq!(
        named(&[field("who_has_them", "Who has them")], 0, "Whose"),
        "who_has_them"
    );
    assert_eq!(
        named(&[field("detail_1", "金额")], 0, "How much"),
        "detail_1"
    );
    // Nor do those of a detail Sovra's helper made.
    assert_eq!(
        named(&[field("amount", "Detail 1")], 0, "How much"),
        "amount"
    );
}

#[test]
fn every_detail_of_a_question_has_a_name_of_its_own() {
    let who = |name: &str| field(name, "Who");
    let new = field("detail_2", "Detail 2");
    assert_eq!(named(&[who("who"), new.clone()], 1, "Who"), "who_2");
    let two = [who("who"), who("who_2"), field("detail_3", "Detail 3")];
    assert_eq!(named(&two, 2, "Who?"), "who_3");
    // The name every answer carries is not a detail's.
    assert_eq!(
        named(std::slice::from_ref(&new), 0, "Answered"),
        "answered_2"
    );
    // A long one is cut to make room for its number.
    let long = "a".repeat(60);
    let full = field(&"a".repeat(40), "Long");
    assert_eq!(
        named(&[full, new], 1, &long),
        format!("{}_2", "a".repeat(38))
    );
    // A new one never takes a name that is there.
    let left = [field("detail_2", "Detail 2")];
    assert_eq!(FormField::one_more(&left), field("detail_3", "Detail 3"));
    // Whatever is typed, the checker takes the name.
    for words in ["Who", "--", "Answered", &long, "金额", "x y", "7"] {
        let mut details = vec![field("who", "Who"), field("detail_2", "Detail 2")];
        asking_for(details.clone()).word_detail(&StepId::from("ask"), &mut details, 1, words);
        let report = check(&asking_for(details.clone()), &builtin_actions());
        let wrong: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.kind == FindingKind::Question)
            .collect();
        assert!(wrong.is_empty(), "{words:?} gave {details:?}: {wrong:?}");
    }
}

#[test]
fn a_detail_a_step_uses_keeps_its_name() {
    let details = vec![FormField::one_more(&[])];
    let mut definition = asking_for(details.clone());
    definition.steps.insert(
        1,
        Step::If(IfStep {
            id: StepId::from("check"),
            left: Reference::new("ask", ["detail_1"]),
            test: Comparison::IsEmpty,
            then: Vec::new(),
            otherwise: Vec::new(),
        }),
    );
    let mut now = details;
    definition.word_detail(&StepId::from("ask"), &mut now, 0, "How much was it?");
    assert_eq!(now, [field("detail_1", "How much was it?")]);
}

#[test]
fn a_name_no_workflow_may_have_is_made_again() {
    // As a file can hold them: nobody is shown a box for a name.
    assert_eq!(
        named(&[field("How Much", "How much")], 0, "How much?"),
        "how_much"
    );
    assert_eq!(named(&[field("Сумма", "Сумма")], 0, "Сумма?"), "detail_2");
    let twice = [field("who", "Who"), field("who", "Whose")];
    assert_eq!(named(&twice, 1, "Whose is it"), "whose_is_it");
    // A box that is not there changes nothing.
    let definition = asking_for(Vec::new());
    let mut none: Vec<FormField> = Vec::new();
    definition.word_detail(&StepId::from("ask"), &mut none, 3, "Who");
    assert_eq!(none, []);
}
