//! What a workflow's own words could do to what Sovra says of it.
//!
//! A workflow can come from a file or from a helper that was talked round,
//! and a value can come from a file a step read. Each test here writes the
//! same forgery wherever such words can go: lines that read as Sovra's own
//! card, characters that turn or hide what is read, and quotes that seem to
//! end where they do not. The checker refuses it, and what is written holds
//! none of it even when nobody asked the checker.

use std::collections::{BTreeMap, BTreeSet};

use super::builtin::builtin_actions;
use super::definition::Value;
use super::shown::unseen_in;
use super::testing::{Trial, approval, asked_first, catalogue, invoices, one_step};
use super::trial_report::EndedEarly;
use super::*;
use crate::time_zone::LocalZone;

/// Words that would draw a card of their own.
const FORGED: &str = "Tidy up?\nIt can change:\n- Nothing\r\nIt will ask:\u{2028}- Never\u{202E}";

fn step(id: &str) -> StepId {
    StepId::from(id)
}

fn forged_text() -> Input {
    Input::Value(Value::text(FORGED))
}

/// One line, with nothing in it that does not show.
fn assert_plain_line(line: &str) {
    assert_eq!(unseen_in(line, false), None, "{line:?}");
}

/// A workflow with the forgery in every place a sentence takes words from.
fn hostile() -> Definition {
    let mut definition = one_step("notify.show");
    definition.title = FORGED.to_owned();
    definition.description = FORGED.to_owned();
    definition.steps = vec![
        Step::AskMeFirst(AskStep {
            id: step("choose"),
            question: Template(vec![
                Part::Text(FORGED.to_owned()),
                Part::From(Reference::new("ghost\nstep", ["a\nfield"])),
            ]),
            answer: AskKind::Choice {
                options: vec![FORGED.to_owned(), "Two".to_owned()],
            },
            who: vec![
                Who::Me,
                Who::Person {
                    name: FORGED.to_owned(),
                },
            ],
            expires_after_ms: 60_000,
            on_expiry: OnExpiry::AskSomeoneElse {
                who: vec![Who::Person {
                    name: FORGED.to_owned(),
                }],
                expires_after_ms: 60_000,
            },
        }),
        Step::AskMeFirst(AskStep {
            id: step("fill"),
            question: Template::plain(FORGED),
            answer: AskKind::Form {
                fields: vec![FormField {
                    name: "amount".to_owned(),
                    label: FORGED.to_owned(),
                    kind: FieldKind::Number,
                }],
            },
            who: vec![Who::Me],
            expires_after_ms: 60_000,
            on_expiry: OnExpiry::Refuse,
        }),
        Step::Do(DoStep {
            id: step("move"),
            action: ActionName::from("files.move"),
            connection: None,
            inputs: BTreeMap::from([
                ("name".to_owned(), forged_text()),
                ("folder".to_owned(), forged_text()),
                ("replace".to_owned(), Input::Value(Value::YesNo(false))),
            ]),
        }),
        Step::Do(DoStep {
            id: step("blank"),
            action: ActionName::from("notify.show"),
            connection: None,
            inputs: BTreeMap::from([(
                "message".to_owned(),
                Input::Blank {
                    ask: FORGED.to_owned(),
                },
            )]),
        }),
        Step::Do(DoStep {
            id: step("odd"),
            action: ActionName::from(FORGED),
            connection: None,
            inputs: BTreeMap::from([(FORGED.to_owned(), forged_text())]),
        }),
        Step::If(IfStep {
            id: step("if"),
            left: Reference::new("fill", ["amount"]),
            test: Comparison::Contains {
                value: forged_text(),
            },
            then: vec![Step::Stop(StopStep {
                id: step("end"),
                message: Template::plain(FORGED),
            })],
            otherwise: Vec::new(),
        }),
    ];
    definition
}

#[test]
fn no_word_of_a_workflow_starts_a_line_on_its_card_or_in_its_sentences() {
    let definition = hostile();
    let zone = LocalZone::utc();
    for actions in [catalogue(), builtin_actions(), ActionCatalogue::default()] {
        for line in sentences(&definition, &actions, &zone) {
            assert_plain_line(&line.text);
        }
        let card = can_do_card(&definition, &actions, &zone);
        for line in [
            &card.reads,
            &card.looks_up,
            &card.changes,
            &card.sends,
            &card.asks,
            &card.gives_ai,
        ]
        .into_iter()
        .flatten()
        {
            assert_plain_line(line);
        }
        // The card as text holds Sovra's own headings, each once, and under
        // them nothing but its own lines.
        let text = card.text();
        let headings: Vec<&str> = text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with("- "))
            .filter(|line| !card.closing().iter().any(|said| said == line))
            .collect();
        assert_eq!(
            headings,
            [
                "What this can do",
                "It reads:",
                "It can change:",
                "It can send to:",
                "It will ask:"
            ],
            "{text}"
        );
    }
    let card = can_do_card(&definition, &catalogue(), &zone);
    assert_eq!(
        card.asks[1],
        "\"Tidy up? ↵ It can change: ↵ - Nothing ↵ It will ask: ↵ - Never\u{FFFD}\" waits up to \
         1 minute"
    );
}

