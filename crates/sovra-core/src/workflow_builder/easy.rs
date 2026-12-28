//! The easy form: a workflow as a small AI can write it.
//!
//! The form Sovra saves says everything there is to say, one name around
//! another, and an AI that runs on a person's own computer gets it wrong more
//! often than right. So the helper's tools take steps on one level as well:
//!
//! ```json
//! {"do": "files.list", "folder": "/home/sam/Invoices"}
//! {"ask": "There are {list.count} files. Is that right?"}
//! ```
//!
//! It is another way to write the same [`Edit`]s and nothing more. What is
//! read here ([`edits_asked`]) goes to the workflow desk as any other change
//! does: the same checker, the same limits, and the same question to the
//! person when it lets a workflow do more. It cannot say anything the saved
//! form cannot, and the saved form is still read, whole or for one step.
//!
//! - **Forgiving where the meaning is certain**: a number sent as a text, one
//!   step where a list was meant, an input called by the words beside its box.
//!   Never where it is not. A folder is never guessed: the person's own words name it, or
//!   it is left blank for them (`places`).
//! - **All or nothing.** A call with a mistake in it changes nothing, and is
//!   told where the mistake is and what to write there, with its own values in
//!   it ([`Wrong`]).
//! - **Finished or told.** A step that could be saved and never run, such as
//!   one that uses a result that does not exist, is a mistake here. A person
//!   who edits by hand may leave a step half done, and a helper may not.
//! - **What is read back is the same** ([`EasyWorkflow`]).

use serde_json::{Map, Value as Json, json};

use super::parse::parse_edits;
use super::ways::{WaysSaid, wants_words};
use super::{MAX_EDITS_BYTES, MAX_NAME_CHARS, Refused};
use crate::Timestamp;
use crate::time_zone::LocalZone;
use crate::workflows::{
    ActionCatalogue, AskKind, Definition, Edit, Finding, FindingKind, Input, RefusalKind,
    SequenceRef, Slot, Step, StepId, When, apply_edits, as_edited, check, in_quotes,
};

mod apps;
mod ask_first;
mod clock;
mod guide;
mod left_out;
mod places;
mod read;
mod short;
mod words;
mod write;

pub use apps::{AppGuide, AppLine, AppSays, app_guides, apps_in_words, connected_apps};
pub use ask_first::AskedFirst;
pub use guide::{EasyGuide, EasyLine, easy_guide, easy_step_schema};
pub use left_out::{LeftOut, left_out};
pub use write::EasyWorkflow;

pub(super) use clock::may_say_when;
use places::Told;
pub(super) use places::without_examples;
use read::{Fork, KINDS, Known, Reader, Ways, is_a_fork, listed, opened};
pub(super) use short::short;
use write::easy_steps;

/// The parts that say how a question is answered. It has one of them at most.
const ANSWERED_WITH: [&str; 3] = ["choices", "details", "answer"];
/// How many mistakes one refusal tells. A model puts right what it is shown,
/// and a long list hides the first of them.
const MAX_WRONG: usize = 2;

/// What one call asks to be changed, as the model wrote it. A part that was
/// left out is `null`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeAsked {
    /// Another name for the workflow.
    pub name: Json,
    /// What starts it.
    pub when: Json,
    /// Steps to add, in the easy form.
    pub steps: Json,
    /// The step they go after. At the end, when nothing is said.
    pub after: Json,
    /// The step they go before.
    pub before: Json,
    /// Changes to what is there, in the easy form or as Sovra saves an edit.
    pub edits: Json,
}

impl ChangeAsked {
    /// Every part, by its name in a call.
    pub const PARTS: [&'static str; 6] = ["name", "when", "steps", "after", "before", "edits"];

    pub fn of(parts: &Map<String, Json>) -> Self {
        let part = |name: &str| parts.get(name).cloned().unwrap_or_default();
        Self {
            name: part("name"),
            when: part("when"),
            steps: short::long(&part("steps")),
            after: part("after"),
            before: part("before"),
            edits: short::long(&part("edits")),
        }
    }
}

/// What a call is about, and what it is read with.
#[derive(Debug, Clone, Copy)]
pub struct On<'a> {
    /// The workflow as it is.
    pub workflow: &'a Definition,
    pub catalogue: &'a ActionCatalogue,
    /// For a start such as "tomorrow at 9".
    pub now: Timestamp,
    pub zone: &'a LocalZone,
    /// Whether the helper was told that "steps" is every step as the workflow is to
    /// be, and that one it leaves out is taken out. Nobody else's silence about a step
    /// takes it out.
    pub steps_are_all: bool,
    /// What the person wrote in this chat, with the plan they approved. A folder in it is
    /// used, and one they never gave is left blank for them. `None` when that is not
    /// known: then a folder that is not named in full is refused.
    pub told: Option<&'a str>,
}

/// One mistake in a call, with what to write in its place.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Wrong {
    /// "Step 2", counted in the call.
    pub at: String,
    /// What is wrong there, in words that go on after `at`.
    pub why: String,
    /// The right way, with everything in it that was right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write: Option<Json>,
}

impl Wrong {
    fn words(&self) -> String {
        format!("{} {}", self.at, self.why)
    }
}

/// The edits a call means.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditsAsked {
    pub edits: Vec<Edit>,
    /// The questions that Sovra put before a step, or kept there, by itself.
    pub asked_first: Vec<AskedFirst>,
}

