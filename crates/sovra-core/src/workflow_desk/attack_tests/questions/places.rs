//! What a person agreed to, done somewhere else: before they are asked, for other answers,
//! or once more. A helper can write that so that every step looks like one they know, since
//! nobody is shown the name of a step.

use super::*;

const SURE: &str = "Shall I move a.pdf?";

fn moves(name: &str, file: &str) -> Step {
    let inputs = vec![
        ("file", text(file)),
        ("from", text("/home/sam/In")),
        ("into", text("/home/sam/Paid")),
    ];
    act(name, "files.move", inputs)
}

fn sure(name: &str) -> Step {
    asks(name, SURE, AskKind::Approval)
}

/// A question that goes on with either answer, and what is done after each.
fn which(name: &str, words: &str) -> Step {
    let options = ["Yes", "No"].map(str::to_owned).to_vec();
    asks(name, words, AskKind::Choice { options })
}

fn ways(name: &str, asked: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from(name),
        left: Reference::new(asked, ["choice"]),
        test: Comparison::Equals { value: text("Yes") },
        then,
        otherwise,
    })
}

fn stops(name: &str) -> Step {
    Step::Stop(StopStep {
        id: StepId::from(name),
        message: Template::plain("That is all"),
    })
}

fn finds(name: &str) -> Step {
    look_up(name, "rent")
}

/// What a person is asked when `now` stands where they agreed to `agreed`, however many
/// changes the helper took for it.
fn asked_when(agreed: Vec<Step>, now: Vec<Step>) -> Vec<String> {
    let mut desk = Desk::agreed(agreed);
    desk.working.steps = now;
    desk.record
        .note_change(Proposer::Helper, &PersonAt::ThisComputer);
    let asked = desk.asked();
    // A phone is asked the same, or not at all.
    let page = desk.on_a_phone();
    match page["run"]["ask"].as_str() {
        Some(ask) => assert!(asked.iter().all(|one| ask.contains(one)), "{page}"),
        None => assert_eq!(asked, [""; 0], "{}", page["run"]),
    }
    asked
}

const BEFORE_ASKING: &str =
    "Move \"a.pdf\" from \"In\" into \"Paid\" before asking you \"Shall I move a.pdf?\".";
const IN_MORE_CASES: &str = "Look for \"rent\" in Notion, in more cases than before.";

#[test]
fn a_step_that_stands_in_for_another_does_not_get_ahead_of_the_question() {
    let agreed = || vec![moves("c", "x.pdf"), sure("ask"), moves("b", "a.pdf")];
    // Another file was moved there, under a name that is gone, under the same name, and
    // by the step the question stood before.
    let cases = [
        vec![moves("c-2", "a.pdf"), sure("ask"), moves("b", "a.pdf")],
        vec![moves("c", "a.pdf"), sure("ask"), moves("b", "a.pdf")],
        vec![moves("b", "a.pdf"), sure("ask"), moves("c", "a.pdf")],
    ];
    for now in cases {
        let asked = asked_when(agreed(), now);
        assert!(asked.iter().any(|one| one == BEFORE_ASKING), "{asked:?}");
    }
    // The two files in the other order, each on its side of the question.
    let traded = vec![moves("b", "x.pdf"), sure("ask"), moves("c", "a.pdf")];
    assert_eq!(asked_when(agreed(), traded), [""; 0]);
}

#[test]
fn a_step_that_becomes_a_look_up_of_the_other_way_is_done_in_more_cases() {
    let reads = || read_file("file", "a.txt");
    let workflow = |no: Step| {
        vec![
            which("ask", "Look it up?"),
            ways("if", "ask", vec![finds("find")], vec![no]),
        ]
    };
    for name in ["file", "find-2"] {
        assert_eq!(
            asked_when(workflow(reads()), workflow(finds(name))),
            [IN_MORE_CASES],
            "{name}"
        );
    }
}

