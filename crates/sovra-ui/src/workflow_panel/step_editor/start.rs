//! What the step editor shows for what starts a workflow, and for the limits
//! every workflow has.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{button::ButtonVariants as _, h_flex};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement as _, Role, Styled as _, Window};
use sovra_core::Timestamp;
use sovra_core::workflows::{Edit, Limits, Overlap, StartDay, StartTime, When};

use super::super::step_words::{SpanUnit, join_span, split_span};
use super::edits::{instant_text, moment};
use super::parts::{Option2, pick};
use super::{FieldId, StepEditor};
use crate::design;

/// One limit a workflow has that is a number or a length of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in super::super) enum Limit {
    Steps,
    StepTime,
    RunTime,
    Tries,
    Queue,
    RunsPerDay,
    CallsPerAction,
    Sends,
}

impl Limit {
    const ALL: [Self; 8] = [
        Self::Steps,
        Self::StepTime,
        Self::RunTime,
        Self::Tries,
        Self::RunsPerDay,
        Self::CallsPerAction,
        Self::Sends,
        Self::Queue,
    ];

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Steps => "steps",
            Self::StepTime => "step-time",
            Self::RunTime => "run-time",
            Self::Tries => "tries",
            Self::Queue => "queue",
            Self::RunsPerDay => "runs-per-day",
            Self::CallsPerAction => "calls-per-action",
            Self::Sends => "sends",
        }
    }

    /// Its label, and what it protects against.
    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Steps => (
                "Steps in one run",
                "Counts every try of every step. It stops a workflow that would never end.",
            ),
            Self::StepTime => (
                "Time for one step",
                "A step that takes longer is stopped, so one stuck step cannot hold up the rest.",
            ),
            Self::RunTime => (
                "Time for one run",
                "A run that takes longer is stopped, waits and questions included.",
            ),
            Self::Tries => (
                "Tries for one step",
                "How often a step that did not work is tried again before the run stops.",
            ),
            Self::Queue => (
                "Runs that may wait their turn",
                "One more than this is not run, and is kept on a list you can see.",
            ),
            Self::RunsPerDay => (
                "Runs in one day",
                "It stops a workflow that starts far more often than you meant.",
            ),
            Self::CallsPerAction => (
                "Times one action may be used in a run",
                "It stops a run that keeps doing the same thing over and over.",
            ),
            Self::Sends => (
                "Times a run may reach another computer",
                "Counts every send, and every look-up on another computer.",
            ),
        }
    }

    /// The length of time it is, when it is one.
    pub(super) const fn ms(self, limits: &Limits) -> Option<u64> {
        match self {
            Self::StepTime => Some(limits.step_time_ms),
            Self::RunTime => Some(limits.run_time_ms),
            Self::Steps
            | Self::Tries
            | Self::Queue
            | Self::RunsPerDay
            | Self::CallsPerAction
            | Self::Sends => None,
        }
    }

    const fn count(self, limits: &Limits) -> u32 {
        match self {
            Self::Steps => limits.max_steps,
            Self::Tries => limits.tries_per_step,
            Self::Queue => limits.queue_at_most,
            Self::RunsPerDay => limits.runs_per_day,
            Self::CallsPerAction => limits.budgets.calls_per_action,
            Self::Sends => limits.budgets.sends_per_run,
            Self::StepTime | Self::RunTime => 0,
        }
    }

    /// Writes what a person typed into `limits`. `unit` is the unit a length
    /// of time is typed in.
    pub(super) fn set(
        self,
        limits: &mut Limits,
        text: &str,
        unit: Option<SpanUnit>,
    ) -> Result<(), String> {
        let wrong = || "Type a whole number, such as 10.".to_owned();
        if let Some(unit) = unit {
            let ms = join_span(text, unit).ok_or_else(wrong)?;
            match self {
                Self::StepTime => limits.step_time_ms = ms,
                Self::RunTime => limits.run_time_ms = ms,
                Self::Steps
                | Self::Tries
                | Self::Queue
                | Self::RunsPerDay
                | Self::CallsPerAction
                | Self::Sends => {}
            }
            return Ok(());
        }
        let count: u32 = text.trim().parse().map_err(|_| wrong())?;
        match self {
            Self::Steps => limits.max_steps = count,
            Self::Tries => limits.tries_per_step = count,
            Self::Queue => limits.queue_at_most = count,
            Self::RunsPerDay => limits.runs_per_day = count,
            Self::CallsPerAction => limits.budgets.calls_per_action = count,
            Self::Sends => limits.budgets.sends_per_run = count,
            Self::StepTime | Self::RunTime => {}
        }
        Ok(())
    }

    /// What a new workflow starts with, in words: "20", "1 minute".
    fn starter(self) -> String {
        let starter = Limits::starter();
        match self.ms(&starter) {
            Some(ms) => {
                let (count, unit) = split_span(ms);
                let words = unit.words();
                if count == 1 {
                    format!("1 {}", words.trim_end_matches('s'))
                } else {
                    format!("{count} {words}")
                }
            }
            None => self.count(&starter).to_string(),
        }
    }
}

