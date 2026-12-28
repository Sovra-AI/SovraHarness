//! The one line under a workflow's name: how it stands now.
//!
//! It says one thing at a time, in this order: that it waits for the person,
//! that it runs, that something has to be filled in, how the last run ended,
//! when it starts next, and else that it is ready. Everything it is decided
//! from is in [`Facts`], so that it is tested without a window.

/// What stands in front of the line. The words say it as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Nothing,
    /// Something is going on.
    Busy,
    /// The person has to do something.
    You,
    Good,
    Bad,
    /// It waits for a time, or its turn.
    Clock,
}

/// Where a press on the line leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeadsTo {
    /// The first card something is left to fill in on.
    WhatIsLeft,
    /// The question a run waits with.
    TheQuestion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Status {
    pub(super) words: String,
    /// What a screen reader says where the words are too short to stand alone.
    pub(super) in_full: Option<String>,
    pub(super) mark: Mark,
    pub(super) leads_to: Option<LeadsTo>,
}

/// Where a run asks what it asks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum AsksIn {
    /// Over the board, where that covers the chat. A sheet covers it now.
    #[default]
    ThePane,
    /// Right under this line. `until` is when it runs out of time, where its card leaves that
    /// to this line.
    RightHere {
        until: Option<String>,
    },
    /// In the chat beside the pane.
    TheChat,
    AnotherChat,
}

/// A run that is going, or an older one that is looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Run {
    /// It was asked for and is not here yet.
    Coming,
    Going {
        trial: bool,
        needs_you: bool,
        asks_in: AsksIn,
        waits_its_turn: bool,
        /// What it says while it only waits for a time: "Waiting until 9:00."
        until: Option<String>,
    },
    /// An older run is looked at. It started then, and stands or ended so.
    Past { when: String, status: String },
}

/// The last run of it that is over, and how long ago that was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Last {
    pub(super) status: String,
    pub(super) ago: String,
    pub(super) trial: bool,
}

/// What stops it from running, and how many things that are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Left {
    #[default]
    Nothing,
    /// Only the person can say them.
    ToFillIn(usize),
    ToPutRight(usize),
}

impl Left {
    fn words(self) -> Option<String> {
        let (count, to_do) = match self {
            Self::Nothing => return None,
            Self::ToFillIn(count) => (count, "to fill in"),
            Self::ToPutRight(count) => (count, "to put right"),
        };
        let things = if count == 1 { "thing" } else { "things" };
        Some(format!("{count} {things} {to_do}"))
    }
}

/// What the line is decided from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Facts {
    /// What the helper is doing, while it builds the workflow.
    pub(super) being_built: Option<String>,
    pub(super) run: Option<Run>,
    pub(super) left: Left,
    pub(super) waits_for_a_yes: bool,
    /// The helper is writing about it, and it was put to use before.
    pub(super) helper_works: bool,
    pub(super) last: Option<Last>,
    /// When it starts next by itself.
    pub(super) next: Option<String>,
    /// It starts by itself, and its switch is off.
    pub(super) paused: bool,
}

/// How a run that is over ended: what became of it in a few words, and the
/// reason where there is one to give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) what: String,
    pub(crate) why: Option<String>,
    pub(crate) mark: Mark,
}

