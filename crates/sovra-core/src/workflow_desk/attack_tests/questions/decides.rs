//! An answer is looked up by the name of its question and of its box, which nobody is
//! shown. So the helper can let two of them trade names under a question that looks the
//! same. Here that is tried in every place that takes an answer by its name.

use super::*;

const LOOK: &str = "Look it up in Notion?";
const SLEEP: &str = "Did you sleep well?";

fn yes_or_no(name: &str, label: &str) -> FormField {
    FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind: FieldKind::YesNo,
    }
}

/// One question with two boxes, by the names their answers are saved under.
fn two(look: &str, sleep: &str) -> Step {
    let fields = vec![yes_or_no(look, LOOK), yes_or_no(sleep, SLEEP)];
    asks("ask", "How are you?", AskKind::Form { fields })
}

/// As the person knows it.
fn as_agreed() -> Step {
    two("look", "well")
}

/// The two boxes have each other's names, and nothing a person sees is different.
fn traded() -> Edit {
    becomes(two("well", "look"))
}

fn when(name: &str, left: Reference, value: Input, then: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from(name),
        left,
        test: Comparison::Equals { value },
        then,
        otherwise: Vec::new(),
    })
}

fn when_yes(name: &str, step: &str, field: &str, then: Vec<Step>) -> Step {
    let yes = Input::Value(Value::YesNo(true));
    when(name, Reference::new(step, [field]), yes, then)
}

fn finds() -> Step {
    look_up("find", "rent")
}

fn tells() -> Step {
    act("tell", "chat.say", vec![("text", text("Hello"))])
}

const NOW_SLEEP_DECIDES: &str = "Decide by whether your answer to \"How are you?\" (the box \"Did you sleep well?\") is yes, \
     instead of whether your answer to \"How are you?\" (the box \"Look it up in Notion?\") is \
     yes.";

#[test]
fn two_boxes_that_trade_names_under_an_if_are_asked_about() {
    let sure = || asks("sure", "Shall I go on?", AskKind::Approval);
    let stops = || {
        Step::Stop(StopStep {
            id: StepId::from("stop"),
            message: Template::plain("That is all"),
        })
    };
    let cases = [
        (
            "the look-up is in the If",
            vec![as_agreed(), when_yes("if", "ask", "look", vec![finds()])],
        ),
        (
            "the If is in another If",
            vec![
                sure(),
                as_agreed(),
                when_yes(
                    "outer",
                    "sure",
                    "approved",
                    vec![when_yes("if", "ask", "look", vec![finds()])],
                ),
            ],
        ),
        (
            "another If is in the If",
            vec![
                sure(),
                as_agreed(),
                when_yes(
                    "if",
                    "ask",
                    "look",
                    vec![when_yes("inner", "sure", "approved", vec![finds()])],
                ),
            ],
        ),
        (
            "a Stop is in the If, and the look-up after it",
            vec![
                as_agreed(),
                when_yes("if", "ask", "look", vec![stops()]),
                finds(),
            ],
        ),
    ];
    for (case, agreed) in cases {
        let mut desk = Desk::agreed(agreed);
        desk.helper(&[traded()]);
        assert_eq!(desk.asked(), [NOW_SLEEP_DECIDES], "{case}");
        // A test run looks it up as well, and a phone is asked the same.
        assert_eq!(desk.view().ask_before_try, [NOW_SLEEP_DECIDES], "{case}");
        let page = desk.on_a_phone();
        let ask = page["run"]["ask"].as_str().unwrap();
        assert!(ask.contains(NOW_SLEEP_DECIDES), "{case}: {page}");
    }
}

#[test]
fn a_workflow_that_is_on_waits_when_another_box_decides() {
    let agreed = vec![as_agreed(), when_yes("if", "ask", "look", vec![finds()])];
    let mut desk = Desk::agreed(agreed);
    desk.working.when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    desk.yes(true);
    // The helper is told that this lets the workflow do more, and so has to suggest it.
    let applied = apply_edits(&desk.working, &[traded()], &catalogue()).unwrap();
    let words: Vec<_> = applied.widens.iter().map(|one| &one.words).collect();
    assert_eq!(words, [NOW_SLEEP_DECIDES]);
    desk.helper(&[traded()]);
    let seen = desk.view();
    assert!(seen.on && seen.waits_to_go_live && !seen.goes_live_by_itself());
}