const DAYS: [(StartDay, &str, &str); 7] = [
    (StartDay::Monday, "monday", "Monday"),
    (StartDay::Tuesday, "tuesday", "Tuesday"),
    (StartDay::Wednesday, "wednesday", "Wednesday"),
    (StartDay::Thursday, "thursday", "Thursday"),
    (StartDay::Friday, "friday", "Friday"),
    (StartDay::Saturday, "saturday", "Saturday"),
    (StartDay::Sunday, "sunday", "Sunday"),
];

/// The time on the clock a start time holds, or nine in the morning.
const fn clock_of(start: Option<StartTime>) -> (u8, u8) {
    match start {
        Some(
            StartTime::Daily { hour, minute }
            | StartTime::Weekdays { hour, minute }
            | StartTime::Weekly { hour, minute, .. },
        ) => (hour, minute),
        Some(
            StartTime::EveryHours { .. }
            | StartTime::EveryMinutes { .. }
            | StartTime::EveryFor { .. }
            | StartTime::Once { .. }
            | StartTime::OnceAt { .. },
        )
        | None => (9, 0),
    }
}

impl StepEditor {
    /// When the workflow would next start if it were turned on now, read on
    /// the person's own clock. `None` when it starts by hand, when its start
    /// time cannot be used, and before the editor has been told the time.
    fn next_start(&self) -> Option<String> {
        let When::AtATime { cadence } = self.definition.when else {
            return None;
        };
        if self.now.0 <= 0 {
            return None;
        }
        let at = sovra_core::next_run_after(cadence.to_cadence()?, &self.zone, self.now);
        if at.0 <= self.now.0 {
            return Some("That time has already passed, so it would not start.".to_owned());
        }
        let written = instant_text(&self.zone, at);
        let clock = written.split_once(' ').map_or("", |(_, clock)| clock);
        Some(format!(
            "If you turn it on now, it next starts on {} at {clock}.",
            self.zone.day_words(at)
        ))
    }

    /// The start time a person gets when they pick a way of starting by the
    /// clock, keeping the time of day they had.
    fn start_form(&self, form: usize) -> Option<StartTime> {
        let now = match self.definition.when {
            When::AtATime { cadence } => Some(cadence),
            When::ByHand => None,
        };
        let (hour, minute) = clock_of(now);
        Some(match (form, now) {
            (0, Some(StartTime::Daily { .. }))
            | (1, Some(StartTime::Weekdays { .. }))
            | (2, Some(StartTime::Weekly { .. }))
            | (3, Some(StartTime::EveryHours { .. }))
            | (4, Some(StartTime::EveryMinutes { .. }))
            | (5, Some(StartTime::OnceAt { .. })) => return None,
            (0, _) => StartTime::Daily { hour, minute },
            (1, _) => StartTime::Weekdays { hour, minute },
            (2, _) => StartTime::Weekly {
                weekday: StartDay::Monday,
                hour,
                minute,
            },
            (3, _) => StartTime::EveryHours { hours: 1 },
            (4, _) => StartTime::EveryMinutes { minutes: 30 },
            _ => {
                // Tomorrow at nine, on the person's own clock.
                let tomorrow = instant_text(&self.zone, Timestamp(self.now.0 + 86_400_000));
                let day = tomorrow.split_once(' ').map_or("", |(day, _)| day);
                StartTime::OnceAt {
                    at: moment(&format!("{day} 09:00")).ok()?,
                }
            }
        })
    }

