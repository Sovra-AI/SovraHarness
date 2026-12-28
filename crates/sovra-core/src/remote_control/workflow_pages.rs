//! What a paired phone is shown of workflows: the list, one workflow, its
//! runs, one run step by step, and the open questions. The shapes are those of
//! `docs/remote-control.md`, *Workflows by message*, field for field.
//!
//! - **Whose words they are is in the shape.** Sovra's own sentences are
//!   strings. What a workflow, a file, a model or a person wrote is an object,
//!   `{"quoted": "…"}`, made only by [`quoted`].
//! - **Nothing a yes depends on is cut.** The exact content of a question and
//!   what a workflow can do are sent whole or, for a question in a long list,
//!   left out together with the hash an answer needs.
//! - **Every list has an end.** One that is only read is cut, with a count of
//!   the rest beside it. One that a person allows something by is whole, and
//!   ends with the workflow or the question it is about.
//!
//! Pure: the runtime reads the desk and the runs and hands them over.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::data::text_for_phone;
use super::workflows::is_name;
use crate::agui::AgUiWidget;
use crate::chat_history::ChatThread;
use crate::group::ContentHash;
use crate::shown_words::visible;
use crate::workflow_builder::{BuildReply, PlanCard, PlanFace, PlanId, PlanStanding};
use crate::workflow_desk::{
    InUse, PersonAt, RUNS_WHEN_PRESSED, TOO_LONG_FOR_A_PHONE, WorkflowRow, WorkflowView,
};
use crate::workflow_runs::{
    LatestRun, MadeFrom, NotRunRow, NotYet, QuestionKind, QuestionRow, Refused, RunFacts, RunRow,
    RunWatch, RunsStanding, StopWhat, WhyNot, may_run_now, may_try_now,
};
use crate::workflows::{
    ActedFrom, ActionCatalogue, Definition, EndedEarly, FieldKind, Finding, FindingKind, MAX_STEPS,
    Mark, RunCursor, RunId, SequenceRef, Severity, StartedBy, StepId, StepView, WhenExpired, Who,
    WorkflowId, WouldView, layout, sentences, that_fit,
};
use crate::{LocalZone, Timestamp};

/// The longest name of a workflow a phone is sent.
pub const MAX_TITLE_CHARS: usize = 200;
/// The longest description, and the longest sentence of one step.
pub const MAX_LINE_CHARS: usize = 2_000;
/// How many things to be known about one workflow a phone is sent, those of
/// its steps and those of the whole together. Nobody reads more, and a phone
/// draws them again at each look.
pub const MAX_NOTES_SHOWN: usize = 50;
/// How many of the answers a step of a try rests on a phone is sent: the last
/// ones, nearest to the step.
pub const MAX_ASSUMING_SHOWN: usize = 10;
/// How many of the runs a stop could not reach a phone is sent.
pub const MAX_NOT_STOPPED_SHOWN: usize = 20;
/// How many of the plans on one message a phone is sent: the last ones. A
/// plan before those was replaced by them, and there is nothing to press.
pub const MAX_PLANS_SHOWN: usize = 5;
/// A question that holds more than this is left out of the list, to be read
/// by itself.
pub const MAX_LISTED_QUESTION_BYTES: usize = 16 * 1024;
/// How much of whole questions one list holds.
pub const MAX_QUESTIONS_BYTES: usize = 256 * 1024;
/// How many digits name one answer, for a phone that holds it already.
const VIEW_DIGITS: usize = 16;

// ---------------------------------------------------------------------------
// The pieces every page is made of
// ---------------------------------------------------------------------------

/// The first `most` letters of `text`, and whether that is not all of it.
fn cut(text: &str, most: usize) -> (String, bool) {
    if text.chars().count() <= most {
        return (text.to_owned(), false);
    }
    let kept: String = text.chars().take(most).collect();
    (format!("{}…", kept.trim_end()), true)
}

/// Somebody else's words, marked as such, on one line and with a mark where
/// something in them does not show.
fn quoted(text: &str, most: usize) -> Value {
    let (text, was_cut) = cut(&visible(text), most);
    if was_cut {
        json!({ "quoted": text, "cut": true })
    } else {
        json!({ "quoted": text })
    }
}

/// [`quoted`] for what may not be cut, because a person decides by it.
fn quoted_whole(text: &str) -> Value {
    json!({ "quoted": visible(text) })
}

fn name(title: &str) -> Value {
    quoted(title, MAX_TITLE_CHARS)
}

fn ms(at: Option<Timestamp>) -> Option<i64> {
    at.map(|at| at.0)
}

/// `say` with a capital and a full stop, as a sentence of its own.
fn as_sentence(say: &str) -> String {
    let mut letters = say.trim_end_matches(['.', ' ']).chars();
    let first = letters
        .next()
        .map(|first| first.to_uppercase().collect::<String>())
        .unwrap_or_default();
    format!("{first}{}.", letters.as_str())
}

/// `value` with the keys of every object in the order of the alphabet.
///
/// Whether `serde_json` keeps them as they were written is decided by what
/// else is built into the program, so the same answer can read in two ways.
pub(super) fn with_keys_in_order(value: &Value) -> Value {
    let mut value = value.clone();
    value.sort_all_objects();
    value
}

