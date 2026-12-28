//! What one workflow says in the list on the Workflows page: when it runs,
//! what came of it last, and the one thing there is to press.

use sovra_core::workflow_desk::{NextStep, WorkflowRow};
use sovra_core::workflow_runs::RunsState;
use sovra_core::workflows::{DefinitionHash, When, start_words};
use sovra_core::{LocalZone, Timestamp};

use super::pane::status::{Ended, Mark, first_sentence};

/// What the button at the end of a row does. There is one at most: a row is
/// no place to choose in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowDoes {
    Nothing,
    /// It waits for the person's answer.
    Answer,
    /// Runs this version of it now.
    Run(DefinitionHash),
    /// Whether it starts by itself.
    Switch {
        on: bool,
        version: DefinitionHash,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowSays {
    /// Under the name: when it runs.
    pub(crate) when: String,
    /// What came of it last, or what it needs.
    pub(crate) result: Option<(String, Mark)>,
    pub(crate) does: RowDoes,
    /// When it starts next by itself. It is read out, and is in the pane.
    next: Option<String>,
}

impl RowSays {
    pub(crate) fn of(
        row: &WorkflowRow,
        runs: &RunsState,
        being_built: bool,
        zone: &LocalZone,
        now: Timestamp,
    ) -> Self {
        let by_hand = !matches!(row.when, Some(When::AtATime { .. }));
        let start = row.when.map(start_words).unwrap_or_default();
        let when = if by_hand {
            "Runs when you press it".to_owned()
        } else if row.on {
            start
        } else if row.put_to_use {
            "Paused".to_owned()
        } else {
            format!("{start}, once you switch it on")
        };
        let latest = runs.latest.get(&row.id);
        let going = latest.is_some_and(|latest| latest.going > 0);
        let does = match row.hash {
            Some(_) if latest.is_some_and(|latest| latest.needs_you) => RowDoes::Answer,
            // There is nothing to run yet.
            None => RowDoes::Nothing,
            Some(_) if being_built => RowDoes::Nothing,
            Some(version) if !by_hand => RowDoes::Switch {
                on: row.on,
                version,
            },
            Some(_) if going || row.next == Some(NextStep::Finish) => RowDoes::Nothing,
            Some(version) => RowDoes::Run(version),
        };
        let next = runs
            .next_start(&row.id)
            .filter(|_| row.on)
            .map(|next| next.words(zone, now));
        Self {
            when,
            result: Self::result(row, runs, being_built, zone, now),
            does,
            next,
        }
    }

    /// What there is to know about it now. What needs the person comes first.
    fn result(
        row: &WorkflowRow,
        runs: &RunsState,
        being_built: bool,
        zone: &LocalZone,
        now: Timestamp,
    ) -> Option<(String, Mark)> {
        let said = |words: &str, mark| Some((words.to_owned(), mark));
        let latest = runs.latest.get(&row.id);
        if latest.is_some_and(|latest| latest.needs_you) {
            return said("Needs you", Mark::You);
        }
        if being_built {
            return said("Sovra is building it", Mark::Busy);
        }
        if let Some(latest) = latest
            && latest.going > 0
        {
            let trial = latest.going == 1 && latest.last.in_progress && latest.last.trial;
            return said(if trial { "Test run" } else { "Running" }, Mark::Busy);
        }
        if row.next == Some(NextStep::Finish) {
            return said("Something to fill in", Mark::You);
        }
        if row.waits_to_go_live || row.proposal_waiting {
            return said("A change waits for you", Mark::You);
        }
        let last = latest.map(|latest| &latest.last);
        let started = last.and_then(|last| last.started_at);
        let missed = runs
            .set_times
            .get(&row.id)
            .filter(|_| row.on)
            .and_then(|times| times.not_started)
            .filter(|missed| started.is_none_or(|started| missed.due_at > started));
        if let Some(missed) = missed {
            let words = missed.words(zone, now);
            return said(first_sentence(&words), Mark::Bad);
        }
        let last = last?;
        let ago = zone.ago_words(last.ended_at.or(started)?, now);
        if last.trial {
            return Some((format!("Test run {ago}"), Mark::Nothing));
        }
        let ended = Ended::of(&last.status);
        Some((ended.when(&ago), ended.mark))
    }

    /// All of it, for a screen reader and a paired phone.
    pub(crate) fn whole(&self) -> String {
        let mut said = format!("{}.", self.when);
        for words in self.result.iter().map(|(words, _)| words).chain(&self.next) {
            said.push(' ');
            said.push_str(words.trim_end_matches('.'));
            said.push('.');
        }
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::workflow_desk::{DeskRecord, PersonAt, ViewParts, view};
    use sovra_core::workflow_runs::{LatestRun, RunRow};
    use sovra_core::workflows::{
        Definition, Edit, Outcome, RunId, SequenceRef, Slot, StartTime, Step, WaitFor, WaitStep,
        WorkflowId, apply_edits, builtin_actions,
    };

    const NOW: Timestamp = Timestamp(1_800_000_000_000);

    fn row(when: When, steps: usize, record: &DeskRecord) -> WorkflowRow {
        let draft = Definition::draft(WorkflowId::from("w"), "Mine");
        let mut edits = vec![Edit::SetWhen { when }];
        edits.extend((0..steps).map(|at| Edit::AddStep {
            at: Slot::new(SequenceRef::Top, at),
            step: Step::Wait(WaitStep {
                id: format!("wait{at}").as_str().into(),
                wait: WaitFor::Duration { ms: 60_000 },
            }),
        }));
        let definition = apply_edits(&draft, &edits, &builtin_actions())
            .expect("a wait is always accepted")
            .definition;
        WorkflowRow::of(&view(
            &ViewParts {
                definition: &definition,
                record,
                versions: &[],
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(0),
                updated_at: Timestamp(0),
                now: NOW,
            },
            &builtin_actions(),
            &LocalZone::utc(),
        ))
    }

    fn says(row: &WorkflowRow, runs: &RunsState) -> RowSays {
        RowSays::of(row, runs, false, &LocalZone::utc(), NOW)
    }

    fn ran(status: String, going: usize, needs_you: bool) -> RunsState {
        let mut runs = RunsState::default();
        let ended = Timestamp(NOW.0 - 120_000);
        runs.latest.insert(
            WorkflowId::from("w"),
            LatestRun {
                workflow: WorkflowId::from("w"),
                last: RunRow {
                    run: RunId::from("r"),
                    status,
                    started_by: None,
                    started_at: Some(ended),
                    ended_at: (going == 0).then_some(ended),
                    in_progress: going > 0,
                    trial: false,
                    waiting_its_turn: false,
                    needs_you,
                },
                going,
                needs_you,
            },
        );
        runs
    }

    #[test]
    fn one_run_by_hand_has_run_and_is_never_called_on_or_off() {
        let ready = row(When::ByHand, 1, &DeskRecord::default());
        let version = ready.hash.expect("it can be read");
        let nothing = says(&ready, &RunsState::default());
        assert_eq!(nothing.when, "Runs when you press it");
        assert_eq!(nothing.result, None);
        assert_eq!(nothing.does, RowDoes::Run(version));
        let done = says(&ready, &ran(Outcome::Done.words(), 0, false));
        assert_eq!(
            done.result,
            Some(("Finished 2 minutes ago".to_owned(), Mark::Good))
        );
        assert_eq!(
            done.whole(),
            "Runs when you press it. Finished 2 minutes ago."
        );
        // There is nothing in it to run.
        let empty = row(When::ByHand, 0, &DeskRecord::default());
        let empty = says(&empty, &RunsState::default());
        assert_eq!(empty.does, RowDoes::Nothing);
        assert_eq!(empty.result.map(|(_, mark)| mark), Some(Mark::You));
    }

    #[test]
    fn one_with_a_set_time_has_its_switch() {
        let daily = When::AtATime {
            cadence: StartTime::Daily { hour: 9, minute: 0 },
        };
        let never = row(daily, 1, &DeskRecord::default());
        let version = never.hash.expect("it can be read");
        let off = RowDoes::Switch { on: false, version };
        let words = says(&never, &RunsState::default());
        assert_eq!(words.when, "Every day at 9:00, once you switch it on");
        assert_eq!(words.does, off);
        let mut record = DeskRecord::default();
        record.turn_on(version, 0, PersonAt::ThisComputer, Timestamp(1));
        let words = says(&row(daily, 1, &record), &RunsState::default());
        assert_eq!(words.when, "Every day at 9:00");
        assert_eq!(words.does, RowDoes::Switch { on: true, version });
        record.turn_off(PersonAt::ThisComputer, Timestamp(2));
        let words = says(&row(daily, 1, &record), &RunsState::default());
        assert_eq!(words.when, "Paused");
        assert_eq!(words.does, off);
    }

    #[test]
    fn what_needs_the_person_comes_before_everything_else() {
        let ready = row(When::ByHand, 1, &DeskRecord::default());
        let asks = says(&ready, &ran("Running.".to_owned(), 1, true));
        assert_eq!(asks.result, Some(("Needs you".to_owned(), Mark::You)));
        assert_eq!(asks.does, RowDoes::Answer);
        let runs = says(&ready, &ran("Running.".to_owned(), 1, false));
        assert_eq!(runs.result, Some(("Running".to_owned(), Mark::Busy)));
        assert_eq!(runs.does, RowDoes::Nothing);
        let failed = says(
            &ready,
            &ran(
                "It ended because a step could not be done. The file was not there.".to_owned(),
                0,
                false,
            ),
        );
        assert_eq!(failed.result.map(|(_, mark)| mark), Some(Mark::Bad));
    }
}
