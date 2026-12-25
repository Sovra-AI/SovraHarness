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
//!
//! Pure: the runtime reads the desk and the runs and hands them over.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use super::workflows::is_name;
use crate::agui::AgUiWidget;
use crate::chat_history::ChatThread;
use crate::group::ContentHash;
use crate::shown_words::visible;
use crate::workflow_builder::{PlanCard, PlanFace, PlanId, PlanStanding};
use crate::workflow_desk::{InUseVersion, PersonAt, WorkflowRow, WorkflowStanding, WorkflowView};
use crate::workflow_runs::{
    LatestRun, MadeFrom, NotRunRow, QuestionKind, QuestionRow, Refused, RunRow, RunWatch,
    RunsStanding, StopWhat, WhyNot, may_run_now, may_try_now,
};
use crate::workflows::{
    ActedFrom, ActionCatalogue, Definition, FieldKind, Finding, FindingKind, Mark, RunCursor,
    RunId, SequenceRef, Severity, StepId, StepView, WhenExpired, Who, WorkflowId, WouldView,
    layout, sentences,
};
use crate::{LocalZone, Timestamp};

/// The longest name of a workflow a phone is sent.
pub const MAX_TITLE_CHARS: usize = 200;
/// The longest description, and the longest sentence of one step.
pub const MAX_LINE_CHARS: usize = 2_000;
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

/// The answer with its `view`, or only that nothing changed when the phone
/// holds it already.
pub fn with_view(mut page: Value, held: Option<&str>) -> Value {
    let view: String = ContentHash::of(page.to_string().as_bytes())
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

/// Who turned a workflow on and from where: "You turned it on, from Sam's
/// phone."
fn turned_on_words(by: &PersonAt) -> String {
    let from = match by {
        PersonAt::ThisComputer => ActedFrom::ThisComputer,
        PersonAt::Phone { device } => ActedFrom::phone(device),
    };
    let from = from
        .words()
        .map_or_else(String::new, |from| format!(", {from}"));
    format!("You turned it on{from}.")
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
    json!({ "kind": kind, "text": finding.message })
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
        self.questions_of(workflow).len().max(usize::from(waits))
    }
}

// ---------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------

/// What is left to do before a workflow is in use as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NextStep {
    /// Something is still to fill in or fix.
    Finish,
    /// It has not been tried as it is, or the try did not work.
    Try,
    TurnOn,
}

impl NextStep {
    pub const fn words(self) -> &'static str {
        match self {
            Self::Finish => "Not ready yet",
            Self::Try => "Ready to try",
            Self::TurnOn => "Ready to turn on",
        }
    }

    /// The next step for the workflow in `view`, or `None` when it is on as
    /// it is.
    pub fn of(view: &WorkflowView) -> Option<Self> {
        if on_as_it_is(view) {
            None
        } else if !view.report.is_ready() {
            Some(Self::Finish)
        } else if view
            .in_use
            .as_ref()
            .is_some_and(|used| used.hash == view.hash)
            || view.tried.as_ref().is_some_and(|tried| tried.worked)
        {
            Some(Self::TurnOn)
        } else {
            Some(Self::Try)
        }
    }
}

