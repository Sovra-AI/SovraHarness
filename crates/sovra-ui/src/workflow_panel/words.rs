//! The plain words the Workflows page and the Workflow pane say about a
//! workflow: its state in one line, the marks on a list row, a kept version,
//! and which lines of a suggestion are new.
//!
//! Nothing here is about what a workflow does. Those words (the sentences, the
//! card, a refusal, what a change lets the workflow do) are written by
//! `sovra_core::workflows` and shown as they are. These are only the words
//! around them, kept in one place and free of any view so they are tested
//! without a window.

use std::borrow::Cow;
use std::fmt::Write as _;

use sovra_core::workflow_desk::{KeptWhy, NextStep, VersionRow, WorkflowRow, WorkflowView};
use sovra_core::workflow_runs::LatestRun;
use sovra_core::workflows::{Sentence, StartedBy, StepId, in_quotes};
use sovra_core::{LocalZone, Timestamp};

/// Said wherever a workflow can be deleted, before the last press.
pub(crate) const DELETES_THE_HISTORY: &str = "The history of its runs is deleted too. The files, \
                                              folders and notes they made stay, and so does its \
                                              chat.";

/// What a line break inside a workflow's own text is shown as.
const BREAK: &str = " \u{21b5} ";

/// Whether `text` holds anything a person would not see in a text box. A tab
/// is only room between words.
pub(crate) fn has_hidden(text: &str) -> bool {
    match visible(text) {
        Cow::Borrowed(_) => false,
        Cow::Owned(shown) => shown != text.replace('\t', " "),
    }
}

/// `text` as one block a person can trust to be all there is: a line break is
/// a mark in the line and not a new line, a character that does not show is
/// said to be there, and a long gap is counted.
///
/// A workflow's names, questions and messages may be written by a model or
/// come in a shared file. Drawn as they are, a question with a line break
/// could look like a heading of Sovra's own under it, and a character that
/// turns text around could make a folder read as another. Whatever draws
/// words that may hold a workflow's own text draws them through this. Sovra's
/// own words have nothing of the kind in them, so they come out as they are.
pub(crate) fn visible(text: &str) -> Cow<'_, str> {
    // Nearly everything a frame draws ends here.
    let plain = |byte: u8| (b' '..=b'~').contains(&byte);
    if text.bytes().all(plain) && !text.contains("    ") {
        return Cow::Borrowed(text);
    }
    let characters: Vec<char> = text.chars().collect();
    let mut shown = String::with_capacity(text.len());
    let mut at = 0;
    // How many of the characters from `at` on `is` holds for.
    let run = |at: usize, is: &dyn Fn(usize) -> bool| {
        (at..characters.len()).take_while(|at| is(*at)).count()
    };
    while let Some(one) = characters.get(at).copied() {
        let breaks = run(at, &|at| is_break(characters[at]));
        let hidden = run(at, &|at| is_hidden(&characters, at));
        let gap = run(at, &|at| is_gap(characters[at]));
        if breaks > 0 {
            let kept = shown.trim_end_matches(' ').len();
            shown.truncate(kept);
            shown.push_str(BREAK);
            at += breaks;
            // The mark has its own space after it.
            at += run(at, &|at| characters[at] == ' ');
        } else if hidden > 0 {
            // Writing into a string cannot fail.
            let _ = match hidden {
                1 => write!(shown, "[hidden character]"),
                many => write!(shown, "[{many} hidden characters]"),
            };
            at += hidden;
        } else if gap > 3 {
            let _ = write!(shown, " [{gap} spaces] ");
            at += gap;
        } else {
            shown.push(if one == '\t' { ' ' } else { one });
            at += 1;
        }
    }
    if shown == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(shown)
    }
}

