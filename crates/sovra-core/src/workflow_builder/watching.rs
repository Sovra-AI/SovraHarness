//! What the pane beside the chat shows of a workflow while Sovra's helper builds
//! it, and what it says first once that is over.
//!
//! The plan's card in the chat and the pane speak of the same thing, so both ask
//! [`PlanFace`] where it stands: [`watching`] says nothing of its own about
//! that, and never offers a way on that the card does not. Nothing a model wrote
//! is in a sentence of Sovra's here. A line of the plan, a question and the last
//! words of the helper are handed over apart, for a screen to set apart too.
//!
//! Pure: the pane keeps the time and the picture.

use super::easy::may_say_when;
use super::plan::DOES;
use super::ways::asks_to_know;
use super::{ApprovedPlan, MAX_LINE_CHARS, PlanFace};
use crate::agui::{ChatMessage, MessageRole};
use crate::time_zone::LocalZone;
use crate::workflow_desk::{NextStep, WorkflowRow, WorkflowView};
use crate::workflows::{
    ActionCatalogue, Definition, Finding, FindingKind, Input, Step, StepId, When, in_quotes,
    in_short, in_short_once_on, sentences, step_in_short, unused_results,
};

/// How long nothing new comes before the pane says that this can take a while.
pub const QUIET_AFTER_SECONDS: u64 = 20;

/// What the pane knows when it is drawn.
#[derive(Debug, Clone, Copy)]
pub struct Watched<'a> {
    /// What the plan's card says now.
    pub face: &'a PlanFace,
    /// The workflow, once the helper has made it and the desk has opened it.
    pub draft: Option<&'a Definition>,
    /// Nothing new came for [`QUIET_AFTER_SECONDS`].
    pub quiet: bool,
    /// The AI that answers in this chat runs on this computer.
    pub ai_here: bool,
}

/// Where the building stands, for as long as the pane shows the building and
/// not simply the workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Building {
    /// The helper is at work, or about to be.
    Going,
    /// It stopped before there was anything to show. The helper can be sent on.
    NothingYet,
}

/// What the pane says and shows while a workflow is being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildView {
    pub stands: Building,
    /// What is going on. It changes once for each step that comes, so a screen
    /// reader has one line to read out for each.
    pub says: String,
    /// The same in three or four words, for a pane with no room for more.
    pub short: String,
    /// Said as well when nothing new came for a while.
    pub patience: Option<&'static str>,
    /// Whether there are steps to draw. Until then the plan is shown.
    pub has_steps: bool,
    /// What the quiet box after the last step says.
    pub coming: &'static str,
}

/// The title of the pane while a workflow is being built.
pub const BUILDING_TITLE: &str = "Building your workflow";

/// What the pane shows of a workflow that is being built. `None` when it is not
/// being built: there is no approved plan, or the workflow is there and is shown
/// for itself ([`first_look`]).
pub fn watching(watched: &Watched<'_>) -> Option<BuildView> {
    let stands = match watched.face {
        PlanFace::Building { .. } => Building::Going,
        PlanFace::NotMadeYet => Building::NothingYet,
        PlanFace::Waiting
        | PlanFace::Built { .. }
        | PlanFace::StoppedShort { .. }
        | PlanFace::Declined
        | PlanFace::Replaced
        | PlanFace::FromBefore
        | PlanFace::StoppedBefore
        | PlanFace::Forgotten => return None,
    };
    let steps = watched.draft.map_or(0, |draft| draft.outline().len());
    let short = match steps {
        0 => "No steps yet.".to_owned(),
        1 => "1 step so far.".to_owned(),
        more => format!("{more} steps so far."),
    };
    let says = match (stands, steps) {
        (Building::NothingYet, _) => watched.face.said().to_owned(),
        (Building::Going, 0) => "Sovra's helper is building it.".to_owned(),
        (Building::Going, _) => format!("Sovra's helper is building it. {short}"),
    };
    let patience = (stands == Building::Going && watched.quiet).then_some(if watched.ai_here {
        "An AI on your own computer can take a few minutes."
    } else {
        "This can take a minute."
    });
    Some(BuildView {
        stands,
        says,
        short,
        patience,
        has_steps: steps > 0,
        coming: "Sovra is adding the next step…",
    })
}