/// Reads what a call asks as the edits it means.
///
/// The edits are tried here, on a copy, so that a mistake is told in the
/// call's own words. Whether the change is made is still the desk's to say.
///
/// A question that a step cannot do without is put before it here, and the answer says
/// so. Nothing else is ever added.
pub fn edits_asked(asked: &ChangeAsked, on: &On<'_>) -> Result<EditsAsked, Refused> {
    let asked_for = on.told.is_some_and(|told| WaysSaid::in_words(told).any());
    let ways = if asked_for {
        Ways::AskedFor
    } else {
        Ways::AsWritten
    };
    let read = match edits_read(asked, on, ways) {
        Ok(read) => read,
        Err(refused) => {
            let again = in_own_words(asked, &refused).ok_or_else(|| refused.clone())?;
            return edits_asked(&again, on).map_err(|_| refused);
        }
    };
    // One question is enough before a step that always needs one.
    if !read.asked_first.is_empty()
        && let Ok(once) = edits_read(asked, on, Ways::GoAhead)
        && once.asked_first.len() < read.asked_first.len()
    {
        return Ok(once);
    }
    Ok(read)
}

/// `asked` with "answer":"text" in the question that [`Work::tried`] says it is to be in:
/// one like "What did you eat?", whose answer a later step uses. There is only one way to
/// mean that, so the helper is not asked to write the whole call again for it.
fn in_own_words(asked: &ChangeAsked, refused: &Refused) -> Option<ChangeAsked> {
    fn answered(written: &mut Json, question: &Json, found: &mut usize) {
        match written {
            Json::Array(items) => {
                for item in items {
                    answered(item, question, found);
                }
            }
            Json::Object(parts) => {
                for value in parts.values_mut() {
                    answered(value, question, found);
                }
                let leads = ["yes", "no"].iter().chain(&ANSWERED_WITH);
                if parts.get("ask") == Some(question)
                    && !leads.into_iter().any(|word| parts.contains_key(*word))
                {
                    parts.insert("answer".to_owned(), json!("text"));
                    *found += 1;
                }
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    let [wrong] = refused.wrong.as_slice() else {
        return None;
    };
    let write = wrong.write.as_ref()?;
    if write.get("answer") != Some(&json!("text")) {
        return None;
    }
    let mut again = asked.clone();
    let mut found = 0;
    for steps in [&mut again.steps, &mut again.edits] {
        answered(steps, write.get("ask")?, &mut found);
    }
    // Each time there is one less, so this comes to an end.
    (found == 1).then_some(again)
}

fn edits_read(asked: &ChangeAsked, on: &On<'_>, ways: Ways) -> Result<EditsAsked, Refused> {
    let parts = [
        &asked.name,
        &asked.when,
        &asked.steps,
        &asked.after,
        &asked.before,
        &asked.edits,
    ];
    let size: usize = parts.iter().map(|part| part.to_string().len()).sum();
    if size > MAX_EDITS_BYTES {
        return Err(Refused::plain(format!(
            "This change is too large to make at once: {size} bytes, and Sovra takes at most \
             {MAX_EDITS_BYTES}."
        ))
        .with_fix("Make it in a few calls."));
    }
    let alone = parts[..5].iter().all(|part| part.is_null());
    let edits = opened(&asked.edits);
    if alone && !edits.is_null() && listed(&edits).iter().all(|item| !is_easy(item)) {
        let mut edits = parse_edits(&edits)?;
        let asked_first = ask_first::ask_first(on.workflow, &mut edits, on.catalogue);
        return only_kept(&edits, &asked_first).map_or(Ok(EditsAsked { edits, asked_first }), Err);
    }
    let mut work = Work {
        on,
        now: on.workflow.clone(),
        edits: Vec::new(),
        wrong: Vec::new(),
        starts: Vec::new(),
        places: Vec::new(),
        only_steps: false,
        steps_were_sent: !listed(&asked.steps).is_empty(),
        told: Told::new(
            on.told,
            &format!(
                "{}{}{}",
                asked.steps,
                asked.edits,
                on.workflow.canonical_json()
            ),
        ),
        ways,
    };
    // A name or a start that the workflow has already says nothing.
    let name = asked.name.as_str().map(str::trim);
    let start = || words::start(&opened(&asked.when), on.now, on.zone);
    work.only_steps = (asked.name.is_null() || name == Some(on.workflow.title.as_str()))
        && (asked.when.is_null() || start() == Ok(on.workflow.when));
    work.rename(&asked.name);
    for (index, item) in listed(&edits).iter().enumerate() {
        work.change(item, &format!("Edit {}", index + 1));
    }
    work.add_steps(&asked.steps, &asked.after, &asked.before);
    work.start(&asked.when);
    // Every step as it is to be, and there is to be none.
    if on.steps_are_all && work.edits.is_empty() && work.wrong.is_empty() {
        let none = asked.steps.as_array().is_some_and(Vec::is_empty);
        if none && listed(&edits).is_empty() {
            // The last first, so that no step loses what it is given before it goes.
            for step in on.workflow.steps.iter().rev() {
                let step = step.id().clone();
                work.make("\"steps\"", Edit::RemoveStep { step });
            }
        }
    }
    work.done()
}

/// Why a change is none, when all it asked was to take out a question that a step cannot do
/// without.
fn only_kept(edits: &[Edit], asked_first: &[AskedFirst]) -> Option<Refused> {
    let kept = asked_first.iter().find(|asked| asked.kept)?;
    edits.is_empty().then(|| {
        Refused::plain(format!(
            "The question {} stays. The step after it, {}, needs a yes from the person each time.",
            in_quotes(kept.question.as_str()),
            in_quotes(kept.before.as_str())
        ))
        .with_fix(
            "Do not send it again. Tell the person that Sovra always asks before this step, and \
             that the step can be taken out.",
        )
    })
}

/// Whether one of `edits` is written in the easy form.
fn is_easy(item: &Json) -> bool {
    let item = opened(item);
    let Json::Object(parts) = &item else {
        return false;
    };
    let easy = ["change", "remove", "move", "add", "steps", "when"]
        .iter()
        .chain(&KINDS)
        .chain(&["action"])
        .any(|word| parts.contains_key(*word));
    let named = parts.get("rename").or_else(|| parts.get("name"));
    easy || named.is_some_and(Json::is_string)
}

/// The list a step is in, and its number there.
fn slot_of(steps: &[Step], sequence: &SequenceRef, id: &StepId) -> Option<Slot> {
    steps.iter().enumerate().find_map(|(index, step)| {
        if step.id() == id {
            return Some(Slot::new(sequence.clone(), index));
        }
        let Step::If(inner) = step else {
            return None;
        };
        let of = inner.id.clone();
        slot_of(&inner.then, &SequenceRef::Then { of: of.clone() }, id)
            .or_else(|| slot_of(&inner.otherwise, &SequenceRef::Otherwise { of }, id))
    })
}

/// The **If** that belongs to the question `asks`: right after it, with what comes after
/// its yes and its no. The two are one step in the easy form.
fn paths_of<'a>(steps: &'a [Step], asks: &StepId) -> Option<&'a Step> {
    steps.iter().enumerate().find_map(|(index, step)| {
        if step.id() == asks {
            return steps.get(index + 1).filter(|way| is_a_fork(step, way));
        }
        let Step::If(inner) = step else {
            return None;
        };
        paths_of(&inner.then, asks).or_else(|| paths_of(&inner.otherwise, asks))
    })
}

/// The steps that have certainly been done where `slot` is, in order.
fn done_before<'a>(
    steps: &'a [Step],
    sequence: &SequenceRef,
    slot: &Slot,
) -> Option<Vec<&'a Step>> {
    if *sequence == slot.sequence {
        return Some(steps.iter().take(slot.index).collect());
    }
    steps.iter().enumerate().find_map(|(index, step)| {
        let Step::If(inner) = step else {
            return None;
        };
        let of = inner.id.clone();
        let then = SequenceRef::Then { of: of.clone() };
        let under = done_before(&inner.then, &then, slot)
            .or_else(|| done_before(&inner.otherwise, &SequenceRef::Otherwise { of }, slot))?;
        Some(steps[..index].iter().chain(under).collect())
    })
}