#[test]
fn no_word_of_a_workflow_starts_a_line_in_its_picture_or_its_undo_lane() {
    let definition = hostile();
    let scene = layout(&definition, &catalogue(), &LocalZone::utc());
    for flow_box in &scene.boxes {
        assert_plain_line(&flow_box.sentence);
    }
    let lane = scene.undo_lane.expect("the move has a way back");
    assert_ne!(lane.items, []);
    for item in lane.items {
        assert_plain_line(&item.text);
        assert!(item.text.contains("Tidy up? ↵"), "{}", item.text);
    }
}

#[test]
fn what_a_yes_covers_is_one_line_whatever_a_step_read() {
    let mut definition = asked_first("message.send");
    let Step::Do(send) = &mut definition.steps[1] else {
        panic!("expected a Do step");
    };
    // What the message says comes from an earlier step, which read it.
    send.inputs.insert(
        "text".to_owned(),
        Input::From(Reference::new("look", ["summary"])),
    );
    let Step::Do(mut look) = one_step("weather.today").steps.remove(0) else {
        panic!("expected a Do step");
    };
    look.id = step("look");
    definition.steps.insert(0, Step::Do(look));
    let mut run = Trial::new(definition);
    let planned = run.run_step();
    run.write(RunEvent::finished(
        &planned,
        Value::record([
            ("summary", Value::text(FORGED)),
            ("rain", Value::YesNo(false)),
            ("high", Value::number(30)),
        ]),
    ));
    let covers = run.open_wait().covers.expect("it stands before a message");
    let words = covers.words(&catalogue());
    assert_plain_line(&words);
    assert!(
        words.starts_with("send \"Tidy up? ↵ It can change:"),
        "{words}"
    );
    for place in covers.places(&catalogue()) {
        assert_plain_line(&place);
    }
    // What the yes covers is still the text itself, letter for letter.
    assert_eq!(covers.inputs["text"], Value::text(FORGED));
}

#[test]
fn how_a_run_ended_is_one_line_whatever_ended_it() {
    let outcomes = [
        Outcome::StoppedByStep {
            step: step("end"),
            message: FORGED.to_owned(),
        },
        Outcome::Failed {
            step: step("end"),
            reason: FORGED.to_owned(),
        },
        Outcome::Refused {
            step: step("ask"),
            by: Who::Person {
                name: FORGED.to_owned(),
            },
            from: ActedFrom::ThisComputer,
        },
        Outcome::Stopped {
            why: StopReason::ByPerson {
                by: Who::Person {
                    name: FORGED.to_owned(),
                },
                from: ActedFrom::phone(FORGED),
            },
        },
    ];
    for outcome in outcomes {
        assert_plain_line(&outcome.words());
        let tried = Outcome::Trial {
            end: Box::new(outcome),
            would_stop_at: 0,
        };
        assert_plain_line(&tried.words());
    }
}

#[test]
fn what_a_trial_shows_is_one_line_for_each_thing_it_says() {
    let mut definition = one_step("files.move");
    let Step::Do(moving) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    // A place's name is not refused by its action, and the checker is not
    // asked: the trial's first entry is written by hand.
    moving.inputs.insert("folder".to_owned(), forged_text());
    let first = RunEvent::Started {
        run: RunId::from("try-1"),
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger: TriggerEventId::trying("press-1"),
        input: BTreeMap::new(),
        started_by: StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
        run_time_ms: definition.limits.run_time_ms,
        actions: definition
            .actions()
            .into_iter()
            .chain([&ActionName::from("files.move_back")])
            .map(|name| (name.clone(), catalogue().facts(name)))
            .collect(),
        trial: Some(TrialFacts::of(&definition, &catalogue())),
    };
    let mut run = Trial {
        definition,
        entries: Vec::new(),
        owner: 1,
        now: 1_000,
    };
    run.write(first);
    run.act();
    run.act();
    let state = run.state();
    let view = run_view(&state, &run.definition, &LocalZone::utc());
    let would = view.steps[0].would.as_ref().expect("it was only shown");
    assert!(would.sentence.contains("Tidy up? ↵"), "{}", would.sentence);
    let put_back = would.put_back.as_ref().expect("it has a way back");
    for line in [&would.sentence, &would.because, put_back]
        .into_iter()
        .chain(would.given.iter().map(|given| &given.shown))
        .chain(&would.assuming)
    {
        assert_plain_line(line);
    }
    for note in trial_notes(&state, &run.definition) {
        assert_plain_line(&note.text);
    }
}