/// Something the helper left for the person to choose, with its question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToChoose {
    pub step: StepId,
    pub input: String,
    /// Written by whoever built the step: shown apart, and never as Sovra's.
    pub asks: String,
}

/// Everything that is left for the person to choose, in reading order.
pub fn to_choose(definition: &Definition) -> Vec<ToChoose> {
    let mut found = Vec::new();
    for row in definition.outline() {
        let Step::Do(step) = row.step else {
            continue;
        };
        for (input, value) in &step.inputs {
            if let Input::Blank { ask } = value {
                found.push(ToChoose {
                    step: step.id.clone(),
                    input: input.clone(),
                    asks: ask.trim().to_owned(),
                });
            }
        }
    }
    found
}

/// A workflow the helper ended its work on with clearly less in it than its plan
/// says.
///
/// Nobody can tell whether the steps do what the lines of a plan say, so this only
/// counts, and is said as what it is: a reason to look. One line is often about
/// when it starts or about what it leaves alone, so one step less is no sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallsShort {
    lines: usize,
    steps: usize,
    /// Whether the helper can be sent on with a button.
    known: bool,
}

impl FallsShort {
    /// `lines` is how many lines the plan has, and `made` is the workflow as the
    /// list has it. `None` while it is being built or once it was turned on, and
    /// for one without a single step, which is said by itself.
    pub fn of(face: &PlanFace, lines: usize, made: Option<&WorkflowRow>) -> Option<Self> {
        let PlanFace::Built { known, .. } = face else {
            return None;
        };
        let made = made.filter(|made| !made.on)?;
        let steps = made.steps.filter(|steps| *steps > 0)?;
        (steps + 1 < lines).then_some(Self {
            lines,
            steps,
            known: *known,
        })
    }

    /// Whether **Carry on** goes with it.
    pub const fn can_carry_on(self) -> bool {
        self.known
    }

    fn counts(self) -> String {
        let steps = match self.steps {
            1 => "1 step".to_owned(),
            more => format!("{more} steps"),
        };
        format!(
            "The plan has {} lines and this has {steps} so far.",
            self.lines
        )
    }

    /// What the card of the plan says of it.
    pub fn said_of(self, made: &WorkflowRow) -> String {
        // One that is run by hand is neither on nor off.
        let (off, use_it) = if made.when == Some(When::ByHand) {
            ("", "run it")
        } else {
            (" It is off.", "switch it on")
        };
        let way_on = if self.known {
            format!("Press Carry on to have the rest added, or read its steps before you {use_it}.")
        } else {
            "To go on, open it and tell Sovra's helper in the chat beside it what is missing."
                .to_owned()
        };
        format!(
            "Sovra's helper ended its work on {}, and it may not be finished. {}{off} {way_on}",
            in_quotes(&made.shown_as),
            self.counts()
        )
    }
}

/// A plan and what was made of it, for the helper to compare once before it ends its
/// reply.
///
/// Nobody can tell from outside whether a step does what a line says. So this counts
/// like [`FallsShort`], only more closely: a small AI that is asked once too often says
/// that everything is there, and one that stops halfway goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparePlan {
    pub lines: Vec<String>,
    pub steps: usize,
    /// Steps that read something no other step uses.
    pub unused: Vec<StepId>,
}

impl ComparePlan {
    /// `None` when there is nothing to compare: no step yet, or something for every
    /// line and a use for everything that is read.
    pub fn of(
        plan: &ApprovedPlan,
        workflow: &Definition,
        catalogue: &ActionCatalogue,
    ) -> Option<Self> {
        let steps = workflow.outline().len();
        // "Every weekday at nine" is a line of its own.
        let starts = match workflow.when {
            When::ByHand => 0,
            When::AtATime { .. } => 1,
        };
        let unused = unused_results(workflow, catalogue);
        let short = steps + starts < plan.lines.len() || !unused.is_empty();
        (steps > 0 && short).then(|| Self {
            lines: plan.lines.clone(),
            steps,
            unused,
        })
    }
}

/// The one thing to do next with a workflow the helper made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstThing<'a> {
    /// Send the helper on. The plan's card offers the same.
    CarryOn,
    /// Choose what the helper left open, or put something right.
    Finish(&'a Finding),
    TurnOn,
    /// Whatever the workflow itself says.
    Nothing,
}