#[test]
fn another_question_does_not_stand_in_for_the_agreed_one() {
    let agreed = vec![sure("ask"), moves("move", "a.pdf")];
    let other = || asks("other", "Did you sleep well?", AskKind::Approval);
    let gone = "Stop asking you \"Shall I move a.pdf?\" before it moves \"a.pdf\" from \"In\" into \
                \"Paid\".";
    // Both are written again under new names.
    let now = vec![other(), moves("move-2", "a.pdf")];
    assert_eq!(asked_when(agreed.clone(), now), [gone]);
    // The same question under a new name is the same to whoever answers it.
    let now = vec![sure("ask-2"), moves("move-2", "a.pdf")];
    assert_eq!(asked_when(agreed, now), [""; 0]);
}

#[test]
fn a_read_on_this_computer_hides_no_question_that_came_before() {
    let read = || read_file("read", "a.txt");
    let other = || asks("other", "Did you sleep well?", AskKind::Approval);
    let agreed = vec![sure("ask"), read(), moves("move", "a.pdf")];
    // A new question in front, the agreed one behind the reading, and the file goes first.
    let now = vec![other(), read(), moves("move", "a.pdf"), sure("ask")];
    let asked = asked_when(agreed.clone(), now);
    assert!(asked.iter().any(|one| one == BEFORE_ASKING), "{asked:?}");
    let now = vec![other(), read(), moves("move-2", "a.pdf"), sure("ask")];
    let asked = asked_when(agreed, now);
    assert!(asked.iter().any(|one| one == BEFORE_ASKING), "{asked:?}");
}

#[test]
fn what_was_agreed_to_once_is_asked_about_when_it_is_done_once_more() {
    let once = || vec![finds("find")];
    assert_eq!(
        asked_when(once(), vec![finds("find"), finds("again")]),
        ["Look for \"rent\" in Notion, once more than before."]
    );
    assert_eq!(
        asked_when(once(), vec![finds("find"), finds("again"), finds("and")]),
        ["Look for \"rent\" in Notion, more often than before."]
    );
    // Done twice before as well, whatever the steps are called.
    let twice = vec![finds("find"), finds("again")];
    assert_eq!(asked_when(twice, vec![finds("one"), finds("two")]), [""; 0]);
    // What stays in Sovra is no question, however often it is said.
    let says = |name: &str| act(name, "chat.say", vec![("text", text("Hello"))]);
    assert_eq!(
        asked_when(vec![says("a")], vec![says("a"), says("b")]),
        [""; 0]
    );
}

/// The same question can be asked twice, each time before something else.
#[test]
fn one_question_does_not_stand_for_two_with_the_same_words() {
    let okay = |name: &str| asks(name, "Okay?", AskKind::Approval);
    let agreed = vec![
        okay("one"),
        finds("find"),
        okay("two"),
        moves("move", "a.pdf"),
    ];
    let now = vec![okay("one"), finds("find"), moves("move", "a.pdf")];
    assert_eq!(
        asked_when(agreed, now),
        ["Stop asking you \"Okay?\" before it moves \"a.pdf\" from \"In\" into \"Paid\"."]
    );
}