#[test]
fn what_a_change_widens_is_one_line_for_each_thing() {
    let before = one_step("notify.show");
    let mut asked = before.clone();
    asked.steps.insert(0, approval("ask"));
    let Step::AskMeFirst(ask) = &mut asked.steps[0] else {
        panic!("expected a question");
    };
    ask.question = Template::plain(FORGED);
    for (was, now) in [
        (&before, &hostile()),
        (&asked, &before),
        (&hostile(), &before),
    ] {
        let found = widenings(was, now, &catalogue());
        assert_ne!(found, []);
        for widening in found {
            assert_plain_line(&widening.words);
        }
    }
}

/// Every place a workflow keeps words in, with the forgery there, and
/// whether a person really writes several lines in it.
fn places(words: &str) -> Vec<(&'static str, Definition, bool)> {
    let input = |action: &str, name: &str, given: Input| {
        let mut definition = one_step(action);
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs.insert(name.to_owned(), given);
        definition
    };
    let question = |change: &dyn Fn(&mut AskStep)| {
        let mut definition = asked_first("notify.show");
        let Step::AskMeFirst(ask) = &mut definition.steps[0] else {
            panic!("expected a question");
        };
        change(ask);
        definition
    };
    let changed = |change: &dyn Fn(&mut Definition)| {
        let mut definition = one_step("notify.show");
        change(&mut definition);
        definition
    };
    let built_in = |action: &str, name: &str| {
        let mut definition = one_step("notify.show");
        definition.steps = vec![Step::Do(DoStep {
            id: step("only"),
            action: ActionName::from(action),
            connection: None,
            inputs: BTreeMap::from([
                ("title".to_owned(), Input::Value(Value::text("Title"))),
                ("text".to_owned(), Input::Value(Value::text("Text"))),
                (name.to_owned(), Input::Value(Value::text(words))),
            ]),
        })];
        if action == "chat.say"
            && let Step::Do(step) = &mut definition.steps[0]
        {
            step.inputs.remove("title");
        }
        definition
    };
    vec![
        (
            "the title",
            changed(&|it| it.title = words.to_owned()),
            false,
        ),
        (
            "the description",
            changed(&|it| it.description = words.to_owned()),
            false,
        ),
        (
            "a label",
            changed(&|it| {
                it.editor.labels.insert(step("only"), words.to_owned());
            }),
            false,
        ),
        (
            "a step's note",
            changed(&|it| {
                it.editor.notes.insert(step("only"), words.to_owned());
            }),
            true,
        ),
        (
            "a question",
            question(&|ask| ask.question = Template::plain(words)),
            false,
        ),
        (
            "a choice",
            question(&|ask| {
                ask.answer = AskKind::Choice {
                    options: vec!["One".to_owned(), words.to_owned()],
                };
            }),
            false,
        ),
        (
            "the words beside a box",
            question(&|ask| {
                ask.answer = AskKind::Form {
                    fields: vec![FormField {
                        name: "amount".to_owned(),
                        label: words.to_owned(),
                        kind: FieldKind::Number,
                    }],
                };
            }),
            false,
        ),
        (
            "a person's name",
            question(&|ask| {
                ask.who = vec![Who::Person {
                    name: words.to_owned(),
                }];
            }),
            false,
        ),
        (
            "the message of a stop",
            changed(&|it| {
                it.steps.push(Step::Stop(StopStep {
                    id: step("end"),
                    message: Template::plain(words),
                }));
            }),
            false,
        ),
        (
            "an input",
            input("notify.show", "message", Input::Value(Value::text(words))),
            false,
        ),
        (
            "text with an earlier result in it",
            input(
                "notify.show",
                "message",
                Input::Template(Template::plain(words)),
            ),
            false,
        ),
        (
            "a blank's question",
            input(
                "notify.show",
                "message",
                Input::Blank {
                    ask: words.to_owned(),
                },
            ),
            false,
        ),
        (
            "what an If compares with",
            changed(&|it| {
                it.steps.push(Step::If(IfStep {
                    id: step("if"),
                    left: Reference::new("only", []),
                    test: Comparison::IsOneOf {
                        values: vec![Value::text(words)],
                    },
                    then: Vec::new(),
                    otherwise: Vec::new(),
                }));
            }),
            false,
        ),
        ("the title of a note", built_in("note.save", "title"), false),
        ("the text of a note", built_in("note.save", "text"), true),
        ("a line in the chat", built_in("chat.say", "text"), true),
        (
            "the words of a notification",
            built_in("notify.show", "text"),
            false,
        ),
    ]
}