/// What stands over a workflow Sovra's helper made, for as long as it was never
/// turned on: one sentence, and the one next thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstLook<'a> {
    pub says: String,
    pub next: FirstThing<'a>,
}

const OFF: &str = "It is off until you switch it on.";
const NOT_LIVE: &str = "This is not live yet. Press Make it live to use it.";

/// The first thing to say of the workflow in `view`. `None` when the workflow
/// speaks for itself: it was put to use before, or the helper had no part in it.
///
/// `face` is what the plan's card says, where the workflow stands beside the chat
/// it was built in. `short` is what [`FallsShort`] says there, and `carry_on` is
/// whether that card offers **Carry on**.
pub fn first_look<'a>(
    view: &'a WorkflowView,
    face: Option<&PlanFace>,
    short: Option<FallsShort>,
    carry_on: bool,
) -> Option<FirstLook<'a>> {
    let stopped = matches!(face, Some(PlanFace::StoppedShort { .. }));
    if stopped && carry_on {
        return Some(FirstLook {
            says: "Building stopped. What was made is kept.".to_owned(),
            next: FirstThing::CarryOn,
        });
    }
    let short = short.map(|short| format!("It may not be finished. {}", short.counts()));
    if let Some(says) = short.as_ref().filter(|_| carry_on) {
        return Some(FirstLook {
            says: says.clone(),
            next: FirstThing::CarryOn,
        });
    }
    if carry_on {
        return Some(FirstLook {
            says: "Sovra's helper ended without adding a step.".to_owned(),
            next: FirstThing::CarryOn,
        });
    }
    if !view.helper_built || view.on || view.put_to_use() {
        return None;
    }
    let start = if stopped {
        "Building stopped. What was made is kept. To go on, tell Sovra's helper in the chat what \
         is missing. "
            .to_owned()
    } else if let Some(short) = short {
        format!("{short} ")
    } else {
        String::new()
    };
    let unfinished = !start.is_empty();
    // One that is run by hand is neither on nor off.
    let by_hand = view.definition.when == When::ByHand;
    let (rest, next) = if view.next == Some(NextStep::Finish) {
        // What only the person can know comes before what is wrong, and a
        // limit is neither theirs to know nor the first thing to read.
        let choose = |finding: &&Finding| finding.kind == FindingKind::Blank;
        let choices = view.report.errors().filter(choose).count();
        let first = view
            .report
            .errors()
            .find(choose)
            .or_else(|| view.report.errors().next())?;
        let rest = match (choices, view.report.errors().count()) {
            (0, 1) => "One thing has to be put right first.".to_owned(),
            (0, more) => format!("{more} things have to be put right first."),
            (1, _) => "One thing is left for you to choose.".to_owned(),
            (more, _) => format!("{more} things are left for you to choose."),
        };
        let off = if by_hand || unfinished {
            String::new()
        } else {
            format!("{OFF} ")
        };
        (format!("{off}{rest}"), FirstThing::Finish(first))
    } else {
        // Nothing is left to do but to use it. The desk names no next thing for one that is
        // run by hand, and it is still said that it is there.
        let (rest, next) = match (by_hand, unfinished) {
            (true, false) => ("It is ready. Press Run to start it.", FirstThing::Nothing),
            (true, true) => ("You can run it as it is.", FirstThing::Nothing),
            (false, false) => (
                "It is ready. Switch it on, and it starts by itself.",
                FirstThing::TurnOn,
            ),
            (false, true) => (OFF, FirstThing::TurnOn),
        };
        (rest.to_owned(), next)
    };
    Some(FirstLook {
        says: format!("{start}{rest}"),
        next,
    })
}

/// The most steps that are gone said one by one.
const MAX_GONE_TOLD: usize = 2;

/// What is left for the person to choose in `now`, as a sentence. `None` when nothing is.
fn still_open(now: &Definition) -> Option<String> {
    let blanks = to_choose(now);
    let asks: Vec<String> = blanks
        .iter()
        .filter(|blank| !blank.asks.is_empty())
        .map(|blank| in_quotes(&blank.asks))
        .collect();
    if !asks.is_empty() {
        Some(format!("Still for you to fill in: {}.", asks.join(", ")))
    } else if !blanks.is_empty() {
        Some("Something in it is still for you to fill in.".to_owned())
    } else {
        None
    }
}