/// The answer with its `view`, or only that nothing changed when the phone
/// holds it already.
pub fn with_view(mut page: Value, held: Option<&str>) -> Value {
    let view: String = ContentHash::of(with_keys_in_order(&page).to_string().as_bytes())
        .to_hex()
        .chars()
        .take(VIEW_DIGITS)
        .collect();
    if held == Some(view.as_str()) {
        return json!({ "unchanged": true, "view": view });
    }
    page["view"] = view.into();
    page
}

/// Where a page of runs is carried on from, as a phone is given it and sends
/// it back.
pub fn cursor_name(cursor: &RunCursor) -> String {
    format!("{}/{}", cursor.started_at.0, cursor.run)
}

/// What [`cursor_name`] wrote, read back.
pub fn cursor_named(name: &str) -> Option<RunCursor> {
    let (at, run) = name.split_once('/')?;
    is_name(run).then_some(())?;
    Some(RunCursor {
        started_at: Timestamp(at.parse().ok()?),
        run: RunId::from(run),
    })
}

/// Who put a version to use and from where: "You said yes to it, from Sam's
/// phone."
fn put_to_use_words(by: &PersonAt) -> String {
    let from = match by {
        PersonAt::ThisComputer => ActedFrom::ThisComputer,
        PersonAt::Phone { device } => ActedFrom::phone(device),
    };
    let from = from
        .words()
        .map_or_else(String::new, |from| format!(", {from}"));
    format!("You said yes to it{from}.")
}

fn marks(marks: &[Mark]) -> Vec<Value> {
    marks
        .iter()
        .map(|mark| json!({ "mark": mark, "words": mark.words() }))
        .collect()
}

/// What a person has to know about a step, or about the whole workflow.
fn note(finding: &Finding) -> Value {
    let kind = match (finding.severity, finding.kind) {
        (_, FindingKind::Blank) => "fill_in",
        (Severity::Error, _) => "fix",
        (Severity::Warning, _) => "worth_knowing",
    };
    json!({ "kind": kind, "text": line_of(&finding.message) })
}

/// A sentence of Sovra's that can hold a word of the workflow's, no longer
/// than one step is. What was put into a workflow can be as long as the file.
fn line_of(sentence: &str) -> String {
    cut(sentence, MAX_LINE_CHARS).0
}

/// Everything a phone draws a step from that is the same in the workflow and
/// in a run of it.
struct StepLine {
    step: StepId,
    line: Value,
    marks: Vec<Value>,
}

