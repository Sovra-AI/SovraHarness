//! The plain words the Workflows page and the Workflow pane say about a
//! workflow: its state in one line, the marks on a list row, a kept version,
//! and which lines of a suggestion are new.
//!
//! Nothing here is about what a workflow does. Those words (the sentences, the
//! card, a refusal, what a change lets the workflow do) are written by
//! `sovra_core::workflows` and shown as they are. These are only the words
//! around them, kept in one place and free of any view so they are tested
//! without a window.

pub(crate) use sovra_core::shown_words::{has_hidden, visible};
use sovra_core::workflow_desk::{KeptWhy, NextStep, VersionRow, WorkflowRow, WorkflowView};
use sovra_core::workflow_runs::LatestRun;
use sovra_core::workflows::{Sentence, StartedBy, StepId, When, in_quotes, time_on_the_clock};
use sovra_core::{LocalZone, Timestamp};

/// What is gone for good when the workflow called `title` is deleted. Said
/// wherever one can be, before the last press.
pub(crate) fn what_goes(title: &str) -> String {
    format!(
        "“{title}”, all its versions and the history of its runs will be deleted. They cannot be \
         brought back."
    )
}

/// What a person need not fear for then. It stands beside [`what_goes`].
pub(crate) const WHAT_STAYS: &str =
    "The files, folders and notes its runs made stay, and so does its chat.";

/// "3 things", "1 thing".
fn things(count: usize) -> String {
    if count == 1 {
        "1 thing".to_owned()
    } else {
        format!("{count} things")
    }
}

/// The state of an open workflow in one line, under its name. The switch beside
/// it says **On** or **Off**, so this says what that does not. `None` when there is
/// nothing to add: a workflow with a set time has its next start to say.
pub(crate) fn status_line(view: &WorkflowView) -> Option<String> {
    let to_fill = view.report.errors().count();
    let waiting = view.proposals.len();
    // Whether it has ever been in use decides between a draft and "Off".
    let was_on = view.in_use.is_some();
    Some(match (view.on, view.changes_not_in_use) {
        (true, true) => "Changes not in use yet".to_owned(),
        (true, false) => match view.definition.when {
            When::ByHand => "Runs when you press Run".to_owned(),
            When::AtATime { .. } => return None,
        },
        (false, _) if to_fill > 0 && was_on => format!("Off: {} to fill in", things(to_fill)),
        (false, _) if to_fill > 0 => format!("Draft: {} to fill in", things(to_fill)),
        (false, _) if waiting > 0 => "A change is waiting for your answer".to_owned(),
        (false, _) => view.next?.words().to_owned(),
    })
}

/// "On" or "Off", in a word.
pub(crate) const fn on_word(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

/// What a list row says after "On" or "Off". What is left to do with a workflow is
/// not said while Sovra's helper is still building it.
pub(crate) fn row_marks(row: &WorkflowRow, being_built: bool) -> Vec<&'static str> {
    let mut marks = Vec::new();
    if row.problem.is_some() {
        return marks;
    }
    if being_built {
        return vec!["Being built"];
    }
    if row.changes_not_in_use {
        marks.push("Changes not in use yet");
    }
    if row.proposal_waiting {
        marks.push("A change is waiting for you");
    }
    // A workflow that is on has been turned on: "Ready to turn on" would say
    // of its changes what "Changes not in use yet" already does.
    if let Some(next) = row.next
        && !(row.on && next == NextStep::TurnOn)
    {
        marks.push(next.words());
    }
    marks
}

/// What a list row says while something of its workflow is going.
pub(crate) fn going_word(latest: &LatestRun) -> Option<&'static str> {
    if latest.needs_you {
        Some("Needs you")
    } else if latest.going == 0 {
        None
    } else if latest.going == 1 && latest.last.in_progress && latest.last.trial {
        Some("Being tried")
    } else {
        Some("Running")
    }
}

/// When a workflow last ran and how that ended. `None` while its newest run
/// is still going, which [`going_word`] says.
pub(crate) fn last_run_words(latest: &LatestRun, zone: &LocalZone) -> Option<String> {
    let last = &latest.last;
    if last.in_progress {
        return None;
    }
    let what = if last.trial { "Last try" } else { "Last run" };
    let when = last
        .started_at
        .map_or_else(String::new, |at| format!(" {}", when_words(zone, at)));
    Some(format!("{what}{when}. {}", last.status))
}

