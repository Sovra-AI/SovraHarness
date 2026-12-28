use super::super::check::check;
use super::super::definition::{
    DoStep, FieldKind, FormField, OnExpiry, StopStep, WaitStep, WorkflowId,
};
use super::super::edit::apply_edits;
use super::super::start_time::{StartDay, StartTime};
use super::super::{builtin_actions, testing};
use super::*;

fn id(name: &str) -> StepId {
    StepId::from(name)
}

fn act(name: &str, action: BuiltinAction, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id(name),
        action: action.action_name(),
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

fn say(name: &str, words: &str) -> Step {
    act(name, BuiltinAction::ChatSay, &[("text", text(words))])
}

fn ask(name: &str, question: &str, answer: AskKind) -> Step {
    Step::AskMeFirst(AskStep {
        id: id(name),
        question: Template::plain(question),
        answer,
        who: vec![Who::Me],
        expires_after_ms: 3_600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn yes_or_no() -> AskKind {
    AskKind::Choice {
        options: vec![YES.to_owned(), NO.to_owned()],
    }
}

fn on_a_yes(name: &str, of: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: id(name),
        left: Reference::new(of, [CHOICE]),
        test: Comparison::Equals { value: text(YES) },
        then,
        otherwise,
    })
}

fn own_words(name: &str, question: &str) -> Step {
    ask(
        name,
        question,
        AskKind::Form {
            fields: vec![FormField {
                name: "said".to_owned(),
                label: question.to_owned(),
                kind: FieldKind::Text,
            }],
        },
    )
}

/// "Say hello, ask if I'm okay. If I say yes, say good, ask why and expand on
/// it": the workflow in the design.
fn checks_in() -> Definition {
    let mut workflow = Definition::draft(WorkflowId::from("w"), "Check in on me");
    workflow.steps = vec![
        say("hello", "Hello"),
        ask("okay", "Are you okay?", yes_or_no()),
        on_a_yes(
            "if",
            "okay",
            vec![
                say("good", "Good!"),
                own_words("why", "Why?"),
                act(
                    "reply",
                    BuiltinAction::AiAnswer,
                    &[
                        ("question", text("Reply warmly")),
                        ("text", Input::From(Reference::new("why", ["said"]))),
                    ],
                ),
            ],
            Vec::new(),
        ),
    ];
    workflow
}

fn of(workflow: &Definition) -> Board {
    let catalogue = builtin_actions();
    board(
        workflow,
        &catalogue,
        &check(workflow, &catalogue),
        &LocalZone::utc(),
    )
}

fn titles(board: &Board) -> Vec<&str> {
    board
        .cards()
        .iter()
        .map(|card| card.title.as_str())
        .collect()
}

fn top(index: usize) -> Slot {
    Slot::new(SequenceRef::Top, index)
}

#[test]
fn a_yes_or_no_question_and_its_if_are_one_card_with_two_paths() {
    let board = of(&checks_in());
    assert_eq!(board.start.words, "When I press Run");
    assert!(board.start.by_hand);
    assert_eq!(
        titles(&board),
        [
            "Say something",
            "Ask me",
            "Say something",
            "Ask me",
            "Ask the AI"
        ]
    );
    let card = board.card(&id("okay")).expect("the question has a card");
    assert_eq!(card.pair, Some(id("if")));
    assert_eq!(line_words(&card.line), "\u{201c}Are you okay?\u{201d}");
    // The If has no card of its own, and is found on the question's.
    assert_eq!(board.card(&id("if")), Some(card));
    let fork = card.fork.as_ref().expect("two paths");
    assert_eq!((fork.yes.cards.len(), fork.no.cards.len()), (3, 0));
    assert_eq!(
        fork.no.end,
        Some(Slot::new(SequenceRef::Otherwise { of: id("if") }, 0))
    );
    assert_eq!(card.cards_inside(), 3);
}

#[test]
fn anything_else_an_if_looks_at_is_a_card_of_its_own() {
    // Another pair of answers, another answer looked for, and a go-ahead.
    let other_options = AskKind::Choice {
        options: vec!["Red".to_owned(), "Blue".to_owned()],
    };
    let three = AskKind::Choice {
        options: vec![YES.to_owned(), NO.to_owned(), "Later".to_owned()],
    };
    for answer in [other_options, three, AskKind::Approval] {
        let mut workflow = Definition::draft(WorkflowId::from("w"), "Mine");
        workflow.steps = vec![
            ask("which", "Which?", answer.clone()),
            on_a_yes("if", "which", vec![say("a", "A")], Vec::new()),
        ];
        let board = of(&workflow);
        assert_eq!(titles(&board), ["Ask me", "Choose a path", "Say something"]);
        assert_eq!(board.card(&id("which")).unwrap().pair, None, "{answer:?}");
    }
    let mut workflow = checks_in();
    // Something comes between the two.
    workflow.steps.insert(2, say("between", "Wait"));
    assert_eq!(
        titles(&of(&workflow))[..4],
        ["Say something", "Ask me", "Say something", "Choose a path"]
    );
    // The question right before it is not the one it looks at.
    let mut workflow = checks_in();
    workflow
        .steps
        .insert(2, ask("sure", "Are you sure?", yes_or_no()));
    let board = of(&workflow);
    assert_eq!(board.card(&id("sure")).unwrap().pair, None);
    assert_eq!(board.card(&id("if")).unwrap().step, id("if"));
}

#[test]
fn no_place_is_offered_between_a_question_and_its_own_paths() {
    let workflow = checks_in();
    let board = of(&workflow);
    assert!(board.has_place(&top(0)) && board.has_place(&top(1)));
    assert!(!board.has_place(&top(2)), "between the question and its If");
    assert!(board.has_place(&top(3)));
    assert_eq!(board.after(&id("okay")), Some(top(3)));
    assert_eq!(board.after(&id("hello")), Some(top(1)));
    // Every place that is offered is one, and every one of them is accepted.
    let catalogue = builtin_actions();
    for place in board.places() {
        assert!(
            workflow.has_slot(&place) && board.has_place(&place),
            "{place:?}"
        );
        let edit = Edit::AddStep {
            at: place.clone(),
            step: say("new", "Something new"),
        };
        let made = apply_edits(&workflow, &[edit], &catalogue)
            .unwrap_or_else(|refused| panic!("{place:?}: {}", refused.reason))
            .definition;
        assert!(of(&made).card(&id("new")).is_some());
        // The question keeps its paths wherever a step was added.
        assert_eq!(of(&made).card(&id("okay")).unwrap().pair, Some(id("if")));
    }
    // A new step goes to the end of the first path, where a person would go on.
    assert_eq!(
        board.end(),
        Some(Slot::new(SequenceRef::Then { of: id("if") }, 3))
    );
}

#[test]
fn a_card_goes_up_and_down_by_one_place_and_through_the_paths() {
    let mut workflow = checks_in();
    workflow.steps.push(say("bye", "Bye"));
    let board = of(&workflow);
    assert_eq!(
        board.next_place(&id("hello"), true),
        None,
        "it is the first"
    );
    assert_eq!(board.next_place(&id("okay"), true), Some(top(0)));
    assert_eq!(board.next_place(&id("okay"), false), Some(top(4)));
    assert_eq!(board.next_place(&id("bye"), false), None, "it is the last");
    // The last place of the last path comes right before what follows it.
    let up = board.next_place(&id("bye"), true).unwrap();
    assert!(
        matches!(&up.sequence, SequenceRef::Otherwise { of } if *of == id("if")),
        "{up:?}"
    );
    assert_eq!(board.next_place(&id("nobody"), true), None);
}

#[test]
fn a_card_with_two_paths_moves_and_goes_as_one() {
    let mut workflow = checks_in();
    workflow.steps.push(say("bye", "Bye"));
    let catalogue = builtin_actions();
    let after = |to: &Slot| {
        let edits = of(&workflow).moves(&id("okay"), to);
        assert_eq!(edits.len(), 2, "{to:?}");
        apply_edits(&workflow, &edits, &catalogue)
            .unwrap_or_else(|refused| panic!("{to:?}: {}", refused.reason))
            .definition
    };
    let order = |workflow: &Definition| -> Vec<String> {
        workflow
            .steps
            .iter()
            .map(|step| step.id().to_string())
            .collect()
    };
    assert_eq!(order(&after(&top(0))), ["okay", "if", "hello", "bye"]);
    assert_eq!(order(&after(&top(4))), ["hello", "bye", "okay", "if"]);
    for to in [top(0), top(4)] {
        assert_eq!(
            of(&after(&to)).card(&id("okay")).unwrap().pair,
            Some(id("if"))
        );
    }
    let board = of(&workflow);
    // Where it is already, inside itself, and where nothing can be.
    for nowhere in [
        top(1),
        top(3),
        top(2),
        Slot::new(SequenceRef::Then { of: id("if") }, 0),
        Slot::new(SequenceRef::Otherwise { of: id("if") }, 0),
    ] {
        assert_eq!(
            board.moves(&id("okay"), &nowhere),
            Vec::new(),
            "{nowhere:?}"
        );
    }
    // Into a path of another card.
    let into = Slot::new(SequenceRef::Otherwise { of: id("if") }, 0);
    let edits = board.moves(&id("bye"), &into);
    let made = apply_edits(&workflow, &edits, &catalogue)
        .unwrap()
        .definition;
    assert_eq!(made.sequence(&into.sequence).unwrap().len(), 1);

    let gone = apply_edits(&workflow, &board.removal(&id("okay")), &catalogue)
        .unwrap()
        .definition;
    assert_eq!(order(&gone), ["hello", "bye"]);
    assert_eq!(board.removal(&id("bye")).len(), 1);
}

#[test]
fn a_chip_says_what_it_is_and_which_when_there_are_two() {
    let board = of(&checks_in());
    let reply = board.card(&id("reply")).unwrap();
    assert_eq!(
        reply.line,
        [
            Piece::Words("Reply warmly Looks at ".to_owned()),
            Piece::Chip {
                words: "your answer to \u{201c}Why?\u{201d}".to_owned(),
                hue: Hue::Ask
            }
        ]
    );
    // With one question there is nothing to tell apart.
    let mut workflow = Definition::draft(WorkflowId::from("w"), "Mine");
    workflow.steps = vec![
        own_words("why", "Why?"),
        act(
            "say",
            BuiltinAction::ChatSay,
            &[(
                "text",
                Input::Template(Template(vec![
                    Part::Text("You wrote ".to_owned()),
                    Part::From(Reference::new("why", ["said"])),
                ])),
            )],
        ),
        act(
            "look",
            BuiltinAction::FilesList,
            &[("folder", text("/home/sam/Inbox"))],
        ),
        act(
            "look2",
            BuiltinAction::FilesList,
            &[("folder", text("/home/sam/Paid"))],
        ),
        Step::If(IfStep {
            id: id("many"),
            left: Reference::new("look2", ["count"]),
            test: Comparison::IsMoreThan {
                value: Input::Value(Value::number(3)),
            },
            then: vec![act(
                "note",
                BuiltinAction::NoteSave,
                &[
                    ("title", Input::From(Reference::new("look2", ["files"]))),
                    ("text", text("Many")),
                ],
            )],
            otherwise: Vec::new(),
        }),
    ];
    let board = of(&workflow);
    let line = |name: &str| line_words(&board.card(&id(name)).unwrap().line);
    assert_eq!(line("say"), "\u{201c}You wrote your answer\u{201d}");
    assert_eq!(line("look"), "Inbox");
    assert_eq!(line("many"), "If the number of files is more than 3");
    assert_eq!(line("note"), "the files (2)");
}

#[test]
fn every_kind_of_step_has_a_plain_name_and_no_number() {
    let workflow = testing::invoices();
    for workflow in [workflow, checks_in()] {
        let board = of(&workflow);
        let steps = workflow.outline().len();
        let pairs = board
            .cards()
            .iter()
            .filter(|card| card.pair.is_some())
            .count();
        // Every step is on exactly one card.
        assert_eq!(board.cards().len() + pairs, steps);
        for card in board.cards() {
            assert_ne!(card.title.trim(), "");
            for words in std::iter::once(&card.title).chain(&card.needs) {
                assert!(
                    !words
                        .to_lowercase()
                        .split("step ")
                        .skip(1)
                        .any(|rest| rest.starts_with(|letter: char| letter.is_ascii_digit())),
                    "{words}"
                );
            }
        }
    }
    let named = |wait: WaitFor| {
        let mut workflow = Definition::draft(WorkflowId::from("w"), "Mine");
        workflow.steps = vec![Step::Wait(WaitStep { id: id("w"), wait })];
        of(&workflow).card(&id("w")).unwrap().title.clone()
    };
    assert_eq!(named(WaitFor::Duration { ms: 600_000 }), "Wait 10 minutes");
    let mut workflow = checks_in();
    workflow
        .editor
        .labels
        .insert(id("hello"), "Greet me".to_owned());
    assert_eq!(titles(&of(&workflow))[0], "Greet me");
}

#[test]
fn a_card_says_what_it_still_needs_in_its_own_words() {
    let mut workflow = Definition::draft(WorkflowId::from("w"), "Mine");
    workflow.steps = vec![
        act(
            "tell",
            BuiltinAction::ChatSay,
            &[(
                "text",
                Input::Blank {
                    ask: "What should it say?".to_owned(),
                },
            )],
        ),
        act(
            "move",
            BuiltinAction::FilesMove,
            &[
                ("file", text("a.pdf")),
                ("from", text("/home/sam/Inbox")),
                ("into", text("/home/sam/Paid")),
                ("replace", Input::Value(Value::YesNo(true))),
            ],
        ),
        act(
            "late",
            BuiltinAction::ChatSay,
            &[("text", Input::From(Reference::new("tell", ["nothing"])))],
        ),
    ];
    let board = of(&workflow);
    assert_eq!(
        board.card(&id("tell")).unwrap().needs,
        ["What should it say?"]
    );
    let needs = &board.card(&id("move")).unwrap().needs;
    assert!(needs[0].starts_with("This cannot be undone"), "{needs:?}");
    let needs = &board.card(&id("late")).unwrap().needs;
    assert!(
        needs.iter().any(|need| need.starts_with("This step uses")
            && need.contains("\u{201c}Say something\u{201d}")),
        "{needs:?}"
    );
}

#[test]
fn nothing_can_be_added_after_the_end() {
    let stop = |name: &str| {
        Step::Stop(StopStep {
            id: id(name),
            message: Template::plain("Done"),
        })
    };
    let mut workflow = checks_in();
    let Step::If(paths) = &mut workflow.steps[2] else {
        panic!("the sample has an If there");
    };
    paths.otherwise.push(stop("no"));
    let board = of(&workflow);
    let fork = board.card(&id("okay")).unwrap().fork.as_ref().unwrap();
    assert!(!fork.no.goes_on() && fork.yes.goes_on() && board.top.goes_on());
    // Before the end there is always room.
    assert!(board.has_place(&fork.no.cards[0].slot));
    let Step::If(paths) = &mut workflow.steps[2] else {
        panic!("the sample has an If there");
    };
    paths.then.push(stop("yes"));
    let board = of(&workflow);
    assert_eq!((board.top.end.clone(), board.end()), (None, None));
}

#[test]
fn a_start_time_reads_like_a_person_says_it() {
    let words = |cadence| start_words(When::AtATime { cadence });
    assert_eq!(
        words(StartTime::Weekly {
            weekday: StartDay::Monday,
            hour: 9,
            minute: 0
        }),
        "Every Monday at 9:00"
    );
    assert_eq!(
        words(StartTime::Weekdays {
            hour: 8,
            minute: 30
        }),
        "Every weekday at 8:30"
    );
    assert_eq!(
        words(StartTime::Daily {
            hour: 18,
            minute: 0
        }),
        "Every day at 18:00"
    );
    assert_eq!(words(StartTime::EveryHours { hours: 1 }), "Every hour");
}

#[test]
fn a_place_is_named_by_what_is_before_it() {
    let board = of(&checks_in());
    let yes = |index| Slot::new(SequenceRef::Then { of: id("if") }, index);
    assert_eq!(board.place_words(&top(0)), "at the start");
    assert_eq!(board.place_words(&top(1)), "after Say something");
    assert_eq!(board.place_words(&top(3)), "after both paths of Ask me");
    assert_eq!(
        board.place_words(&yes(0)),
        "at the start of the Yes path of Ask me"
    );
    assert_eq!(
        board.place_words(&yes(3)),
        "after Ask the AI, on the Yes path"
    );
}

#[test]
fn a_run_fades_the_path_it_did_not_take() {
    let workflow = checks_in();
    let board = of(&workflow);
    let steps = |states: &[(&str, StepState)]| -> Vec<StepView> {
        states
            .iter()
            .map(|(name, state)| StepView {
                step: id(name),
                number: String::new(),
                depth: 0,
                state: *state,
                tries: 1,
                started_at: None,
                ended_at: None,
                why: None,
                would: None,
                exchange: None,
                gave: None,
            })
            .collect()
    };
    let no = SequenceRef::Otherwise { of: id("if") };
    let yes = SequenceRef::Then { of: id("if") };
    let faded = |states: &[(&str, StepState)]| board.way_of(&steps(states)).not_taken;
    // Nothing was decided yet, or the run ended before it was.
    assert!(faded(&[("good", StepState::NotYet)]).is_empty());
    assert!(faded(&[("good", StepState::NotReached)]).is_empty());
    // The empty path is known by the one that was taken, and the other way.
    assert_eq!(faded(&[("good", StepState::Running)]), BTreeSet::from([no]));
    assert_eq!(
        faded(&[("good", StepState::Skipped)]),
        BTreeSet::from([yes])
    );
}

#[test]
fn nothing_after_an_open_question_counts_as_gone() {
    // Yes says something, no is empty, and both come together.
    let mut workflow = Definition::draft(WorkflowId::from("w"), "Say hello");
    workflow.steps = vec![
        ask("ask", "Are you okay?", yes_or_no()),
        on_a_yes("if", "ask", vec![say("good", "Good!")], Vec::new()),
    ];
    let board = of(&workflow);
    let way = |ask: StepState, good: StepState| {
        let one = |name: &str, state| StepView {
            step: id(name),
            number: String::new(),
            depth: 0,
            state,
            tries: 1,
            started_at: None,
            ended_at: None,
            why: None,
            would: None,
            exchange: None,
            gave: None,
        };
        board.way_of(&[one("ask", ask), one("good", good)])
    };
    let yes = SequenceRef::Then { of: id("if") };
    let no = SequenceRef::Otherwise { of: id("if") };

    // While it waits, neither path was gone, and the empty one least of all.
    for open in [
        StepState::NotYet,
        StepState::Running,
        StepState::Waiting,
        StepState::NeedsYou,
        StepState::NobodyAnswered,
        StepState::NotReached,
    ] {
        assert_eq!(
            way(open, StepState::NotYet),
            RunPaths::default(),
            "{open:?}"
        );
        assert_eq!(way(open, StepState::NotReached), RunPaths::default());
    }
    // The moment between the answer and the step it leads to.
    assert_eq!(way(StepState::Done, StepState::NotYet), RunPaths::default());

    let on_the_way = way(StepState::Done, StepState::Running);
    assert_eq!(on_the_way.taken, BTreeSet::from([yes.clone()]));
    assert_eq!(on_the_way.not_taken, BTreeSet::from([no.clone()]));
    assert!(on_the_way.to_the_end.is_empty());

    let said_yes = way(StepState::Done, StepState::Done);
    assert_eq!(
        said_yes.to_the_end,
        BTreeSet::from([SequenceRef::Top, yes.clone()])
    );
    let said_no = way(StepState::Done, StepState::Skipped);
    assert_eq!(said_no.taken, BTreeSet::from([no.clone()]));
    assert_eq!(said_no.not_taken, BTreeSet::from([yes]));
    assert_eq!(said_no.to_the_end, BTreeSet::from([SequenceRef::Top, no]));
}

#[test]
fn the_largest_workflow_is_worked_out_at_once() {
    let mut workflow = Definition::draft(WorkflowId::from("w"), "Large");
    workflow.steps = (0..50)
        .flat_map(|at| {
            let ask_id = format!("ask{at}");
            [
                ask(&ask_id, "Go on?", yes_or_no()),
                on_a_yes(
                    &format!("if{at}"),
                    &ask_id,
                    vec![say(&format!("a{at}"), "A")],
                    vec![say(&format!("b{at}"), "B")],
                ),
            ]
        })
        .collect();
    let catalogue = builtin_actions();
    let report = check(&workflow, &catalogue);
    let begun = std::time::Instant::now();
    let board = board(&workflow, &catalogue, &report, &LocalZone::utc());
    assert_eq!(board.cards().len(), 150);
    assert!(begun.elapsed() < std::time::Duration::from_millis(250));
}