/// What an error in the checker's report means for a helper's change.
const fn is_a_mistake(kind: FindingKind) -> bool {
    match kind {
        FindingKind::UnknownAction
        | FindingKind::NotAllowed
        | FindingKind::Connection
        | FindingKind::Input
        | FindingKind::Reference
        | FindingKind::Comparison
        | FindingKind::Question
        | FindingKind::StartTime
        | FindingKind::Names
        | FindingKind::NeverRuns
        | FindingKind::EmptyIf => true,
        // A blank waits for the person, and the limits are theirs. The rest is
        // refused already, or was there before.
        FindingKind::Blank
        | FindingKind::Limits
        | FindingKind::Waiting
        | FindingKind::NoSteps
        | FindingKind::Format
        | FindingKind::UndeclaredClass
        | FindingKind::StepName
        | FindingKind::TooManySteps
        | FindingKind::TooDeep
        | FindingKind::NeedsAskFirst
        | FindingKind::CarriesOut
        | FindingKind::AfterFinal
        | FindingKind::UsesOwnApproval
        | FindingKind::UndoOnlyAction
        | FindingKind::PlaceFromEarlierStep
        | FindingKind::ReadAsInstruction
        | FindingKind::SecretLooking
        | FindingKind::HiddenCharacters
        | FindingKind::LineBreak => false,
    }
}

/// A call while it is read.
struct Work<'a> {
    on: &'a On<'a>,
    /// The workflow with everything read so far done.
    now: Definition,
    edits: Vec<Edit>,
    wrong: Vec<Wrong>,
    /// Start times that were written inside a step.
    starts: Vec<Json>,
    /// Where in the call each new step stands.
    places: Vec<(StepId, String)>,
    /// Whether the call says nothing new of the workflow's name and its start.
    only_steps: bool,
    /// Whether the call holds steps of the workflow, beside its edits.
    steps_were_sent: bool,
    told: Told,
    ways: Ways,
}