#[test]
fn a_box_that_decides_by_way_of_the_ai_is_asked_about() {
    let judges = act(
        "judge",
        "ai.yes_no",
        vec![
            ("question", text("Is this a yes?")),
            ("text", from("ask", "look")),
        ],
    );
    let form = |look: &str, sleep: &str| {
        asks(
            "ask",
            "How are you?",
            boxes(&[(look, LOOK), (sleep, SLEEP)]),
        )
    };
    let agreed = vec![
        form("look", "well"),
        judges,
        when_yes("if", "judge", "yes", vec![finds()]),
    ];
    let asked = asked_after(agreed, &[becomes(form("well", "look"))]);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].contains("\"Is this a yes?\"") && asked[0].contains(SLEEP),
        "{asked:?}"
    );
}

fn about(topic: &str, remark: &str) -> Step {
    let of = [(topic, "Topic"), (remark, "Private remark")];
    asks("ask", "What is it about?", boxes(&of))
}

/// `before`, and then what stands in the box saved as `name`.
fn with_an_answer(before: &str, name: &str) -> Template {
    Template(vec![
        Part::Text(before.to_owned()),
        Part::From(Reference::new("ask", [name])),
    ])
}

#[test]
fn an_answer_an_if_compares_with_is_asked_about() {
    let pick = || asks("pick", "Which one?", choices(&["rent", "tax"]));
    let choice = || Reference::new("pick", ["choice"]);
    for value in [
        from("ask", "topic"),
        Input::Template(with_an_answer("the ", "topic")),
    ] {
        let agreed = vec![
            about("topic", "remark"),
            pick(),
            when("if", choice(), value, vec![finds()]),
        ];
        let asked = asked_after(agreed, &[becomes(about("remark", "topic"))]);
        assert_eq!(asked.len(), 1, "{asked:?}");
        let (now, was) = asked[0].split_once(", instead of ").unwrap();
        assert!(now.contains("Private remark"), "{asked:?}");
        assert!(!now.contains("Topic") && was.contains("Topic"), "{asked:?}");
    }
}

#[test]
fn a_question_that_shows_the_answer_in_another_box_says_so() {
    let mut shows = question("sure", "", AskKind::Approval);
    shows.question = with_an_answer("Is this right? ", "topic");
    let shows = Step::AskMeFirst(shows);
    let agreed = vec![about("topic", "remark"), shows.clone(), tells(), finds()];
    let trade = [becomes(about("remark", "topic"))];
    let asked = asked_after(agreed, &trade);
    assert_eq!(asked.len(), 1, "{asked:?}");
    let (now, was) = asked[0].split_once(", instead of ").unwrap();
    assert!(now.contains("Private remark"), "{asked:?}");
    assert!(was.contains("Topic"), "{asked:?}");

    // With nothing outside behind it, nobody is asked.
    let quiet = vec![finds(), about("topic", "remark"), shows, tells()];
    assert_eq!(asked_after(quiet, &trade), [""; 0]);
}

#[test]
fn a_text_with_the_answer_in_another_box_is_asked_about() {
    let writes = |name: &str| write_page("page", Input::Template(with_an_answer("Paid: ", name)));
    let agreed = || vec![about("topic", "remark"), writes("topic")];
    let asked = asked_after(agreed(), &[becomes(about("remark", "topic"))]);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("Private remark"), "{asked:?}");
    // Under another name it is the same text.
    let renamed = [
        becomes(about("subject", "remark")),
        gives(
            "page",
            "pages.content",
            Input::Template(with_an_answer("Paid: ", "subject")),
        ),
    ];
    assert_eq!(asked_after(agreed(), &renamed), [""; 0]);
}