const fn is_break(one: char) -> bool {
    matches!(
        one,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// A character that is only room between others.
fn is_gap(one: char) -> bool {
    !is_break(one) && one.is_whitespace()
}

/// Whether the character at `at` takes no room, or turns the text around it
/// about, so that a person cannot see it is there.
fn is_hidden(characters: &[char], at: usize) -> bool {
    let one = characters[at];
    // Joining marks and the marks that pick a picture's look are part of how
    // some languages and pictures are written. Beside plain letters they are
    // not.
    let beside = |at: Option<usize>| {
        at.and_then(|at| characters.get(at))
            .is_some_and(|one| !one.is_ascii() && !one.is_whitespace())
    };
    match one {
        '\u{200c}' | '\u{200d}' => !(beside(at.checked_sub(1)) && beside(Some(at + 1))),
        '\u{fe0e}' | '\u{fe0f}' => {
            let keycap = at
                .checked_sub(1)
                .is_some_and(|at| matches!(characters[at], '0'..='9' | '#' | '*'));
            !(keycap || beside(at.checked_sub(1)))
        }
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0d}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}' => true,
        _ => one.is_control() && one != '\t' && !is_break(one),
    }
}

/// "3 things", "1 thing".
fn things(count: usize) -> String {
    if count == 1 {
        "1 thing".to_owned()
    } else {
        format!("{count} things")
    }
}

/// The state of an open workflow in one line, under its name.
pub(crate) fn status_line(view: &WorkflowView) -> String {
    let to_fill = view.report.errors().count();
    let waiting = view.proposals.len();
    // Whether it has ever been in use decides between a draft and "Off".
    let was_on = view.in_use.is_some();
    match (view.on, view.changes_not_in_use) {
        (true, true) => "On. Changes not in use yet".to_owned(),
        (true, false) => "On".to_owned(),
        (false, _) if to_fill > 0 && was_on => format!("Off: {} to fill in", things(to_fill)),
        (false, _) if to_fill > 0 => format!("Draft: {} to fill in", things(to_fill)),
        (false, _) if waiting > 0 => "A change is waiting for your answer".to_owned(),
        (false, _) if was_on => "Off".to_owned(),
        (false, _) => view.next.map_or("Off", NextStep::words).to_owned(),
    }
}