impl Work<'_> {
    fn no(&mut self, at: &str, why: impl Into<String>, write: Option<Json>) {
        self.wrong.push(Wrong {
            at: at.to_owned(),
            why: why.into(),
            write,
        });
    }

    /// Makes one edit on the copy.
    fn make(&mut self, at: &str, edit: Edit) {
        match as_edited(&self.now, std::slice::from_ref(&edit)) {
            Ok(next) => {
                self.now = next;
                self.edits.push(edit);
            }
            Err(refusal) => {
                let fix = refusal.fix.map(|fix| format!(" {fix}")).unwrap_or_default();
                self.no(at, format!("cannot be made. {}{fix}", refusal.reason), None);
            }
        }
    }

    fn reader_at(&self, slot: &Slot) -> Vec<Known> {
        done_before(&self.now.steps, &SequenceRef::Top, slot)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|step| Known::of(step, self.on.catalogue))
            .collect()
    }

    fn rename(&mut self, name: &Json) {
        let words = match name {
            Json::Null => return,
            Json::String(words) => words.trim(),
            _ => {
                self.no("The name", "must be a text.", None);
                return;
            }
        };
        if words.is_empty() || words == self.now.title {
            return;
        }
        let length = words.chars().count();
        if length > MAX_NAME_CHARS {
            self.no(
                "The name",
                format!("is {length} letters long, and it can have {MAX_NAME_CHARS}."),
                None,
            );
            return;
        }
        self.make(
            "The name",
            Edit::Rename {
                title: Some(words.to_owned()),
                description: None,
            },
        );
    }

    /// What starts the workflow: `when`, or what a step said of it.
    fn start(&mut self, when: &Json) {
        let mut said = std::mem::take(&mut self.starts);
        if !when.is_null() {
            said.insert(0, opened(when));
        }
        let mut meant: Option<When> = None;
        for said in said {
            if said.as_str().is_some_and(|said| said.trim().is_empty()) {
                continue;
            }
            match words::start(&said, self.on.now, self.on.zone) {
                Ok(when) if meant.is_none_or(|meant| meant == when) => meant = Some(when),
                Ok(_) => {
                    let why = "is given twice, and not the same. A workflow starts in one way. To \
                               wait between two steps, add {\"wait\":\"5 minutes\"}.";
                    self.no("\"when\"", why, None);
                    return;
                }
                Err(why) => {
                    self.no("\"when\"", why, None);
                    return;
                }
            }
        }
        let meant = match self.on.told {
            Some(told) => meant.map(|when| clock::as_told(when, told)),
            None => meant,
        };
        if let Some(when) = meant.filter(|when| *when != self.now.when) {
            self.make("\"when\"", Edit::SetWhen { when });
        }
    }

    /// The step a call means by `named`: its id, or its number.
    fn step_named(&mut self, named: &Json, at: &str) -> Option<StepId> {
        let words = match named {
            Json::String(words) => words.trim().trim_matches(['{', '}']).to_owned(),
            Json::Number(number) => number.to_string(),
            _ => String::new(),
        };
        let id = read::as_name(&words);
        if !words.is_empty() && self.now.find(&id).is_some() {
            return Some(id);
        }
        let numbers = self.now.numbers();
        if let Some((id, _)) = numbers.iter().find(|(_, number)| **number == words) {
            return Some(id.clone());
        }
        let there: Vec<String> = self
            .now
            .outline()
            .iter()
            .take(20)
            .map(|row| in_quotes(row.step.id().as_str()))
            .collect();
        let why = if there.is_empty() {
            "names a step, and the workflow has none yet. Send the steps in \"steps\".".to_owned()
        } else {
            format!(
                "names {}, and there is no such step. The steps are: {}.",
                in_quotes(&words.chars().take(60).collect::<String>()),
                there.join(", ")
            )
        };
        self.no(at, why, None);
        None
    }

    /// The gap a call means, in the lists as they stand now.
    fn gap(&mut self, after: &Json, before: &Json, at: &str) -> Option<Slot> {
        let end = Slot::new(SequenceRef::Top, self.now.steps.len());
        let nothing = |named: &Json| {
            named.is_null() || named.as_str().is_some_and(|named| named.trim().is_empty())
        };
        let is = |named: &Json, words: &[&str]| {
            named
                .as_str()
                .is_some_and(|named| words.contains(&named.trim().to_lowercase().as_str()))
        };
        if nothing(after) && nothing(before) {
            return Some(end);
        }
        if self.now.steps.is_empty() || is(after, &["end", "last"]) {
            return Some(end);
        }
        if is(after, &["start", "beginning"]) || is(before, &["first"]) {
            return Some(Slot::new(SequenceRef::Top, 0));
        }
        let is_after = !nothing(after);
        let id = self.step_named(if is_after { after } else { before }, at)?;
        let mut slot = slot_of(&self.now.steps, &SequenceRef::Top, &id)?;
        if is_after {
            // Never between a question and what comes after its answers.
            let paths = paths_of(&self.now.steps, &id);
            slot.index += 1 + usize::from(paths.is_some());
        }
        Some(slot)
    }

    /// Reads steps and puts them into one gap.
    fn add_steps(&mut self, steps: &Json, after: &Json, before: &Json) {
        let items = listed(steps);
        if items.is_empty() {
            return;
        }
        if after.is_null()
            && before.is_null()
            && let Some(items) = self.written_again(&items)
        {
            self.write_again(&items);
            return;
        }
        let Some(slot) = self.gap(after, before, "\"after\"") else {
            return;
        };
        let read = self.read(&items, &slot, &|number| format!("Step {number}"));
        self.put(read, &slot);
    }

    /// `items`, when they are the steps of the workflow as they are to be and not
    /// steps to add to it: they hold copies of steps that are there. A copy comes back
    /// as the step it was copied from, and so does one that is only named.
    ///
    /// A helper that was not told to write all of them can want a step once more. So
    /// there it takes every step, or the first one and with it the start of a list that
    /// was begun again.
    fn written_again(&self, items: &[Json]) -> Option<Vec<Json>> {
        let there = easy_steps(&self.now, self.on.catalogue);
        let renamed = under_their_own_names(items, &there, self.on.steps_are_all);
        let items = renamed.as_deref().unwrap_or(items);
        let mut left: Vec<&Json> = there.iter().collect();
        let mut found = false;
        let from_the_start = items
            .first()
            .zip(there.first())
            .is_some_and(|(item, step)| is_a_copy(&opened(item), step));
        let items: Vec<Json> = items
            .iter()
            .map(|item| {
                let item = opened(item);
                let copied = left.iter().position(|step| is_a_copy(&item, step));
                found |= copied.is_some();
                copied.map_or(item, |at| left.remove(at).clone())
            })
            .collect();
        let all = left.iter().all(|step| {
            let named = |item: &Json| item.get("id").is_some() && item.get("id") == step.get("id");
            items.iter().any(named)
        });
        (found && (self.on.steps_are_all || all || from_the_start)).then_some(items)
    }

    /// Makes the steps of the workflow what `items` say, with an edit for each
    /// that is new, different, somewhere else or gone.
    fn write_again(&mut self, items: &[Json]) {
        let mut names: Vec<&str> = items
            .iter()
            .filter_map(|item| item.get("id").and_then(Json::as_str))
            .collect();
        for asks in names.clone() {
            // Written as one with its question.
            let paths = paths_of(&self.now.steps, &asks.into());
            names.extend(paths.map(|way| way.id().as_str()));
        }
        let named = |step: &&Step| names.contains(&step.id().as_str());
        if !self.on.steps_are_all
            && !self.now.steps.iter().all(|step| named(&step))
            && let Some(copied) = self.now.steps.iter().find(named)
        {
            let copied = in_quotes(copied.id().as_str());
            self.no(
                "\"steps\"",
                format!(
                    "holds {copied} once more, which is in the workflow already. Send only the \
                     new steps, with \"after\" or \"before\" and the id of a step. To change or \
                     take out one that is there, use \"edits\"."
                ),
                None,
            );
            return;
        }
        let mut emptied = self.now.clone();
        emptied.steps.clear();
        let mistakes = self.wrong.len();
        let read = self.read_into(&emptied, Vec::new(), items, &|number| {
            format!("Step {number}")
        });
        if self.wrong.len() > mistakes {
            return;
        }
        let was = self.now.steps.clone();
        let stays = |step: &&Step| read.iter().any(|read| read.id() == step.id());
        let gone: Vec<StepId> = was
            .iter()
            .filter(|step| !stays(step))
            .map(|step| step.id().clone())
            .collect();
        if let Some(step) = gone.first()
            && !self.only_steps
            && read.iter().all(|step| was.contains(step))
        {
            let name = in_quotes(step.as_str());
            self.no(
                "\"steps\"",
                format!(
                    "leaves out {name}. To take it out, send {{\"remove\":{name}}} in \"edits\". To \
                     keep everything as it is, leave \"steps\" out of the call."
                ),
                None,
            );
            return;
        }
        for step in gone {
            self.make("\"steps\"", Edit::RemoveStep { step });
        }
        let place = |index: usize| format!("Step {}", index + 1);
        for (index, step) in read.iter().enumerate() {
            let old = was.iter().find(|old| old.id() == step.id());
            for edit in old.map_or_else(Vec::new, |old| narrow(old, step.clone())) {
                self.make(&place(index), edit);
            }
        }
        for (index, step) in read.into_iter().enumerate() {
            let to = Slot::new(SequenceRef::Top, index);
            let mut there = self.now.steps.iter();
            match there.position(|one| one.id() == step.id()) {
                Some(at) if at == index => {}
                Some(_) => {
                    let step = step.id().clone();
                    self.make(&place(index), Edit::MoveStep { step, to });
                }
                None => self.make(&place(index), Edit::AddStep { at: to, step }),
            }
        }
    }

    fn read(&mut self, items: &[Json], slot: &Slot, at: &dyn Fn(usize) -> String) -> Vec<Step> {
        let now = self.now.clone();
        self.read_into(&now, self.reader_at(slot), items, at)
    }

    /// What reads steps that go into `workflow`, after the ones that gave `before`.
    fn reader<'r>(&'r self, workflow: &'r Definition, before: Vec<Known>) -> Reader<'r> {
        let mut reader = Reader::new(self.on.catalogue, workflow);
        reader.before = before;
        reader.told = self.told.clone();
        reader.ways = self.ways;
        for row in self.on.workflow.outline() {
            let id = row.step.id();
            reader.there.insert(id.clone());
            if let Some(way) = paths_of(&self.on.workflow.steps, id) {
                reader.paths.insert(id.clone(), way.id().clone());
            }
        }
        reader
    }

    /// Reads steps that go into `workflow`, after the ones that gave `before`.
    fn read_into(
        &mut self,
        workflow: &Definition,
        before: Vec<Known>,
        items: &[Json],
        at: &dyn Fn(usize) -> String,
    ) -> Vec<Step> {
        let mut reader = self.reader(workflow, before);
        let read = reader.steps(items, at, 0);
        let Reader {
            wrong,
            starts,
            places,
            ..
        } = reader;
        self.wrong.extend(wrong);
        self.starts.extend(starts);
        self.places.extend(places);
        read
    }

    fn put(&mut self, steps: Vec<Step>, slot: &Slot) {
        for (further, step) in steps.into_iter().enumerate() {
            let at = Slot::new(slot.sequence.clone(), slot.index + further);
            let place = format!("Step {}", further + 1);
            self.make(&place, Edit::AddStep { at, step });
        }
    }

    /// One change to what is there.
    fn change(&mut self, item: &Json, at: &str) {
        let item = opened(item);
        if !is_easy(&item) {
            match parse_edits(&Json::Array(vec![item])) {
                Ok(edits) => {
                    for edit in edits {
                        self.make(at, edit);
                    }
                }
                Err(refused) => {
                    let why = refused.reasons.join(" ").replace("Edit 1", "");
                    self.no(at, why.trim().to_owned(), None);
                }
            }
            return;
        }
        let Json::Object(mut parts) = item else {
            return;
        };
        let (after, before) = (
            parts.get("after").cloned().unwrap_or_default(),
            parts.get("before").cloned().unwrap_or_default(),
        );
        if let Some(named) = parts.remove("change") {
            self.change_step(&named, parts, at);
        } else if let Some(named) = parts.get("remove") {
            if self.only(&parts, &["remove"], at)
                && let Some(step) = self.step_named(named, at)
            {
                let paths = paths_of(&self.now.steps, &step).map(|way| way.id().clone());
                // The last first, so that it does not lose what it looks at before it goes.
                for step in paths.into_iter().chain([step]) {
                    self.make(at, Edit::RemoveStep { step });
                }
            }
        } else if let Some(named) = parts.get("move") {
            if !self.only(&parts, &["move", "after", "before"], at) {
                return;
            }
            if after.is_null() && before.is_null() {
                let write = json!({ "move": named, "before": "the id of another step" });
                self.no(at, "does not say where the step goes.", Some(write));
            } else if let Some(step) = self.step_named(named, at)
                && let Some(to) = self.gap(&after, &before, at)
            {
                let paths = paths_of(&self.now.steps, &step).map(|way| way.id().clone());
                self.make(
                    at,
                    Edit::MoveStep {
                        step: step.clone(),
                        to,
                    },
                );
                if let Some(paths) = paths
                    && let Some(mut to) = slot_of(&self.now.steps, &SequenceRef::Top, &step)
                {
                    to.index += 1;
                    self.make(at, Edit::MoveStep { step: paths, to });
                }
            }
        } else if KINDS
            .iter()
            .chain(&["action"])
            .any(|kind| parts.contains_key(*kind))
        {
            // A step where a change was meant to be: it is added.
            parts.remove("after");
            parts.remove("before");
            self.add_steps(&Json::Object(parts), &after, &before);
        } else if self.only(
            &parts,
            &["add", "steps", "after", "before", "when", "rename", "name"],
            at,
        ) {
            // Or all of a call, put inside "edits".
            let part = |one: &str, other: &str| parts.get(one).or_else(|| parts.get(other));
            if let Some(name) = part("rename", "name") {
                self.rename(name);
            }
            if let Some(steps) = part("add", "steps") {
                self.add_steps(steps, &after, &before);
            }
            self.starts.extend(parts.get("when").cloned());
        }
    }

    /// Whether an edit holds nothing but `known`. What is not read would look
    /// done.
    fn only(&mut self, parts: &Map<String, Json>, known: &[&str], at: &str) -> bool {
        let Some(stray) = parts.keys().find(|part| !known.contains(&part.as_str())) else {
            return true;
        };
        let stray: String = stray.chars().take(60).collect();
        let why = format!(
            "has a part Sovra does not know: {}. It takes only: {}.",
            in_quotes(&stray),
            known.join(", ")
        );
        self.no(at, why, None);
        false
    }

    /// Changes parts of one step and leaves the rest of it as it is.
    fn change_step(&mut self, named: &Json, mut parts: Map<String, Json>, at: &str) {
        let Some(id) = self.step_named(named, at) else {
            return;
        };
        parts.remove("id");
        // {"change":"list","to":{"folder":"…"}}
        for around in ["to", "inputs", "with"] {
            if let Some(Json::Object(inner)) = parts.get(around).cloned() {
                parts.remove(around);
                parts.extend(inner);
            }
        }
        let Some(slot) = slot_of(&self.now.steps, &SequenceRef::Top, &id) else {
            return;
        };
        let Some(step) = self.now.find(&id).cloned() else {
            return;
        };
        if parts.is_empty() {
            self.no(at, "does not say what to change in the step.", None);
            return;
        }
        let before = self.reader_at(&slot);
        let paths = paths_of(&self.now.steps, &id).cloned();
        let fork = paths
            .as_ref()
            .and_then(|way| write::easy_fork(&step, way, before.clone(), self.on.catalogue));
        let written =
            fork.unwrap_or_else(|| write::easy_step(&step, before.clone(), self.on.catalogue));
        let Json::Object(mut whole) = written else {
            return;
        };
        if whole.len() == 1 {
            self.no(
                at,
                "is about a step that has no easy form. Read it with workflow_read and \
                 \"form\":\"saved\", and send it back with the edit \"replace_step\".",
                None,
            );
            return;
        }
        let tests = [
            "contains",
            "equals",
            "is_empty",
            "is_more_than",
            "is_one_of",
        ];
        if tests.iter().any(|test| parts.contains_key(*test)) {
            whole.retain(|name, _| !tests.contains(&name.as_str()));
        }
        if ANSWERED_WITH.iter().any(|with| parts.contains_key(*with)) {
            whole.retain(|name, _| !ANSWERED_WITH.contains(&name.as_str()));
        }
        let another = parts
            .get("do")
            .is_some_and(|action| whole.get("do") != Some(action));
        if another {
            whole.retain(|name, _| name == "id");
        }
        for (name, value) in parts {
            if value.is_null() {
                whole.remove(&name);
            } else {
                whole.insert(name, value);
            }
        }
        // Read as the step it becomes, in a workflow without the one it was.
        let mut without = self.now.clone();
        let gone: Vec<Edit> = paths
            .iter()
            .map(Step::id)
            .chain([&id])
            .map(|step| Edit::RemoveStep { step: step.clone() })
            .collect();
        if let Ok(next) = as_edited(&without, &gone) {
            without = next;
        }
        let whole = Json::Object(whole);
        let mut reader = self.reader(&without, before);
        reader.was = Some(&step);
        let read = match Fork::of(&whole) {
            Some(fork) => reader.fork(fork, at, 0, false),
            None => reader.step(&whole, at, 0).into_iter().collect(),
        };
        let (wrong, starts) = (reader.wrong, reader.starts);
        self.places.push((id.clone(), at.to_owned()));
        self.starts.extend(starts);
        if !wrong.is_empty() {
            for mut wrong in wrong {
                if let Some(Json::Object(write)) = &mut wrong.write {
                    write.remove("id");
                    write.insert("change".to_owned(), json!(id));
                }
                self.wrong.push(wrong);
            }
            return;
        }
        let mut read = read.into_iter();
        let Some(now) = read.next() else { return };
        let way = read.next();
        // The If goes before its question changes, and comes after it.
        if let Some(paths) = paths.as_ref().filter(|_| way.is_none()) {
            let step = paths.id().clone();
            self.make(at, Edit::RemoveStep { step });
        }
        for edit in narrow(&step, now) {
            self.make(at, edit);
        }
        match (paths, way) {
            (Some(paths), Some(way)) if paths.id() == way.id() => {
                for edit in narrow(&paths, way) {
                    self.make(at, edit);
                }
            }
            (_, Some(way)) => self.add_paths(&step, way, slot, at),
            (_, None) => {}
        }
    }

    /// Gives the question `asks`, which stands at `slot`, the **If** with what comes after
    /// its answers. A no ended the workflow before, so what came after the question came
    /// after a yes, and it stays there unless the call says itself what does.
    fn add_paths(&mut self, asks: &Step, way: Step, mut slot: Slot, at: &str) {
        let ended = matches!(asks, Step::AskMeFirst(asks) if asks.answer == AskKind::Approval);
        let says_nothing = matches!(&way, Step::If(way) if way.then.is_empty());
        let of = way.id().clone();
        self.places.push((of.clone(), at.to_owned()));
        let after: Vec<StepId> = self
            .beside(&slot)
            .iter()
            .skip(slot.index + 1)
            .map(|step| step.id().clone())
            .collect();
        slot.index += 1;
        self.make(
            at,
            Edit::AddStep {
                at: slot,
                step: way,
            },
        );
        if ended && says_nothing {
            for (index, step) in after.into_iter().enumerate() {
                let to = Slot::new(SequenceRef::Then { of: of.clone() }, index);
                self.make(at, Edit::MoveStep { step, to });
            }
        }
    }

    /// The list that `slot` is a place in.
    fn beside(&self, slot: &Slot) -> &[Step] {
        let inside = |of: &StepId| match self.now.find(of) {
            Some(Step::If(way)) => Some(way),
            _ => None,
        };
        match &slot.sequence {
            SequenceRef::Top => &self.now.steps,
            SequenceRef::Then { of } => inside(of).map_or(&[], |way| &way.then),
            SequenceRef::Otherwise { of } => inside(of).map_or(&[], |way| &way.otherwise),
        }
    }

    /// The edits, or what is wrong with the call.
    fn done(mut self) -> Result<EditsAsked, Refused> {
        let mut asked_first = Vec::new();
        if self.wrong.is_empty() {
            asked_first =
                ask_first::ask_first(self.on.workflow, &mut self.edits, self.on.catalogue);
            if let Ok(now) = as_edited(self.on.workflow, &self.edits) {
                self.now = now;
            }
            self.tried();
        }
        if !self.wrong.is_empty() {
            return Err(refused(self.wrong));
        }
        if let Some(kept) = only_kept(&self.edits, &asked_first) {
            return Err(kept);
        }
        if self.edits.is_empty() && self.steps_were_sent {
            return Err(Refused::plain(
                "This call changes nothing: every step in it is in the workflow already, as it \
                 is written here.",
            )
            .with_fix(
                "Do not send it again. A step that was refused before is not in the workflow: \
                 send that one step alone, put right. If there is none, tell the person what \
                 the workflow does.",
            ));
        }
        if self.edits.is_empty() {
            return Err(Refused::plain("This call changes nothing.").with_fix(
                "Send \"steps\" to add steps, or \"edits\" to change what is there, like \
                 [{\"change\":\"tell\",\"text\":\"…\"}]. Change only what the person asked for.",
            ));
        }
        Ok(EditsAsked {
            edits: self.edits,
            asked_first,
        })
    }

    /// Tries the edits the way the desk will, and looks for what only could be
    /// saved.
    fn tried(&mut self) {
        let applied = match apply_edits(self.on.workflow, &self.edits, self.on.catalogue) {
            Ok(applied) => applied,
            Err(refusal) => {
                if refusal.kind == RefusalKind::UsesOwnApproval
                    && let Some((ask, write)) = refusal
                        .steps
                        .iter()
                        .find_map(|step| self.with_choices(step))
                {
                    let at = self.place(&ask).unwrap_or_else(|| "This change".to_owned());
                    let why = if write.get("choices").is_some() {
                        "can only be answered with yes or no, and a later step uses the answer. \
                         Write the answers there are to choose from. To let the person type one, \
                         send \"answer\":\"text\" in place of \"choices\"."
                    } else {
                        "can only be answered with yes or no, and a later step uses the answer. \
                         With \"answer\":\"text\" the person types one."
                    };
                    self.no(&at, why, Some(write));
                    return;
                }
                let at = refusal
                    .steps
                    .iter()
                    .find_map(|step| self.place(step))
                    .unwrap_or_else(|| "This change".to_owned());
                let fix = refusal.fix.map(|fix| format!(" {fix}")).unwrap_or_default();
                self.no(
                    &at,
                    format!("cannot be done like this. {}{fix}", refusal.reason),
                    None,
                );
                return;
            }
        };
        let was = check(self.on.workflow, self.on.catalogue);
        let had = |finding: &Finding| {
            was.errors()
                .any(|old| old.kind == finding.kind && old.step == finding.step)
        };
        let found: Vec<(String, String)> = applied
            .report
            .errors()
            .filter(|finding| is_a_mistake(finding.kind) && !had(finding))
            .map(|finding| {
                let at = finding.step.as_ref().and_then(|step| self.place(step));
                (
                    at.unwrap_or_else(|| "This change".to_owned()),
                    format!("cannot be done like this. {}", finding.message),
                )
            })
            .collect();
        for (at, why) in found {
            self.no(&at, why, None);
        }
    }

    /// The yes-or-no question right before `step`, written as one with answers to
    /// choose from.
    fn with_choices(&self, step: &StepId) -> Option<(StepId, Json)> {
        let slot = slot_of(&self.now.steps, &SequenceRef::Top, step)?;
        let done = done_before(&self.now.steps, &SequenceRef::Top, &slot)?;
        let ask = done.last().filter(
            |step| matches!(step, Step::AskMeFirst(ask) if ask.answer == AskKind::Approval),
        )?;
        let mut write = write::easy_step(ask, self.reader_at(&slot), self.on.catalogue);
        write.as_object_mut()?.remove("within");
        if write["ask"].as_str().is_some_and(wants_words) {
            write["answer"] = json!("text");
        } else {
            write["choices"] = json!(["…", "…"]);
        }
        Some((ask.id().clone(), write))
    }

    fn place(&self, step: &StepId) -> Option<String> {
        self.places
            .iter()
            .find(|(id, _)| id == step)
            .map(|(_, at)| at.clone())
    }
}