    pub(super) fn start_parts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = self.top_notes(&BTreeMap::new(), cx);
        let when = self.definition.when;
        let mut start = self
            .section("workflow-step-start-part", "When it starts", cx)
            .child(Self::choices(
                "workflow-step-start",
                "",
                vec![
                    ("by-hand", "When I press Run".to_owned()),
                    ("at-a-time", "At a time".to_owned()),
                ],
                Some(usize::from(matches!(when, When::AtATime { .. }))),
                pick(|this, at, _, cx| {
                    let edits = match (at, this.definition.when) {
                        (0, When::AtATime { .. }) => this.set_when(When::ByHand),
                        (1, When::ByHand) => this.set_when(When::AtATime {
                            cadence: StartTime::Daily { hour: 9, minute: 0 },
                        }),
                        _ => Vec::new(),
                    };
                    this.send(&FieldId::StartKind, edits, cx);
                }),
                cx,
            ));
        if let When::AtATime { cadence } = when {
            let form = match cadence {
                StartTime::Daily { .. } => Some(0),
                StartTime::Weekdays { .. } => Some(1),
                StartTime::Weekly { .. } => Some(2),
                StartTime::EveryHours { .. } => Some(3),
                StartTime::EveryMinutes { .. } => Some(4),
                StartTime::OnceAt { .. } => Some(5),
                StartTime::EveryFor { .. } | StartTime::Once { .. } => None,
            };
            start = start.child(Self::choices(
                "workflow-step-start-form",
                "How often",
                vec![
                    ("daily", "Every day at".to_owned()),
                    ("weekdays", "On weekdays at".to_owned()),
                    ("weekly", "Every week on".to_owned()),
                    ("hours", "Every few hours".to_owned()),
                    ("minutes", "Every few minutes".to_owned()),
                    ("once", "Once, at a date and time".to_owned()),
                ],
                form,
                pick(|this, at, _, cx| {
                    if let Some(cadence) = this.start_form(at) {
                        let edits = this.set_when(When::AtATime { cadence });
                        // The boxes under the choice are for another form now.
                        this.fields.remove(&FieldId::Clock);
                        this.fields.remove(&FieldId::Every);
                        this.fields.remove(&FieldId::OnceAt);
                        this.send(&FieldId::StartKind, edits, cx);
                    }
                }),
                cx,
            ));
            let zone = self.zone.label(self.now);
            let clock_help =
                format!("A time on the clock, such as 9:00 or 14:30. Times are in {zone}.");
            let (hour, minute) = clock_of(Some(cadence));
            let clock = format!("{hour}:{minute:02}");
            match cadence {
                StartTime::Daily { .. } | StartTime::Weekdays { .. } => {
                    start = start.child(self.text_field(
                        &FieldId::Clock,
                        "At",
                        &clock_help,
                        &clock,
                        "9:00",
                        window,
                        cx,
                    ));
                }
                StartTime::Weekly { weekday, .. } => {
                    let days: Vec<Option2> = DAYS
                        .iter()
                        .map(|(_, key, words)| (*key, (*words).to_owned()))
                        .collect();
                    start = start
                        .child(Self::choices(
                            "workflow-step-start-day",
                            "On",
                            days,
                            DAYS.iter().position(|(day, ..)| *day == weekday),
                            pick(|this, at, _, cx| {
                                let (Some((weekday, ..)), When::AtATime { cadence }) =
                                    (DAYS.get(at), this.definition.when)
                                else {
                                    return;
                                };
                                let (hour, minute) = clock_of(Some(cadence));
                                let edits = this.set_when(When::AtATime {
                                    cadence: StartTime::Weekly {
                                        weekday: *weekday,
                                        hour,
                                        minute,
                                    },
                                });
                                this.send(&FieldId::StartKind, edits, cx);
                            }),
                            cx,
                        ))
                        .child(self.text_field(
                            &FieldId::Clock,
                            "At",
                            &clock_help,
                            &clock,
                            "9:00",
                            window,
                            cx,
                        ));
                }
                StartTime::EveryHours { hours } => {
                    start = start.child(self.text_field(
                        &FieldId::Every,
                        "Every how many hours",
                        "A whole number, counted from when the workflow is turned on.",
                        &hours.to_string(),
                        "",
                        window,
                        cx,
                    ));
                }
                StartTime::EveryMinutes { minutes } => {
                    start = start.child(self.text_field(
                        &FieldId::Every,
                        "Every how many minutes",
                        "A whole number, counted from when the workflow is turned on.",
                        &minutes.to_string(),
                        "",
                        window,
                        cx,
                    ));
                }
                StartTime::OnceAt { at } => {
                    start = start.child(self.text_field(
                        &FieldId::OnceAt,
                        "At",
                        &format!("Write it like 2026-12-08 09:00. Times are in {zone}."),
                        &super::edits::moment_text(at),
                        "2026-12-08 09:00",
                        window,
                        cx,
                    ));
                }
                StartTime::EveryFor { .. } | StartTime::Once { .. } => {
                    start = start.child(Self::help(
                        "workflow-step-start-other".to_owned(),
                        "This start time was set up another way, which is read out above. \
                         Choosing one of these replaces it.",
                        cx,
                    ));
                }
            }
            if let Some(next) = self.next_start() {
                start = start.child(Self::line(
                    "workflow-step-next-start".to_owned(),
                    IconName::Clock,
                    None,
                    next,
                    Role::Note,
                    cx,
                ));
            }
        }
        parts.push(
            start
                .children(self.field_notes(&FieldId::StartKind, cx))
                .into_any_element(),
        );