/// "On" or "Off", in a word.
pub(crate) const fn on_word(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

/// What a list row says after "On" or "Off".
pub(crate) fn row_marks(row: &WorkflowRow) -> Vec<&'static str> {
    let mut marks = Vec::new();
    if row.problem.is_some() {
        return marks;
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
pub(crate) fn row_name(row: &WorkflowRow) -> String {
    let mut name = format!("{}. {}.", visible(&row.shown_as), on_word(row.on));
    for mark in row_marks(row) {
        name.push(' ');
        name.push_str(mark);
        name.push('.');
    }
    if let Some(problem) = &row.problem {
        name.push(' ');
        name.push_str(problem);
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

/// A day and a time on the person's own clock: "Today · 14:05".
pub(crate) fn when_words(zone: &LocalZone, at: Timestamp) -> String {
    let stamp = zone.rfc3339(at);
    let clock = stamp
        .split_once('T')
        .and_then(|(_, rest)| rest.get(..5))
        .unwrap_or_default();
    format!("{} · {clock}", zone.day_words(at))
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
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )
    }

    #[test]
    fn the_state_line_and_the_list_row_say_where_a_workflow_stands() {
        use sovra_core::workflow_desk::{DeskRecord, PersonAt};
        let never_on = DeskRecord::default();
        // Nothing in it yet: a draft, with what is missing counted.
        let empty = seen(0, &never_on);
        assert_eq!(status_line(&empty), "Draft: 1 thing to fill in");
        let row = WorkflowRow::of(&empty);
        assert_eq!(row_marks(&row), ["Not ready yet"]);
        assert_eq!(row_name(&row), "Mine. Off. Not ready yet.");

        // Finished, tried as it is, and the try worked.
        let mut tried = DeskRecord::default();
        tried.note_try(sovra_core::workflow_desk::Tried::new(
            seen(1, &never_on).hash,
            Timestamp(1),
            true,
            None,
        ));
        let ready = seen(1, &tried);
        assert_eq!(status_line(&ready), "Ready to turn on");
        assert_eq!(row_marks(&WorkflowRow::of(&ready)), ["Ready to turn on"]);

        // Finished and not tried: nothing is wrong with it, and that is not
        // what the list says.
        let untried = seen(1, &never_on);
        assert_eq!(status_line(&untried), "Ready to try");
        assert_eq!(row_marks(&WorkflowRow::of(&untried)), ["Ready to try"]);

        // On as it is: "On" says it all, and "Ready" would only repeat it.
        let mut on = DeskRecord::default();
        on.turn_on(ready.hash, 0, PersonAt::ThisComputer, Timestamp(1));
        let in_use = seen(1, &on);
        assert_eq!(status_line(&in_use), "On");
        assert_eq!(row_marks(&WorkflowRow::of(&in_use)), [""; 0]);
        assert_eq!(row_name(&WorkflowRow::of(&in_use)), "Mine. On.");

        // On, and changed since. The changes have to be tried before they
        // are put into use.
        let changed = seen(2, &on);
        assert_eq!(status_line(&changed), "On. Changes not in use yet");
        assert_eq!(
            row_marks(&WorkflowRow::of(&changed)),
            ["Changes not in use yet", "Ready to try"]
        );
        on.note_try(sovra_core::workflow_desk::Tried::new(
            changed.hash,
            Timestamp(2),
            true,
            None,
        ));
        assert_eq!(
            row_marks(&WorkflowRow::of(&seen(2, &on))),
            ["Changes not in use yet"]
        );

        // Turned off again: it is "Off", not a draft, whatever is missing.
        on.turn_off(PersonAt::ThisComputer, Timestamp(3));
        assert_eq!(status_line(&seen(1, &on)), "Off");
        assert_eq!(status_line(&seen(0, &on)), "Off: 1 thing to fill in");

        // A file that cannot be read says its problem and nothing else.
        let broken = WorkflowRow {
            problem: Some("Sovra cannot read it.".to_owned()),
            ..row
        };
        assert_eq!(row_marks(&broken), [""; 0]);
        assert_eq!(row_name(&broken), "Mine. Off. Sovra cannot read it.");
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
    fn nothing_in_a_workflows_own_words_is_hidden_and_ordinary_words_are_left_alone() {
        // What people write in any language, and pictures made of several
        // characters, are shown as they are.
        for plain in [
            "",
            "Move the invoice into Paid?",
            "/home/sam/My  Folder/Año 2026",
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
            "\u{2764}\u{fe0f} \u{1f469}\u{200d}\u{1f467} 1\u{fe0f}\u{20e3}",
            "\u{65e5}\u{672c}\u{8a9e}",
        ] {
            assert_eq!(visible(plain), plain);
            assert!(!has_hidden(plain), "{plain:?}");
        }
        for (written, shown) in [
            ("One\nTwo", "One \u{21b5} Two"),
            ("One \r\n\r\n  Two", "One \u{21b5} Two"),
            ("One\u{2028}Two\u{85}", "One \u{21b5} Two \u{21b5} "),
            ("a\u{202e}b", "a[hidden character]b"),
            ("a\u{200b}\u{200b}\u{feff}b", "a[3 hidden characters]b"),
            // The same joining marks between plain letters hide something.
            ("in\u{200d}voice", "in[hidden character]voice"),
            ("a\u{fe0f}", "a[hidden character]"),
            ("a\u{7}\u{1b}[2J", "a[2 hidden characters][2J"),
            (
                "Yes?          It can change:",
                "Yes? [10 spaces] It can change:",
            ),
        ] {
            assert_eq!(visible(written), shown, "{written:?}");
            assert!(has_hidden(written), "{written:?}");
        }
        assert_eq!(visible("One\tTwo"), "One Two");
        assert!(!has_hidden("One\tTwo"));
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
