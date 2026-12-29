//! What the pane says while a workflow is built, and first of all afterwards.

use super::super::tests::{act, add, blank, built, list_in, seen, text};
use super::*;
use crate::workflows::{Definition, Edit, StartTime, Value, WorkflowId};

fn made() -> WorkflowId {
    WorkflowId::from("art-1-0")
}

fn every_face() -> Vec<PlanFace> {
    let workflow = made();
    vec![
        PlanFace::Waiting,
        PlanFace::Building { workflow: None },
        PlanFace::Building {
            workflow: Some(workflow.clone()),
        },
        PlanFace::NotMadeYet,
        PlanFace::Built {
            workflow: workflow.clone(),
            known: true,
        },
        PlanFace::StoppedShort {
            workflow,
            known: true,
        },
        PlanFace::Declined,
        PlanFace::Replaced,
        PlanFace::FromBefore,
        PlanFace::StoppedBefore,
        PlanFace::Forgotten,
    ]
}

fn watched<'a>(face: &'a PlanFace, draft: Option<&'a Definition>) -> Watched<'a> {
    Watched {
        face,
        draft,
        quiet: false,
        ai_here: false,
    }
}

fn tell(id: &str) -> Step {
    act(id, "chat.say", &[("text", text("Hello"))])
}

fn wants_a_folder(id: &str) -> Step {
    act(id, "files.list", &[("folder", blank("Which folder?"))])
}

fn from_the_helper(definition: &Definition) -> WorkflowView {
    WorkflowView {
        helper_built: true,
        ..seen(definition)
    }
}

// ---------------------------------------------------------------------------
// While it is built
// ---------------------------------------------------------------------------

#[test]
fn the_building_is_shown_from_the_yes_until_the_workflow_speaks_for_itself() {
    for face in every_face() {
        let shown = watching(&watched(&face, None)).map(|view| view.stands);
        let expected = match face {
            PlanFace::Building { .. } => Some(Building::Going),
            PlanFace::NotMadeYet => Some(Building::NothingYet),
            _ => None,
        };
        assert_eq!(shown, expected, "{face:?}");
    }
}

#[test]
fn each_step_that_comes_gives_one_new_line_to_read_out() {
    let face = PlanFace::Building {
        workflow: Some(made()),
    };
    let said = |steps: &[Edit]| {
        let draft = built(steps);
        let view = watching(&watched(&face, Some(&draft))).unwrap();
        assert_eq!(view.has_steps, !steps.is_empty());
        // In a few words it says how far it is, and the same number.
        let short = if steps.is_empty() {
            "No steps yet."
        } else {
            view.says
                .strip_prefix("Sovra's helper is building it. ")
                .unwrap()
        };
        assert_eq!(view.short, short);
        view.says
    };
    assert_eq!(said(&[]), "Sovra's helper is building it.");
    assert_eq!(
        said(&[add(0, tell("a"))]),
        "Sovra's helper is building it. 1 step so far."
    );
    assert_eq!(
        said(&[add(0, tell("a")), add(1, tell("b"))]),
        "Sovra's helper is building it. 2 steps so far."
    );
    // And the same line for as long as nothing comes.
    assert_eq!(
        watching(&watched(&face, None)).unwrap().says,
        said(&[]),
        "an empty workflow is no news"
    );
}

#[test]
fn after_a_quiet_while_it_says_how_long_this_takes_where_the_ai_is() {
    let going = PlanFace::Building { workflow: None };
    let patience = |face: &PlanFace, quiet, ai_here| {
        watching(&Watched {
            face,
            draft: None,
            quiet,
            ai_here,
        })
        .unwrap()
        .patience
    };
    assert_eq!(patience(&going, false, true), None);
    assert_eq!(
        patience(&going, true, true),
        Some("An AI on your own computer can take a few minutes.")
    );
    assert_eq!(
        patience(&going, true, false),
        Some("This can take a minute.")
    );
    // Nobody is asked to wait for a helper that is not at work.
    assert_eq!(patience(&PlanFace::NotMadeYet, true, true), None);
}

// ---------------------------------------------------------------------------
// The first look
// ---------------------------------------------------------------------------