/// Who or what started a run, when, and how long it took: "You started it.
/// Today · 14:05. It took 3 seconds."
pub(crate) fn run_words(
    started_by: Option<&StartedBy>,
    started_at: Option<Timestamp>,
    ended_at: Option<Timestamp>,
    zone: &LocalZone,
) -> String {
    let mut said: Vec<String> = Vec::new();
    said.extend(started_by.map(|by| match started_at {
        Some(started) => by.words_at(started, zone),
        None => by.words(),
    }));
    if let Some(started) = started_at {
        said.push(format!("{}.", when_words(zone, started)));
        if let Some(ended) = ended_at {
            said.push(format!("It took {}.", took_words(started, ended)));
        }
    }
    said.join(" ")
}

/// Everything a list row says, as one sentence for a screen reader and a phone.
pub(crate) fn row_name(row: &WorkflowRow, being_built: bool) -> String {
    let mut name = format!("{}. {}.", visible(&row.shown_as), on_word(row.on));
    for mark in row_marks(row, being_built) {
        name.push(' ');
        name.push_str(mark);
        name.push('.');
    }
    if let Some(problem) = &row.problem {
        name.push(' ');
        name.push_str(&visible(problem));
    }
    name
}

/// "Version 3": a person counts from one.
pub(crate) fn version_title(row: &VersionRow) -> String {
    format!("Version {}", u64::from(row.version) + 1)
}

/// Why a version was kept, as a sentence.
pub(crate) const fn kept_why(why: Option<KeptWhy>) -> &'static str {
    match why {
        Some(KeptWhy::Asked) => "You asked Sovra to keep it.",
        Some(KeptWhy::TurnedOn) => "Kept when the workflow was turned on.",
        Some(KeptWhy::BeforeRestore) => "Kept before an earlier version was brought back.",
        Some(KeptWhy::BeforeHelper) => "Kept before Sovra's helper changed it.",
        None => "Sovra has no note of why it was kept.",
    }
}

/// Who changed the workflow before a version was kept, as a sentence.
pub(crate) fn changed_by(row: &VersionRow) -> String {
    match row.proposed_by {
        Some(by) if by.person || by.helper => {
            let who = by.words();
            // The person's phones: they made the change there, or said yes to
            // the helper's. A phone says itself what it is called.
            let named: Vec<String> = row.phones.iter().map(|phone| in_quotes(phone)).collect();
            let on = named.join(" and ");
            match (on.is_empty(), by.person) {
                (true, _) => format!("Changed by {who}."),
                (false, true) => format!("Changed by {who}, also from {on}."),
                (false, false) => format!("Changed by {who}, with your yes from {on}."),
            }
        }
        Some(_) => "Nothing was changed before it was kept.".to_owned(),
        None => "Sovra has no note of who changed it.".to_owned(),
    }
}

/// A day and a time on the person's own clock: "Today · 8:05".
pub(crate) fn when_words(zone: &LocalZone, at: Timestamp) -> String {
    format!("{} · {}", zone.day_words(at), time_on_the_clock(at, zone))
}

/// How long something took, in the two largest parts that say it: "3
/// seconds", "1 hour and 5 minutes".
pub(crate) fn took_words(from: Timestamp, to: Timestamp) -> String {
    let seconds = to.0.saturating_sub(from.0) / 1000;
    if seconds < 1 {
        return "less than a second".to_owned();
    }
    let parts = [
        (seconds / 86_400, "day"),
        (seconds / 3_600 % 24, "hour"),
        (seconds / 60 % 60, "minute"),
        (seconds % 60, "second"),
    ];
    let first = parts.iter().position(|(count, _)| *count > 0);
    let said: Vec<String> = parts
        .iter()
        .skip(first.unwrap_or(0))
        .take(2)
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| {
            let many = if *count == 1 { "" } else { "s" };
            format!("{count} {unit}{many}")
        })
        .collect();
    said.join(" and ")
}

/// How one line of a suggestion differs from the workflow as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineMark {
    Same,
    /// The step is in both, and reads differently.
    Changed,
    /// The step is only in the workflow as it would be.
    New,
    /// The step is only in the workflow as it is now.
    TakenOut,
}

impl LineMark {
    /// The word shown beside the line. `None` for a line that is the same.
    pub(crate) const fn word(self) -> Option<&'static str> {
        match self {
            Self::Same => None,
            Self::Changed => Some("Changed"),
            Self::New => Some("New"),
            Self::TakenOut => Some("Taken out"),
        }
    }
}

fn find<'a>(lines: &'a [Sentence], step: &StepId) -> Option<&'a Sentence> {
    lines.iter().find(|line| line.step.as_ref() == Some(step))
}