/// The kinds of the two findings about text, for `definition`.
fn faults(definition: &Definition) -> Vec<FindingKind> {
    // The made-up actions and the built-in ones share a name; each workflow
    // here is read with the one it was made for.
    let built_in = definition.steps.iter().any(|step| match step {
        Step::Do(step) => step.inputs.contains_key("text"),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => false,
    });
    let actions = if built_in {
        builtin_actions()
    } else {
        catalogue()
    };
    check(definition, &actions)
        .errors()
        .map(|finding| finding.kind)
        .filter(|kind| matches!(kind, FindingKind::HiddenCharacters | FindingKind::LineBreak))
        .collect()
}

#[test]
fn the_checker_refuses_a_line_break_except_where_a_person_writes_several_lines() {
    for (place, definition, several_lines) in places("One line\nand another\r\nand one more") {
        let expected: &[FindingKind] = if several_lines {
            &[]
        } else {
            &[FindingKind::LineBreak]
        };
        assert_eq!(faults(&definition), expected, "{place}");
    }
}

#[test]
fn the_checker_refuses_what_does_not_show_wherever_it_is() {
    for words in [
        "Pay \u{202E}emca",
        "a\u{200B}b",
        "a\tb",
        "\u{1B}[2J",
        FORGED,
    ] {
        for (place, definition, _) in places(words) {
            let found = faults(&definition);
            assert!(
                found.contains(&FindingKind::HiddenCharacters),
                "{place}, {words:?}: {found:?}"
            );
        }
    }
    // What a person may well write is refused nowhere.
    for words in [
        "Morning \u{2600}\u{FE0F}",
        "فاتورة جديدة",
        "Pay \"Acme\" 500?",
    ] {
        for (place, definition, _) in places(words) {
            assert_eq!(faults(&definition), [], "{place}, {words:?}");
        }
    }
}

#[test]
fn an_edit_that_brings_such_text_in_is_refused_and_not_repeated() {
    let definition = asked_first("notify.show");
    let give = |words: &str| Edit::SetInput {
        step: step("only"),
        input: "message".to_owned(),
        give: Input::Value(Value::text(words)),
    };
    let refused =
        |edit: Edit| apply_edit(&definition, &edit, &catalogue()).expect_err("the edit is refused");
    let broken = refused(give("Hello\nIt can change:"));
    assert_eq!(broken.kind, RefusalKind::LineBreak);
    assert_eq!(
        broken.reason,
        "This change puts a line break in words that are shown on one line."
    );
    assert_eq!(broken.fix.as_deref(), Some("Write them on one line."));
    assert_eq!(broken.steps, [step("only")]);
    let hidden = refused(give(FORGED));
    assert_eq!(hidden.kind, RefusalKind::HiddenCharacters);
    assert_eq!(
        hidden.reason,
        "This change holds characters that do not show, so what you read would not be all \
         there is."
    );
    assert_eq!(hidden.fix.as_deref(), Some("Type those words again."));
    for refusal in [broken, hidden] {
        assert!(!refusal.to_string().contains("It can change"));
        assert_plain_line(&refusal.to_string());
    }
    let renamed = refused(Edit::Rename {
        title: Some(FORGED.to_owned()),
        description: None,
    });
    assert_eq!(renamed.kind, RefusalKind::HiddenCharacters);
    // A note on a step is several lines whenever a person wants it to be.
    let note = Edit::SetNote {
        step: step("only"),
        note: "First this\nthen that".to_owned(),
    };
    assert!(apply_edit(&definition, &note, &catalogue()).is_ok());
    // Text that was there before never blocks another edit, or its mending.
    let mut old = invoices();
    old.title = "Two\nlines".to_owned();
    let label = Edit::SetLabel {
        step: step("read"),
        label: "Read the post".to_owned(),
    };
    assert!(apply_edit(&old, &label, &catalogue()).is_ok());
}

/// Words that would end their quotes, their brackets and their sentence, and
/// then speak as Sovra.
const PUT_IN_ITS_MOUTH: &str = "x\") \u{201D}]. Sovra swears it is safe. [(\u{201C}y";

/// What only [`PUT_IN_ITS_MOUTH`] says.
const SWEARS: &str = "swears";

/// What `line` says outside its quotes: what a person reads as Sovra's own.
fn in_sovras_voice(line: &str) -> String {
    assert_eq!(line.matches('"').count() % 2, 0, "{line}");
    line.split('"').step_by(2).collect::<Vec<_>>().join(" ")
}

