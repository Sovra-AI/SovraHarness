//! Where a person was when they acted: what a run's history says of it, and
//! that a history written before it was recorded is still the same history.

use serde_json::json;

use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::store::{RunEnding, RunIndex, RunSummary};
use crate::workflows::testing::Trial;
use crate::workflows::trial_report::trial_result;
use crate::workflows::view::run_view;

fn sams_phone() -> ActedFrom {
    ActedFrom::phone("Sam's phone")
}

fn sam() -> Who {
    Who::Person {
        name: "Sam".to_owned(),
    }
}

/// Reads a journal that was written before this Sovra: each line as it was
/// saved, with the hash it had then. Every line must read back as the same
/// letters under the same hash, and the whole must load.
pub(super) fn read_as_written(lines: &[(&str, &str)]) -> (Vec<JournalEntry>, RunState) {
    let entries: Vec<JournalEntry> = lines
        .iter()
        .map(|(saved, hash)| {
            let entry: JournalEntry = serde_json::from_str(saved).unwrap();
            assert_eq!(serde_json::to_string(&entry).unwrap(), *saved);
            assert_eq!(entry.hash().to_hex(), *hash, "{saved}");
            entry
        })
        .collect();
    let head = JournalHead {
        count: u64::try_from(entries.len()).unwrap(),
        last: entries.last().map(JournalEntry::hash),
    };
    let state = load(&entries, &head).unwrap();
    assert_eq!(state.rejected(), []);
    (entries, state)
}

/// A question that was answered no, before a history said from where. The
/// lines and the hashes are what Sovra wrote then.
const ANSWERED_NO_BEFORE: [(&str, &str); 4] = [
    (
        r#"{"run":"run-1","seq":0,"owner":1,"at":1000,"event":{"started":{"run":"run-1","workflow":"one-step","definition":"e397aca97cccc8c8af7e03db0d1c37ee2d169925fae82550a7a094869db76ccd","trigger":"hand:press-1","input":{},"started_by":{"by_hand":{"by":"me"}},"run_time_ms":3600000,"actions":{"notify.show":{"class":"repeat_safe","leaves_computer":false,"undo":null,"inputs":{"message":{"shape":"text","required":true}}}}}}}"#,
        "440c80f75ecd49471b3f9c6f0512fff3997c6292eef7d96b051d76a742e7ee2c",
    ),
    (
        r#"{"run":"run-1","seq":1,"prev":"440c80f75ecd49471b3f9c6f0512fff3997c6292eef7d96b051d76a742e7ee2c","owner":1,"at":1000,"event":{"wait_opened":{"wait":{"step":"ask","about":{"question":{"round":1}}},"asked":{"question":{"text":"Go ahead?","answer":"approval"}},"covers":{"step":"only","action":"notify.show","connection":null,"inputs":{"message":{"text":"Hello"}},"class":"repeat_safe","leaves_computer":false,"undo":null},"content":"fd999cf2709057d68e91f1cc16b79297d24ad607faeb3fc3d3f2a278e916250f","who":["me"],"expiry":{"at":601000,"then":"refuse"}}}}"#,
        "0c3d0a4790d829fefe302bd1e323c10414f2acb45e78547b49bc182731d9d949",
    ),
    (
        r#"{"run":"run-1","seq":2,"prev":"0c3d0a4790d829fefe302bd1e323c10414f2acb45e78547b49bc182731d9d949","owner":1,"at":1000,"event":{"wait_answered":{"wait":{"step":"ask","about":{"question":{"round":1}}},"by":"me","answer":"no","content":"fd999cf2709057d68e91f1cc16b79297d24ad607faeb3fc3d3f2a278e916250f"}}}"#,
        "b982736e8b0b78b21478c48b889a870edb8cabf6a92c7f7c57b6281631b7117c",
    ),
    (
        r#"{"run":"run-1","seq":3,"prev":"b982736e8b0b78b21478c48b889a870edb8cabf6a92c7f7c57b6281631b7117c","owner":1,"at":1000,"event":{"finished":{"outcome":{"refused":{"step":"ask","by":"me"}}}}}"#,
        "7241f726834d5a869abbe2e6fa263d1688e67e55fd3db74229c0dd24294a9e0a",
    ),
];