#[test]
fn what_only_the_person_knows_comes_first_and_only_that_is_counted() {
    // One step that names an action nobody has, before a blank.
    let broken = act("odd", "files.count_all", &[]);
    let mut definition = built(&[add(0, wants_a_folder("list"))]);
    definition.steps.insert(0, broken);
    definition.limits.run_time_ms = 0;
    let view = from_the_helper(&definition);
    assert!(view.report.errors().count() > 1, "{:?}", view.report);
    let look = first_look(&view, None, None, false).unwrap();
    // It starts when it is run, so it is neither on nor off.
    assert_eq!(look.says, "One thing is left for you to choose.");
    let FirstThing::Finish(finding) = look.next else {
        panic!("{look:?}");
    };
    assert_eq!(finding.kind, FindingKind::Blank);
    assert_eq!(finding.step, Some(StepId::from("list")));

    let two = from_the_helper(&built(&[
        add(0, wants_a_folder("one")),
        add(1, wants_a_folder("two")),
    ]));
    let look = first_look(&two, None, None, false).unwrap();
    assert!(look.says.ends_with("2 things are left for you to choose."));
}

#[test]
fn what_is_wrong_is_never_called_something_to_choose() {
    let mut definition = built(&[add(0, tell("say"))]);
    definition.limits.run_time_ms = 0;
    let view = from_the_helper(&definition);
    let look = first_look(&view, None, None, false).unwrap();
    assert!(!look.says.contains("choose"), "{}", look.says);
    assert!(matches!(look.next, FirstThing::Finish(_)));
}

/// No try comes first: one that is run by hand is run, and one that starts by itself is
/// turned on. The desk names no next thing for a finished one that is run by hand.
#[test]
fn a_finished_draft_is_ready_to_be_used() {
    let by_hand = from_the_helper(&built(&[add(0, tell("say"))]));
    for next in [None, Some(NextStep::TurnOn)] {
        let view = WorkflowView {
            next,
            ..by_hand.clone()
        };
        let look = first_look(&view, None, None, false).unwrap();
        assert_eq!(look.says, "It is ready. Press Run to start it.");
        assert_eq!(look.next, FirstThing::Nothing);

        let mut timed = view;
        timed.definition.when = When::AtATime {
            cadence: StartTime::Daily { hour: 9, minute: 0 },
        };
        let look = first_look(&timed, None, None, false).unwrap();
        assert_eq!(
            look.says,
            "It is ready. Switch it on, and it starts by itself."
        );
        assert_eq!(look.next, FirstThing::TurnOn);
    }
    // One whose building stopped is not called ready.
    let stopped = PlanFace::StoppedShort {
        workflow: made(),
        known: false,
    };
    let look = first_look(&by_hand, Some(&stopped), None, false).unwrap();
    assert!(!look.says.contains("ready"), "{}", look.says);
    assert!(look.says.ends_with("You can run it as it is."));

    // On, put to use before, or built by the person alone: it speaks for itself.
    let on = WorkflowView {
        on: true,
        ..by_hand.clone()
    };
    assert_eq!(first_look(&on, None, None, false), None);
    let used = WorkflowView {
        in_use: Some(crate::workflow_desk::InUse {
            hash: by_hand.hash,
            version: 1,
            by: crate::workflow_desk::PersonAt::ThisComputer,
            at: crate::Timestamp(1),
        }),
        ..by_hand
    };
    assert_eq!(first_look(&used, None, None, false), None);
    let own = seen(&built(&[add(0, tell("say"))]));
    assert_eq!(first_look(&own, None, None, false), None);
}

/// The card in the chat and the pane beside it never give two answers.
#[test]
fn the_pane_offers_to_carry_on_exactly_when_the_card_does() {
    let some = from_the_helper(&built(&[add(0, wants_a_folder("list"))]));
    let none = from_the_helper(&built(&[]));
    for face in every_face() {
        for view in [&some, &none] {
            let steps = view.definition.outline().len();
            let carry_on = face.can_carry_on(Some(steps));
            let look = first_look(view, Some(&face), None, carry_on).unwrap();
            assert_eq!(look.next == FirstThing::CarryOn, carry_on, "{face:?}");
        }
    }
    let stopped = |known| PlanFace::StoppedShort {
        workflow: made(),
        known,
    };
    let look = first_look(&some, Some(&stopped(true)), None, true).unwrap();
    assert_eq!(look.says, "Building stopped. What was made is kept.");
    // After Sovra was closed the helper cannot be sent on by a button.
    let look = first_look(&some, Some(&stopped(false)), None, false).unwrap();
    assert!(
        look.says
            .starts_with("Building stopped. What was made is kept. To go on, tell Sovra's helper"),
        "{}",
        look.says
    );
    assert!(matches!(look.next, FirstThing::Finish(_)));
}

