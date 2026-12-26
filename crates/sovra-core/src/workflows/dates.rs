//! What is worth knowing about the dates a workflow waits for, as things
//! stand now.
//!
//! [`check`](super::check) looks at a workflow alone, and says the same of it
//! today and in a year. Whether a date is over, or further away than a run may
//! wait, changes with the day. So this is asked each time a screen shows the
//! workflow, and it only ever warns.

use super::check::{Finding, FindingKind, Severity};
use super::definition::{
    Definition, Limits, MAX_RUN_TIME_MS, Step, StepId, WaitFor, WaitStep, When,
};
use super::edit::Edit;
use super::summary::{moment_words, span_words};
use crate::Timestamp;
use crate::schedules::next_run_after;
use crate::time_zone::LocalZone;

const DAY_MS: u64 = 86_400_000;

/// How the next run of a workflow finds the date a step waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Over,
    InTime,
    /// The date is `away_ms` after the run starts, and the run may only wait
    /// `at_most_ms`.
    TooFar {
        away_ms: u64,
        at_most_ms: u64,
    },
}

/// When the next run can start: now, or at the next set time.
fn next_start(definition: &Definition, now: Timestamp, zone: &LocalZone) -> Timestamp {
    match definition.when {
        When::ByHand => now,
        When::AtATime { cadence } => cadence
            .to_cadence()
            .map_or(now, |cadence| next_run_after(cadence, zone, now)),
    }
}

fn reach(definition: &Definition, wait: WaitFor, start: Timestamp) -> Reach {
    let (at, at_most_ms) = match wait {
        WaitFor::Duration { .. } => return Reach::InTime,
        WaitFor::Until { at, at_most_ms } => (at, at_most_ms),
    };
    let Some(away_ms) = u64::try_from(at.0.saturating_sub(start.0))
        .ok()
        .filter(|away| *away > 0)
    else {
        return Reach::Over;
    };
    let at_most_ms = at_most_ms.min(definition.limits.run_time_ms);
    if away_ms > at_most_ms {
        Reach::TooFar {
            away_ms,
            at_most_ms,
        }
    } else {
        Reach::InTime
    }
}

/// What to know about every date `definition` waits for.
pub fn date_findings(definition: &Definition, now: Timestamp, zone: &LocalZone) -> Vec<Finding> {
    let start = next_start(definition, now, zone);
    let by_hand = definition.when == When::ByHand;
    definition
        .outline()
        .into_iter()
        .filter_map(|row| {
            let Step::Wait(step) = row.step else {
                return None;
            };
            let WaitFor::Until { at, .. } = step.wait else {
                return None;
            };
            let waits = format!("Step {} waits until {}", row.number, moment_words(at, zone));
            let message = match reach(definition, step.wait, start) {
                Reach::InTime => return None,
                Reach::Over if at <= now => {
                    format!("{waits}. That is over, so a run does not wait there at all.")
                }
                Reach::Over => format!(
                    "{waits}. The next run starts after that, so it does not wait there at all."
                ),
                Reach::TooFar {
                    away_ms,
                    at_most_ms,
                } => {
                    let from = if by_hand {
                        "from now"
                    } else {
                        "after the next run starts"
                    };
                    let way_out = if away_ms > MAX_RUN_TIME_MS {
                        format!(
                            "No run may take longer than {}, so start the workflow nearer to \
                             that day.",
                            span_words(MAX_RUN_TIME_MS)
                        )
                    } else {
                        "Give a run more time, or start the workflow nearer to that day.".to_owned()
                    };
                    format!(
                        "{waits}, which is {} {from}. A run may wait {} for it and is stopped \
                         then. {way_out}",
                        span_words(away_ms),
                        span_words(at_most_ms)
                    )
                }
            };
            Some(Finding {
                severity: Severity::Warning,
                kind: FindingKind::Waiting,
                step: Some(step.id.clone()),
                other: None,
                input: None,
                message,
            })
        })
        .collect()
}

impl Definition {
    /// How long a run needs so that the next one can wait until the date that
    /// `step` waits for: whole days, with some time to spare. `None` when it
    /// has that already, or when no run may take that long.
    pub fn time_to_reach(&self, step: &StepId, now: Timestamp, zone: &LocalZone) -> Option<u64> {
        let Some(Step::Wait(wait)) = self.find(step) else {
            return None;
        };
        match reach(self, wait.wait, next_start(self, now, zone)) {
            Reach::TooFar { away_ms, .. } if away_ms <= MAX_RUN_TIME_MS => {
                let days = (away_ms / DAY_MS + 1).saturating_mul(DAY_MS);
                Some(days.min(MAX_RUN_TIME_MS).max(self.limits.run_time_ms))
            }
            Reach::TooFar { .. } | Reach::Over | Reach::InTime => None,
        }
    }

    /// The change that gives it that time: the limit on one run, and the
    /// longest the step itself waits.
    pub fn give_time_to_reach(
        &self,
        step: &StepId,
        now: Timestamp,
        zone: &LocalZone,
    ) -> Option<Vec<Edit>> {
        let run_time_ms = self.time_to_reach(step, now, zone)?;
        let Some(Step::Wait(WaitStep {
            wait: WaitFor::Until { at, .. },
            ..
        })) = self.find(step)
        else {
            return None;
        };
        let mut edits = Vec::new();
        if run_time_ms != self.limits.run_time_ms {
            edits.push(Edit::SetLimits {
                limits: Limits {
                    run_time_ms,
                    ..self.limits
                },
            });
        }
        edits.push(Edit::ReplaceStep {
            step: step.clone(),
            with: Step::Wait(WaitStep {
                id: step.clone(),
                wait: WaitFor::Until {
                    at: *at,
                    at_most_ms: run_time_ms,
                },
            }),
        });
        Some(edits)
    }