/// A run that was stopped by hand, from the same time.
const STOPPED_BEFORE: [(&str, &str); 3] = [
    (
        r#"{"run":"run-1","seq":0,"owner":1,"at":1000,"event":{"started":{"run":"run-1","workflow":"one-step","definition":"a3e3442ce601ca46aff83baf2f500de12dd8631fa7b439ec92a2af9a753f526e","trigger":"hand:press-1","input":{},"started_by":{"by_hand":{"by":"me"}},"run_time_ms":3600000,"actions":{"notify.show":{"class":"repeat_safe","leaves_computer":false,"undo":null,"inputs":{"message":{"shape":"text","required":true}}}}}}}"#,
        "fd38359cf4a13c4e52315e899426c4b33ff46acbb798b26d4189b3f2e2c3f554",
    ),
    (
        r#"{"run":"run-1","seq":1,"prev":"fd38359cf4a13c4e52315e899426c4b33ff46acbb798b26d4189b3f2e2c3f554","owner":1,"at":1000,"event":{"stopped":{"by":"me"}}}"#,
        "eec9deceb0fbcb89c066a61de9dcee2d6e050e329f1192c1de923d39b4c0cccd",
    ),
    (
        r#"{"run":"run-1","seq":2,"prev":"eec9deceb0fbcb89c066a61de9dcee2d6e050e329f1192c1de923d39b4c0cccd","owner":1,"at":1000,"event":{"finished":{"outcome":{"stopped":{"why":{"by_person":{"by":"me"}}}}}}}"#,
        "a4d91c36bc050fdd3e260e960f216548bc31878c5fadd1b4aec0c48dab109118",
    ),
];

#[test]
fn a_history_written_before_this_reads_the_same_under_the_same_hashes() {
    let (old, state) = read_as_written(&ANSWERED_NO_BEFORE);
    assert_eq!(
        state.outcome(),
        Some(&Outcome::Refused {
            step: StepId::from("ask"),
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        })
    );
    // It is also what a run at this computer writes today, to the letter.
    let mut today = Trial::new(asked_first("notify.show"));
    let wait = today.open_wait();
    today.answer(&wait, Answer::No);
    today.act();
    assert_eq!(today.entries, old);

    let (old, state) = read_as_written(&STOPPED_BEFORE);
    assert_eq!(
        state.started_by(),
        Some(&StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        })
    );
    let mut today = Trial::new(one_step("notify.show"));
    today.write(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    });
    today.act();
    assert_eq!(today.entries, old);
    let saved = serde_json::to_string(&today.entries).unwrap();
    assert!(!saved.contains("from"), "{saved}");
}

#[test]
fn a_phones_answer_is_the_persons_own_and_the_history_says_where_it_came_from() {
    let mut run = Trial::new(asked_first("message.send"));
    let wait = run.open_wait();
    let answer = |by: Who, from: ActedFrom| RunEvent::WaitAnswered {
        wait: wait.wait.clone(),
        by,
        from,
        answer: Answer::Yes,
        content: wait.content,
    };
    // The question is put to the person this Sovra belongs to. Where someone
    // else was does not make them that person.
    let refused = run
        .state()
        .entry(1, Timestamp(run.now), answer(sam(), sams_phone()));
    assert_eq!(
        run.state().check(&refused),
        Err(WorkflowError::NotAllowedToAnswer)
    );
    // On their phone they are that person still, and the step goes ahead.
    let here = run.state().entry(
        1,
        Timestamp(run.now),
        answer(Who::Me, ActedFrom::ThisComputer),
    );
    run.write(answer(Who::Me, sams_phone()));
    let there = run.entries.last().unwrap();
    assert_eq!(there.prev, here.prev);
    assert_ne!(there.hash(), here.hash());
    assert_eq!(run.run_step().step, StepId::from("only"));
    assert_eq!(
        run.state().wait(&wait.wait).unwrap().end,
        Some(WaitEnd::Answered {
            by: Who::Me,
            from: sams_phone(),
            answer: Answer::Yes,
        })
    );
}