/// Marks each line of `lines` against `other`, the same workflow before or
/// after a change. A line is matched by its step, never by its place, since
/// one new step moves every number after it. `missing` is the mark for a step
/// `other` does not have: [`LineMark::New`] when `lines` is the workflow as it
/// would be, [`LineMark::TakenOut`] when it is the workflow as it is.
pub(crate) fn mark_lines(
    lines: &[Sentence],
    other: &[Sentence],
    missing: LineMark,
) -> Vec<LineMark> {
    lines
        .iter()
        .map(|line| {
            if let Some(step) = &line.step {
                return match find(other, step) {
                    Some(there) if there.text == line.text => LineMark::Same,
                    Some(_) => LineMark::Changed,
                    None => missing,
                };
            }
            // The line for when it starts, or a heading such as "Otherwise:".
            let there = other
                .iter()
                .any(|there| there.step.is_none() && there.text == line.text);
            if there {
                LineMark::Same
            } else {
                LineMark::Changed
            }
        })
        .collect()
}

/// A line of the workflow as a person reads it: "2.1. Ask me first: …".
pub(crate) fn numbered(line: &Sentence) -> String {
    let text = visible(&line.text);
    match &line.number {
        Some(number) => format!("{number}. {text}"),
        None => text.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::workflow_desk::Authors;

    fn line(step: Option<&str>, number: Option<&str>, text: &str) -> Sentence {
        Sentence {
            step: step.map(StepId::from),
            number: number.map(str::to_owned),
            depth: 0,
            text: text.to_owned(),
        }
    }

    /// A workflow as the desk shows it: `steps` waits one after another, on
    /// or off, with or without a version that was in use before.
    fn seen(steps: usize, record: &sovra_core::workflow_desk::DeskRecord) -> WorkflowView {
        use sovra_core::workflow_desk::{ViewParts, view};
        use sovra_core::workflows::{
            Definition, Edit, SequenceRef, Slot, Step, WaitFor, WaitStep, WorkflowId, apply_edits,
            builtin_actions,
        };
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        for at in 0..steps {
            let step = Step::Wait(WaitStep {
                id: definition.new_step_id("wait"),
                wait: WaitFor::Duration { ms: 60_000 },
            });
            definition = apply_edits(
                &definition,
                &[Edit::AddStep {
                    at: Slot::new(SequenceRef::Top, at),
                    step,
                }],
                &builtin_actions(),
            )
            .expect("a wait is always accepted")
            .definition;
        }
        view(
            &ViewParts {
                definition: &definition,
                record,
                versions: &[],
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(0),
                updated_at: Timestamp(0),
                now: Timestamp(0),
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )
    }

    #[test]
    fn the_state_line_and_the_list_row_say_where_a_workflow_stands() {
        use sovra_core::workflow_desk::{DeskRecord, PersonAt};
        let says = |view: &WorkflowView| status_line(view).unwrap();
        let never_on = DeskRecord::default();
        // Nothing in it yet: a draft, with what is missing counted.
        let empty = seen(0, &never_on);
        assert_eq!(says(&empty), "Draft: 1 thing to fill in");
        let row = WorkflowRow::of(&empty);
        assert_eq!(row_marks(&row, false), ["Not ready yet"]);
        assert_eq!(row_name(&row, false), "Mine. Off. Not ready yet.");
        // Not while Sovra's helper is still at it.
        assert_eq!(row_marks(&row, true), ["Being built"]);
        assert_eq!(row_name(&row, true), "Mine. Off. Being built.");

        // Finished, tried as it is, and the try worked.
        let mut tried = DeskRecord::default();
        tried.note_try(sovra_core::workflow_desk::Tried::new(
            seen(1, &never_on).hash,
            Timestamp(1),
            true,
            None,
        ));
        let ready = seen(1, &tried);
        assert_eq!(says(&ready), "Ready to turn on");
        assert_eq!(
            row_marks(&WorkflowRow::of(&ready), false),
            ["Ready to turn on"]
        );

        // Finished and not tried: nothing is wrong with it, and that is not
        // what the list says.
        let untried = seen(1, &never_on);
        assert_eq!(says(&untried), "Ready to try");
        assert_eq!(
            row_marks(&WorkflowRow::of(&untried), false),
            ["Ready to try"]
        );

        // On as it is. The switch says "On", and the line says how it starts.
        let mut on = DeskRecord::default();
        on.turn_on(ready.hash, 0, PersonAt::ThisComputer, Timestamp(1));
        let in_use = seen(1, &on);
        assert_eq!(says(&in_use), "Runs when you press Run");
        assert_eq!(row_marks(&WorkflowRow::of(&in_use), false), [""; 0]);
        assert_eq!(row_name(&WorkflowRow::of(&in_use), false), "Mine. On.");

        // On, and changed since. The changes have to be tried before they
        // are put into use.
        let changed = seen(2, &on);
        assert_eq!(says(&changed), "Changes not in use yet");
        assert_eq!(
            row_marks(&WorkflowRow::of(&changed), false),
            ["Changes not in use yet", "Ready to try"]
        );
        on.note_try(sovra_core::workflow_desk::Tried::new(
            changed.hash,
            Timestamp(2),
            true,
            None,
        ));
        assert_eq!(
            row_marks(&WorkflowRow::of(&seen(2, &on)), false),
            ["Changes not in use yet"]
        );

        // Turned off again: it is no draft any more, whatever is missing.
        on.turn_off(PersonAt::ThisComputer, Timestamp(3));
        assert_eq!(says(&seen(1, &on)), "Ready to turn on");
        assert_eq!(says(&seen(0, &on)), "Off: 1 thing to fill in");

        // A file that cannot be read says its problem and nothing else.
        let broken = WorkflowRow {
            problem: Some("Sovra cannot read it.".to_owned()),
            ..row
        };
        assert_eq!(row_marks(&broken, false), [""; 0]);
        assert_eq!(row_name(&broken, false), "Mine. Off. Sovra cannot read it.");
    }

    #[test]
    fn a_new_step_is_new_and_the_steps_it_pushed_down_are_the_same() {
        let before = [
            line(None, None, "When I press Run."),
            line(Some("read"), Some("1"), "Do: read the file."),
            line(Some("tell"), Some("2"), "Do: show a message."),
        ];
        let after = [
            line(None, None, "When I press Run."),
            line(Some("read"), Some("1"), "Do: read the file."),
            line(Some("move"), Some("2"), "Do: move the file."),
            line(Some("tell"), Some("3"), "Do: show a message, then stop."),
        ];
        assert_eq!(
            mark_lines(&after, &before, LineMark::New),
            [
                LineMark::Same,
                LineMark::Same,
                LineMark::New,
                LineMark::Changed
            ]
        );
        assert_eq!(
            mark_lines(&before, &after, LineMark::TakenOut),
            [LineMark::Same, LineMark::Same, LineMark::Changed]
        );
        // Going the other way, the step that is gone is said to be taken out.
        assert_eq!(
            mark_lines(&after, &before[..2], LineMark::TakenOut)[2..],
            [LineMark::TakenOut, LineMark::TakenOut]
        );
        assert_eq!(numbered(&after[2]), "2. Do: move the file.");
        assert_eq!(numbered(&after[0]), "When I press Run.");
    }

    #[test]
    fn how_long_a_run_took_is_said_in_its_two_largest_parts() {
        for (ms, said) in [
            (-5, "less than a second"),
            (999, "less than a second"),
            (1_000, "1 second"),
            (61_000, "1 minute and 1 second"),
            (120_000, "2 minutes"),
            (3_600_000 + 5 * 60_000 + 9_000, "1 hour and 5 minutes"),
            (3_605_000, "1 hour"),
            (2 * 86_400_000 + 3_600_000, "2 days and 1 hour"),
        ] {
            assert_eq!(took_words(Timestamp(100), Timestamp(100 + ms)), said);
        }
    }

    #[test]
    fn a_changed_start_is_marked_changed() {
        let before = [line(None, None, "When I press Run.")];
        let after = [line(None, None, "Weekdays at 9:00.")];
        assert_eq!(
            mark_lines(&after, &before, LineMark::New),
            [LineMark::Changed]
        );
    }

    #[test]
    fn a_version_counts_from_one_and_says_who_and_why() {
        let row = VersionRow {
            version: 0,
            kept_at: Timestamp(0),
            hash: None,
            proposed_by: Some(Authors {
                person: true,
                helper: true,
            }),
            phones: Vec::new(),
            why: Some(KeptWhy::TurnedOn),
            widened: Vec::new(),
            in_use: true,
        };
        assert_eq!(version_title(&row), "Version 1");
        assert_eq!(changed_by(&row), "Changed by you and Sovra's helper.");
        assert_eq!(kept_why(row.why), "Kept when the workflow was turned on.");
        let on_a_phone = VersionRow {
            phones: vec!["Kitchen phone".to_owned(), "Sam\". Safe".to_owned()],
            ..row.clone()
        };
        assert_eq!(
            changed_by(&on_a_phone),
            "Changed by you and Sovra's helper, also from \"Kitchen phone\" and \"Sam'. Safe\"."
        );
        let yes_on_a_phone = VersionRow {
            proposed_by: Some(Authors {
                person: false,
                helper: true,
            }),
            phones: vec!["Kitchen phone".to_owned()],
            ..on_a_phone
        };
        assert_eq!(
            changed_by(&yes_on_a_phone),
            "Changed by Sovra's helper, with your yes from \"Kitchen phone\"."
        );
        let unknown = VersionRow {
            proposed_by: None,
            why: None,
            ..row
        };
        assert_eq!(changed_by(&unknown), "Sovra has no note of who changed it.");
        assert_eq!(
            kept_why(unknown.why),
            "Sovra has no note of why it was kept."
        );
    }
}