impl Ended {
    /// `status` is the run's own account of its end
    /// (`sovra_core::workflows::Outcome::words`): a list has no more than that.
    pub(crate) fn of(status: &str) -> Self {
        /// It ended so, and what comes after is the reason.
        const BECAUSE: [&str; 3] = [
            "It ended because a step could not be done.",
            "It ended because a step was not allowed.",
            "It was stopped.",
        ];
        let said = |what: &str, why: Option<&str>, mark| Self {
            what: what.trim().trim_end_matches('.').to_owned(),
            why: why
                .map(|why| why.trim().trim_end_matches('.').to_owned())
                .filter(|why| !why.is_empty()),
            mark,
        };
        if let Some(rest) = status.strip_prefix("It finished") {
            let word = rest.strip_prefix(" and said: ");
            let mut ended = said("Finished", word, Mark::Good);
            ended.why = ended.why.map(|word| format!("It said {word}"));
            return ended;
        }
        if let Some(why) = BECAUSE.iter().find_map(|lead| status.strip_prefix(lead)) {
            return said("Did not finish", Some(why), Mark::Bad);
        }
        if status.starts_with("It ended because nobody answered in time") {
            return said(
                "Did not finish",
                Some("Nobody answered in time"),
                Mark::Nothing,
            );
        }
        if status.starts_with("It ended because Sovra") {
            return said(
                "Did not finish",
                status.strip_prefix("It ended because "),
                Mark::Bad,
            );
        }
        // Somebody said no, or stopped it.
        let who = status.strip_prefix("It ended because ").unwrap_or(status);
        said(
            first_sentence(who).trim_end_matches(", so it ended"),
            None,
            Mark::Nothing,
        )
    }

    /// With when: "Finished yesterday".
    pub(crate) fn when(&self, ago: &str) -> String {
        format!("{} {ago}", self.what)
    }
}

pub(crate) fn first_sentence(words: &str) -> &str {
    words
        .split_once(". ")
        .map_or(words, |(first, _)| first)
        .trim_end_matches('.')
}