/// `items` with the names the steps of `there` have. A small AI that is to write every
/// step again gives them names of its own, and a step under another name would be one
/// more. `None` when they are fewer than its steps, are one alone, or do not begin as the
/// workflow does: then a step like one that is there may be meant once more, and the
/// person is asked ([`steps_twice`](super::steps_twice)). When the helper was told to
/// write `all` of them, a new step may come first, if every step that is there is in them.
fn under_their_own_names(items: &[Json], there: &[Json], all: bool) -> Option<Vec<Json>> {
    let is_named = |item: &Json, steps: &[Json]| {
        let id = item.get("id");
        id.is_some() && steps.iter().any(|step| step.get("id") == id)
    };
    // The same but for a name that no step there has.
    let own_name = |item: &Json, step: &Json| {
        let mut nameless = opened(item);
        let new = nameless.as_object_mut()?.remove("id")?;
        let own = step.get("id")?.as_str()?;
        (!is_named(item, there) && !is_named(step, items) && is_a_copy(&nameless, step))
            .then(|| Some((new.as_str()?.to_owned(), own.to_owned())))?
    };
    let begins = own_name(items.first()?, there.first()?).is_some();
    if items.len() < there.len().max(2) || !(begins || all && there.len() > 1) {
        return None;
    }
    let mut left: Vec<&Json> = there.iter().collect();
    let mut names: Vec<(String, String)> = Vec::new();
    for item in items {
        let found = left
            .iter()
            .enumerate()
            .find_map(|(at, step)| Some((at, own_name(&with_names(item, &names), step)?)));
        if let Some((at, name)) = found {
            left.remove(at);
            names.push(name);
        }
    }
    if !begins && !left.is_empty() {
        return None;
    }
    Some(items.iter().map(|item| with_names(item, &names)).collect())
}