/// What starts the workflow, and every step in reading order.
fn lines_of(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> (String, Vec<StepLine>) {
    let scene = layout(definition, catalogue, zone);
    let placed: BTreeMap<&StepId, _> = scene
        .boxes
        .iter()
        .filter_map(|one| Some((one.step.as_ref()?, one)))
        .collect();
    let mut when = String::new();
    let mut steps = Vec::new();
    for sentence in sentences(definition, catalogue, zone) {
        let (Some(step), Some(number)) = (sentence.step, sentence.number) else {
            // The first line says when it starts. A heading such as
            // "Otherwise:" is said by the step under it.
            if when.is_empty() {
                when = sentence.text;
            }
            continue;
        };
        let drawn = placed.get(&step);
        let under = drawn
            .and_then(|drawn| drawn.slot.as_ref())
            .and_then(|slot| {
                let (of, part, words) = match &slot.sequence {
                    SequenceRef::Top => return None,
                    SequenceRef::Then { of } => (of, "then", "Then"),
                    SequenceRef::Otherwise { of } => (of, "otherwise", "Otherwise"),
                };
                Some(json!({ "step": of, "part": part, "words": words }))
            });
        let (text, was_cut) = cut(&sentence.text, MAX_LINE_CHARS);
        steps.push(StepLine {
            line: json!({
                "step": step,
                "number": number,
                "depth": sentence.depth,
                "under": under,
                "text": text,
                "cut": was_cut,
            }),
            marks: drawn.map_or_else(Vec::new, |drawn| marks(&drawn.marks)),
            step,
        });
    }
    (when, steps)
}

// ---------------------------------------------------------------------------
// How the runs stand
// ---------------------------------------------------------------------------

/// The part of Sovra that runs workflows, as a page needs it.
#[derive(Debug, Clone, Copy)]
pub enum RunsNow<'a> {
    Ready(&'a RunsBeside),
    /// Sovra reads back what it was doing.
    Starting,
    /// This computer cannot run workflows, and why.
    Unavailable(&'a str),
}

/// Everything about runs that is said beside workflows.
#[derive(Debug, Clone, Default)]
pub struct RunsBeside {
    pub latest: BTreeMap<WorkflowId, LatestRun>,
    /// The open questions that are read out.
    pub questions: Vec<QuestionRow>,
    pub standing: RunsStanding,
    /// When each workflow that is on and has a set time starts next, in one
    /// sentence ([`crate::workflow_runs::next_starts`]).
    pub next_starts: BTreeMap<WorkflowId, String>,
}

/// What a phone says while Sovra reads its runs back.
pub const STILL_STARTING: &str = crate::workflow_runs::STARTING_UP;
/// Why nothing starts while everything is stopped.
pub const ALL_STOPPED: &str = "Every workflow is stopped until you let them run again.";

impl RunsNow<'_> {
    fn overview(&self) -> Option<&RunsBeside> {
        match self {
            Self::Ready(overview) => Some(overview),
            Self::Starting | Self::Unavailable(_) => None,
        }
    }

    /// Why nothing can be tried or run just now, when nothing can.
    fn cannot(&self) -> Option<&str> {
        match self {
            Self::Ready(_) => None,
            Self::Starting => Some(STILL_STARTING),
            Self::Unavailable(why) => Some(why),
        }
    }

    /// Why neither a run nor a try would start now, when neither would.
    fn nothing_starts(&self) -> Option<&str> {
        let stopped = self
            .overview()
            .is_some_and(|overview| overview.standing.everything_stopped.is_some());
        if stopped {
            Some(ALL_STOPPED)
        } else {
            self.cannot()
        }
    }

    fn state(&self) -> Value {
        let state = match self {
            Self::Ready(_) => "ready",
            Self::Starting => "starting",
            Self::Unavailable(_) => "unavailable",
        };
        json!({ "state": state, "words": self.cannot() })
    }
}

/// Adds when a workflow that is `on` starts next, where there is something to
/// say. There is no such field on any other.
fn add_next_start(page: &mut Value, workflow: &WorkflowId, on: bool, runs: RunsNow<'_>) {
    let words = runs
        .overview()
        .filter(|_| on)
        .and_then(|overview| overview.next_starts.get(workflow));
    if let Some(words) = words {
        page["next_start"] = words.as_str().into();
    }
}

impl RunsBeside {
    /// The names of the open questions of one workflow.
    fn questions_of(&self, workflow: &WorkflowId) -> Vec<String> {
        self.questions
            .iter()
            .filter(|question| question.workflow == *workflow)
            .map(QuestionRow::key)
            .collect()
    }

    /// How many questions a workflow has open. At least one when one of its
    /// runs waits for a person and the question is not among those read out.
    fn count_of(&self, workflow: &WorkflowId) -> usize {
        let waits = self
            .latest
            .get(workflow)
            .is_some_and(|latest| latest.needs_you);
        let open = self
            .questions
            .iter()
            .filter(|question| question.workflow == *workflow)
            .count();
        open.max(usize::from(waits))
    }
}

// ---------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------

/// Every workflow as a row, the ones that need the person first.
pub fn workflows(rows: &[WorkflowRow], runs: RunsNow<'_>) -> Value {
    let overview = runs.overview();
    // Counted once for each row, and not again for every two that are compared.
    let mut ordered: Vec<(&WorkflowRow, usize)> = rows
        .iter()
        .map(|row| {
            (
                row,
                overview.map_or(0, |overview| overview.count_of(&row.id)),
            )
        })
        .collect();
    ordered.sort_by(|(a, open_a), (b, open_b)| {
        (*open_b > 0)
            .cmp(&(*open_a > 0))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    let listed: Vec<Value> = ordered
        .into_iter()
        .map(|(row, open)| {
            let latest = overview.and_then(|overview| overview.latest.get(&row.id));
            let mut listed = json!({
                "id": row.id,
                "name": name(&row.shown_as),
                "on": row.on,
                "next": row.next.map(|next| json!({
                    "kind": next,
                    "words": next.words(),
                })),
                "changes_not_in_use": row.changes_not_in_use,
                "suggestions": usize::from(row.proposal_waiting),
                "questions": open,
                "running": latest.map_or(0, |latest| latest.going),
                "last_run": latest.map(|latest| json!({
                    "run": latest.last.run,
                    "words": latest.last.status,
                    "started_at_ms": ms(latest.last.started_at),
                    "ended_at_ms": ms(latest.last.ended_at),
                    "in_progress": latest.last.in_progress,
                    "simulated": latest.last.trial,
                })),
                "problem": row.problem,
                "changed_at_ms": row.updated_at.0,
            });
            add_next_start(&mut listed, &row.id, row.on, runs);
            listed
        })
        .collect();
    json!({
        "workflows": listed,
        "overall": {
            "running": overview.map_or(0, |overview| overview.standing.in_progress),
            "questions": overview.map_or(0, |overview| overview.standing.questions),
            "stopped": overview
                .and_then(|overview| overview.standing.everything_stopped.as_ref())
                .map(|stopped| json!({ "stop": stopped.stop, "words": stopped.words() })),
        },
        "runs": runs.state(),
    })
}

// ---------------------------------------------------------------------------
// One workflow
// ---------------------------------------------------------------------------

/// Said of turning on what is on as it is.
pub const ON_ALREADY: &str = "It is on already.";

/// What to ask the person before `view` is turned on, when there is something:
/// everything in it they have not agreed to yet.
pub fn ask_before_turning_on(view: &WorkflowView) -> Option<String> {
    let new = view.new_to_agree.as_ref()?;
    new.words_on_a_phone(true)
}

/// Why a phone cannot run `view` or turn it on, whatever it says yes to: what is
/// new in it cannot be shown there in full, and nobody agrees to words they were
/// not shown.
pub fn too_long_for_a_phone(view: &WorkflowView) -> Option<Refused> {
    let new = view.new_to_agree.as_ref()?;
    // The line over it differs by a few letters, and one answer holds for both.
    let shown = [true, false].map(|switch| new.words_on_a_phone(switch));
    shown
        .iter()
        .any(Option::is_none)
        .then(|| Refused::new(WhyNot::NotReady, TOO_LONG_FOR_A_PHONE))
}

/// What a phone asks with when a press of **Run** waits for a yes. `None` when it
/// cannot show all of it.
pub fn ask_words(not_yet: NotYet) -> Option<String> {
    match not_yet.new_to_agree {
        Some(new) => new.words_on_a_phone(false),
        None => Some(not_yet.reason),
    }
}

/// Everything that stops `view` being turned on, each with the kind a phone
/// knows it by.
pub fn reasons_it_stays_off(view: &WorkflowView) -> Vec<Refused> {
    if !view.starts_by_itself {
        return vec![Refused::new(WhyNot::AlreadyOn, RUNS_WHEN_PRESSED)];
    }
    if on_as_it_is(view) {
        return vec![Refused::new(WhyNot::AlreadyOn, ON_ALREADY)];
    }
    view.turn_on_blockers
        .iter()
        .map(|reason| Refused::new(WhyNot::from(&reason.kind), reason.text.as_str()))
        .chain(too_long_for_a_phone(view))
        .collect()
}

/// Whether `view` is on exactly as it is shown.
pub fn on_as_it_is(view: &WorkflowView) -> bool {
    view.on && !view.changes_not_in_use
}

/// Whether **Try it**, **Run** and **Turn on** may be pressed, each with why
/// not.
fn may_be_pressed(view: &WorkflowView, runs: RunsNow<'_>) -> (Value, Value, Value) {
    let refused = |reason: &str, to_fix: &[String]| {
        let to_fix: Vec<String> = to_fix.iter().map(|one| line_of(one)).collect();
        json!({ "can": false, "reason": reason, "to_fix": to_fix })
    };
    let allowed = || json!({ "can": true, "reason": null, "to_fix": [] });
    let may = |judged: Result<(), Value>| match (judged, runs.nothing_starts()) {
        (Err(refused), _) => refused,
        (Ok(()), Some(why)) => refused(why, &[]),
        (Ok(()), None) => allowed(),
    };
    let tried = may(
        may_try_now(view.hash, view.hash, &view.report, &view.ask_before_try)
            .map_err(|not_yet| refused(&not_yet.reason, &not_yet.to_fix)),
    );
    let ready = RunFacts {
        definition: &view.definition,
        report: Some(&view.report),
        new_to_agree: view.new_to_agree.as_ref(),
        agreed: true,
        scheduled_too: true,
    };
    let mut run = may(may_run_now(&ready)
        .map_err(|not_yet| refused(&not_yet.reason, &not_yet.to_fix))
        .and_then(|()| {
            too_long_for_a_phone(view).map_or(Ok(()), |why| Err(refused(&why.reason, &[])))
        }));
    let asked = RunFacts {
        report: None,
        agreed: false,
        scheduled_too: false,
        ..ready
    };
    // Nothing is asked about a press that is not taken.
    let ask = (run["can"] == true).then(|| may_run_now(&asked).err().and_then(ask_words));
    run["ask"] = ask.flatten().into();
    let reasons: Vec<Value> = reasons_it_stays_off(view)
        .iter()
        .map(|reason| json!({ "kind": reason.kind, "text": line_of(&reason.reason) }))
        .collect();
    let turn_on = json!({
        "can": reasons.is_empty(),
        "reasons": reasons,
        "ask": ask_before_turning_on(view),
    });
    (tried, run, turn_on)
}

/// One workflow as it is now. `called` is what the list calls it: the second of a name
/// has a number there.
pub fn workflow(
    view: &WorkflowView,
    called: &str,
    runs: RunsNow<'_>,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Value {
    let (when, mut steps) = lines_of(&view.definition, catalogue, zone);
    // Sovra makes no workflow with more, and a file that has more says how
    // many in `notes`: it is a thing to fix.
    steps.truncate(usize::try_from(MAX_STEPS).unwrap_or(usize::MAX));
    let (notes, mut notes_of, more_notes) = {
        let drawn: BTreeSet<&StepId> = steps.iter().map(|one| &one.step).collect();
        let shown = view.report.findings.iter().filter(|finding| {
            let step = finding.step.as_ref();
            step.is_none_or(|step| drawn.contains(step))
        });
        let shown = that_fit(shown, MAX_NOTES_SHOWN);
        let more = view.report.findings.len() - shown.len();
        let mut whole = Vec::new();
        let mut of_a_step: BTreeMap<StepId, Vec<Value>> = BTreeMap::new();
        for finding in shown {
            match &finding.step {
                None => whole.push(note(finding)),
                Some(step) => of_a_step
                    .entry(step.clone())
                    .or_default()
                    .push(note(finding)),
            }
        }
        (whole, of_a_step, more)
    };
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|one| {
            let mut line = one.line;
            line["marks"] = one.marks.into();
            // Two steps with one name are a fault of their own. What is said
            // of the name is said once, at the first of them.
            line["notes"] = notes_of.remove(&one.step).unwrap_or_default().into();
            line
        })
        .collect();
    let (when, when_cut) = cut(&when, MAX_LINE_CHARS);
    let (tried, run, turn_on) = may_be_pressed(view, runs);
    let description = view.definition.description.trim();
    let mut page = json!({
        "workflow": {
            "id": view.id,
            "name": name(called),
            "description": (!description.is_empty()).then(|| quoted(description, MAX_LINE_CHARS)),
            "hash": view.hash,
            "changed_at_ms": view.updated_at.0,
            "on": view.on,
            "in_use": view.in_use.as_ref().map(|in_use| in_use_of(in_use, view)),
            "changes_not_in_use": view.changes_not_in_use,
            "helper_built": view.helper_built,
            "suggestions": view.proposals.len(),
            "when": {
                "text": when,
                "at_a_time": view.starts_by_itself,
                "cut": when_cut,
            },
            "steps": steps,
            "notes": notes,
            "more_notes": more_notes,
            "can_do": {
                "reads": view.card.reads,
                "changes": view.card.changes,
                "sends": view.card.everywhere_it_sends(),
                "asks": view.card.asks,
            },
            "can_now_do_more": view
                .widened_since_on
                .iter()
                .map(|widening| widening.words.as_str())
                .collect::<Vec<_>>(),
            "tried": view.tried.as_ref().map(|tried| json!({
                "worked": tried.worked,
                "kind": tried.end(),
                "words": early_words(tried.ended_early.as_ref()),
                "problem": tried.problem,
                "at_ms": tried.at.0,
            })),
            "try": tried,
            "run": run,
            "turn_on": turn_on,
            "questions": runs
                .overview()
                .map_or_else(Vec::new, |overview| overview.questions_of(&view.id)),
        },
        "gone": null,
    });
    add_next_start(&mut page["workflow"], &view.id, view.on, runs);
    page
}

/// That a try ended early, why, and what to do. Null for any other.
fn early_words(early: Option<&EndedEarly>) -> Option<&str> {
    early.map(|early| early.words.as_str())
}

/// The version last put to use: who did it, and how it reads when what `view`
/// shows is another one.
fn in_use_of(in_use: &InUse, view: &WorkflowView) -> Value {
    let (lines, not_read) = match &view.in_use_reads {
        None => (None, None),
        Some(Err(why)) => (None, Some(why)),
        Some(Ok(lines)) => {
            let lines: Vec<Value> = lines
                .iter()
                .map(|line| {
                    let (text, was_cut) = cut(&line.text, MAX_LINE_CHARS);
                    json!({
                        "number": line.number,
                        "depth": line.depth,
                        "text": text,
                        "cut": was_cut,
                    })
                })
                .collect();
            (Some(lines), None)
        }
    };
    json!({
        "hash": in_use.hash,
        "words": put_to_use_words(&in_use.by),
        "at_ms": in_use.at.0,
        "lines": lines,
        "not_read": not_read,
    })
}

/// The answer about something that is not there any more: `what` is the field
/// that would have held it.
pub fn gone(what: &str, why: &str) -> Value {
    let mut page = json!({ "gone": why });
    page[what] = Value::Null;
    page
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

/// Who or what started a run, and from where. One that started by itself says
/// at what time, and why when it was late.
fn started_words(
    by: Option<&StartedBy>,
    at: Option<Timestamp>,
    zone: &LocalZone,
) -> Option<String> {
    let by = by?;
    Some(at.map_or_else(|| by.words(), |at| by.words_at(at, zone)))
}

fn run_row(row: &RunRow, questions: &[QuestionRow], zone: &LocalZone) -> Value {
    let open = questions
        .iter()
        .filter(|question| question.run == row.run)
        .count();
    json!({
        "run": row.run,
        "words": row.status,
        "started": started_words(row.started_by.as_ref(), row.started_at, zone),
        "started_at_ms": ms(row.started_at),
        "ended_at_ms": ms(row.ended_at),
        "in_progress": row.in_progress,
        "waiting_its_turn": row.waiting_its_turn,
        "questions": open.max(usize::from(row.needs_you)),
        "simulated": row.trial,
    })
}

/// One page of a workflow's runs, the newest first.
#[derive(Debug, Clone, Copy)]
pub struct RunsShown<'a> {
    pub workflow: &'a WorkflowId,
    /// What the workflow is called now.
    pub title: &'a str,
    pub runs: &'a [RunRow],
    /// Where the next page begins, when something is older.
    pub next: Option<&'a RunCursor>,
    /// How many runs come after this page.
    pub older: u64,
    /// Starts that did not happen. Only the first page has them.
    pub not_run: &'a [NotRunRow],
}

/// [`RunsShown`], with the questions its runs have open.
pub fn workflow_runs(page: &RunsShown<'_>, questions: &[QuestionRow], zone: &LocalZone) -> Value {
    json!({
        "id": page.workflow,
        "name": name(page.title),
        "runs": page
            .runs
            .iter()
            .map(|row| run_row(row, questions, zone))
            .collect::<Vec<_>>(),
        "next": page.next.map(cursor_name),
        "older": page.older,
        "not_started": page
            .not_run
            .iter()
            .map(|row| json!({ "at_ms": row.at.0, "why": row.why }))
            .collect::<Vec<_>>(),
        "gone": null,
    })
}

fn would(would: &WouldView) -> Value {
    let assumed_before = would.assuming.len().saturating_sub(MAX_ASSUMING_SHOWN);
    json!({
        "kind": would.kind,
        "text": would.sentence,
        "because": (!would.because.is_empty()).then_some(&would.because),
        "assuming": &would.assuming[assumed_before..],
        "given": would
            .given
            .iter()
            .map(|input| json!({
                "name": input.name,
                // Sovra's own words, with somebody else's in quotes in them.
                "value": visible(&input.shown),
                "comes_from": input.comes_from,
            }))
            .collect::<Vec<_>>(),
        "put_back": would.put_back,
        "covers": would.covers,
        "marks": marks(&would.marks),
        "cut": would.shortened || assumed_before > 0,
    })
}

fn run_step(line: Value, step: &StepView) -> Value {
    let mut line = line;
    line["state"] = json!(step.state);
    line["words"] = step.state.words().into();
    line["why"] = json!(step.why);
    line["tries"] = step.tries.into();
    line["started_at_ms"] = json!(ms(step.started_at));
    line["ended_at_ms"] = json!(ms(step.ended_at));
    line["would"] = step.would.as_ref().map(would).into();
    line
}

/// One run or try, drawn from the workflow it was made from and never from
/// the workflow as it is now. `now` is the hash of that, when it still exists.
pub fn workflow_run(
    watch: &RunWatch,
    made_from: &MadeFrom,
    now: Option<crate::workflows::DefinitionHash>,
    questions: &[QuestionRow],
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Value {
    let (steps, no_steps) = match made_from {
        MadeFrom::Kept(definition) => {
            let stands: BTreeMap<&StepId, &StepView> =
                watch.steps.iter().map(|step| (&step.step, step)).collect();
            let steps: Vec<Value> = lines_of(definition, catalogue, zone)
                .1
                .into_iter()
                .filter_map(|one| Some(run_step(one.line, stands.get(&one.step)?)))
                .collect();
            (steps, None)
        }
        MadeFrom::NotKept { words } => (Vec::new(), Some(words.as_str())),
    };
    let trouble = watch
        .set_aside
        .as_deref()
        .or(watch.damage.as_deref())
        .or(no_steps);
    json!({
        "run": {
            "run": watch.run,
            "workflow": watch.workflow,
            "name": name(&watch.title),
            "same_as_now": watch.definition.is_some() && watch.definition == now,
            "simulated": watch.trial,
            "words": watch.status,
            "started": started_words(watch.started_by.as_ref(), watch.started_at, zone),
            "started_at_ms": ms(watch.started_at),
            "ended_at_ms": ms(watch.ended_at),
            "in_progress": watch.in_progress,
            "waiting_its_turn": watch.waiting_its_turn,
            "trouble": trouble,
            "steps": steps,
            "questions": questions
                .iter()
                .filter(|question| question.run == watch.run)
                .map(QuestionRow::key)
                .collect::<Vec<_>>(),
            "try_result": watch.trial_result.as_ref().map(|result| json!({
                "worked": result.worked,
                "kind": result.end(),
                "words": early_words(result.ended_early.as_ref()),
                "problems": result.problems,
                "not_checked": watch
                    .trial_notes
                    .iter()
                    .map(|note| json!({ "kind": note.kind, "text": note.text }))
                    .collect::<Vec<_>>(),
            })),
        },
        "gone": null,
    })
}

// ---------------------------------------------------------------------------
// Questions
// ---------------------------------------------------------------------------

fn answer_kind(kind: &QuestionKind) -> Value {
    match kind {
        QuestionKind::YesOrNo => json!({ "kind": "yes_or_no" }),
        QuestionKind::Choice { options } => json!({
            "kind": "choice",
            "options": options
                .iter()
                .enumerate()
                .map(|(at, option)| json!({ "option": at + 1, "label": quoted_whole(option) }))
                .collect::<Vec<_>>(),
        }),
        QuestionKind::Form { fields } => json!({
            "kind": "form",
            "fields": fields
                .iter()
                .enumerate()
                .map(|(at, field)| json!({
                    "field": at + 1,
                    "label": quoted_whole(&field.label),
                    "type": match field.kind {
                        FieldKind::Text => "text",
                        FieldKind::Number => "number",
                        FieldKind::YesNo => "yes_no",
                    },
                }))
                .collect::<Vec<_>>(),
        }),
        QuestionKind::Decision { choices } => json!({
            "kind": "decision",
            "choices": choices
                .iter()
                .map(|offered| json!({ "choice": offered.choice, "label": offered.label }))
                .collect::<Vec<_>>(),
        }),
    }
}

/// One question, whole.
fn question(row: &QuestionRow) -> Value {
    // A step that went wrong is Sovra's to say; anything else asked is the
    // workflow's own question.
    let trouble = match &row.kind {
        QuestionKind::Decision { .. } => true,
        QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. } => false,
    };
    json!({
        "question": row.key(),
        "whole": true,
        "content": row.content,
        "run": row.run,
        "workflow": row.workflow,
        "name": name(&row.title),
        "step": row.wait.step,
        "simulated": row.trial,
        "asks": (!trouble).then(|| quoted_whole(&row.words)),
        // A phone that meets a field it does not know leaves the question to
        // the computer, so what helps to decide ends the sentence it has.
        "trouble": trouble.then(|| match row.advice() {
            Some(advice) => {
                visible(&format!("{} {}", row.words.trim_end(), advice.words())).into_owned()
            }
            None => visible(&row.words).into_owned(),
        }),
        "about": row.covers.as_ref().map(|covers| json!({
            "text": as_sentence(&visible(&covers.words)),
            "places": covers.places,
            "cannot_be_undone": covers.cannot_be_undone,
            "leaves_this_computer": covers.leaves_computer,
        })),
        "answer": answer_kind(&row.kind),
        "you_may_answer": row.who.contains(&Who::Me),
        // A phone shows this only to somebody who may not answer.
        "who_may_answer": row.who_words(),
        "expires_at_ms": ms(row.expires_at),
        "then": row.when_expired.zip(row.if_nobody_words()).map(|(then, words)| json!({
            "kind": match then {
                WhenExpired::Refuse => "refuse",
                WhenExpired::CarryOn => "carry_on",
                WhenExpired::AskSomeoneElse => "ask_someone_else",
            },
            // Where the answer goes stands here for the same reason as above: a phone
            // shows this above the answers, whoever may give one. A question of a
            // workflow always has it, since each has a time limit.
            "words": match &row.answer_goes_to {
                Some(goes_to) => format!("{} {words}", visible(goes_to)),
                None => words,
            },
        })),
    })
}

/// What a list shows of a question that is too long for it: enough to know it
/// by, and nothing an answer could be given with.
fn question_to_read(whole: &Value) -> Value {
    let mut short = whole.clone();
    if let Some(short) = short.as_object_mut() {
        for left_out in ["content", "about", "answer"] {
            short.remove(left_out);
        }
        short.insert("whole".into(), false.into());
        for words in ["asks", "trouble"] {
            let said = whole[words]["quoted"]
                .as_str()
                .map(|said| quoted(said, MAX_LINE_CHARS));
            let said = said.or_else(|| {
                whole[words]
                    .as_str()
                    .map(|said| cut(said, MAX_LINE_CHARS).0.into())
            });
            short.insert(words.into(), said.unwrap_or(Value::Null));
        }
    }
    short
}

/// Every open question, the one that runs out of time first at the top.
///
/// The chats the questions are asked in stand beside the questions and not
/// inside them: a phone that meets a field it does not know in a question
/// leaves that question to the computer.
pub fn workflow_questions(rows: &[QuestionRow], more: usize) -> Value {
    let mut ordered: Vec<&QuestionRow> = rows.iter().collect();
    ordered.sort_by_key(|row| (row.expires_at.is_none(), row.expires_at, row.key()));
    let mut room = MAX_QUESTIONS_BYTES;
    let questions: Vec<Value> = ordered
        .into_iter()
        .map(|row| {
            let whole = question(row);
            let size = whole.to_string().len();
            if size <= MAX_LISTED_QUESTION_BYTES && size <= room {
                room -= size;
                whole
            } else {
                question_to_read(&whole)
            }
        })
        .collect();
    let chats: BTreeMap<String, &str> = rows
        .iter()
        .filter_map(|row| Some((row.key(), row.chat.as_deref()?)))
        .collect();
    json!({ "questions": questions, "more": more, "chats": chats })
}

/// One open question by its name, whole.
pub fn workflow_question(rows: &[QuestionRow], asked_for: &str) -> Value {
    rows.iter().find(|row| row.key() == asked_for).map_or_else(
        || gone("question", QUESTION_GONE),
        |row| json!({ "question": question(row), "gone": null, "chat": row.chat }),
    )
}

/// Said of a question that is not open any more.
pub const QUESTION_GONE: &str =
    "This question is not open any more. It was answered, it ran out of time, or its run ended.";

// ---------------------------------------------------------------------------
// What came of an act
// ---------------------------------------------------------------------------

/// Said over the reasons a workflow cannot be turned on.
pub const CANNOT_TURN_ON: &str =
    "This workflow cannot be turned on yet. Do what is listed here first.";

/// An act that was done.
pub fn act_done(
    press: &str,
    words: &str,
    run: Option<&RunId>,
    not_stopped: &[(RunId, String)],
) -> Value {
    json!({
        "outcome": "done",
        "press": press,
        "again": false,
        "words": words,
        "run": run,
        "not_stopped": not_stopped
            .iter()
            .take(MAX_NOT_STOPPED_SHOWN)
            .map(|(run, why)| json!({ "run": run, "why": why }))
            .collect::<Vec<_>>(),
        "more_not_stopped": not_stopped.len().saturating_sub(MAX_NOT_STOPPED_SHOWN),
    })
}

/// An act that was refused: nothing was done.
pub fn act_refused(press: &str, kind: WhyNot, reason: &str, to_fix: &[String]) -> Value {
    let to_fix: Vec<String> = to_fix.iter().map(|one| line_of(one)).collect();
    json!({
        "outcome": "refused",
        "press": press,
        "again": false,
        "kind": kind,
        "reason": reason,
        "to_fix": to_fix,
    })
}

/// What a stop did, as a sentence.
pub const fn stopped_words(what: &StopWhat) -> &'static str {
    match what {
        StopWhat::Run(_) => "It was stopped.",
        StopWhat::Workflow(_) => "Its runs were stopped.",
        StopWhat::Everything => {
            "Every workflow is stopped. None starts until you let them run again."
        }
        StopWhat::TurnedOff(_) => "It is off, and its runs were stopped.",
    }
}

// ---------------------------------------------------------------------------
// The plan for a new workflow
// ---------------------------------------------------------------------------

/// Where the plan on `card` stands now.
///
/// `known` is what this run of Sovra knows of a plan. A saved card that still
/// waits, or was approved and not built, is from before Sovra was closed when
/// nothing is known of it, and can no longer be answered.
fn stands_now(card: &PlanCard, known: impl Fn(&PlanId) -> Option<PlanStanding>) -> PlanStanding {
    known(&card.plan).unwrap_or_else(|| match &card.standing {
        PlanStanding::Waiting | PlanStanding::Approved => PlanStanding::Forgotten,
        // Saved while its workflow was being built: that is over.
        PlanStanding::Built {
            workflow,
            reply: BuildReply::Going,
        } => PlanStanding::Built {
            workflow: workflow.clone(),
            reply: BuildReply::BrokeOff,
        },
        settled @ (PlanStanding::Built { .. }
        | PlanStanding::Declined
        | PlanStanding::Replaced
        | PlanStanding::Forgotten) => settled.clone(),
    })
}

/// The plans on one message, for a phone that draws them as cards. `known` is
/// what this run of Sovra knows of a plan ([`stands_now`]).
pub fn plans<'a>(
    reply: &str,
    cards: impl Iterator<Item = &'a PlanCard>,
    known: impl Fn(&PlanId) -> Option<PlanStanding>,
) -> Value {
    let written =
        |lines: &[String]| -> Vec<Value> { lines.iter().map(|line| quoted_whole(line)).collect() };
    let cards: Vec<Value> = cards
        .map(|card| {
            let standing = stands_now(card, &known);
            let (kind, words, workflow) = match &standing {
                PlanStanding::Waiting => ("waiting", PlanFace::Waiting.said(), None),
                PlanStanding::Approved => ("approved", PLAN_APPROVED, None),
                // The phone goes on reading the chat while the helper writes.
                PlanStanding::Built {
                    reply: BuildReply::Going,
                    ..
                } => ("approved", BEING_BUILT, None),
                PlanStanding::Built { workflow, reply } => {
                    let (workflow, known) = (workflow.clone(), true);
                    let face = if *reply == BuildReply::Ended {
                        PlanFace::Built { workflow, known }
                    } else {
                        PlanFace::StoppedShort { workflow, known }
                    };
                    ("built", face.said(), face.workflow().cloned())
                }
                PlanStanding::Declined => ("declined", PlanFace::Declined.said(), None),
                PlanStanding::Replaced => ("replaced", PlanFace::Replaced.said(), None),
                PlanStanding::Forgotten => ("forgotten", PlanFace::Forgotten.said(), None),
            };
            json!({
                "plan": card.plan,
                "lines": written(&card.lines),
                "assumptions": written(&card.assumptions),
                "standing": { "kind": kind, "words": words },
                "workflow": workflow,
                "can_answer": standing == PlanStanding::Waiting,
            })
        })
        .collect();
    json!({ "reply": reply, "plans": cards })
}