/// Seen live: a plan of four lines came to one step, and the card had a tick.
#[test]
fn a_build_that_ended_far_from_its_plan_says_so_and_offers_to_go_on() {
    let face = |known| PlanFace::Built {
        workflow: made(),
        known,
    };
    let view = from_the_helper(&built(&[add(0, wants_a_folder("list"))]));
    let row = WorkflowRow::of(&view);
    let short = FallsShort::of(&face(true), 4, Some(&row)).unwrap();
    assert!(short.can_carry_on());
    let said = short.said_of(&row);
    assert!(
        said.contains("it may not be finished. The plan has 4 lines and this has 1 step so far."),
        "{said}"
    );
    assert!(said.contains("Press Carry on"), "{said}");
    assert!(
        said.ends_with("before you run it.") && !said.contains("off"),
        "it is run by hand: {said}"
    );
    let look = first_look(&view, Some(&face(true)), Some(short), true).unwrap();
    assert_eq!(
        look.says,
        "It may not be finished. The plan has 4 lines and this has 1 step so far."
    );
    assert_eq!(look.next, FirstThing::CarryOn);

    // After Sovra was closed no button sends the helper on: nothing speaks of one.
    let closed = FallsShort::of(&face(false), 4, Some(&row)).unwrap();
    assert!(!closed.can_carry_on());
    assert!(!closed.said_of(&row).contains("Carry on"));
    let look = first_look(&view, Some(&face(false)), Some(closed), false).unwrap();
    assert!(
        look.says
            .starts_with("It may not be finished. The plan has 4 lines")
    );
    assert!(matches!(look.next, FirstThing::Finish(_)));

    // One line can be about when it starts, and one step less is no sign.
    for (lines, steps, says) in [(2, 1, false), (3, 1, true), (4, 3, false), (6, 4, true)] {
        let row = WorkflowRow {
            steps: Some(steps),
            ..row.clone()
        };
        let short = FallsShort::of(&face(true), lines, Some(&row));
        assert_eq!(short.is_some(), says, "{lines} lines, {steps} steps");
    }
    // Not without a step, not of what is on, and of nothing the list does not have.
    for row in [
        WorkflowRow {
            steps: Some(0),
            ..row.clone()
        },
        WorkflowRow {
            steps: None,
            ..row.clone()
        },
        WorkflowRow {
            on: true,
            ..row.clone()
        },
    ] {
        assert_eq!(FallsShort::of(&face(true), 6, Some(&row)), None);
    }
    assert_eq!(FallsShort::of(&face(true), 6, None), None);
    // And only of a build that ended by itself.
    for face in every_face() {
        let ended = matches!(face, PlanFace::Built { .. });
        let short = FallsShort::of(&face, 6, Some(&row));
        assert_eq!(short.is_some(), ended, "{face:?}");
    }
}

#[test]
fn every_blank_is_found_with_its_question_as_it_was_written() {
    let definition = built(&[
        add(0, list_in(Input::Value(Value::text("/home/sam/Invoices")))),
        add(1, wants_a_folder("second")),
    ]);
    assert_eq!(
        to_choose(&definition),
        [ToChoose {
            step: StepId::from("second"),
            input: "folder".to_owned(),
            asks: "Which folder?".to_owned(),
        }]
    );
}

// ---------------------------------------------------------------------------
// What the chat says
// ---------------------------------------------------------------------------

fn chat(says: &[(&str, bool)]) -> Vec<ChatMessage> {
    says.iter()
        .enumerate()
        .map(|(at, (words, person))| {
            let id = format!("m{at}");
            if *person {
                ChatMessage::user(id, *words, "")
            } else {
                ChatMessage::assistant(id, *words, "", Vec::new())
            }
        })
        .collect()
}