pub(super) fn status(facts: &Facts) -> Status {
    let plain = |words: String, mark: Mark| Status {
        words,
        in_full: None,
        mark,
        leads_to: None,
    };
    if let Some(says) = &facts.being_built {
        return plain(says.clone(), Mark::Busy);
    }
    match &facts.run {
        Some(Run::Coming) => return plain("Starting\u{2026}".to_owned(), Mark::Busy),
        Some(Run::Going {
            needs_you: true,
            asks_in,
            ..
        }) => {
            let words = match asks_in {
                AsksIn::RightHere { until: Some(until) } => {
                    return Status {
                        in_full: Some(format!("Waiting for you until {until}")),
                        ..plain(format!("Until {until}"), Mark::You)
                    };
                }
                AsksIn::RightHere { until: None } | AsksIn::ThePane => "Waiting for you",
                AsksIn::TheChat => "Waiting for you in the chat",
                AsksIn::AnotherChat => "Waiting for you in another chat",
            };
            return Status {
                leads_to: (!matches!(asks_in, AsksIn::RightHere { .. }))
                    .then_some(LeadsTo::TheQuestion),
                ..plain(words.to_owned(), Mark::You)
            };
        }
        Some(Run::Going {
            waits_its_turn: true,
            ..
        }) => return plain("Waiting its turn".to_owned(), Mark::Clock),
        Some(Run::Going {
            until: Some(until), ..
        }) => return plain(until.trim_end_matches('.').to_owned(), Mark::Clock),
        Some(Run::Going { trial: true, .. }) => {
            return plain("Test run. Nothing changes".to_owned(), Mark::Busy);
        }
        Some(Run::Going { .. }) => return plain("Running".to_owned(), Mark::Busy),
        Some(Run::Past { when, status }) => {
            // Its own card says all there is to say about how it ended.
            let ended = Ended::of(status);
            return plain(
                format!("{when}: {}", ended.what),
                if ended.mark == Mark::Nothing {
                    Mark::Clock
                } else {
                    ended.mark
                },
            );
        }
        None => {}
    }
    if facts.helper_works {
        return plain("Sovra is working on it".to_owned(), Mark::Busy);
    }
    if let Some(words) = facts.left.words() {
        return Status {
            leads_to: Some(LeadsTo::WhatIsLeft),
            ..plain(words, Mark::You)
        };
    }
    if facts.waits_for_a_yes {
        return plain("A change is waiting for your answer".to_owned(), Mark::You);
    }
    let next = facts.next.as_deref().map(|next| next.trim_end_matches('.'));
    if let Some(last) = &facts.last {
        let (mut words, mark) = if last.trial {
            (format!("Test run {}", last.ago), Mark::Nothing)
        } else {
            let ended = Ended::of(&last.status);
            (ended.when(&last.ago), ended.mark)
        };
        if let Some(next) = next {
            words.push_str(". ");
            words.push_str(next);
        } else if facts.paused {
            words.push_str(". Paused");
        }
        return plain(words, mark);
    }
    match next {
        Some(next) => plain(next.to_owned(), Mark::Clock),
        None if facts.paused => plain("Paused".to_owned(), Mark::Nothing),
        None => plain("Ready".to_owned(), Mark::Nothing),
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{ActedFrom, LimitHit, Outcome, StepId, StopReason, Who};

    use super::*;

    fn going() -> Run {
        Run::Going {
            trial: false,
            needs_you: false,
            asks_in: AsksIn::TheChat,
            waits_its_turn: false,
            until: None,
        }
    }

    fn done(ago: &str) -> Last {
        Last {
            status: Outcome::Done.words(),
            ago: ago.to_owned(),
            trial: false,
        }
    }

    fn says(facts: &Facts) -> String {
        status(facts).words
    }

    #[test]
    fn the_line_says_one_thing_and_what_needs_the_person_comes_first() {
        let mut facts = Facts {
            run: Some(Run::Going {
                trial: false,
                needs_you: true,
                asks_in: AsksIn::TheChat,
                waits_its_turn: false,
                until: None,
            }),
            left: Left::ToFillIn(2),
            waits_for_a_yes: true,
            last: Some(done("yesterday")),
            next: Some("Next: Monday 4 January at 9:00.".to_owned()),
            ..Facts::default()
        };
        assert_eq!(says(&facts), "Waiting for you in the chat");
        assert_eq!(status(&facts).leads_to, Some(LeadsTo::TheQuestion));
        // Where the question is right under the line, nothing leads to it.
        let asks = |until: Option<&str>| {
            Some(Run::Going {
                trial: false,
                needs_you: true,
                asks_in: AsksIn::RightHere {
                    until: until.map(str::to_owned),
                },
                waits_its_turn: false,
                until: None,
            })
        };
        facts.run = asks(None);
        assert_eq!(says(&facts), "Waiting for you");
        assert_eq!(status(&facts).leads_to, None);
        facts.run = asks(Some("9:01 tomorrow"));
        let line = status(&facts);
        assert_eq!(line.words, "Until 9:01 tomorrow");
        assert_eq!(
            line.in_full.as_deref(),
            Some("Waiting for you until 9:01 tomorrow")
        );
        assert_eq!((line.mark, line.leads_to), (Mark::You, None));
        facts.run = Some(going());
        assert_eq!(says(&facts), "Running");
        facts.run = None;
        assert_eq!(says(&facts), "2 things to fill in");
        assert_eq!(status(&facts).leads_to, Some(LeadsTo::WhatIsLeft));
        facts.left = Left::ToPutRight(1);
        assert_eq!(says(&facts), "1 thing to put right");
        facts.left = Left::Nothing;
        assert_eq!(says(&facts), "A change is waiting for your answer");
        facts.waits_for_a_yes = false;
        assert_eq!(
            says(&facts),
            "Finished yesterday. Next: Monday 4 January at 9:00"
        );
        facts.last = None;
        assert_eq!(says(&facts), "Next: Monday 4 January at 9:00");
        facts.next = None;
        assert_eq!(says(&facts), "Ready");
    }

    #[test]
    fn every_way_a_run_can_end_is_said_in_a_few_words_with_its_reason() {
        let step = || StepId::from("find");
        let said = |outcome: &Outcome| {
            let ended = Ended::of(&outcome.words());
            (ended.what, ended.why, ended.mark)
        };
        let whole = |what: &str, why: Option<&str>, mark| {
            (what.to_owned(), why.map(ToOwned::to_owned), mark)
        };
        for (outcome, expected) in [
            (Outcome::Done, whole("Finished", None, Mark::Good)),
            (
                Outcome::StoppedByStep {
                    step: step(),
                    message: "Nothing is due".to_owned(),
                },
                whole("Finished", Some("It said \"Nothing is due\""), Mark::Good),
            ),
            (
                Outcome::Failed {
                    step: step(),
                    reason: "Notion did not answer.".to_owned(),
                },
                whole("Did not finish", Some("Notion did not answer"), Mark::Bad),
            ),
            (
                Outcome::RefusedByGate {
                    step: step(),
                    reason: "You have not agreed to it.".to_owned(),
                },
                whole(
                    "Did not finish",
                    Some("You have not agreed to it"),
                    Mark::Bad,
                ),
            ),
            (
                Outcome::Stopped {
                    why: StopReason::Limit {
                        limit: LimitHit::RunTime,
                    },
                },
                whole(
                    "Did not finish",
                    Some("It reached its time limit"),
                    Mark::Bad,
                ),
            ),
            (
                Outcome::Stopped {
                    why: StopReason::ByPerson {
                        by: Who::Me,
                        from: ActedFrom::ThisComputer,
                    },
                },
                whole("You stopped it", None, Mark::Nothing),
            ),
            (
                Outcome::Refused {
                    step: step(),
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                },
                whole("You said no", None, Mark::Nothing),
            ),
            (
                Outcome::NobodyAnswered { step: step() },
                whole(
                    "Did not finish",
                    Some("Nobody answered in time"),
                    Mark::Nothing,
                ),
            ),
        ] {
            assert_eq!(said(&outcome), expected, "{outcome:?}");
        }
        let gone = said(&Outcome::WorkflowGone);
        assert_eq!((gone.0.as_str(), gone.2), ("Did not finish", Mark::Bad));
        assert!(
            gone.1
                .is_some_and(|why| why.starts_with("Sovra no longer has"))
        );
        assert_eq!(
            Ended::of(&Outcome::Done.words()).when("just now"),
            "Finished just now"
        );
    }

    #[test]
    fn a_workflow_run_by_hand_is_never_called_on_or_off() {
        for facts in [
            Facts::default(),
            Facts {
                last: Some(done("just now")),
                ..Facts::default()
            },
            Facts {
                run: Some(going()),
                ..Facts::default()
            },
        ] {
            let words = says(&facts).to_lowercase();
            for word in ["on", "off", "paused"] {
                assert!(
                    !words
                        .split(|c: char| !c.is_alphabetic())
                        .any(|one| one == word),
                    "{words}"
                );
            }
        }
        // One that starts by itself says that it does not now.
        let paused = Facts {
            paused: true,
            ..Facts::default()
        };
        assert_eq!(says(&paused), "Paused");
    }

    #[test]
    fn a_test_run_says_that_nothing_changes() {
        let trial = |run| Facts {
            run: Some(run),
            ..Facts::default()
        };
        let mut run = going();
        if let Run::Going { trial, .. } = &mut run {
            *trial = true;
        }
        assert_eq!(says(&trial(run)), "Test run. Nothing changes");
        let after = Facts {
            last: Some(Last {
                status: "The try worked.".to_owned(),
                ago: "just now".to_owned(),
                trial: true,
            }),
            ..Facts::default()
        };
        assert_eq!(says(&after), "Test run just now");
    }

    #[test]
    fn an_older_run_says_when_it_was() {
        let past = Facts {
            run: Some(Run::Past {
                when: "Today \u{b7} 9:12".to_owned(),
                status: Outcome::Done.words(),
            }),
            left: Left::ToFillIn(3),
            ..Facts::default()
        };
        assert!(says(&past).starts_with("Today \u{b7} 9:12: "));
        assert_eq!(status(&past).mark, Mark::Good);
    }
}