/// The steps of `before` that `now` does not have, as a sentence. `None` when it has all.
fn gone(
    before: &Definition,
    now: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Option<String> {
    let gone: Vec<String> = before
        .outline()
        .iter()
        .filter(|row| now.find(row.step.id()).is_none())
        .map(|row| step_in_short(row.step, before, catalogue, zone))
        .collect();
    match gone.len() {
        0 => None,
        1..=MAX_GONE_TOLD => Some(format!("It will no longer {}.", gone.join(" or "))),
        many => Some(format!("{many} steps are taken out.")),
    }
}

/// Whether nothing but the name of `before` is another one in `now`.
fn only_the_name_is_new(before: &Definition, now: &Definition) -> bool {
    !before.steps.is_empty() && before.steps == now.steps && before.when == now.when
}

/// The end of a reply that made or changed a workflow, in Sovra's own words: what the
/// workflow in `view` does now, what is left for the person to choose, and what is gone
/// since `before`. All of it is read from what is saved. An AI on the person's own computer
/// was seen to say that a question leads two ways when it did not.
///
/// `called` is its name as the list of workflows shows it: "Say hello (2)" when another
/// one has the name too. The person looks for it there.
///
/// One that is run by hand is neither on nor off, so nothing is said of that. One that is
/// finished and off has its switch said first, as the next thing to do: until then nothing
/// happens, and the person asked for something to happen.
///
/// `asked` is the message of the person's this answers. What they called a reminder is one.
pub fn built_words(
    asked: &str,
    before: &Definition,
    view: &WorkflowView,
    called: &str,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> String {
    let now = &view.definition;
    let name = in_quotes(called.trim());
    if only_the_name_is_new(before, now) {
        return format!("Done. It is called {name} now.");
    }
    let open = still_open(now);
    let fault = view
        .report
        .errors()
        .find(|finding| finding.kind != FindingKind::Blank);
    let is_finished = open.is_none() && fault.is_none();
    let mut said = vec![if !before.steps.is_empty() {
        "Done.".to_owned()
    } else if is_finished && is_a_reminder(asked, now) {
        "Your reminder is ready.".to_owned()
    } else if is_finished {
        format!("{name} is ready.")
    } else {
        format!("{name} is made.")
    }];
    let once_on = (is_finished && !view.on)
        .then(|| in_short_once_on(now, catalogue, zone))
        .flatten();
    let says_the_switch = once_on.is_some();
    said.push(once_on.unwrap_or_else(|| in_short(now, catalogue, zone)));
    said.extend(gone(before, now, catalogue, zone));
    said.extend(open);
    if let Some(fault) = fault {
        let fault = fault.message.trim();
        said.push(format!("Something still has to be put right. {fault}"));
    }
    match now.when {
        When::AtATime { .. } if says_the_switch => {}
        When::AtATime { .. } if !view.on => said.push(OFF.to_owned()),
        // What starts by itself is still the version from before.
        When::AtATime { .. } if view.waits_to_go_live => said.push(NOT_LIVE.to_owned()),
        When::AtATime { .. } | When::ByHand => {}
    }
    said.join(" ")
}

/// Whether the person asked in `asked` to be reminded, and `now` does that and nothing else.
fn is_a_reminder(asked: &str, now: &Definition) -> bool {
    const TELLS: [&str; 2] = ["chat.say", "notify.show"];
    let asks = asked
        .split(|letter: char| !letter.is_alphabetic())
        .any(|word| ["remind", "reminder"].contains(&&*word.to_lowercase()));
    let tells = |step: &Step| match step {
        Step::Do(step) => TELLS.contains(&step.action.as_str()),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => false,
    };
    asks && matches!(now.steps.as_slice(), [only] if tells(only))
}

/// Whether the change from `before` to `now` does as many things as the person asks for in
/// `said`, so that nothing is left for the helper to look at or to answer. What it did it
/// does not have to say: Sovra does ([`built_words`]).
///
/// This only counts, and a time they name has to be a new start. With one thing too few the
/// helper is asked to look again, which costs a while and nothing else.
pub fn does_all(
    said: &str,
    before: &Definition,
    now: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> bool {
    // "call it Morning" names no time.
    let name = now.title.trim().to_lowercase();
    let beside_the_name = if before.title == now.title || name.is_empty() {
        said.to_owned()
    } else {
        said.to_lowercase().replace(&name, " ")
    };
    let has_a_time = may_say_when(&beside_the_name);
    if asks_to_know(said) || (has_a_time && before.when == now.when) {
        return false;
    }
    let steps = |definition: &Definition| -> Vec<(StepId, String)> {
        sentences(definition, catalogue, zone)
            .into_iter()
            .filter_map(|line| Some((line.step?, line.text)))
            .collect()
    };
    let (was, is) = (steps(before), steps(now));
    let new = is.iter().filter(|step| !was.contains(step)).count();
    let gone = before
        .outline()
        .iter()
        .filter(|row| now.find(row.step.id()).is_none())
        .count();
    let beside = usize::from(before.when != now.when) + usize::from(before.title != now.title);
    let done = new + gone + beside;
    done > 0 && done >= changes_asked(said)
}

/// How many things `said` tells to do: a first one, and one more after each "and", "then" or
/// comma that such a word follows.
fn changes_asked(said: &str) -> usize {
    /// What is done to a workflow, next to what its steps do.
    const CHANGES: [&str; 14] = [
        "begin", "call", "change", "delete", "drop", "edit", "have", "replace", "run", "set",
        "start", "swap", "turn", "use",
    ];
    let mut asked = 0;
    let mut may_begin = true;
    for word in said.split_whitespace() {
        let plain = word
            .trim_matches(|letter: char| !letter.is_alphanumeric())
            .to_lowercase();
        let plain = plain.as_str();
        if ["and", "then", "also"].contains(&plain) {
            may_begin = true;
        } else if may_begin && (DOES.contains(&plain) || CHANGES.contains(&plain)) {
            asked += 1;
            may_begin = false;
        }
        may_begin |= word.ends_with([',', '.', ';', ':', '!', '?']);
    }
    asked
}

/// The end of a reply whose change waits for the person: what the workflow does once they
/// keep it (`would_be`), and that nothing is changed until then.
pub fn waiting_words(
    before: &Definition,
    would_be: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> String {
    let mut said = vec!["This change waits for you, and nothing is changed yet.".to_owned()];
    if only_the_name_is_new(before, would_be) {
        let name = in_quotes(would_be.title.trim());
        said.push(format!("Press Keep to call it {name}."));
        return said.join(" ");
    }
    let does = in_short(would_be, catalogue, zone);
    let mut letters = does.chars();
    let first = letters.next().map(|first| first.to_ascii_lowercase());
    said.push(format!(
        "Once you press Keep: {}{}",
        first.map(String::from).unwrap_or_default(),
        letters.as_str()
    ));
    said.extend(gone(before, would_be, catalogue, zone));
    said.extend(still_open(would_be));
    said.join(" ")
}

/// The last words of the helper, for a pane that covers the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatNow {
    /// Written by a model: one line, plain.
    pub text: String,
    /// It ended with a question, so the person is needed in the chat.
    pub asks: bool,
}

/// What the helper says now, in answer to the last thing the person sent.
/// `going` is whether it is still writing. `None` while it has said nothing.
pub fn chat_now(messages: &[ChatMessage], going: bool) -> Option<ChatNow> {
    let last = messages.last()?;
    if last.role != MessageRole::Assistant {
        return None;
    }
    let line = last
        .text
        .lines()
        .rev()
        .map(plain)
        .find(|line| !line.is_empty())?;
    let asks = !going
        && line
            .trim_end_matches(['"', '”', '\'', '’', ')', ' '])
            .ends_with(['?', '？', '؟']);
    let mut text: String = line.chars().take(MAX_LINE_CHARS).collect();
    if text.len() < line.len() {
        text.push('…');
    }
    Some(ChatNow { text, asks })
}

/// A line without the marks a model writes to start a list or make words bold.
fn plain(line: &str) -> String {
    line.trim()
        .trim_start_matches(['#', '>', '-', '*', ' '])
        .replace("**", "")
        .replace(['`', '_'], "")
        .trim_end_matches('*')
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests;