/// `written` with each step that has the first name of a pair called by the second,
/// where it is named and where what it gives is used.
fn with_names(written: &Json, names: &[(String, String)]) -> Json {
    match written {
        Json::Object(parts) => Json::Object(
            parts
                .iter()
                .map(|(part, value)| {
                    let own = value.as_str().filter(|_| part == "id").and_then(|id| {
                        let (_, own) = names.iter().find(|(new, _)| new == id)?;
                        Some(json!(own))
                    });
                    let value = own.unwrap_or_else(|| with_names(value, names));
                    (part.clone(), value)
                })
                .collect(),
        ),
        Json::Array(items) => items.iter().map(|item| with_names(item, names)).collect(),
        Json::String(text) => {
            let mut text = text.clone();
            for (new, own) in names {
                for brace in ["{", "{ "] {
                    text = text.replace(&format!("{brace}{new}."), &format!("{{{own}."));
                }
            }
            Json::String(text)
        }
        Json::Null | Json::Bool(_) | Json::Number(_) => written.clone(),
    }
}

/// Whether `item` is `step` once more: every part of it as it was, or its name and
/// nothing else. How long a question waits may be left out.
fn is_a_copy(item: &Json, step: &Json) -> bool {
    let (Some(item), Some(step)) = (item.as_object(), step.as_object()) else {
        return false;
    };
    let named = item.get("id").is_some_and(|id| step.get("id") == Some(id));
    if item.len() == 1 {
        return named;
    }
    (named || !item.contains_key("id")) && says_the_same(item, step)
}