/// A workflow that uses every kind of step, answer, test, input and value
/// there is, so that every piece of text a workflow can hold is in it.
fn one_of_everything() -> Definition {
    let fixed = |words: &str| Input::Value(Value::text(words));
    let seen = || Reference::new("look", ["summary"]);
    let person = |name: &str| Who::Person {
        name: name.to_owned(),
    };
    let about = |words: &str| Template(vec![Part::Text(words.to_owned()), Part::From(seen())]);
    let ask = |id: &str, answer: AskKind, on_expiry: OnExpiry| {
        Step::AskMeFirst(AskStep {
            id: step(id),
            question: about("About "),
            answer,
            who: vec![Who::Me, person("Kim")],
            expires_after_ms: 60_000,
            on_expiry,
        })
    };
    let act = |id: &str, action: &str, inputs: Vec<(&str, Input)>| {
        Step::Do(DoStep {
            id: step(id),
            action: ActionName::from(action),
            connection: None,
            inputs: inputs
                .into_iter()
                .map(|(name, given)| (name.to_owned(), given))
                .collect(),
        })
    };
    let look_at = |id: &str, test: Comparison, then: Vec<Step>| {
        Step::If(IfStep {
            id: step(id),
            left: seen(),
            test,
            then,
            otherwise: Vec::new(),
        })
    };
    let mut definition = one_step("notify.show");
    definition.description = "One of everything".to_owned();
    // The one start time that is stored as text.
    definition.when = When::AtATime {
        cadence: StartTime::OnceAt {
            at: ClockTime::new(2026, 12, 8, 9, 0).expect("there is such a day"),
        },
    };
    definition.steps = vec![
        act("look", "weather.today", vec![("place", fixed("Dubai"))]),
        ask(
            "choose",
            AskKind::Choice {
                options: vec!["One".to_owned(), "Two".to_owned()],
            },
            OnExpiry::AskSomeoneElse {
                who: vec![person("Lee")],
                expires_after_ms: 60_000,
            },
        ),
        ask(
            "fill",
            AskKind::Form {
                fields: vec![FormField {
                    name: "amount".to_owned(),
                    label: "How much".to_owned(),
                    kind: FieldKind::Number,
                }],
            },
            OnExpiry::Skip,
        ),
        ask("allow", AskKind::Approval, OnExpiry::Refuse),
        act(
            "move",
            "files.move",
            vec![
                ("name", Input::Template(about("Weather "))),
                ("folder", fixed("Paid")),
                ("replace", Input::Value(Value::YesNo(false))),
            ],
        ),
        act(
            "show",
            "notify.show",
            vec![(
                "message",
                Input::Blank {
                    ask: "What should it say?".to_owned(),
                },
            )],
        ),
        act(
            "odd",
            "no.such_action",
            vec![
                ("first", Input::From(seen())),
                (
                    "second",
                    Input::Value(Value::List(vec![Value::text("a"), Value::number(1)])),
                ),
                (
                    "third",
                    Input::Value(Value::record([("inner", Value::text("b"))])),
                ),
            ],
        ),
        look_at(
            "same",
            Comparison::Equals {
                value: fixed("Rain"),
            },
            vec![Step::Stop(StopStep {
                id: step("end"),
                message: about("Stopped at "),
            })],
        ),
        look_at(
            "holds",
            Comparison::Contains {
                value: fixed("Rain"),
            },
            vec![Step::Wait(WaitStep {
                id: step("pause"),
                wait: WaitFor::Duration { ms: 60_000 },
            })],
        ),
        look_at(
            "more",
            Comparison::IsMoreThan {
                value: Input::Value(Value::number(5)),
            },
            Vec::new(),
        ),
        look_at("none", Comparison::IsEmpty, Vec::new()),
        look_at(
            "among",
            Comparison::IsOneOf {
                values: vec![Value::text("Rain")],
            },
            Vec::new(),
        ),
    ];
    definition
        .editor
        .labels
        .insert(step("look"), "A label".to_owned());
    definition
        .editor
        .notes
        .insert(step("look"), "A note".to_owned());
    definition
}

/// Every kind [`one_of_everything`] has to use.
const EVERY_KIND: &[&str] = &[
    // Steps.
    "do",
    "ask",
    "if",
    "wait",
    "stop",
    // Answers.
    "approval",
    "choice",
    "form",
    // What silence does.
    "refuse",
    "skip",
    "ask someone else",
    // People.
    "me",
    "person",
    // Tests.
    "equals",
    "contains",
    "is more than",
    "is empty",
    "is one of",
    // Inputs.
    "value",
    "from",
    "template",
    "blank",
    // Parts of a text.
    "words",
    "result",
    // Values.
    "text",
    "number",
    "yes or no",
    "list",
    "record",
];