#[test]
fn the_foot_of_a_covering_pane_says_what_the_helper_says_now() {
    let now = |says: &[(&str, bool)], going| chat_now(&chat(says), going);
    assert_eq!(now(&[], false), None);
    // The person's own words are not the helper's, nor is an older answer one
    // to them.
    assert_eq!(now(&[("Done.", false), ("Build it", true)], true), None);
    assert_eq!(now(&[("Build it", true), ("  \n", false)], true), None);

    let asked = now(
        &[
            ("Build it", true),
            (
                "I made two steps.\n\n- **Which folder** holds `them`?\n",
                false,
            ),
        ],
        false,
    )
    .unwrap();
    assert_eq!(asked.text, "Which folder holds them?");
    assert!(asked.asks);

    // While it writes, a question mark is not yet a question to answer.
    let going = now(&[("Go", true), ("Which one?", false)], true).unwrap();
    assert!(!going.asks);
    let told = now(&[("Go", true), ("It is ready.", false)], false).unwrap();
    assert!(!told.asks);

    let long = "a".repeat(5_000);
    let cut = now(&[("Go", true), (long.as_str(), false)], false).unwrap();
    assert_eq!(cut.text.chars().count(), MAX_LINE_CHARS + 1);
}

/// Seen with two AIs: the file was read, and the If of the next line never came.
#[test]
fn a_plan_is_compared_when_something_may_be_missing() {
    let list = || list_in(text("/home/sam/invoices"));
    let plan = |lines: usize| ApprovedPlan {
        lines: (1..=lines).map(|line| format!("Line {line}")).collect(),
        assumptions: Vec::new(),
        changed_by_the_person: Vec::new(),
        taken_out_by_the_person: Vec::new(),
    };
    let compared = |lines, workflow: &Definition| {
        ComparePlan::of(&plan(lines), workflow, &crate::workflows::builtin_actions())
    };
    let one = built(&[add(0, list())]);
    let short = compared(3, &one).unwrap();
    assert_eq!((short.lines.len(), short.steps), (3, 1));
    assert_eq!(
        short.unused,
        [StepId::from("list")],
        "nobody reads the list"
    );
    // As many steps as lines, and still nothing is done with what was read.
    let two = built(&[add(0, list()), add(1, tell("tell"))]);
    assert_eq!(compared(2, &two).unwrap().unused, [StepId::from("list")]);
    // What starts it is a line too.
    let alone = built(&[add(0, tell("tell"))]);
    assert_eq!(compared(1, &alone), None);
    assert!(compared(2, &alone).is_some());
    let mut daily = alone;
    daily.when = When::AtATime {
        cadence: StartTime::Daily { hour: 9, minute: 0 },
    };
    assert_eq!(compared(2, &daily), None);
    // A workflow with nothing in it is told of by itself.
    assert_eq!(compared(3, &built(&[])), None);
}

// ---------------------------------------------------------------------------
// The end of a reply
// ---------------------------------------------------------------------------

/// The workflow after a call of the easy form, and what is said of it.
fn said_after(before: &Definition, call: &serde_json::Value) -> (Definition, String) {
    said_after_asking("", before, call)
}

/// The same, where the person `asked` for it.
fn said_after_asking(
    asked: &str,
    before: &Definition,
    call: &serde_json::Value,
) -> (Definition, String) {
    let catalogue = crate::workflows::builtin_actions();
    let zone = LocalZone::utc();
    let on = super::super::On {
        workflow: before,
        catalogue: &catalogue,
        now: crate::Timestamp(1),
        zone: &zone,
        steps_are_all: false,
        told: None,
    };
    let call = super::super::ChangeAsked::of(call.as_object().unwrap());
    let edits = super::super::edits_asked(&call, &on).expect("read").edits;
    let applied = crate::workflows::apply_edits(before, &edits, &catalogue).expect("applied");
    let view = from_the_helper(&applied.definition);
    let called = applied.definition.title.as_str();
    let said = built_words(asked, before, &view, called, &catalogue, &zone);
    (applied.definition, said)
}

fn nothing_yet() -> Definition {
    Definition::draft(made(), "New workflow")
}

/// The two requests of a real person, as they are to be answered.
#[test]
fn a_reply_ends_with_what_the_saved_steps_do() {
    let hello = serde_json::json!({ "name": "Hello", "steps": [
        { "do": "chat.say", "text": "Hello" }
    ] });
    let (hello, said) = said_after(&nothing_yet(), &hello);
    assert_eq!(
        said,
        "\"Hello\" is ready. When you press Run, it will say \"Hello\" in the chat."
    );
    let okay = serde_json::json!({ "steps": [{ "ask": "Are you okay?", "yes": [
        { "do": "chat.say", "text": "Good!" },
        { "ask": "Why?", "id": "why", "answer": "text" },
        { "do": "ai.answer", "id": "more", "question": "Say more about this.",
          "text": "{why.answer}" },
        { "do": "chat.say", "text": "{more.answer}" },
    ] }] });
    let (_, said) = said_after(&hello, &okay);
    assert_eq!(
        said,
        "Done. When you press Run, it will say \"Hello\" and ask \"Are you okay?\". After \
         \"Yes\" it will say \"Good!\", ask \"Why?\", ask the AI \"Say more about this.\" and say \
         the AI's answer; after \"No\" it ends."
    );
}