    /// The change to a new longest time for one run. A step that waits until a
    /// date and has no shorter limit of its own goes along with it.
    pub fn set_run_time(&self, limits: Limits) -> Vec<Edit> {
        let old = self.limits.run_time_ms;
        let follow = self.outline().into_iter().filter_map(|row| match row.step {
            Step::Wait(WaitStep {
                id,
                wait: WaitFor::Until { at, at_most_ms },
            }) if *at_most_ms == old && old != limits.run_time_ms => Some(Edit::ReplaceStep {
                step: id.clone(),
                with: Step::Wait(WaitStep {
                    id: id.clone(),
                    wait: WaitFor::Until {
                        at: *at,
                        at_most_ms: limits.run_time_ms,
                    },
                }),
            }),
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        });
        std::iter::once(Edit::SetLimits { limits })
            .chain(follow)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::edit::apply_edits;
    use crate::workflows::start_time::StartTime;
    use crate::workflows::testing::{catalogue, one_step};

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    /// 26 December 2026 at 16:00.
    const NOW: Timestamp = Timestamp(1_798_300_800_000);

    fn waits(ahead_ms: i64, at_most_ms: u64, run_time_ms: u64) -> Definition {
        let mut definition = one_step("notify.show");
        definition.limits.run_time_ms = run_time_ms;
        definition.steps.insert(
            0,
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Until {
                    at: Timestamp(NOW.0 + ahead_ms),
                    at_most_ms,
                },
            }),
        );
        definition
    }

    fn said(definition: &Definition) -> Vec<String> {
        date_findings(definition, NOW, &LocalZone::utc())
            .into_iter()
            .map(|finding| {
                assert_eq!(finding.severity, Severity::Warning);
                assert_eq!(finding.step, Some(StepId::from("pause")));
                finding.message
            })
            .collect()
    }

    #[test]
    fn a_date_that_is_over_is_worth_knowing() {
        assert_eq!(
            said(&waits(-25 * DAY - 7 * HOUR, DAY_MS, DAY_MS)),
            [
                "Step 1 waits until 1 December 2026 at 9:00. That is over, so a run does not wait \
                 there at all."
            ]
        );
        // By the time the next run starts it is.
        let mut definition = waits(HOUR, DAY_MS, DAY_MS);
        assert_eq!(said(&definition), [] as [String; 0]);
        definition.when = When::AtATime {
            cadence: StartTime::Daily { hour: 9, minute: 0 },
        };
        assert_eq!(
            said(&definition),
            [
                "Step 1 waits until 26 December 2026 at 17:00. The next run starts after that, so \
                 it does not wait there at all."
            ]
        );
    }

    #[test]
    fn a_date_no_run_can_wait_for_is_worth_knowing_and_one_change_mends_it() {
        let zone = LocalZone::utc();
        let pause = StepId::from("pause");
        // Seen live: the step kept the minute it had as a length of time.
        let definition = waits(DAY, 60_000, 3_600_000);
        assert_eq!(
            said(&definition),
            [
                "Step 1 waits until 27 December 2026 at 16:00, which is 1 day from now. A run may \
                 wait 1 minute for it and is stopped then. Give a run more time, or start the \
                 workflow nearer to that day."
            ]
        );
        assert_eq!(
            definition.time_to_reach(&pause, NOW, &zone),
            Some(2 * DAY_MS)
        );
        let edits = definition.give_time_to_reach(&pause, NOW, &zone).unwrap();
        let mended = apply_edits(&definition, &edits, &catalogue())
            .unwrap()
            .definition;
        assert_eq!(mended.limits.run_time_ms, 2 * DAY_MS);
        assert_eq!(said(&mended), [] as [String; 0]);
        assert_eq!(mended.time_to_reach(&pause, NOW, &zone), None);
        // Where the run has the time, only the step gets it.
        let edits = waits(HOUR, 60_000, DAY_MS)
            .give_time_to_reach(&pause, NOW, &zone)
            .unwrap();
        assert_eq!(edits.len(), 1);

        // Further away than any run may take: there is nothing to press.
        let far = waits(31 * DAY, DAY_MS, DAY_MS);
        assert!(
            said(&far)[0].ends_with(
                "No run may take longer than 30 days, so start the workflow nearer to that day."
            ),
            "{:?}",
            said(&far)
        );
        assert_eq!(far.time_to_reach(&pause, NOW, &zone), None);
        assert_eq!(
            waits(30 * DAY, DAY_MS, DAY_MS).time_to_reach(&pause, NOW, &zone),
            Some(MAX_RUN_TIME_MS)
        );
    }

    #[test]
    fn a_wait_without_a_limit_of_its_own_goes_along_with_the_run() {
        let longer = |definition: &Definition| {
            definition.set_run_time(Limits {
                run_time_ms: 3 * DAY_MS,
                ..definition.limits
            })
        };
        let along = waits(DAY, DAY_MS, DAY_MS);
        let edits = longer(&along);
        let made = apply_edits(&along, &edits, &catalogue())
            .unwrap()
            .definition;
        assert_eq!(
            made.find(&StepId::from("pause")),
            waits(DAY, 3 * DAY_MS, DAY_MS).find(&StepId::from("pause"))
        );
        // One that was given a shorter time keeps it, and so does any wait
        // when another limit changes.
        assert_eq!(longer(&waits(DAY, 60_000, DAY_MS)).len(), 1);
        let steps = Limits {
            max_steps: 40,
            ..along.limits
        };
        assert_eq!(along.set_run_time(steps).len(), 1);
    }
}