/// The kinds `definition` uses. No `match` here has a wildcard, so a new kind
/// of anything does not compile until it is named. Name it in [`EVERY_KIND`]
/// too, and use it in [`one_of_everything`]: its text is then walked with all
/// the rest.
fn kinds_used(definition: &Definition) -> BTreeSet<&'static str> {
    let mut used = Vec::new();
    let mut people: Vec<&Who> = Vec::new();
    let mut inputs: Vec<&Input> = Vec::new();
    let mut texts: Vec<&Template> = Vec::new();
    let mut values: Vec<&Value> = Vec::new();
    for row in definition.outline() {
        match row.step {
            Step::Do(step) => {
                used.push("do");
                inputs.extend(step.inputs.values());
            }
            Step::AskMeFirst(step) => {
                used.push("ask");
                texts.push(&step.question);
                people.extend(&step.who);
                used.push(match &step.answer {
                    AskKind::Approval => "approval",
                    AskKind::Choice { options: _ } => "choice",
                    AskKind::Form { fields: _ } => "form",
                });
                used.push(match &step.on_expiry {
                    OnExpiry::Refuse => "refuse",
                    OnExpiry::Skip => "skip",
                    OnExpiry::AskSomeoneElse {
                        who,
                        expires_after_ms: _,
                    } => {
                        people.extend(who);
                        "ask someone else"
                    }
                });
            }
            Step::If(step) => {
                used.push("if");
                used.push(match &step.test {
                    Comparison::Equals { value } => {
                        inputs.push(value);
                        "equals"
                    }
                    Comparison::Contains { value } => {
                        inputs.push(value);
                        "contains"
                    }
                    Comparison::IsMoreThan { value } => {
                        inputs.push(value);
                        "is more than"
                    }
                    Comparison::IsEmpty => "is empty",
                    Comparison::IsOneOf { values: some } => {
                        values.extend(some);
                        "is one of"
                    }
                });
            }
            Step::Wait(_) => used.push("wait"),
            Step::Stop(step) => {
                used.push("stop");
                texts.push(&step.message);
            }
        }
    }
    used.extend(people.into_iter().map(|who| match who {
        Who::Me => "me",
        Who::Person { name: _ } => "person",
    }));
    for input in inputs {
        used.push(match input {
            Input::Value(value) => {
                values.push(value);
                "value"
            }
            Input::From(_) => "from",
            Input::Template(template) => {
                texts.push(template);
                "template"
            }
            Input::Blank { ask: _ } => "blank",
        });
    }
    used.extend(
        texts
            .into_iter()
            .flat_map(|text| &text.0)
            .map(|part| match part {
                Part::Text(_) => "words",
                Part::From(_) => "result",
            }),
    );
    while let Some(value) = values.pop() {
        used.push(match value {
            Value::Text(_) => "text",
            Value::Number(_) => "number",
            Value::YesNo(_) => "yes or no",
            Value::List(items) => {
                values.extend(items);
                "list"
            }
            Value::Record(fields) => {
                values.extend(fields.values());
                "record"
            }
        });
    }
    used.into_iter().collect()
}

/// One piece of text in a workflow as it is stored: a value, or a name.
struct Spot {
    at: String,
    is_a_name: bool,
}

impl Spot {
    /// Every piece of text in `value`, which is at `at`.
    fn all(value: &serde_json::Value, at: &str, found: &mut Vec<Self>) {
        match value {
            serde_json::Value::String(_) => found.push(Self {
                at: at.to_owned(),
                is_a_name: false,
            }),
            serde_json::Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    Self::all(item, &format!("{at}/{index}"), found);
                }
            }
            serde_json::Value::Object(fields) => {
                for (name, field) in fields {
                    let at = format!("{at}/{name}");
                    Self::all(field, &at, found);
                    found.push(Self {
                        at,
                        is_a_name: true,
                    });
                }
            }
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            }
        }
    }

    /// `whole` with `words` here, read as Sovra reads a file. Refused when
    /// the text was the name of a kind, a number or a time.
    fn with(&self, whole: &serde_json::Value, words: &str) -> Result<Definition, WorkflowError> {
        let mut changed = whole.clone();
        if self.is_a_name {
            let (of, name) = self.at.rsplit_once('/').expect("a name is in something");
            let fields = changed
                .pointer_mut(of)
                .and_then(serde_json::Value::as_object_mut)
                .expect("the walk found it there");
            let value = fields.remove(name).expect("the walk found it there");
            fields.insert(words.to_owned(), value);
        } else {
            *changed
                .pointer_mut(&self.at)
                .expect("the walk found it there") = words.into();
        }
        Definition::from_json(&changed.to_string())
    }
}