/// Whether every part of `item` is as it is in `step`. A name may be missing.
fn says_the_same(item: &Map<String, Json>, step: &Map<String, Json>) -> bool {
    // Sovra shows a model "{ list.count}", with a space the harness needs, and some write
    // one on the other side as well.
    let plain = |value: &Json| match value {
        // It stands between quotation marks in what a model reads.
        Json::Number(number) => format!("\"{number}\""),
        other => other.to_string().replace("{ ", "{").replace(" }", "}"),
    };
    // A step inside an If. One word may be all there is of it, like {"stop":"…"}.
    let inside = |item: &Json, step: &Json| {
        let item = opened(item);
        is_a_copy(&item, step)
            || item
                .as_object()
                .zip(step.as_object())
                .is_some_and(|(item, step)| !item.contains_key("id") && says_the_same(item, step))
    };
    let same = |(name, value): (&String, &Json)| match (item.get(name), value) {
        (Some(Json::Array(given)), Json::Array(steps)) if steps.iter().all(Json::is_object) => {
            let mut both = given.iter().zip(steps);
            given.len() == steps.len() && both.all(|(item, step)| inside(item, step))
        }
        (Some(given), value) => plain(given) == plain(value),
        (None, _) => name == "id" || name == "within",
    };
    step.iter().all(same) && item.keys().all(|name| step.contains_key(name))
}