#[test]
fn a_no_from_a_phone_ends_the_run_and_says_so() {
    let ends = |by: Who, from: ActedFrom, trial: bool| {
        let mut definition = asked_first("notify.show");
        let Step::AskMeFirst(ask) = &mut definition.steps[0] else {
            panic!("expected a question first");
        };
        ask.who = vec![Who::Me, sam()];
        let mut run = Trial::new(definition);
        if trial {
            let first = start_trial(
                &run.definition,
                &catalogue(),
                RunId::from("run-1"),
                "press-1",
                BTreeMap::new(),
                Who::Me,
                ActedFrom::ThisComputer,
            )
            .unwrap();
            run.entries.clear();
            run.write(first);
        }
        let wait = run.open_wait();
        run.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: by.clone(),
            from: from.clone(),
            answer: Answer::No,
            content: wait.content,
        });
        run.act();
        let state = run.state();
        let step = StepId::from("ask");
        assert_eq!(
            state.outcome().map(Outcome::without_trial),
            Some(&Outcome::Refused { step, by, from })
        );
        // The run read back and the list of runs say the same sentence.
        let words = run_view(&state, &run.definition, &LocalZone::utc()).status;
        assert_eq!(
            RunIndex::of(&state).summary,
            RunSummary::Ended {
                outcome: RunEnding::SaidNo,
                words: words.clone(),
            }
        );
        if !trial {
            return words;
        }
        // The list and the try itself say only that it ended early. Who said
        // no, and where, is in what the try adds up to.
        assert_eq!(words, "Ended early. Nothing was changed.");
        trial_result(&state, &run.definition)
            .and_then(|result| result.ended_early)
            .expect("a no ends a try early")
            .words
    };
    let here = ActedFrom::ThisComputer;
    assert_eq!(
        ends(Who::Me, here.clone(), false),
        "You said no, so it ended."
    );
    assert_eq!(
        ends(Who::Me, sams_phone(), false),
        "You said no from \"Sam's phone\", so it ended."
    );
    assert_eq!(
        ends(sam(), here.clone(), false),
        "It ended because \"Sam\" said no."
    );
    assert_eq!(
        ends(sam(), sams_phone(), false),
        "It ended because \"Sam\" said no, from \"Sam's phone\"."
    );
    assert_eq!(
        ends(Who::Me, here.clone(), true),
        "The test run ended early, because you said no to \"Go ahead?\". Start it again and answer \
         yes, to see the rest."
    );
    assert_eq!(
        ends(Who::Me, sams_phone(), true),
        "The test run ended early, because you said no to \"Go ahead?\", from \"Sam's phone\". \
         Start it again and answer yes, to see the rest."
    );
    assert_eq!(
        ends(sam(), here, true),
        "The test run ended early, because \"Sam\" said no to \"Go ahead?\". Start it again and \
         answer yes, to see the rest."
    );
    assert_eq!(
        ends(sam(), sams_phone(), true),
        "The test run ended early, because \"Sam\" said no to \"Go ahead?\", from \"Sam's phone\". \
         Start it again and answer yes, to see the rest."
    );
}

#[test]
fn a_stop_from_a_phone_is_the_stop_the_run_ends_with() {
    let mut run = Trial::new(one_step("notify.show"));
    run.write(RunEvent::Stopped {
        by: Who::Me,
        from: sams_phone(),
    });
    let why = StopReason::ByPerson {
        by: Who::Me,
        from: sams_phone(),
    };
    assert_eq!(run.state().stopped(), Some(&why));
    assert_eq!(
        run_view(&run.state(), &run.definition, &LocalZone::utc()).status,
        "Stopping. You stopped it, from \"Sam's phone\"."
    );
    // It ends for the reason it was stopped, the place included: an ending
    // that leaves the phone out is not this run's ending.
    let elsewhere = run.state().entry(
        1,
        Timestamp(run.now),
        RunEvent::Finished {
            outcome: Outcome::Stopped {
                why: StopReason::ByPerson {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                },
            },
        },
    );
    assert_eq!(run.state().check(&elsewhere), Err(WorkflowError::OutOfTurn));
    run.act();
    assert_eq!(run.state().outcome(), Some(&Outcome::Stopped { why }));
    assert_eq!(
        run_view(&run.state(), &run.definition, &LocalZone::utc()).status,
        "You stopped it, from \"Sam's phone\"."
    );

    // Every sentence for a stop, at this computer and not.
    let words = |by: Who, from: ActedFrom| {
        let why = StopReason::ByPerson { by, from };
        assert_eq!(Outcome::Stopped { why: why.clone() }.words(), why.words());
        let tried = Outcome::Trial {
            end: Box::new(Outcome::Stopped { why: why.clone() }),
            would_stop_at: 0,
        };
        assert_eq!(tried.words(), "Stopped. Nothing was changed.");
        why.words()
    };
    let here = ActedFrom::ThisComputer;
    assert_eq!(words(Who::Me, here.clone()), "You stopped it.");
    assert_eq!(words(sam(), here), "It was stopped by \"Sam\".");
    assert_eq!(
        words(sam(), sams_phone()),
        "It was stopped by \"Sam\", from \"Sam's phone\"."
    );
}