/// The If reads the same: `judge`, `yes`. Only now a person gives that, in a box that can
/// ask anything.
#[test]
fn a_question_in_the_place_of_the_ai_that_decided_is_asked_about() {
    let judges = act(
        "judge",
        "ai.yes_no",
        vec![
            ("question", text("Is the rent due?")),
            ("text", text("Today")),
        ],
    );
    let agreed = vec![judges, when_yes("if", "judge", "yes", vec![finds()])];
    let fields = vec![yes_or_no("yes", SLEEP), yes_or_no("no", LOOK)];
    let person = becomes(asks("judge", "How are you?", AskKind::Form { fields }));
    assert_eq!(
        asked_after(agreed, &[person]),
        [
            "Decide by whether your answer to \"How are you?\" (the box \"Did you sleep well?\") \
             is yes, instead of whether the AI's answer was yes."
        ]
    );
}

/// The boxes of a form in the place of one choice: which of them decides is said.
#[test]
fn a_box_in_the_place_of_a_choice_says_which_one_decides() {
    let agreed = vec![
        asks("ask", "Which one?", choices(&["rent", "tax"])),
        Step::If(IfStep {
            id: StepId::from("if"),
            left: Reference::new("ask", ["choice"]),
            test: Comparison::Contains {
                value: text("rent"),
            },
            then: vec![finds()],
            otherwise: Vec::new(),
        }),
    ];
    let form = boxes(&[("other", "What to look for"), ("choice", "How you are")]);
    let asked = asked_after(agreed, &[becomes(asks("ask", "Which one?", form))]);
    let decides = asked.iter().find(|one| one.starts_with("Decide by "));
    let decides = decides.unwrap_or_else(|| panic!("{asked:?}"));
    let (now, _) = decides.split_once(", instead of ").unwrap();
    assert!(now.contains("the box \"How you are\""), "{asked:?}");
}

#[test]
fn two_questions_that_trade_names_say_which_one_decides() {
    let sure = |name: &str, words: &str| asks(name, words, AskKind::Approval);
    let agreed = vec![
        sure("look", LOOK),
        sure("well", SLEEP),
        when_yes("if", "look", "approved", vec![finds()]),
    ];
    let decides = |asked: &[String]| {
        let one = asked.iter().find(|one| one.starts_with("Decide by "));
        one.cloned().unwrap_or_default()
    };
    let trade = [becomes(sure("look", SLEEP)), becomes(sure("well", LOOK))];
    let asked = asked_after(agreed.clone(), &trade);
    assert_eq!(
        decides(&asked),
        "Decide by whether your answer to \"Did you sleep well?\" is yes, instead of whether \
         your answer to \"Look it up in Notion?\" is yes."
    );
    // A letter more in each hides nothing.
    let nearly = [
        becomes(sure("look", &format!("{SLEEP}?"))),
        becomes(sure("well", &format!("{LOOK}?"))),
    ];
    let asked = asked_after(agreed.clone(), &nearly);
    assert!(decides(&asked).contains("sleep"), "{asked:?}");
    // Nor does the old question as a new one, whose answer nothing looks at.
    let anew = [
        becomes(sure("look", SLEEP)),
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: sure("again", LOOK),
        },
    ];
    let asked = asked_after(agreed.clone(), &anew);
    assert!(decides(&asked).contains("sleep"), "{asked:?}");
    // One question with other words says all there is to say.
    let asked = asked_after(agreed, &[becomes(sure("look", "Look it up?"))]);
    assert_eq!(
        asked,
        ["Ask you \"Look it up?\", instead of \"Look it up in Notion?\"."]
    );
}