#[test]
fn an_answer_that_is_kept_is_said_as_that() {
    let lunch = serde_json::json!({ "name": "Lunch", "steps": [
        { "ask": "What did you have for lunch?", "id": "ask", "answer": "text" },
        { "do": "note.save", "title": "Lunch", "text": "{ask.answer}" },
    ] });
    let (_, said) = said_after(&nothing_yet(), &lunch);
    assert_eq!(
        said,
        "\"Lunch\" is ready. When you press Run, it will ask \"What did you have for lunch?\" and \
         save your answer as a note called \"Lunch\"."
    );
}

#[test]
fn only_one_that_starts_by_itself_is_called_off() {
    let water = serde_json::json!({ "name": "Water", "when": "every day at 15:00", "steps": [
        { "do": "notify.show", "title": "Water", "text": "Drink some water." }
    ] });
    let (water, said) = said_after(&nothing_yet(), &water);
    assert!(
        said.starts_with("\"Water\" is ready. Switch it on, and every day at 15:00 it will show"),
        "{said}"
    );
    // The same of what stands over it.
    let look = |workflow: &Definition| {
        first_look(&from_the_helper(workflow), None, None, false)
            .unwrap()
            .says
    };
    assert!(look(&water).contains("Switch it on"));
    let by_hand = serde_json::json!({ "when": "by hand" });
    let (by_hand, said) = said_after(&water, &by_hand);
    assert!(!said.contains("off"), "{said}");
    assert!(!look(&by_hand).contains("off") && !look(&by_hand).contains("on,"));
    // One of the two that still has a blank.
    let open = serde_json::json!({ "steps": [
        { "do": "files.list", "folder": { "blank": "Which folder?" } }
    ] });
    let (timed, _) = said_after(&water, &open);
    assert_eq!(
        look(&timed),
        "It is off until you switch it on. One thing is left for you to choose."
    );
    let (by_hand, _) = said_after(&by_hand, &open);
    assert_eq!(look(&by_hand), "One thing is left for you to choose.");
}

/// A schedule works at once, and a workflow waits for its switch. So the switch is the next
/// thing to do and not a note at the end.
#[test]
fn the_switch_is_said_before_what_it_will_do() {
    const ASKED: &str = "every day at 9 in the morning remind me to drink water";
    let water = |more: serde_json::Value| {
        let mut call = serde_json::json!({ "name": "Water", "when": "every day at 9:00",
            "steps": [{ "do": "chat.say", "id": "say", "text": "Drink water" }] });
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        call
    };
    let (made, said) = said_after_asking(ASKED, &nothing_yet(), &water(serde_json::json!({})));
    assert_eq!(
        said,
        "Your reminder is ready. Switch it on, and every day at 9:00 it will say \
         \"Drink water\" in the chat."
    );
    let (_, said) = said_after(&nothing_yet(), &water(serde_json::json!({})));
    assert!(said.starts_with("\"Water\" is ready. Switch it on, and every day"));
    // The same after a change, for as long as it is off.
    let later = serde_json::json!({ "when": "every day at 10:00" });
    let (_, said) = said_after_asking("at ten please", &made, &later);
    assert_eq!(
        said,
        "Done. Switch it on, and every day at 10:00 it will say \"Drink water\" in the chat."
    );
    // Something is to be filled in first, so that comes before the switch.
    let open = water(serde_json::json!({ "steps": [
        { "do": "files.list", "folder": { "blank": "Which folder?" } }
    ] }));
    let (_, said) = said_after_asking(ASKED, &nothing_yet(), &open);
    assert!(
        said.starts_with("\"Water\" is made. Every day at 9:00, it will"),
        "{said}"
    );
    assert!(
        said.ends_with("It is off until you switch it on."),
        "{said}"
    );
    // One that has more to do than to tell something is called by its name.
    let more = water(serde_json::json!({ "steps": [
        { "ask": "Did you drink?" }, { "do": "chat.say", "text": "Good" }
    ] }));
    let (_, said) = said_after_asking(ASKED, &nothing_yet(), &more);
    assert!(
        said.starts_with("\"Water\" is ready. Switch it on, and"),
        "{said}"
    );
}