/// Every workflow as a row, the ones that need the person first. `next` holds
/// what is left to do for each that is not on as it is.
pub fn workflows(
    rows: &[WorkflowRow],
    next: &BTreeMap<WorkflowId, NextStep>,
    runs: RunsNow<'_>,
) -> Value {
    let overview = runs.overview();
    let open = |row: &WorkflowRow| overview.map_or(0, |overview| overview.count_of(&row.id));
    let mut ordered: Vec<&WorkflowRow> = rows.iter().collect();
    ordered.sort_by(|a, b| {
        (open(b) > 0)
            .cmp(&(open(a) > 0))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    let listed: Vec<Value> = ordered
        .into_iter()
        .map(|row| {
            let latest = overview.and_then(|overview| overview.latest.get(&row.id));
            json!({
                "id": row.id,
                "name": name(&row.shown_as),
                "on": row.on,
                "next": next.get(&row.id).map(|next| json!({
                    "kind": next,
                    "words": next.words(),
                })),
                "changes_not_in_use": row.changes_not_in_use,
                "suggestions": usize::from(row.proposal_waiting),
                "questions": open(row),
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
            })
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

/// Asked before a workflow that Sovra's helper built parts of is turned on
/// for the first time.
pub const ASK_HELPER_BUILT: &str =
    "Sovra's helper built parts of this. Read what it can do before you turn it on.";
/// Asked before a version is put into use that can do more than the one
/// there.
pub const ASK_CAN_DO_MORE: &str =
    "This version can do more than the one in use. Read what it can do before you turn it on.";
/// Asked before a workflow that starts by itself is run by hand.
pub const ASK_RUN_NOW_TOO: &str =
    "This workflow starts by itself at its time. Do you want to run it now as well?";
/// Said of turning on what is on as it is.
pub const ON_ALREADY: &str = "It is on already.";

/// What to ask the person before `view` is turned on, when there is something.
pub fn ask_before_turning_on(view: &WorkflowView) -> Option<&'static str> {
    if view.helper_built {
        Some(ASK_HELPER_BUILT)
    } else if view.in_use.is_some() && !view.widened_since_on.is_empty() {
        Some(ASK_CAN_DO_MORE)
    } else {
        None
    }
}

/// Everything that stops `view` being turned on, each with its kind.
///
/// Temporary: the desk is about to give each reason a kind itself. Until then
/// the kinds are read from what the reasons are made of, in the order the desk
/// writes them ([`turn_on_blockers`](crate::workflow_desk::turn_on_blockers)):
/// what is to fix, then that it has to be tried, then the suggestions. They are
/// never read out of a sentence.
pub fn reasons_it_stays_off(view: &WorkflowView) -> Vec<Refused> {
    let ready = view.report.is_ready();
    let suggestions = usize::from(!view.proposals.is_empty());
    let about_the_steps = view.turn_on_blockers.len().saturating_sub(suggestions);
    view.turn_on_blockers
        .iter()
        .enumerate()
        .map(|(at, reason)| {
            let kind = if at >= about_the_steps {
                WhyNot::SuggestionWaiting
            } else if ready {
                WhyNot::NotTried
            } else {
                WhyNot::NotReady
            };
            Refused::new(kind, reason.as_str())
        })
        .collect()
}

/// Whether `view` is on exactly as it is shown.
pub fn on_as_it_is(view: &WorkflowView) -> bool {
    view.on && !view.changes_not_in_use
}

/// Whether **Try it**, **Run** and **Turn on** may be pressed, each with why
/// not.
fn may_be_pressed(view: &WorkflowView, runs: RunsNow<'_>) -> (Value, Value, Value) {
    let refused = |reason: &str, to_fix: &[String]| json!({ "can": false, "reason": reason, "to_fix": to_fix });
    let allowed = || json!({ "can": true, "reason": null, "to_fix": [] });
    let may = |judged: Result<(), Value>| match (judged, runs.nothing_starts()) {
        (Err(refused), _) => refused,
        (Ok(()), Some(why)) => refused(why, &[]),
        (Ok(()), None) => allowed(),
    };
    let tried = may(may_try_now(view.hash, view.hash, &view.report)
        .map_err(|not_yet| refused(&not_yet.reason, &not_yet.to_fix)));
    // Only the version in use is run. Its definition is read only when it is
    // the one on screen, so the one on screen can stand for it.
    let standing = WorkflowStanding {
        id: view.id.clone(),
        title: view.definition.title.clone(),
        on: view.on,
        in_use: view.in_use.clone().map(|in_use| InUseVersion {
            in_use,
            definition: view.definition.clone(),
        }),
        turned_off: view.turned_off.clone(),
    };
    let mut run = may(may_run_now(&standing, view.hash, true)
        .map(|_| ())
        .map_err(|refusal| refused(&refusal.reason, &[])));
    run["ask"] = starts_by_itself(&view.definition)
        .then_some(ASK_RUN_NOW_TOO)
        .into();
    let reasons: Vec<Value> = if on_as_it_is(view) {
        vec![json!({ "kind": "already_on", "text": ON_ALREADY })]
    } else {
        reasons_it_stays_off(view)
            .iter()
            .map(|reason| json!({ "kind": reason.kind, "text": reason.reason }))
            .collect()
    };
    let turn_on = json!({
        "can": reasons.is_empty(),
        "reasons": reasons,
        "ask": ask_before_turning_on(view),
    });
    (tried, run, turn_on)
}

/// Whether the workflow starts by itself at a time.
pub fn starts_by_itself(definition: &Definition) -> bool {
    match definition.when {
        crate::workflows::When::ByHand => false,
        crate::workflows::When::AtATime { .. } => true,
    }
}

/// One workflow as it is now.
pub fn workflow(
    view: &WorkflowView,
    runs: RunsNow<'_>,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Value {
    let (when, steps) = lines_of(&view.definition, catalogue, zone);
    let notes_of = |step: Option<&StepId>| -> Vec<Value> {
        view.report
            .findings
            .iter()
            .filter(|finding| finding.step.as_ref() == step)
            .map(note)
            .collect()
    };
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|one| {
            let mut line = one.line;
            line["marks"] = one.marks.into();
            line["notes"] = notes_of(Some(&one.step)).into();
            line
        })
        .collect();
    let (when, when_cut) = cut(&when, MAX_LINE_CHARS);
    let (tried, run, turn_on) = may_be_pressed(view, runs);
    let description = view.definition.description.trim();
    json!({
        "workflow": {
            "id": view.id,
            "name": name(&view.definition.title),
            "description": (!description.is_empty()).then(|| quoted(description, MAX_LINE_CHARS)),
            "hash": view.hash,
            "changed_at_ms": view.updated_at.0,
            "on": view.on,
            "in_use": view.in_use.as_ref().map(|in_use| json!({
                "hash": in_use.hash,
                "words": turned_on_words(&in_use.by),
                "at_ms": in_use.at.0,
            })),
            "changes_not_in_use": view.changes_not_in_use,
            "helper_built": view.helper_built,
            "suggestions": view.proposals.len(),
            "when": {
                "text": when,
                "at_a_time": starts_by_itself(&view.definition),
                "cut": when_cut,
            },
            "steps": steps,
            "notes": notes_of(None),
            "can_do": {
                "reads": view.card.reads,
                "changes": view.card.changes,
                "sends": view.card.sends,
                "asks": view.card.asks,
            },
            "can_now_do_more": view
                .widened_since_on
                .iter()
                .map(|widening| widening.words.as_str())
                .collect::<Vec<_>>(),
            "tried": view.tried.as_ref().map(|tried| json!({
                "worked": tried.worked,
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

fn run_row(row: &RunRow, questions: &[QuestionRow]) -> Value {
    let open = questions
        .iter()
        .filter(|question| question.run == row.run)
        .count();
    json!({
        "run": row.run,
        "words": row.status,
        "started": row.started_by.as_ref().map(crate::workflows::StartedBy::words),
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
pub fn workflow_runs(page: &RunsShown<'_>, questions: &[QuestionRow]) -> Value {
    json!({
        "id": page.workflow,
        "name": name(page.title),
        "runs": page.runs.iter().map(|row| run_row(row, questions)).collect::<Vec<_>>(),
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
    json!({
        "kind": would.kind,
        "text": would.sentence,
        "because": (!would.because.is_empty()).then_some(&would.because),
        "assuming": would.assuming,
        "given": would
            .given
            .iter()
            .map(|input| json!({
                "name": input.name,
                "value": quoted_whole(&input.shown),
                "comes_from": input.comes_from,
            }))
            .collect::<Vec<_>>(),
        "put_back": would.put_back,
        "covers": would.covers,
        "marks": marks(&would.marks),
        "cut": would.shortened,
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
            "started": watch.started_by.as_ref().map(crate::workflows::StartedBy::words),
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
        "trouble": trouble.then(|| visible(&row.words)),
        "about": row.covers.as_ref().map(|covers| json!({
            "text": as_sentence(&visible(&covers.words)),
            "places": covers.places,
            "cannot_be_undone": covers.cannot_be_undone,
            "leaves_this_computer": covers.leaves_computer,
        })),
        "answer": answer_kind(&row.kind),
        "you_may_answer": row.who.contains(&Who::Me),
        "who_may_answer": row.who_words(),
        "expires_at_ms": ms(row.expires_at),
        "then": row.when_expired.zip(row.if_nobody_words()).map(|(then, words)| json!({
            "kind": match then {
                WhenExpired::Refuse => "refuse",
                WhenExpired::CarryOn => "carry_on",
                WhenExpired::AskSomeoneElse => "ask_someone_else",
            },
            "words": words,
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
    json!({ "questions": questions, "more": more })
}

/// One open question by its name, whole.
pub fn workflow_question(rows: &[QuestionRow], asked_for: &str) -> Value {
    rows.iter().find(|row| row.key() == asked_for).map_or_else(
        || gone("question", QUESTION_GONE),
        |row| json!({ "question": question(row), "gone": null }),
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
            .map(|(run, why)| json!({ "run": run, "why": why }))
            .collect::<Vec<_>>(),
    })
}

/// An act that was refused: nothing was done.
pub fn act_refused(press: &str, kind: WhyNot, reason: &str, to_fix: &[String]) -> Value {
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

/// The plans on one message, for a phone that draws them as cards.
///
/// `known` is what this run of Sovra knows of a plan. A saved card that still
/// waits, or was approved and not built, is from before Sovra was closed when
/// nothing is known of it, and can no longer be answered.
pub fn plans<'a>(
    reply: &str,
    cards: impl Iterator<Item = &'a PlanCard>,
    known: impl Fn(&PlanId) -> Option<PlanStanding>,
) -> Value {
    let written =
        |lines: &[String]| -> Vec<Value> { lines.iter().map(|line| quoted_whole(line)).collect() };
    let cards: Vec<Value> = cards
        .map(|card| {
            let standing = known(&card.plan).unwrap_or_else(|| match &card.standing {
                PlanStanding::Waiting | PlanStanding::Approved => PlanStanding::Forgotten,
                settled @ (PlanStanding::Built { .. }
                | PlanStanding::Declined
                | PlanStanding::Replaced
                | PlanStanding::Forgotten) => settled.clone(),
            });
            let (kind, words, workflow) = match &standing {
                PlanStanding::Waiting => ("waiting", PlanFace::Waiting.said(), None),
                PlanStanding::Approved => ("approved", PLAN_APPROVED, None),
                PlanStanding::Built { workflow } => (
                    "built",
                    PlanFace::Built {
                        workflow: workflow.clone(),
                    }
                    .said(),
                    Some(workflow),
                ),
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
/// it is on. A message without one is left as it is, for every phone.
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
        if !cards.is_empty() {
            let reply = crate::hide_memory_citation_tokens(&message.text);
            row["workflow_plans"] = plans(&reply, cards.into_iter(), &known);
        }
    }
}

/// Said of a plan that was approved and whose workflow is not made: the phone
/// is not told whether the helper is still at it.
pub const PLAN_APPROVED: &str = "You pressed Build it. The workflow has not been made yet.";

#[cfg(test)]
#[path = "workflow_pages_tests.rs"]
mod tests;