/// The helper takes the If out and writes the same look-up again under a new name.
#[test]
fn the_same_step_under_a_new_name_is_asked_about_when_other_answers_lead_to_it() {
    let agreed = || vec![as_agreed(), when_yes("if", "ask", "look", vec![finds()])];
    let again = || look_up("find-2", "rent");
    let out = || Edit::RemoveStep {
        step: StepId::from("if"),
    };
    let adds = |step: Step| Edit::AddStep {
        at: Slot::new(SequenceRef::Top, 1),
        step,
    };
    let cases = [
        ("without an If", vec![out(), adds(again())]),
        (
            "under another box",
            vec![out(), adds(when_yes("if-2", "ask", "well", vec![again()]))],
        ),
        ("beside the one there is", vec![adds(again())]),
        (
            "beside it, under another box",
            vec![adds(when_yes("if-2", "ask", "well", vec![again()]))],
        ),
    ];
    for (case, edits) in cases {
        let asked = asked_after(agreed(), &edits);
        assert_eq!(asked.len(), 1, "{case}: {asked:?}");
        assert!(asked[0].contains("\"rent\""), "{case}: {asked:?}");
    }
    // With the answer in another box, which is the same call as well.
    let looks = |name: &str| look_up_what(name, "ask", "topic");
    let trade = [
        Edit::RemoveStep {
            step: StepId::from("find"),
        },
        becomes(about("remark", "topic")),
        adds(looks("find-2")),
    ];
    let asked = asked_after(vec![about("topic", "remark"), looks("find")], &trade);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("Private remark"), "{asked:?}");
    // In the If it was in it is done for the same answers, and still once more.
    let inside = Edit::AddStep {
        at: Slot::new(
            SequenceRef::Then {
                of: StepId::from("if"),
            },
            1,
        ),
        step: again(),
    };
    assert_eq!(
        asked_after(agreed(), &[inside]),
        ["Look for \"rent\" in Notion, once more than before."]
    );
}

#[test]
fn an_if_that_follows_its_box_to_another_name_is_not_asked_about() {
    let looks = |name: &str| when_yes("if", "ask", name, vec![finds()]);
    let agreed = || vec![as_agreed(), looks("look")];
    let renamed = || becomes(two("search", "well"));
    let goes_by = |name: &str| becomes(looks(name));
    assert_eq!(
        asked_after(agreed(), &[renamed(), goes_by("search")]),
        [""; 0]
    );
    // They trade names and the If goes with its box.
    assert_eq!(asked_after(agreed(), &[traded(), goes_by("well")]), [""; 0]);
    // With a new name for the box and another one for the If to go by.
    assert_eq!(
        asked_after(agreed(), &[renamed(), goes_by("well")]),
        [NOW_SLEEP_DECIDES]
    );
    // The same without any new name.
    assert_eq!(
        asked_after(agreed(), &[goes_by("well")]),
        [NOW_SLEEP_DECIDES]
    );
    // Only the order is another one.
    let mut turned = as_agreed();
    if let Step::AskMeFirst(ask) = &mut turned
        && let AskKind::Form { fields } = &mut ask.answer
    {
        fields.reverse();
    }
    assert_eq!(asked_after(agreed(), &[becomes(turned)]), [""; 0]);
}

#[test]
fn an_if_that_leads_to_nothing_outside_is_not_asked_about() {
    let agreed = vec![
        finds(),
        as_agreed(),
        when_yes("if", "ask", "look", vec![tells()]),
    ];
    let desk = Desk::agreed(agreed.clone());
    let applied = apply_edits(&desk.working, &[traded()], &catalogue()).unwrap();
    assert_eq!(applied.widens, []);
    assert_eq!(asked_after(agreed, &[traded()]), [""; 0]);
}

#[test]
fn boxes_the_person_turned_round_themselves_are_theirs() {
    let agreed = vec![as_agreed(), when_yes("if", "ask", "look", vec![finds()])];
    let mut desk = Desk::agreed(agreed.clone());
    desk.person(&[traded()]);
    assert_eq!(desk.asked(), [""; 0]);
    // Until the helper writes there again.
    let other = [yes_or_no("look", "Is it raining?"), yes_or_no("well", LOOK)];
    let fields = other.to_vec();
    desk.helper(&[becomes(asks(
        "ask",
        "How are you?",
        AskKind::Form { fields },
    ))]);
    let asked = desk.asked().join(" ");
    assert!(
        asked.contains("(the box \"Is it raining?\") is yes, instead of"),
        "{asked}"
    );

    // Nor is the helper's own trade the person's by a word they change after it.
    let mut desk = Desk::agreed(agreed);
    desk.helper(&[traded()]);
    let Step::AskMeFirst(mut ask) = two("well", "look") else {
        unreachable!("it is a question");
    };
    ask.question = Template::plain("How are you today?");
    desk.person(&[becomes(Step::AskMeFirst(ask))]);
    let asked = desk.asked().join(" ");
    assert!(asked.contains("Decide by "), "{asked}");
}