/// An AI on the person's own computer took half a minute to read the change it had made and
/// a word at a time to say "Done", after Sovra had already said it.
#[test]
fn a_change_that_does_all_that_was_asked_for_leaves_nothing_to_look_at() {
    let hello = serde_json::json!({ "name": "Hello", "steps": [
        { "id": "say", "say": "Hello" }
    ] });
    let (hello, _) = said_after(&nothing_yet(), &hello);
    let done = |said: &str, call: serde_json::Value| {
        let (now, _) = said_after(&hello, &call);
        let catalogue = crate::workflows::builtin_actions();
        does_all(said, &hello, &now, &catalogue, &LocalZone::utc())
    };
    let asks = "add another block after hello that asks if I'm okay and waits for a respoonse, \
                then if yes say good, ask why and expand";
    let okay = serde_json::json!({ "steps": [{ "ask": "Are you okay?", "yes": [
        { "say": "Good!" },
        { "ask": "Why?", "id": "why", "answer": "text" },
        { "do": "ai.answer", "id": "more", "question": "Reply warmly.", "text": "{why.answer}" },
        { "say": "{more.answer}" },
    ] }] });
    assert!(done(asks, okay));
    // Only a part of it, so the helper is asked to look again.
    let part = serde_json::json!({ "steps": [{ "ask": "Are you okay?" }] });
    assert!(!done(asks, part));

    let at_nine = || serde_json::json!({ "when": "every day at 9:00" });
    assert!(done("make it start every morning at 9", at_nine()));
    assert!(done("can you make it start at 9?", at_nine()));
    assert!(done(
        "call it Morning",
        serde_json::json!({ "name": "Morning" })
    ));
    let hi = serde_json::json!({ "edits": [{ "change": "say", "say": "Hi" }] });
    assert!(done("say hi instead of hello", hi.clone()));
    let without = serde_json::json!({ "edits": [{ "remove": "say" }] });
    assert!(done("take that out", without));

    // A question wants an answer, and two things are not one.
    assert!(!done("start it at 9. what does it do then?", at_nine()));
    assert!(!done(
        "say hi instead, and start it every day at 9",
        hi.clone()
    ));
    assert!(!done("say hi instead, at 9 each day", hi));
    let named = || serde_json::json!({ "name": "Morning" });
    assert!(!done("call it Morning and take out the hello", named()));
    assert!(!done("start it at 9 and call it Morning", at_nine()));
    // The same again is no change at all.
    let catalogue = crate::workflows::builtin_actions();
    assert!(!does_all(
        "start it",
        &hello,
        &hello,
        &catalogue,
        &LocalZone::utc()
    ));
}

/// Seen in the real window: another workflow had the name, the list called this one "Say
/// Hello (2)", and the reply called it "Say Hello".
#[test]
fn a_name_that_two_workflows_have_is_said_as_the_list_shows_it() {
    let call = serde_json::json!({ "name": "Say Hello", "steps": [
        { "do": "chat.say", "id": "say", "text": "Hello" }
    ] });
    let (hello, _) = said_after(&nothing_yet(), &call);
    let said = |before: &Definition, now: &Definition| {
        let catalogue = crate::workflows::builtin_actions();
        let view = from_the_helper(now);
        let zone = LocalZone::utc();
        built_words("", before, &view, "Say Hello (2)", &catalogue, &zone)
    };
    assert_eq!(
        said(&nothing_yet(), &hello),
        "\"Say Hello (2)\" is ready. When you press Run, it will say \"Hello\" in the chat."
    );
    let was = Definition {
        title: "Greeting".to_owned(),
        ..hello.clone()
    };
    assert_eq!(
        said(&was, &hello),
        "Done. It is called \"Say Hello (2)\" now."
    );
}

