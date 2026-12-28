use super::*;
use crate::workflows::definition::{APPROVED, Shape, Template, Value, WorkflowId};
use crate::workflows::{ActionName, builtin_actions, testing};

fn card_of(steps: Vec<Step>, catalogue: &ActionCatalogue) -> CanDoCard {
    let mut made = Definition::draft(WorkflowId::from("w"), "Mine");
    made.steps = steps;
    can_do_card(&made, catalogue, &LocalZone::utc())
}

fn act(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id.into(),
        action: action.into(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, given)| ((*name).to_owned(), given.clone()))
            .collect(),
    })
}

fn fixed(text: &str) -> Input {
    Input::Value(Value::text(text))
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn ask(id: &str, question: &str) -> AskStep {
    let Step::AskMeFirst(asked) = testing::approval(id) else {
        panic!("it is a question");
    };
    AskStep {
        question: Template::plain(question),
        expires_after_ms: 86_400_000,
        ..asked
    }
}

/// A step of `spec` with every input it knows filled in.
fn filled(spec: &ActionSpec) -> Step {
    let inputs: Vec<(&str, Input)> = spec
        .inputs
        .iter()
        .map(|(name, input)| {
            let value = match input.shape {
                Shape::YesNo => Value::YesNo(true),
                _ => Value::text("/home/sam/Letters"),
            };
            (name.as_str(), Input::Value(value))
        })
        .collect();
    act("only", spec.name.as_str(), &inputs)
}

/// Whatever is said more kindly, no change and nothing that leaves this computer may be
/// missing from the card. Every action Sovra has is taken as it is, and as if it declared
/// every class and every way out.
#[test]
fn every_change_and_everything_that_leaves_this_computer_has_a_line() {
    let classes = [
        None,
        Some(EffectClass::Reads),
        Some(EffectClass::RepeatSafe),
        Some(EffectClass::CanBeUndone),
        Some(EffectClass::Final),
    ];
    let mut looked_at = 0;
    for all in [builtin_actions(), testing::catalogue()] {
        let names: Vec<_> = all.names().cloned().collect();
        for name in names {
            let as_it_is = all.get(&name).unwrap();
            let mut specs = vec![as_it_is.clone()];
            for class in classes {
                for sends_to in [None, Some("a service".to_owned())] {
                    specs.push(ActionSpec {
                        declared_class: class,
                        sends_to,
                        ..as_it_is.clone()
                    });
                }
            }
            for spec in specs {
                looked_at += 1;
                let step = filled(&spec);
                let Step::Do(only) = &step else {
                    panic!("it is an action");
                };
                let changes = spec.facts().strictest_class(&only.inputs).changes();
                let leaves = spec.leaves_computer();
                let only_tells = only_tells(only, &spec).is_some();
                let about = format!("{name}, {:?}, {:?}", spec.declared_class, spec.sends_to);
                let card = card_of(vec![step], &ActionCatalogue::new([spec]));

                assert_eq!(!card.changes.is_empty(), changes && !only_tells, "{about}");
                let goes = [&card.sends, &card.looks_up, &card.gives_ai]
                    .into_iter()
                    .any(|lines| !lines.is_empty());
                assert_eq!(goes, leaves, "{about}");
                assert_eq!(!card.everywhere_it_sends().is_empty(), leaves, "{about}");
                let shown = card.text();
                assert_eq!(
                    shown.contains("nothing leaves this computer"),
                    only_tells,
                    "{about}: {shown}"
                );
                assert_eq!(card.parts().is_empty(), only_tells, "{about}");
                if leaves {
                    assert!(!shown.contains("Nowhere"), "{about}: {shown}");
                }
                if !changes && !leaves {
                    assert_ne!(card.reads, Vec::<String>::new(), "{about}");
                }
                assert_eq!(
                    shown.contains("to the AI you chose for your chats."),
                    !card.gives_ai.is_empty(),
                    "{about}: {shown}"
                );
                for line in card.parts().iter().flat_map(|part| &part.lines) {
                    assert!(shown.contains(line.as_str()), "{about}: {line}");
                }
                assert!(!shown.to_lowercase().contains("step "), "{shown}");
            }
        }
    }
    assert!(looked_at > 200, "{looked_at}");
}

/// Only writing in the chat and showing a notification are talking, and only while that is
/// all they do.
#[test]
fn only_the_chat_and_a_notification_are_not_changes() {
    let actions = builtin_actions();
    let tell: Vec<&str> = actions
        .names()
        .filter(|name| {
            let spec = actions.get(name).unwrap();
            let Step::Do(step) = filled(spec) else {
                panic!("it is an action");
            };
            only_tells(&step, spec).is_some()
        })
        .map(ActionName::as_str)
        .collect();
    assert_eq!(tell, ["chat.say", "notify.show"]);
}

#[test]
fn a_workflow_that_only_talks_is_one_line() {
    let actions = builtin_actions();
    let hello = act("hello", "chat.say", &[("text", fixed("Hello"))]);
    let okay = Step::AskMeFirst(ask("okay", "Are you okay?"));
    let card = card_of(vec![hello.clone(), okay.clone()], &actions);
    assert_eq!(
        card.text(),
        "What this can do\n\nIt only talks to you. It changes nothing and nothing leaves this \
         computer.\n"
    );
    // A screen with the four lists alone still has the question.
    assert_eq!(card.asks, ["\"Are you okay?\" waits up to 1 day"]);
    assert_eq!(card.everywhere_it_sends(), Vec::<String>::new());

    // Where the AI is cannot be known here, so it is no longer said that nothing leaves.
    let more = act(
        "more",
        "ai.answer",
        &[
            ("question", fixed("Say more.")),
            ("text", from("okay", APPROVED)),
        ],
    );
    let card = card_of(vec![hello, okay, more], &actions);
    assert_eq!(
        card.text(),
        "\
What this can do

It reads:
- Nothing

It can change:
- Nothing

It will ask:
- \"Are you okay?\" waits up to 1 day

It gives a question and your answer to the AI you chose for your chats.
It writes to you in the chat.
"
    );
    // A screen that has only the four lists does not write "Nowhere".
    assert_eq!(
        card.everywhere_it_sends(),
        ["The AI you chose for your chats. What goes there: a question and your answer"]
    );
}

#[test]
fn somebody_else_who_is_asked_is_named_and_it_is_not_said_to_talk_only_to_you() {
    let sam = || Who::Person { name: "Sam".into() };
    let asks = |asked: AskStep| card_of(vec![Step::AskMeFirst(asked)], &builtin_actions());
    let card = asks(AskStep {
        who: vec![Who::Me, sam()],
        on_expiry: OnExpiry::Skip,
        ..ask("a", "Go on?")
    });
    assert_eq!(
        card.asks,
        [
            "\"Go on?\" waits up to 1 day for an answer from you or \"Sam\", then it carries on \
             without an answer"
        ]
    );
    assert_eq!(card.talks, None);
    let card = asks(AskStep {
        on_expiry: OnExpiry::AskSomeoneElse {
            who: vec![sam()],
            expires_after_ms: 7_200_000,
        },
        ..ask("b", "Go on?")
    });
    assert_eq!(
        card.asks,
        ["\"Go on?\" waits up to 1 day, then it asks \"Sam\" and waits 2 hours more"]
    );
    assert_eq!(card.talks, None);
    // Nobody has written the question yet.
    let card = asks(ask("c", ""));
    assert_eq!(card.asks, ["(to fill in) waits up to 1 day"]);
}

/// "The words it looks for" are what the workflow or the person says. A text it has read is
/// more than that, and is said for what it is.
#[test]
fn a_look_up_that_is_given_what_was_read_says_so() {
    let looks = |place: Input| {
        let read = act("read", "files.move", &[("folder", fixed("/home/sam/In"))]);
        let asked = Step::AskMeFirst(ask("okay", "Go on?"));
        let look = act("look", "weather.today", &[("place", place)]);
        card_of(vec![read, asked, look], &testing::catalogue())
    };
    for own in [fixed("Dubai"), from("okay", APPROVED)] {
        let card = looks(own);
        assert_eq!(card.looks_up, ["The weather service"]);
        assert_eq!(card.sends, Vec::<String>::new());
    }
    let card = looks(from("read", "moved"));
    assert_eq!(card.looks_up, ["The weather service"]);
    assert_eq!(card.sends.len(), 1);
    assert!(
        card.sends[0].starts_with("The weather service. What goes there: "),
        "{:?}",
        card.sends
    );
    let card = looks(from("gone", "text"));
    assert_eq!(
        card.sends,
        ["The weather service. What goes there: what came from a step that was removed"]
    );
}

#[test]
fn a_label_is_written_small_in_a_sentence_and_letters_that_stand_for_words_are_not() {
    for (label, said) in [("Text", "text"), ("ID", "ID"), ("A", "a"), ("", "")] {
        assert_eq!(in_a_sentence(label), said);
    }
}