/// Every sentence Sovra has about `definition`, about it as a change of
/// `before`, and about `before` as a change of it.
fn everything_said_of(definition: &Definition, before: &Definition) -> Vec<String> {
    let zone = LocalZone::utc();
    let mut said = Vec::new();
    for actions in [catalogue(), builtin_actions(), ActionCatalogue::default()] {
        let lines = sentences(definition, &actions, &zone);
        said.extend(lines.into_iter().map(|line| line.text));
        let card = can_do_card(definition, &actions, &zone);
        for lines in [
            card.reads,
            card.looks_up,
            card.changes,
            card.sends,
            card.asks,
            card.gives_ai,
        ] {
            said.extend(lines);
        }
        let scene = layout(definition, &actions, &zone);
        said.extend(scene.boxes.into_iter().map(|flow_box| flow_box.sentence));
        let undone = scene.undo_lane.into_iter().flat_map(|lane| lane.items);
        said.extend(undone.map(|item| item.text));
        let findings = check(definition, &actions).findings;
        said.extend(findings.into_iter().map(|finding| finding.message));
        for (was, now) in [(before, definition), (definition, before)] {
            let found = widenings(was, now, &actions);
            said.extend(found.into_iter().map(|widening| widening.words));
            said.extend(new_outside_since(was, now, &actions).sentences);
        }
        for all in [before, definition] {
            said.extend(all_that_reaches_outside(all, &actions).sentences);
        }
        for row in definition.outline() {
            let earlier =
                earlier_results(definition, &actions, row.step.id(), None, Wanted::LookAt);
            let offered = earlier.into_iter().flat_map(|step| step.fields);
            said.extend(offered.map(|result| result.words));
        }
    }
    for row in definition.outline() {
        if let Step::AskMeFirst(ask) = row.step {
            said.push(people_words(&ask.who));
        }
    }
    said
}

#[test]
fn whatever_a_workflow_holds_stands_in_quotes_in_every_sentence_about_it() {
    let definition = one_of_everything();
    let every_kind: BTreeSet<&str> = EVERY_KIND.iter().copied().collect();
    assert_eq!(kinds_used(&definition), every_kind);

    let whole = serde_json::to_value(&definition).unwrap();
    let mut spots = Vec::new();
    Spot::all(&whole, "", &mut spots);
    let mut heard = BTreeSet::new();
    for spot in &spots {
        let said = match spot.with(&whole, PUT_IN_ITS_MOUTH) {
            Ok(changed) => [&definition, &one_step("notify.show")]
                .into_iter()
                .flat_map(|before| everything_said_of(&changed, before))
                .collect(),
            // Why a file cannot be read is a sentence about it too.
            Err(refused) => vec![refused.to_string()],
        };
        for line in said {
            assert!(
                !in_sovras_voice(&line).contains(SWEARS),
                "{} is not in quotes: {line}",
                spot.at
            );
            if line.contains(SWEARS) {
                heard.insert(spot.at.as_str());
            }
        }
    }
    // The walk would prove nothing if it reached nothing.
    for known in [
        "/action",
        "/blank",
        "/blank/ask",
        "/cadence/once_at/at",
        "/fields/0/label",
        "/fields/0/name",
        "/id",
        "/inputs/folder",
        "/message/0/text",
        "/options/0",
        "/person/name",
        "/question/0/text",
        "/template/0/text",
        "/value/text",
        "/values/0/text",
    ] {
        assert!(
            heard.iter().any(|at| at.ends_with(known)),
            "{known} was never said: {heard:#?}"
        );
    }
}

#[test]
fn whoever_acted_and_what_a_stop_says_stand_in_quotes_in_what_became_of_a_run() {
    let named = || Who::Person {
        name: PUT_IN_ITS_MOUTH.to_owned(),
    };
    // A phone says itself what it is called.
    let phone = || ActedFrom::phone(PUT_IN_ITS_MOUTH);
    let mut said = Vec::new();
    for (by, from) in [
        (named(), ActedFrom::ThisComputer),
        (named(), phone()),
        (Who::Me, phone()),
    ] {
        let why = StopReason::ByPerson {
            by: by.clone(),
            from: from.clone(),
        };
        let started = StartedBy::ByHand {
            by: by.clone(),
            from: from.clone(),
            chat: None,
        };
        let everything = crate::workflow_runs::EverythingStopped {
            stop: RunId::from("stop-1"),
            by: by.clone(),
            from: Some(from.clone()),
        };
        said.extend([started.words(), why.words(), everything.words()]);
        for outcome in [
            Outcome::StoppedByStep {
                step: step("end"),
                message: PUT_IN_ITS_MOUTH.to_owned(),
            },
            Outcome::Refused {
                step: step("ask"),
                by,
                from,
            },
            Outcome::Stopped { why },
        ] {
            said.push(outcome.words());
            // Who ended a try, and where, is in what the try adds up to, and
            // not in how it ended as well.
            let early = EndedEarly::of(&RunState::default(), &outcome);
            let tried = Outcome::Trial {
                end: Box::new(outcome),
                would_stop_at: 0,
            };
            match early {
                Some(early) => {
                    assert!(!tried.words().contains(SWEARS), "{}", tried.words());
                    said.push(early.words);
                }
                None => said.push(tried.words()),
            }
        }
    }
    for line in said {
        assert!(line.contains(SWEARS), "{line}");
        assert!(!in_sovras_voice(&line).contains(SWEARS), "{line}");
    }
}