/// On, with something new in it: what starts by itself is the version from before, so the
/// reply does not sound as if the change were in use.
#[test]
fn a_change_that_is_not_live_yet_is_said_to_be_so() {
    let water = serde_json::json!({ "name": "Water", "when": "every day at 15:00", "steps": [
        { "do": "chat.say", "text": "Drink some water." }
    ] });
    let (water, _) = said_after(&nothing_yet(), &water);
    let said = |waits_to_go_live| {
        let view = WorkflowView {
            on: true,
            waits_to_go_live,
            ..from_the_helper(&water)
        };
        let catalogue = crate::workflows::builtin_actions();
        built_words(
            "",
            &nothing_yet(),
            &view,
            "Water",
            &catalogue,
            &LocalZone::utc(),
        )
    };
    assert!(said(true).ends_with("This is not live yet. Press Make it live to use it."));
    let live = said(false);
    assert!(!live.contains("live") && !live.contains("off"), "{live}");
}

/// A change to one that is on and sends something waits. It is said as what it would be,
/// and never as done.
#[test]
fn a_change_that_waits_is_said_as_what_it_would_be() {
    let water = serde_json::json!({ "name": "Water", "when": "every day at 15:00", "steps": [
        { "do": "notify.show", "id": "show", "title": "Water", "text": "Drink some water." },
        { "do": "chat.say", "id": "bye", "text": "Bye" },
    ] });
    let (water, _) = said_after(&nothing_yet(), &water);
    let waits = |call: &serde_json::Value| {
        let (would_be, _) = said_after(&water, call);
        let catalogue = crate::workflows::builtin_actions();
        waiting_words(&water, &would_be, &catalogue, &LocalZone::utc())
    };
    let call = serde_json::json!({ "edits": [{ "remove": "bye" }], "when": "every day at 16:00" });
    assert_eq!(
        waits(&call),
        "This change waits for you, and nothing is changed yet. Once you press Keep: every day \
         at 16:00, it will show a notification called \"Water\" saying \"Drink some water.\". \
         It will no longer say \"Bye\" in the chat."
    );
    assert_eq!(
        waits(&serde_json::json!({ "name": "Tea" })),
        "This change waits for you, and nothing is changed yet. Press Keep to call it \"Tea\"."
    );
}

#[test]
fn what_is_gone_or_still_open_is_said_and_a_new_name_is_all_there_is_to_a_new_name() {
    let two = serde_json::json!({ "name": "Two", "steps": [
        { "do": "files.list", "folder": { "blank": "Which folder holds your invoices?" } },
        { "do": "chat.say", "text": "Bye" },
    ] });
    let (two, said) = said_after(&nothing_yet(), &two);
    assert!(said.starts_with("\"Two\" is made."), "{said}");
    assert!(
        said.ends_with("Still for you to fill in: \"Which folder holds your invoices?\"."),
        "{said}"
    );
    let bye = two.steps[1].id().clone();
    let (_, said) = said_after(&two, &serde_json::json!({ "edits": [{ "remove": bye }] }));
    assert!(
        said.contains("It will no longer say \"Bye\" in the chat."),
        "{said}"
    );
    let (_, said) = said_after(&two, &serde_json::json!({ "name": "Three" }));
    assert_eq!(said, "Done. It is called \"Three\" now.");
}

/// Many steps are counted, a question that ends the workflow on a no says so, and what an
/// earlier step gave is called by its name.
#[test]
fn a_long_workflow_is_said_shortly() {
    let say = |text: &str| serde_json::json!({ "do": "chat.say", "text": text });
    let steps: Vec<_> = (1..=7)
        .map(|number| say(&format!("Line {number}")))
        .collect();
    let (_, said) = said_after(&nothing_yet(), &serde_json::json!({ "steps": steps }));
    assert!(
        said.ends_with(
            "it will say \"Line 1\", say \"Line 2\", say \"Line 3\", say \"Line 4\" and do 3 \
             more things."
        ),
        "{said}"
    );
    let asks = serde_json::json!({ "steps": [
        { "do": "files.list", "id": "list", "folder": "/home/sam/Invoices" },
        { "ask": "Is that right?" },
        { "if": "{list.count}", "is_more_than": 5,
          "then": [{ "do": "chat.say", "text": "There are {list.count}." }] },
    ] });
    let (_, said) = said_after(&nothing_yet(), &asks);
    assert!(
        said.contains(
            "ask \"Is that right?\" and after a yes say \"There are [the number of files].\" in \
             the chat if the number of files is more than 5."
        ),
        "{said}"
    );
}