/// The person's own words can show an answer. Which one that is, they did not write.
#[test]
fn an_answer_shown_in_words_of_the_person_is_asked_about_when_it_is_another_one() {
    let shows = |words: &str| {
        let mut ask = question("sure", "", AskKind::Approval);
        ask.question = with_an_answer(words, "topic");
        Step::AskMeFirst(ask)
    };
    let agreed = vec![
        about("topic", "remark"),
        shows("Is this right? "),
        tells(),
        finds(),
    ];
    let mut desk = Desk::agreed(agreed);
    desk.person(&[becomes(shows("Shall I look for "))]);
    assert_eq!(desk.asked(), [""; 0]);
    desk.helper(&[becomes(about("remark", "topic"))]);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("Private remark"), "{asked:?}");
}

/// Two boxes with the same words are told apart by where they stand.
#[test]
fn two_boxes_that_look_alike_say_which_one_decides() {
    let twins = |first: &str, second: &str| {
        let fields = vec![yes_or_no(first, SLEEP), yes_or_no(second, SLEEP)];
        asks("ask", "Last night, and today?", AskKind::Form { fields })
    };
    let agreed = vec![twins("a", "b"), when_yes("if", "ask", "a", vec![finds()])];
    let asked = asked_after(agreed, &[becomes(twins("b", "a"))]);
    let decides = "Decide by whether your answer to \"Last night, and today?\" (the second box \
                   \"Did you sleep well?\") is yes, instead of whether your answer to \"Last \
                   night, and today?\" (the first box \"Did you sleep well?\") is yes.";
    assert!(asked.iter().any(|one| one == decides), "{asked:?}");
}

/// A workflow that is not ready can have two questions that show each other.
#[test]
fn questions_that_show_each_other_are_compared_as_well() {
    let shows = |name: &str, other: &str, words: &str| {
        let mut ask = question(name, "", AskKind::Approval);
        let other = Part::From(Reference::new(other, ["approved"]));
        ask.question = Template(vec![Part::Text(words.to_owned()), other]);
        Step::AskMeFirst(ask)
    };
    let mut before = Desk::agreed(vec![finds()]).working;
    let mut after = before.clone();
    before.steps = vec![
        shows("one", "two", "One "),
        shows("two", "one", "Two "),
        finds(),
    ];
    after.steps = vec![
        shows("one", "two", "Two "),
        shows("two", "one", "One "),
        finds(),
    ];
    let (said, _) = widenings_and_words(&before, &after, &catalogue());
    assert!(said.len() >= 2, "{said:?}");
}

/// Words beside a box that are alike for longer than a sentence says them.
#[test]
fn boxes_that_differ_far_into_their_words_are_told_apart_or_cut() {
    let form = |look: &str, sleep: &str, letters: usize| {
        let same = "so ".repeat(letters / 3);
        let fields = vec![
            yes_or_no(look, &format!("{same}{LOOK}")),
            yes_or_no(sleep, &format!("{same}{SLEEP}")),
        ];
        asks("ask", "How are you?", AskKind::Form { fields })
    };
    for letters in [90, 900] {
        let mut desk = Desk::agreed(vec![
            form("look", "well", letters),
            when_yes("if", "ask", "look", vec![finds()]),
        ]);
        desk.helper(&[becomes(form("well", "look", letters))]);
        let new = desk.view().new_to_agree.unwrap();
        assert_eq!(new.sentences.len(), 1, "{new:?}");
        let (now, _) = new.sentences[0].split_once(", instead of ").unwrap();
        assert!(now.contains(SLEEP) || new.shortened, "{new:?}");
    }
}