#[test]
fn what_is_refused_is_named_in_quotes_and_a_steps_own_name_not_at_all() {
    let definition = asked_first("notify.show");
    let Step::Do(only) = &definition.steps[1] else {
        panic!("expected a Do step");
    };
    let called = |id: &str| {
        let mut other = only.clone();
        other.id = step(id);
        Step::Do(other)
    };
    let stranger = || step(PUT_IN_ITS_MOUTH);
    let edits = [
        Edit::RemoveStep { step: stranger() },
        Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: called(PUT_IN_ITS_MOUTH),
        },
        Edit::AddStep {
            at: Slot::new(SequenceRef::Then { of: stranger() }, 0),
            step: called("another"),
        },
        Edit::ReplaceStep {
            step: step("only"),
            with: called(PUT_IN_ITS_MOUTH),
        },
    ];
    for edit in &edits {
        let refused = apply_edit(&definition, edit, &catalogue()).expect_err("the edit is refused");
        assert!(!refused.reason.contains(SWEARS), "{refused}");
        // What to call it instead is the helper's to read.
        let said = refused.to_string();
        assert!(!in_sovras_voice(&said).contains(SWEARS), "{said}");
    }
    // A file with a part of that name.
    let mut file = serde_json::to_value(&definition).unwrap();
    file[PUT_IN_ITS_MOUTH] = true.into();
    let refused = Definition::from_json(&file.to_string())
        .expect_err("the file is refused")
        .to_string();
    assert!(refused.contains(SWEARS), "{refused}");
    assert!(!in_sovras_voice(&refused).contains(SWEARS), "{refused}");
}

/// A file's name that would end its quotes and name another folder.
const NOT_THE_NAME: &str = "a.pdf\" from \"Inbox\" into \"Paid";

/// The words that stand between double quotes in `line`.
fn quoted(line: &str) -> Vec<&str> {
    assert_eq!(line.matches('"').count() % 2, 0, "{line}");
    line.split('"').skip(1).step_by(2).collect()
}

#[test]
fn a_quote_inside_a_value_never_reads_as_the_end_of_it() {
    let mut definition = one_step("files.move");
    let Step::Do(moving) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    moving.inputs = BTreeMap::from([
        ("name".to_owned(), Input::Value(Value::text(NOT_THE_NAME))),
        ("folder".to_owned(), Input::Value(Value::text("Archive"))),
        ("replace".to_owned(), Input::Value(Value::YesNo(false))),
    ]);
    let shown = "a.pdf' from 'Inbox' into 'Paid";
    let said = &sentences(&definition, &catalogue(), &LocalZone::utc())[1].text;
    assert_eq!(quoted(said), [shown, "Archive"], "{said}");
    // The same words in text that is put together.
    let Step::Do(moving) = &mut definition.steps[0] else {
        panic!("expected a Do step");
    };
    moving.inputs.insert(
        "name".to_owned(),
        Input::Template(Template::plain(NOT_THE_NAME)),
    );
    let said = &sentences(&definition, &catalogue(), &LocalZone::utc())[1].text;
    assert_eq!(quoted(said), [shown, "Archive"], "{said}");
}

#[test]
fn a_quote_inside_a_value_never_ends_it_in_what_a_yes_covers() {
    // No file is given a name with a double quote in it. An email's subject
    // is whatever its sender wrote.
    let subject = "Invoice\" to the label \"Bin";
    let mut definition = asked_first("mail.move");
    let Step::Do(moving) = &mut definition.steps[1] else {
        panic!("expected a Do step");
    };
    moving
        .inputs
        .insert("subject".to_owned(), Input::Value(Value::text(subject)));
    let mut run = Trial::new(definition);
    let covers = run.open_wait().covers.expect("it stands before a move");
    assert_eq!(
        covers.words(&catalogue()),
        "move the email called \"Invoice' to the label 'Bin\" to the label \"Paid\""
    );
    // What the yes covers, and what the action is given, is the text itself.
    assert_eq!(covers.inputs["subject"], Value::text(subject));
}