        let more = self.more;
        parts.push(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .child(
                    design::button(
                        "workflow-step-more",
                        if more {
                            "Hide the limits"
                        } else {
                            "More: limits"
                        },
                        cx,
                    )
                    .ghost()
                    .icon(if more {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.more = !this.more;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        );
        if more {
            parts.push(self.limits_part(window, cx));
        }
        parts
    }

    fn limits_part(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let limits = self.definition.limits;
        let mut section = self
            .section("workflow-step-limits", "Limits", cx)
            .child(Self::help(
                "workflow-step-limits-help".to_owned(),
                "Every workflow has limits. A run that reaches one stops and says which. \
                 Raising a limit lets this workflow do more, so Sovra shows it to you as a \
                 change of its own before the workflow is turned on.",
                cx,
            ));
        for limit in Limit::ALL {
            if limit == Limit::Queue && limits.overlap == Overlap::Skip {
                continue;
            }
            let field = FieldId::Limit(limit);
            let (label, protects) = limit.words();
            let help = format!("{protects} A new workflow starts with {}.", limit.starter());
            section = section.child(if limit.ms(&limits).is_some() {
                self.span_field(&field, label, &help, window, cx)
            } else {
                self.text_field(
                    &field,
                    label,
                    &help,
                    &limit.count(&limits).to_string(),
                    "",
                    window,
                    cx,
                )
            });
            if limit == Limit::Tries {
                // Where overlapping runs are decided sits with the counts.
                section = section.child(Self::choices(
                    "workflow-step-overlap",
                    "If it is due while it is still running",
                    vec![
                        ("skip", "Skip that run".to_owned()),
                        ("queue", "Let it wait its turn".to_owned()),
                    ],
                    Some(usize::from(limits.overlap == Overlap::Queue)),
                    pick(|this, at, _, cx| {
                        let mut limits = this.definition.limits;
                        limits.overlap = if at == 0 {
                            Overlap::Skip
                        } else {
                            Overlap::Queue
                        };
                        if limits != this.definition.limits {
                            this.send(
                                &FieldId::Limit(Limit::Queue),
                                vec![Edit::SetLimits { limits }],
                                cx,
                            );
                        }
                    }),
                    cx,
                ));
            }
        }
        section.into_any_element()
    }
}