/// Adds the plans in `thread` to a page of its messages, each to the message
/// it is on. The plans written out in its text, for a phone that draws no
/// cards, then say where they stand now too. A message without one is left as
/// it is, for every phone.
pub fn add_plans(
    page: &mut Value,
    thread: &ChatThread,
    known: impl Fn(&PlanId) -> Option<PlanStanding>,
) {
    let Some(rows) = page["messages"].as_array_mut() else {
        return;
    };
    for row in rows {
        let Some(message) = thread
            .messages
            .iter()
            .find(|message| row["id"] == message.id.as_str())
        else {
            continue;
        };
        let cards: Vec<&PlanCard> = message
            .widgets
            .iter()
            .filter_map(|widget| {
                if let AgUiWidget::WorkflowPlan(card) = widget {
                    Some(card)
                } else {
                    None
                }
            })
            .collect();
        let replaced = cards.len().saturating_sub(MAX_PLANS_SHOWN);
        let cards = &cards[replaced..];
        if !cards.is_empty() {
            let reply = crate::hide_memory_citation_tokens(&message.text);
            row["workflow_plans"] = plans(&reply, cards.iter().copied(), &known);
            let mut now = message.clone();
            for widget in &mut now.widgets {
                if let AgUiWidget::WorkflowPlan(card) = widget {
                    card.standing = stands_now(card, &known);
                }
            }
            row["text"] = text_for_phone(&now).into();
        }
    }
}

/// Said of a plan whose workflow is being built.
const BEING_BUILT: &str = PlanFace::Building { workflow: None }.said();
/// Said of a plan that was approved and whose workflow is not made: the phone
/// is not told whether the helper is still at it.
pub const PLAN_APPROVED: &str = "You pressed Build it. The workflow has not been made yet.";

#[cfg(test)]
#[path = "workflow_pages_tests.rs"]
mod tests;