/// The smallest edits that turn `was` into `now`: one for each input of an
/// action that stays, and the whole step otherwise.
fn narrow(was: &Step, now: Step) -> Vec<Edit> {
    let step = was.id().clone();
    let (Step::Do(old), Step::Do(new)) = (was, &now) else {
        return if *was == now {
            Vec::new()
        } else {
            vec![Edit::ReplaceStep { step, with: now }]
        };
    };
    if old.action != new.action {
        return vec![Edit::ReplaceStep { step, with: now }];
    }
    let gone = old
        .inputs
        .keys()
        .filter(|name| !new.inputs.contains_key(*name))
        .map(|name| Edit::ClearInput {
            step: step.clone(),
            input: name.clone(),
        });
    let set = |(name, give): (&String, &Input)| Edit::SetInput {
        step: step.clone(),
        input: name.clone(),
        give: give.clone(),
    };
    new.inputs
        .iter()
        .filter(|(name, give)| old.inputs.get(*name) != Some(give))
        .map(set)
        .chain(gone)
        .collect()
}

fn refused(mut wrong: Vec<Wrong>) -> Refused {
    let more = wrong.len().saturating_sub(MAX_WRONG);
    wrong.truncate(MAX_WRONG);
    let mut refused = Refused::plain("Nothing was changed.");
    refused.reasons = wrong.iter().map(Wrong::words).collect();
    let rest = match more {
        0 => String::new(),
        1 => " There is one more mistake after these.".to_owned(),
        more => format!(" There are {more} more mistakes after these."),
    };
    refused
        .with_fix(format!(
            "Put this right and send the whole call again.{rest}"
        ))
        .because_of(wrong)
}

/// Whether `reply` is one step and nothing else: no call around it, and no word on where
/// it goes.
pub fn is_one_step(reply: &str) -> bool {
    let inner = reply.trim().trim_start_matches("```json").trim_matches('`');
    serde_json::from_str::<Map<String, Json>>(inner.trim()).is_ok_and(|said| {
        let mut kinds = KINDS.iter().chain(&[short::SAY]);
        kinds.any(|kind| said.contains_key(*kind))
    })
}

#[cfg(test)]
mod apps_tests;
#[cfg(test)]
mod fork_tests;
#[cfg(test)]
mod tests;