#[test]
fn a_run_and_a_trial_remember_where_they_were_started_from() {
    let by = StartedBy::ByHand {
        by: Who::Me,
        from: sams_phone(),
        chat: None,
    };
    let definition = one_step("notify.show");
    let real = start(
        &definition,
        &catalogue(),
        RunId::from("run-1"),
        TriggerEventId::by_hand("press-1"),
        BTreeMap::new(),
        by.clone(),
    )
    .unwrap();
    let tried = start_trial(
        &definition,
        &catalogue(),
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        sams_phone(),
    )
    .unwrap();
    for started in [real, tried] {
        let first = RunState::default().entry(1, Timestamp(1_000), started);
        let state = fold(std::slice::from_ref(&first));
        assert_eq!(state.started_by(), Some(&by));
    }
}

#[test]
fn the_saved_form_of_where_a_person_was_is_pinned() {
    let phone = json!({"phone": {"device": "Sam's phone"}});
    let wait = WaitId::question(&StepId::from("ask"), 1);
    let content = ContentHash::of(b"what was asked");
    let written = [
        (
            RunEvent::WaitAnswered {
                wait,
                by: Who::Me,
                from: sams_phone(),
                answer: Answer::Yes,
                content,
            },
            json!({"wait_answered": {
                "wait": {"step": "ask", "about": {"question": {"round": 1}}},
                "by": "me",
                "from": phone,
                "answer": "yes",
                "content": content.to_hex()
            }}),
        ),
        (
            RunEvent::Stopped {
                by: Who::Me,
                from: sams_phone(),
            },
            json!({"stopped": {"by": "me", "from": phone}}),
        ),
        (
            RunEvent::Finished {
                outcome: Outcome::Stopped {
                    why: StopReason::ByPerson {
                        by: sam(),
                        from: sams_phone(),
                    },
                },
            },
            json!({"finished": {"outcome": {"stopped": {"why": {"by_person": {
                "by": {"person": {"name": "Sam"}},
                "from": phone
            }}}}}}),
        ),
        (
            RunEvent::Finished {
                outcome: Outcome::Refused {
                    step: StepId::from("ask"),
                    by: Who::Me,
                    from: sams_phone(),
                },
            },
            json!({"finished": {"outcome": {"refused": {
                "step": "ask", "by": "me", "from": phone
            }}}}),
        ),
    ];
    for (event, saved) in written {
        assert_eq!(serde_json::to_value(&event).unwrap(), saved);
        assert_eq!(serde_json::from_value::<RunEvent>(saved).unwrap(), event);
    }
    assert_eq!(
        serde_json::to_value(StartedBy::ByHand {
            by: Who::Me,
            from: sams_phone(),
            chat: None,
        })
        .unwrap(),
        json!({"by_hand": {"by": "me", "from": phone}})
    );
}

/// The chat a run was started from is written into its first line, and a run
/// started from none is written as one always was.
#[test]
fn a_history_says_which_chat_a_run_was_started_from_and_only_then() {
    let started_from = |chat: Option<&str>| StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
        chat: chat.map(str::to_owned),
    };
    let saved = |chat| serde_json::to_string(&started_from(chat)).unwrap();
    assert_eq!(saved(None), r#"{"by_hand":{"by":"me"}}"#);
    assert_eq!(
        saved(Some("chat-1")),
        r#"{"by_hand":{"by":"me","chat":"chat-1"}}"#
    );
    let back: StartedBy = serde_json::from_str(&saved(Some("chat-1"))).unwrap();
    assert_eq!(back.chat(), Some("chat-1"));
    let long = "c".repeat(300);
    for odd in ["", "chat\n1", long.as_str()] {
        assert_eq!(started_from(Some(odd)).chat(), None, "{odd:?}");
    }
    assert_eq!(
        StartedBy::AtATime {
            due_at: Timestamp(1),
            held: None,
        }
        .chat(),
        None
    );
}