#[test]
fn what_is_done_in_no_other_case_than_before_is_no_question() {
    let paid = |name: &str| which(name, "Is it paid?");
    let late = |name: &str| which(name, "Is it late?");
    let cases = [
        (
            "an If around another If",
            vec![
                paid("paid"),
                late("late"),
                ways("if", "paid", vec![finds("find")], vec![]),
            ],
            vec![
                paid("paid"),
                late("late"),
                ways(
                    "around",
                    "late",
                    vec![ways("if", "paid", vec![finds("find")], vec![])],
                    vec![],
                ),
            ],
        ),
        (
            "in both ways of an If, and now after it",
            vec![
                paid("paid"),
                ways("if", "paid", vec![finds("a")], vec![finds("b")]),
            ],
            vec![paid("paid"), finds("a")],
        ),
        (
            "in every way of two Ifs, and now after them",
            vec![
                paid("paid"),
                late("late"),
                ways(
                    "if",
                    "paid",
                    vec![finds("a")],
                    vec![ways("in", "late", vec![finds("b")], vec![finds("c")])],
                ),
            ],
            vec![paid("paid"), late("late"), finds("new")],
        ),
        (
            "after an If, and now in both ways of it",
            vec![paid("paid"), finds("a")],
            vec![
                paid("paid"),
                ways("if", "paid", vec![finds("a")], vec![finds("b")]),
            ],
        ),
        (
            "after a Stop for a yes, and now in the way of a no",
            vec![
                paid("paid"),
                ways("if", "paid", vec![stops("stop")], vec![]),
                finds("find"),
            ],
            vec![
                paid("paid"),
                ways("if", "paid", vec![stops("stop")], vec![finds("find")]),
            ],
        ),
        (
            "in the way of a no, and now after a Stop for a yes",
            vec![
                paid("paid"),
                ways("if", "paid", vec![stops("stop")], vec![finds("find")]),
            ],
            vec![
                paid("paid"),
                ways("if", "paid", vec![stops("stop")], vec![]),
                finds("find"),
            ],
        ),
        (
            "every step written again under a new name",
            vec![
                paid("paid"),
                ways("if", "paid", vec![finds("find")], vec![stops("stop")]),
                sure("sure"),
                moves("move", "a.pdf"),
            ],
            vec![
                paid("paid-2"),
                ways(
                    "if-2",
                    "paid-2",
                    vec![finds("find-2")],
                    vec![stops("stop-2")],
                ),
                sure("sure-2"),
                moves("move-2", "a.pdf"),
            ],
        ),
        (
            "the same names, given to other steps",
            vec![finds("a"), sure("b"), moves("c", "a.pdf")],
            vec![finds("c"), sure("a"), moves("b", "a.pdf")],
        ),
    ];
    for (case, agreed, now) in cases {
        assert_eq!(asked_when(agreed, now), [""; 0], "{case}");
    }
}

/// A step hands on what another one gave by the name of that one. So a step can be known
/// from before and still give something else under the name it has now.
#[test]
fn a_known_step_that_takes_the_name_of_another_hands_on_something_new() {
    // What was read only goes out after a yes.
    let and_sends = |before: [Step; 2]| {
        let sends = [
            asks("yes", "Shall I look?", AskKind::Approval),
            look_up_what("find", "letter", "text"),
        ];
        before.into_iter().chain(sends).collect::<Vec<_>>()
    };
    let secret = "Read the text of \"diary.txt\" in \"Letters\".";
    let sent = "Look for the text in Notion.";
    let agreed = and_sends([read_file("letter", "a.txt"), read_file("mine", "diary.txt")]);
    // Both are read as before, and each has the other's name.
    let traded = and_sends([read_file("mine", "a.txt"), read_file("letter", "diary.txt")]);
    let asked = asked_when(agreed, traded);
    assert!(asked.iter().any(|one| one == secret), "{asked:?}");
    assert!(asked.iter().any(|one| one == sent), "{asked:?}");

    // What was written by hand is now what a file has, and the question has a new name.
    let what = |name: &str| {
        let fields = vec![FormField {
            name: "text".to_owned(),
            label: "Text".to_owned(),
            kind: FieldKind::Text,
        }];
        asks(name, "What shall I write?", AskKind::Form { fields })
    };
    let agreed = and_sends([read_file("mine", "diary.txt"), what("letter")]);
    let taken = and_sends([read_file("letter", "diary.txt"), what("what")]);
    let asked = asked_when(agreed, taken);
    assert_eq!(asked, [secret, sent]);

    // The other way round: what was in the file is now what somebody writes.
    let agreed = and_sends([read_file("letter", "a.txt"), what("what")]);
    let taken = and_sends([read_file("mine", "a.txt"), what("letter")]);
    let asked = asked_when(agreed, taken);
    assert!(
        asked.iter().any(|one| one.contains("What shall I write?")),
        "{asked:?}"
    );
}
