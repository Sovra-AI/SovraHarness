//! A workflow as a board of cards, one under the other: what each card is
//! called, the one line under its name, where a step can be added, and where
//! the way divides.
//!
//! The board is worked out from the workflow and nothing else, so it is always
//! the same for the same workflow and there is nothing to arrange. A question
//! that is answered with yes or no, directly followed by the **If** that looks
//! at that answer, is **one** card with two paths. A person made one thing, and
//! that the workflow keeps it as two steps is nobody's business but Sovra's:
//! the two are moved and removed together ([`Board::moves`],
//! [`Board::removal`]), and no place for a step is ever offered between them.
//!
//! No step has a number here. Where a sentence would say "step 2", it says what
//! that step is called.

mod answers;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub use answers::{AnswerWith, two_paths};

use super::address::{SequenceRef, Slot};
use super::builtin::BuiltinAction;
use super::check::{Finding, FindingKind, Report, Severity};
use super::connected::{connected_tool, connected_words, unknown_words};
use super::definition::{
    ANSWERED, AskKind, AskStep, CHOICE, Comparison, Definition, DoStep, IfStep, Input, Part,
    Reference, Step, StepId, Template, Value, WaitFor, When, Who,
};
use super::edit::Edit;
use super::effects::{ActionCatalogue, ActionName, folder_name};
use super::shown::{on_one_line, shortened};
use super::summary::{Called, MadeBy, capitalised, moment_words, span_words, value_words};
use super::view::{StepState, StepView};
use crate::time_zone::LocalZone;
use crate::{ScheduleCadence, Timestamp};

/// The two answers of a question whose card has two paths.
pub const YES: &str = "Yes";
/// See [`YES`].
pub const NO: &str = "No";
/// The most letters of the line under a card's name, chips included.
const MAX_LINE_CHARS: usize = 180;
/// The most letters of a question that a chip repeats to tell two answers apart.
const MAX_TOLD_APART_CHARS: usize = 28;
const MAX_TITLE_CHARS: usize = 60;

/// What a card is about. It decides the icon and the colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardKind {
    Say,
    Ask,
    Note,
    Notify,
    AskAi,
    AiDecides,
    ReadFile,
    LookInFolder,
    CopyFile,
    MoveFile,
    MakeFolder,
    /// Something a connected app does.
    App,
    /// Goes one way or the other by what an earlier step gave.
    Path,
    Wait,
    Stop,
    /// An action this Sovra does not have.
    Unknown,
}

/// The colour a kind of card has. A person tells steps apart by it before they
/// read a word, and the icon and the name always say the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hue {
    Talk,
    Ask,
    Ai,
    File,
    App,
    Flow,
    /// What starts the workflow.
    Start,
    Stop,
}

impl CardKind {
    /// The kind of the step `step`.
    pub fn of(step: &Step) -> Self {
        match step {
            Step::Do(step) => Self::of_action(&step.action),
            Step::AskMeFirst(_) => Self::Ask,
            Step::If(_) => Self::Path,
            Step::Wait(_) => Self::Wait,
            Step::Stop(_) => Self::Stop,
        }
    }

    /// The kind of a step that uses `action`.
    pub fn of_action(action: &ActionName) -> Self {
        if connected_tool(action).is_some() {
            return Self::App;
        }
        let Some(action) = BuiltinAction::named(action) else {
            return Self::Unknown;
        };
        match action {
            BuiltinAction::ChatSay => Self::Say,
            BuiltinAction::NotifyShow => Self::Notify,
            BuiltinAction::NoteSave | BuiltinAction::NoteRemove => Self::Note,
            BuiltinAction::FilesList => Self::LookInFolder,
            BuiltinAction::FilesReadText => Self::ReadFile,
            BuiltinAction::FilesCopy | BuiltinAction::FilesRemoveCopy => Self::CopyFile,
            BuiltinAction::FilesMove | BuiltinAction::FilesMoveBack => Self::MoveFile,
            BuiltinAction::FilesMakeFolder => Self::MakeFolder,
            BuiltinAction::AiAnswer => Self::AskAi,
            BuiltinAction::AiYesNo => Self::AiDecides,
        }
    }

    pub const fn hue(self) -> Hue {
        match self {
            Self::Say | Self::Note | Self::Notify => Hue::Talk,
            Self::Ask => Hue::Ask,
            Self::AskAi | Self::AiDecides => Hue::Ai,
            Self::ReadFile
            | Self::LookInFolder
            | Self::CopyFile
            | Self::MoveFile
            | Self::MakeFolder => Hue::File,
            Self::App => Hue::App,
            Self::Path | Self::Wait | Self::Unknown => Hue::Flow,
            Self::Stop => Hue::Stop,
        }
    }

    /// What a card of this kind is called until its person calls it something
    /// else, and what the list of steps to add calls it.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Say => "Say something",
            Self::Ask => "Ask me",
            Self::Note => "Save a note",
            Self::Notify => "Notify me",
            Self::AskAi => "Ask the AI",
            Self::AiDecides => "AI decides",
            Self::ReadFile => "Read a file",
            Self::LookInFolder => "Look in a folder",
            Self::CopyFile => "Copy a file",
            Self::MoveFile => "Move a file",
            Self::MakeFolder => "Make a folder",
            Self::App => "Use an app",
            Self::Path => "Choose a path",
            Self::Wait => "Wait",
            Self::Stop => "Stop here",
            Self::Unknown => "Something Sovra does not have",
        }
    }
}

/// A piece of the line under a card's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Words(String),
    /// Something an earlier step gives, named for what it is and coloured as
    /// that step is.
    Chip {
        words: String,
        hue: Hue,
    },
}

/// The words of a line, chips and all, as a screen reader says them.
pub fn line_words(line: &[Piece]) -> String {
    line.iter()
        .map(|piece| match piece {
            Piece::Words(words) | Piece::Chip { words, .. } => words.as_str(),
        })
        .collect()
}

/// The connected app a card is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardApp {
    /// The service, as the catalogue of a workflow names it.
    pub service: String,
    /// What the app is called. `None` when it is not connected here any more.
    pub name: Option<String>,
}

/// One card of the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The step the card is about, and the one its fields change.
    pub step: StepId,
    /// The **If** that belongs to the same card, for a question with a yes and
    /// a no path.
    pub pair: Option<StepId>,
    pub kind: CardKind,
    pub app: Option<CardApp>,
    pub title: String,
    pub line: Vec<Piece>,
    /// What an AI is given to read, where `line` is what it is asked. It has a line of its
    /// own, so that a long question does not push it off the card.
    pub looks_at: Vec<Piece>,
    /// What the person has to fill in or put right before this can run, one
    /// sentence each.
    pub needs: Vec<String>,
    /// The place right before the card.
    pub slot: Slot,
    pub fork: Option<Fork>,
}

/// Where the way divides under a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fork {
    /// The **If** that divides it.
    pub of: StepId,
    pub yes: Lane,
    pub no: Lane,
}

/// Cards that come one after the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub sequence: SequenceRef,
    pub cards: Vec<Card>,
    /// The place after the last card. `None` when nothing could ever come
    /// there, because the last card ends the workflow.
    pub end: Option<Slot>,
}

impl Lane {
    /// Whether anything can follow this lane.
    pub fn goes_on(&self) -> bool {
        self.end.is_some()
    }
}

/// What starts the workflow, in a few words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub words: String,
    /// It starts when its person presses **Run**, and never by itself.
    pub by_hand: bool,
}

/// A workflow as cards. See the module's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub start: Start,
    pub top: Lane,
}

/// Works out the board of `definition`. `report` is what the checker found in
/// it, for what each card still needs, and `zone` the person's time zone.
pub fn board(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    report: &Report,
    zone: &LocalZone,
) -> Board {
    let writer = Writer::new(definition, catalogue, zone);
    let mut found: BTreeMap<&StepId, Vec<&Finding>> = BTreeMap::new();
    for finding in &report.findings {
        if finding.severity == Severity::Error
            && let Some(step) = &finding.step
        {
            found.entry(step).or_default().push(finding);
        }
    }
    let mut top = writer.lane(SequenceRef::Top, &definition.steps, &found);
    // Nothing can follow two paths that both end the workflow.
    if ends_for_good(&definition.steps) {
        top.end = None;
    }
    Board {
        start: Start {
            words: start_words(definition.when),
            by_hand: matches!(definition.when, When::ByHand),
        },
        top,
    }
}

/// What steps and the values they give are called on the board of one
/// workflow, for the places that name them away from their card: a field that
/// holds a value from an earlier step, and the list such a value is picked from.
pub struct Names<'a>(Writer<'a>);

impl std::fmt::Debug for Names<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Names")
            .field("workflow", &self.0.definition.id)
            .finish_non_exhaustive()
    }
}

impl<'a> Names<'a> {
    pub fn new(
        definition: &'a Definition,
        catalogue: &'a ActionCatalogue,
        zone: &'a LocalZone,
    ) -> Self {
        Self(Writer::new(definition, catalogue, zone))
    }

    /// The chip that stands for `reference`.
    pub fn chip(&self, reference: &Reference) -> Piece {
        self.0.chip(reference)
    }

    /// What `step` is called on its card.
    pub fn title(&self, step: &Step) -> String {
        self.0.title(step)
    }

    /// The first words of the line under its name, to tell two cards of the
    /// same name apart.
    pub fn line(&self, step: &Step) -> String {
        shortened(line_words(&self.0.line(step)).trim(), MAX_TITLE_CHARS)
    }

    /// What the checker found, in words that name steps as the board does.
    pub fn found(&self, finding: &Finding) -> String {
        self.0.needed(finding)
    }
}

/// Whether the last of `steps` always ends the workflow.
fn ends_for_good(steps: &[Step]) -> bool {
    match steps.last() {
        Some(Step::Stop(_)) => true,
        Some(Step::If(inner)) => ends_for_good(&inner.then) && ends_for_good(&inner.otherwise),
        Some(Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_)) | None => false,
    }
}

/// Whether `next` looks at the yes or no that `ask` asks for, so that the two
/// are one card.
fn is_one_card(ask: &AskStep, next: Option<&Step>) -> bool {
    let AskKind::Choice { options } = &ask.answer else {
        return false;
    };
    let Some(Step::If(looks)) = next else {
        return false;
    };
    let [yes, no] = options.as_slice() else {
        return false;
    };
    let at_the_answer = looks.left.step == ask.id
        && matches!(looks.left.field.as_slice(), [field] if field == CHOICE);
    let for_a_yes = matches!(
        &looks.test,
        Comparison::Equals { value: Input::Value(Value::Text(words)) } if words == YES
    );
    yes == YES && no == NO && at_the_answer && for_a_yes
}

/// "When I press Run", "Every Monday at 9:00".
pub fn start_words(when: When) -> String {
    let When::AtATime { cadence } = when else {
        return "When I press Run".to_owned();
    };
    let Some(cadence) = cadence.to_cadence() else {
        return "At a time Sovra cannot use".to_owned();
    };
    match cadence {
        ScheduleCadence::Weekly {
            weekday,
            hour,
            minute,
        } => format!(
            "Every {} at {}",
            weekday.label(),
            super::clock(hour, minute)
        ),
        ScheduleCadence::Weekdays { hour, minute } => {
            format!("Every weekday at {}", super::clock(hour, minute))
        }
        ScheduleCadence::Daily { .. }
        | ScheduleCadence::EveryHours { .. }
        | ScheduleCadence::EveryMinutes { .. }
        | ScheduleCadence::EveryFor { .. }
        | ScheduleCadence::Once { .. }
        | ScheduleCadence::OnceAt { .. } => cadence.label(),
    }
}

struct Writer<'a> {
    definition: &'a Definition,
    catalogue: &'a ActionCatalogue,
    zone: &'a LocalZone,
    numbers: BTreeMap<StepId, String>,
    /// What the main thing a step gives is called, for every step that gives
    /// something, in reading order.
    gives: Vec<(&'a StepId, String)>,
}

impl<'a> Writer<'a> {
    fn new(
        definition: &'a Definition,
        catalogue: &'a ActionCatalogue,
        zone: &'a LocalZone,
    ) -> Self {
        let mut writer = Self {
            definition,
            catalogue,
            zone,
            numbers: definition.numbers(),
            gives: Vec::new(),
        };
        writer.gives = definition
            .outline()
            .into_iter()
            .filter_map(|row| Some((row.step.id(), writer.gives(row.step, None)?)))
            .collect();
        writer
    }

    fn lane(
        &self,
        sequence: SequenceRef,
        steps: &'a [Step],
        found: &BTreeMap<&StepId, Vec<&Finding>>,
    ) -> Lane {
        let mut cards = Vec::with_capacity(steps.len());
        let mut at = 0;
        while let Some(step) = steps.get(at) {
            let slot = Slot::new(sequence.clone(), at);
            let next = steps.get(at + 1);
            let divides = match (step, next) {
                (Step::AskMeFirst(ask), Some(Step::If(looks))) if is_one_card(ask, next) => {
                    Some((looks, true))
                }
                (Step::If(looks), _) => Some((looks, false)),
                (Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_), _) => None,
            };
            let pair = divides.and_then(|(looks, paired)| paired.then(|| looks.id.clone()));
            let needs = std::iter::once(step.id())
                .chain(pair.as_ref())
                .filter_map(|id| found.get(id))
                .flatten()
                .map(|finding| self.needed(finding))
                .fold(Vec::new(), |mut needs, need| {
                    if !needs.contains(&need) {
                        needs.push(need);
                    }
                    needs
                });
            at += 1 + usize::from(pair.is_some());
            cards.push(Card {
                step: step.id().clone(),
                pair,
                kind: CardKind::of(step),
                app: self.app(step),
                title: self.title(step),
                line: within(self.line(step), MAX_LINE_CHARS),
                looks_at: within(self.looks_at(step), MAX_LINE_CHARS),
                needs,
                slot,
                fork: divides.map(|(looks, _)| Fork {
                    of: looks.id.clone(),
                    yes: self.lane(
                        SequenceRef::Then {
                            of: looks.id.clone(),
                        },
                        &looks.then,
                        found,
                    ),
                    no: self.lane(
                        SequenceRef::Otherwise {
                            of: looks.id.clone(),
                        },
                        &looks.otherwise,
                        found,
                    ),
                }),
            });
        }
        let end = (!ends_for_good(steps)).then(|| Slot::new(sequence.clone(), steps.len()));
        Lane {
            sequence,
            cards,
            end,
        }
    }

    fn app(&self, step: &Step) -> Option<CardApp> {
        let Step::Do(step) = step else {
            return None;
        };
        let (service, _) = connected_tool(&step.action)?;
        Some(CardApp {
            service: service.to_owned(),
            name: self.app_of(&step.action).map(str::to_owned),
        })
    }

    fn app_of(&self, action: &ActionName) -> Option<&str> {
        let spec = self.catalogue.get(action)?;
        connected_words(spec).map(|(app, _)| app)
    }

    fn title(&self, step: &Step) -> String {
        if let Some(own) = self.definition.editor.labels.get(step.id())
            && !own.trim().is_empty()
        {
            return shortened(on_one_line(own.trim()).trim(), MAX_TITLE_CHARS);
        }
        self.own_title(step)
    }

    /// What the step is called when its person gave it no name.
    fn own_title(&self, step: &Step) -> String {
        match step {
            Step::Do(step) => match CardKind::of_action(&step.action) {
                CardKind::App => {
                    let spec = self.catalogue.get(&step.action);
                    match spec.and_then(connected_words) {
                        // "Find pages in Team notes"
                        Some((app, does)) => format!("{does} in {app}"),
                        None => unknown_words(&step.action).map_or_else(
                            || CardKind::App.title().to_owned(),
                            |does| does.trim_matches('"').to_owned(),
                        ),
                    }
                }
                kind @ (CardKind::Say
                | CardKind::Ask
                | CardKind::Note
                | CardKind::Notify
                | CardKind::AskAi
                | CardKind::AiDecides
                | CardKind::ReadFile
                | CardKind::LookInFolder
                | CardKind::CopyFile
                | CardKind::MoveFile
                | CardKind::MakeFolder
                | CardKind::Path
                | CardKind::Wait
                | CardKind::Stop
                | CardKind::Unknown) => kind.title().to_owned(),
            },
            Step::AskMeFirst(step) => match step.who.as_slice() {
                [Who::Person { name }] if !name.trim().is_empty() => {
                    format!("Ask {}", shortened(on_one_line(name.trim()).trim(), 40))
                }
                _ => CardKind::Ask.title().to_owned(),
            },
            Step::Wait(step) => match step.wait {
                WaitFor::Duration { ms } => format!("Wait {}", span_words(ms)),
                WaitFor::Until { at, .. } => self.until(at),
            },
            Step::If(_) => CardKind::Path.title().to_owned(),
            Step::Stop(_) => CardKind::Stop.title().to_owned(),
        }
    }

    fn until(&self, at: Timestamp) -> String {
        format!("Wait until {}", moment_words(at, self.zone))
    }

    // -----------------------------------------------------------------------
    // The line under the name
    // -----------------------------------------------------------------------

    fn line(&self, step: &Step) -> Vec<Piece> {
        match step {
            Step::Do(step) => self.does(step),
            Step::AskMeFirst(step) => self.said(&step.question),
            Step::If(step) => self.divides(step),
            Step::Wait(_) => Vec::new(),
            Step::Stop(step) => self.said(&step.message),
        }
    }

    fn does(&self, step: &DoStep) -> Vec<Piece> {
        let input = |name: &str| step.inputs.get(name);
        let place = |name: &str| match input(name) {
            Some(Input::Value(Value::Text(location))) if !location.trim().is_empty() => {
                vec![words(&on_one_line(folder_name(location)))]
            }
            given => self.given(given),
        };
        let between = |first: Vec<Piece>, middle: &str, last: Vec<Piece>| match (
            first.is_empty(),
            last.is_empty(),
        ) {
            (false, false) => join([first, vec![words(middle)], last]),
            (true, false) => last,
            (_, true) => first,
        };
        match CardKind::of_action(&step.action) {
            CardKind::Say => quoted(self.given(input("text"))),
            CardKind::Notify => {
                let text = self.given(input("text"));
                quoted(if text.is_empty() {
                    self.given(input("title"))
                } else {
                    text
                })
            }
            CardKind::Note => self.given(input("title").or_else(|| input("note"))),
            CardKind::AskAi | CardKind::AiDecides => {
                let asked = self.given(input("question"));
                if asked.is_empty() {
                    self.given(input("text"))
                } else {
                    asked
                }
            }
            CardKind::ReadFile => between(self.given(input("file")), " in ", place("folder")),
            CardKind::LookInFolder => {
                let folder = place("folder");
                let ending = self.given(input("ending"));
                if folder.is_empty() || ending.is_empty() {
                    folder
                } else {
                    join([folder, vec![words(", only ")], ending])
                }
            }
            CardKind::CopyFile | CardKind::MoveFile => {
                let into = ["into", "back_into", "folder"]
                    .into_iter()
                    .map(place)
                    .find(|into| !into.is_empty())
                    .unwrap_or_default();
                between(self.given(input("file")), " to ", into)
            }
            CardKind::MakeFolder => between(self.given(input("name")), " in ", place("folder")),
            CardKind::App => self.does_in_an_app(step),
            CardKind::Ask
            | CardKind::Path
            | CardKind::Wait
            | CardKind::Stop
            | CardKind::Unknown => Vec::new(),
        }
    }

    /// What the AI is given to read, where the line under the name says what it is asked.
    fn looks_at(&self, step: &Step) -> Vec<Piece> {
        let Step::Do(step) = step else {
            return Vec::new();
        };
        let given = |name: &str| self.given(step.inputs.get(name));
        match CardKind::of_action(&step.action) {
            CardKind::AskAi | CardKind::AiDecides => {
                if given("question").is_empty() {
                    Vec::new()
                } else {
                    given("text")
                }
            }
            CardKind::Say
            | CardKind::Ask
            | CardKind::Path
            | CardKind::Wait
            | CardKind::Stop
            | CardKind::Notify
            | CardKind::Note
            | CardKind::ReadFile
            | CardKind::LookInFolder
            | CardKind::CopyFile
            | CardKind::MoveFile
            | CardKind::MakeFolder
            | CardKind::App
            | CardKind::Unknown => Vec::new(),
        }
    }

    /// What an app is given: the value by itself when there is one, and each
    /// with its name when there are several.
    fn does_in_an_app(&self, step: &DoStep) -> Vec<Piece> {
        const MOST: usize = 2;
        let spec = self.catalogue.get(&step.action);
        let mut given: Vec<(bool, String, Vec<Piece>)> = step
            .inputs
            .iter()
            .filter_map(|(name, input)| {
                let about = spec.and_then(|spec| spec.inputs.get(name));
                let value = self.given(Some(input));
                if value.is_empty() {
                    return None;
                }
                let label = about.map_or_else(String::new, |about| about.label.clone());
                Some((!about.is_some_and(|about| about.required), label, value))
            })
            // How many at most, and which account: nobody looks for that here.
            .filter(|(optional, label, _)| !optional || label != "How many at most")
            .collect();
        given.sort_by_key(|(optional, ..)| *optional);
        if let [(_, _, only)] = given.as_mut_slice() {
            return std::mem::take(only);
        }
        let mut line = Vec::new();
        for (at, (_, label, value)) in given.into_iter().take(MOST).enumerate() {
            if at > 0 {
                line.push(words(", "));
            }
            if !label.is_empty() {
                line.push(words(&format!("{}: ", on_one_line(&label))));
            }
            line.extend(value);
        }
        line
    }

    fn divides(&self, step: &IfStep) -> Vec<Piece> {
        let looks_at = self.chip(&step.left);
        let shows_yes = |value: &Input| match value {
            Input::Value(Value::YesNo(yes)) => Some(*yes),
            Input::Value(Value::Text(_) | Value::Number(_) | Value::List(_) | Value::Record(_))
            | Input::From(_)
            | Input::Template(_)
            | Input::Blank { .. } => None,
        };
        let against = |input: &Input| match input {
            Input::Value(value) => vec![words(&said_value(value))],
            Input::From(_) | Input::Template(_) => self.given(Some(input)),
            Input::Blank { .. } => vec![words("…")],
        };
        let mut line = vec![words("If "), looks_at];
        match &step.test {
            Comparison::Equals { value } => match shows_yes(value) {
                Some(true) => line.push(words(" is yes")),
                Some(false) => line.push(words(" is no")),
                None => {
                    line.push(words(" is "));
                    line.extend(against(value));
                }
            },
            Comparison::Contains { value } => {
                line.push(words(" has "));
                line.extend(against(value));
                line.push(words(" in it"));
            }
            Comparison::IsMoreThan { value } => {
                line.push(words(" is more than "));
                line.extend(against(value));
            }
            Comparison::IsEmpty => line.push(words(" is empty")),
            Comparison::IsOneOf { values } => {
                let values: Vec<String> = values.iter().map(said_value).collect();
                line.push(words(&format!(
                    " is {}",
                    super::summary::any_of_words(&values)
                )));
            }
        }
        line
    }

    /// Text a person reads as it stands: a question, or how it ends.
    fn said(&self, template: &Template) -> Vec<Piece> {
        quoted(self.text(template))
    }

    fn text(&self, template: &Template) -> Vec<Piece> {
        template
            .0
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) if text.is_empty() => None,
                Part::Text(text) => Some(words(&flat(text))),
                Part::From(reference) => Some(self.chip(reference)),
            })
            .collect()
    }

    /// What an input is given, or nothing when nobody gave it anything yet.
    fn given(&self, input: Option<&Input>) -> Vec<Piece> {
        match input {
            Some(Input::Value(Value::Text(text))) if text.trim().is_empty() => Vec::new(),
            Some(Input::Value(Value::Text(text))) => vec![words(&flat(text.trim()))],
            Some(Input::Value(value)) => vec![words(&said_value(value))],
            Some(Input::From(reference)) => vec![self.chip(reference)],
            Some(Input::Template(template)) => self.text(template),
            Some(Input::Blank { .. }) | None => Vec::new(),
        }
    }

    // -----------------------------------------------------------------------
    // Chips
    // -----------------------------------------------------------------------

    fn chip(&self, reference: &Reference) -> Piece {
        let step = self.definition.find(&reference.step);
        Piece::Chip {
            words: self.chip_words(reference),
            hue: step.map_or(Hue::Flow, |step| CardKind::of(step).hue()),
        }
    }

    /// What a chip for `reference` says: "your answer", "the AI's answer",
    /// "what Notion gave". Where two steps give the same, it says which.
    fn chip_words(&self, reference: &Reference) -> String {
        let Some(step) = self.definition.find(&reference.step) else {
            return "something that was removed".to_owned();
        };
        let field = reference.field.as_slice();
        let Some(called) = self.gives(step, Some(field)) else {
            return Called::of(MadeBy::step(Some(step)), field).alone();
        };
        let alike = || {
            self.gives
                .iter()
                .filter(|(_, others)| *others == called)
                .map(|(id, _)| *id)
        };
        if alike().count() < 2 {
            return called;
        }
        let asked = match step {
            Step::AskMeFirst(ask) => plain(&ask.question),
            Step::Do(step) => match step.inputs.get("question") {
                Some(Input::Value(Value::Text(question))) => question.clone(),
                Some(Input::Template(template)) => plain(template),
                Some(Input::Value(_) | Input::From(_) | Input::Blank { .. }) | None => {
                    String::new()
                }
            },
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => String::new(),
        };
        let asked = flat(asked.trim());
        if !asked.is_empty() {
            return format!(
                "{called} to \u{201c}{}\u{201d}",
                shortened(&asked, MAX_TOLD_APART_CHARS)
            );
        }
        match alike().position(|id| id == step.id()) {
            None | Some(0) => called,
            Some(at) => format!("{called} ({})", at + 1),
        }
    }

    /// What `field` of what `step` gives is called on a board, or with no field
    /// the main thing it gives. `None` for a step that gives nothing, and for a
    /// part that has no shorter name here than everywhere else.
    fn gives(&self, step: &Step, field: Option<&[String]>) -> Option<String> {
        match step {
            Step::AskMeFirst(ask) => {
                let whose = match ask.who.as_slice() {
                    [Who::Me] | [] => "your answer".to_owned(),
                    [Who::Person { name }] if !name.trim().is_empty() => {
                        format!("the answer of {}", shortened(&flat(name.trim()), 40))
                    }
                    _ => "the answer".to_owned(),
                };
                match (field, &ask.answer) {
                    (Some([field]), _) if field == ANSWERED => Some(
                        if matches!(ask.who.as_slice(), [Who::Me] | []) {
                            "whether you answered"
                        } else {
                            "whether anybody answered"
                        }
                        .to_owned(),
                    ),
                    (Some([name]), AskKind::Form { fields }) if fields.len() > 1 => {
                        let label = &fields.iter().find(|field| field.name == *name)?.label;
                        Some(format!(
                            "{whose} to \u{201c}{}\u{201d}",
                            shortened(&flat(label.trim()), MAX_TOLD_APART_CHARS)
                        ))
                    }
                    _ => Some(whose),
                }
            }
            Step::Do(step) => {
                if connected_tool(&step.action).is_some() {
                    return Some(match self.app_of(&step.action) {
                        Some(app) => format!("what {app} gave"),
                        None => "what the app gave".to_owned(),
                    });
                }
                let action = BuiltinAction::named(&step.action)?;
                let main = action.main_output()?;
                if let Some(field) = field
                    && !matches!(field, [] | [_] if field.first().is_none_or(|name| name == main))
                {
                    return None;
                }
                Some(match action {
                    BuiltinAction::AiYesNo => "the AI's yes or no".to_owned(),
                    BuiltinAction::AiAnswer
                    | BuiltinAction::NotifyShow
                    | BuiltinAction::ChatSay
                    | BuiltinAction::NoteSave
                    | BuiltinAction::NoteRemove
                    | BuiltinAction::FilesList
                    | BuiltinAction::FilesReadText
                    | BuiltinAction::FilesCopy
                    | BuiltinAction::FilesRemoveCopy
                    | BuiltinAction::FilesMove
                    | BuiltinAction::FilesMoveBack
                    | BuiltinAction::FilesMakeFolder => action.output_label(main)?.words(),
                })
            }
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        }
    }

    // -----------------------------------------------------------------------
    // What is still needed
    // -----------------------------------------------------------------------

    /// What the checker found, as it stands on the card of the step it is about.
    fn needed(&self, finding: &Finding) -> String {
        match finding.kind {
            FindingKind::Blank => self
                .asked_for(finding)
                .unwrap_or_else(|| "Something is still to be filled in here.".to_owned()),
            FindingKind::NeedsAskFirst => {
                "This cannot be undone, so Sovra has to ask for your go-ahead right before it."
                    .to_owned()
            }
            FindingKind::CarriesOut => {
                "This sends something out, so Sovra has to ask for your go-ahead right before it."
                    .to_owned()
            }
            FindingKind::Format
            | FindingKind::Names
            | FindingKind::Limits
            | FindingKind::StartTime
            | FindingKind::NoSteps
            | FindingKind::TooManySteps
            | FindingKind::TooDeep
            | FindingKind::StepName
            | FindingKind::UnknownAction
            | FindingKind::UndoOnlyAction
            | FindingKind::UndeclaredClass
            | FindingKind::Connection
            | FindingKind::Input
            | FindingKind::PlaceFromEarlierStep
            | FindingKind::ReadAsInstruction
            | FindingKind::Reference
            | FindingKind::Comparison
            | FindingKind::Question
            | FindingKind::Waiting
            | FindingKind::SecretLooking
            | FindingKind::HiddenCharacters
            | FindingKind::LineBreak
            | FindingKind::UsesOwnApproval
            | FindingKind::NotAllowed
            | FindingKind::AfterFinal
            | FindingKind::NeverRuns
            | FindingKind::EmptyIf => self.by_name(finding),
        }
    }

    /// The question a blank asks.
    fn asked_for(&self, finding: &Finding) -> Option<String> {
        let Step::Do(step) = self.definition.find(finding.step.as_ref()?)? else {
            return None;
        };
        let given = match &finding.input {
            Some(input) => step.inputs.get(input),
            None => step
                .inputs
                .values()
                .find(|input| matches!(input, Input::Blank { .. })),
        }?;
        let Input::Blank { ask } = given else {
            return None;
        };
        let ask = flat(ask.trim());
        (!ask.is_empty()).then(|| capitalised(&ask))
    }

    /// The checker's sentence with every step by its name in place of its
    /// number: no card has a number on it.
    fn by_name(&self, finding: &Finding) -> String {
        let own = finding.step.as_ref().and_then(|id| self.numbers.get(id));
        let mut said = String::with_capacity(finding.message.len());
        let mut rest = finding.message.as_str();
        while let Some(at) = rest.to_ascii_lowercase().find("step ") {
            let (before, from) = rest.split_at(at);
            let after = from.get("step ".len()..).unwrap_or_default();
            let digits = after
                .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
                .unwrap_or(after.len());
            let number = after.get(..digits).unwrap_or_default();
            let bare = number.trim_end_matches('.');
            said.push_str(before);
            let named = self
                .numbers
                .iter()
                .find(|(_, theirs)| !bare.is_empty() && theirs.as_str() == bare)
                .and_then(|(id, theirs)| Some((theirs, self.definition.find(id)?)));
            if let Some((theirs, step)) = named {
                if Some(theirs) == own {
                    said.push_str(if from.starts_with('S') {
                        "This step"
                    } else {
                        "this step"
                    });
                } else {
                    // Writing into a string cannot fail.
                    let _ = write!(said, "\u{201c}{}\u{201d}", self.title(step));
                }
                rest = after.get(bare.len()..).unwrap_or_default();
            } else {
                said.push_str(from.get(.."step ".len()).unwrap_or_default());
                rest = after;
            }
        }
        said.push_str(rest);
        said
    }
}

fn words(text: &str) -> Piece {
    Piece::Words(text.to_owned())
}

/// Somebody's text on one line, without the marks a sentence puts where a line
/// ended: a card shows the beginning of it, and the field has all of it.
fn flat(text: &str) -> String {
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .filter(|line| !line.is_empty())
        .collect();
    on_one_line(&lines.join(" "))
}

/// The words of a template alone.
fn plain(template: &Template) -> String {
    template
        .0
        .iter()
        .map(|part| match part {
            Part::Text(text) => text.as_str(),
            Part::From(_) => "…",
        })
        .collect()
}

fn said_value(value: &Value) -> String {
    match value {
        Value::Text(text) => format!("\u{201c}{}\u{201d}", flat(text.trim())),
        Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_) => {
            value_words(value)
        }
    }
}

/// In quotes, unless a chip is all there is or nothing is.
fn quoted(mut pieces: Vec<Piece>) -> Vec<Piece> {
    if !pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Words(text) if !text.trim().is_empty()))
    {
        return pieces;
    }
    pieces.insert(0, words("\u{201c}"));
    pieces.push(words("\u{201d}"));
    join([pieces])
}

/// Pieces one after the other, with words that touch made one piece.
fn join<const N: usize>(lines: [Vec<Piece>; N]) -> Vec<Piece> {
    let mut line: Vec<Piece> = Vec::new();
    for piece in lines.into_iter().flatten() {
        match (line.last_mut(), piece) {
            (Some(Piece::Words(before)), Piece::Words(more)) => before.push_str(&more),
            (_, piece) => line.push(piece),
        }
    }
    line
}

/// `line` with its words cut so that it is at most `most` letters long.
fn within(line: Vec<Piece>, most: usize) -> Vec<Piece> {
    let mut left = most;
    let mut kept = Vec::with_capacity(line.len());
    for piece in join([line]) {
        if left == 0 {
            break;
        }
        match piece {
            Piece::Words(text) => {
                let long = text.chars().count();
                if long <= left {
                    left -= long;
                    kept.push(Piece::Words(text));
                } else {
                    kept.push(Piece::Words(shortened(&text, left)));
                    left = 0;
                }
            }
            Piece::Chip { words, hue } => {
                left = left.saturating_sub(words.chars().count());
                kept.push(Piece::Chip { words, hue });
            }
        }
    }
    kept
}

// ---------------------------------------------------------------------------
// Finding the way on a board
// ---------------------------------------------------------------------------

impl Lane {
    fn walk<'a>(&'a self, found: &mut impl FnMut(&'a Self, &'a Card)) {
        for card in &self.cards {
            found(self, card);
            if let Some(fork) = &card.fork {
                fork.yes.walk(found);
                fork.no.walk(found);
            }
        }
    }

    fn find<'a>(&'a self, step: &StepId) -> Option<(&'a Self, usize)> {
        for (at, card) in self.cards.iter().enumerate() {
            if card.step == *step || card.pair.as_ref() == Some(step) {
                return Some((self, at));
            }
            if let Some(fork) = &card.fork
                && let Some(found) = fork.yes.find(step).or_else(|| fork.no.find(step))
            {
                return Some(found);
            }
        }
        None
    }

    fn lane<'a>(&'a self, sequence: &SequenceRef) -> Option<&'a Self> {
        if self.sequence == *sequence {
            return Some(self);
        }
        self.cards.iter().find_map(|card| {
            let fork = card.fork.as_ref()?;
            fork.yes.lane(sequence).or_else(|| fork.no.lane(sequence))
        })
    }

    /// The place after the card at `at`.
    fn after(&self, at: usize) -> Option<Slot> {
        self.cards
            .get(at + 1)
            .map(|next| next.slot.clone())
            .or_else(|| self.end.clone())
    }
}

impl Board {
    /// Every card in the order a person reads them: a card, its yes path, its
    /// no path, and what comes after.
    pub fn cards(&self) -> Vec<&Card> {
        let mut cards = Vec::new();
        self.top.walk(&mut |_, card| cards.push(card));
        cards
    }

    /// The card of `step`, also when it is the second of two steps on one card.
    pub fn card(&self, step: &StepId) -> Option<&Card> {
        let (lane, at) = self.top.find(step)?;
        lane.cards.get(at)
    }

    /// The place right after the card of `step`. For a card with two paths that
    /// is after both of them.
    pub fn after(&self, step: &StepId) -> Option<Slot> {
        let (lane, at) = self.top.find(step)?;
        lane.after(at)
    }

    /// Where the top list of steps ends, or the end of the yes path when the
    /// board ends in a fork: where a step goes that nobody gave a place.
    pub fn end(&self) -> Option<Slot> {
        fn end_of(lane: &Lane) -> Option<Slot> {
            match lane.cards.last().and_then(|card| card.fork.as_ref()) {
                Some(fork) => end_of(&fork.yes)
                    .or_else(|| end_of(&fork.no))
                    .or_else(|| lane.end.clone()),
                None => lane.end.clone(),
            }
        }
        end_of(&self.top)
    }

    /// Whether a step can be put at `slot`. A place between a question and the
    /// paths of its own card is none.
    pub fn has_place(&self, slot: &Slot) -> bool {
        self.top.lane(&slot.sequence).is_some_and(|lane| {
            lane.end.as_ref() == Some(slot) || lane.cards.iter().any(|card| card.slot == *slot)
        })
    }

    /// Every place a step can be put, in reading order.
    pub fn places(&self) -> Vec<Slot> {
        fn into(lane: &Lane, places: &mut Vec<Slot>) {
            for card in &lane.cards {
                places.push(card.slot.clone());
                if let Some(fork) = &card.fork {
                    into(&fork.yes, places);
                    into(&fork.no, places);
                }
            }
            places.extend(lane.end.clone());
        }
        let mut places = Vec::new();
        into(&self.top, &mut places);
        places
    }

    /// The card before `slot` in its own list.
    fn before(&self, slot: &Slot) -> Option<&Card> {
        let lane = self.top.lane(&slot.sequence)?;
        let mut cards = lane.cards.iter().rev();
        cards.find(|card| card.slot.index < slot.index)
    }

    /// Whether `slot` is where two paths came together again.
    pub fn follows_a_fork(&self, slot: &Slot) -> bool {
        self.before(slot).is_some_and(|card| card.fork.is_some())
    }

    /// Where `slot` is, in words that finish "Add a step": "at the start",
    /// "after Ask me", "at the start of the Yes path of Ask me".
    pub fn place_words(&self, slot: &Slot) -> String {
        let path = match &slot.sequence {
            SequenceRef::Top => None,
            SequenceRef::Then { of } => self.card(of).map(|card| (YES, card.title.as_str())),
            SequenceRef::Otherwise { of } => self.card(of).map(|card| (NO, card.title.as_str())),
        };
        match (self.before(slot), path) {
            (Some(card), _) if card.fork.is_some() => {
                format!("after both paths of {}", card.title)
            }
            (Some(card), None) => format!("after {}", card.title),
            (Some(card), Some((path, _))) => format!("after {}, on the {path} path", card.title),
            (None, None) => "at the start".to_owned(),
            (None, Some((path, of))) => format!("at the start of the {path} path of {of}"),
        }
    }

    /// The edits that put the card of `step` at `to`, with everything that
    /// belongs to it. No edits when it is there already, or when it would go
    /// into one of its own paths.
    pub fn moves(&self, step: &StepId, to: &Slot) -> Vec<Edit> {
        let Some((from, at)) = self.top.find(step) else {
            return Vec::new();
        };
        let Some(card) = from.cards.get(at) else {
            return Vec::new();
        };
        let stays = card.slot == *to || from.after(at).as_ref() == Some(to);
        if stays || !self.has_place(to) || card.holds(&to.sequence) {
            return Vec::new();
        }
        let first = Edit::MoveStep {
            step: card.step.clone(),
            to: to.clone(),
        };
        let Some(pair) = &card.pair else {
            return vec![first];
        };
        // Each edit names its place as the places are when it is made. A card
        // that went further down its own list left the place it had.
        let down = from.sequence == to.sequence && to.index > card.slot.index;
        vec![
            first,
            Edit::MoveStep {
                step: pair.clone(),
                to: Slot::new(to.sequence.clone(), to.index + usize::from(!down)),
            },
        ]
    }

    /// The next place up or down that the card of `step` can go to from where
    /// it is.
    pub fn next_place(&self, step: &StepId, up: bool) -> Option<Slot> {
        let card = self.card(step)?;
        let places = self.places();
        let here = places.iter().position(|slot| *slot == card.slot)?;
        let can = |slot: &&Slot| !self.moves(step, slot).is_empty();
        if up {
            places[..here].iter().rev().find(can)
        } else {
            places[here + 1..].iter().find(can)
        }
        .cloned()
    }

    /// The edits that take the card of `step` away, with its paths.
    pub fn removal(&self, step: &StepId) -> Vec<Edit> {
        let Some(card) = self.card(step) else {
            return Vec::new();
        };
        card.pair
            .iter()
            .chain([&card.step])
            .map(|step| Edit::RemoveStep { step: step.clone() })
            .collect()
    }

    /// The way a run went, by the steps it has. Nothing after a question that
    /// waits, and nothing that cannot be told yet, counts as gone.
    pub fn way_of(&self, steps: &[StepView]) -> RunPaths {
        let states: BTreeMap<&StepId, StepState> =
            steps.iter().map(|step| (&step.step, step.state)).collect();
        let mut paths = RunPaths::default();
        self.top.walk(&mut |_, card| {
            let Some(fork) = &card.fork else {
                return;
            };
            // Whether the run went into a path. `None` when it cannot be told.
            let went = |lane: &Lane| {
                let first = lane.cards.first()?;
                match states.get(&first.step)? {
                    StepState::Skipped => Some(false),
                    // A run that ended before it came here took neither.
                    StepState::NotYet | StepState::NotReached => None,
                    StepState::Waiting
                    | StepState::Running
                    | StepState::Done
                    | StepState::Failed
                    | StepState::NeedsYou
                    | StepState::PutBack
                    | StepState::CannotTell
                    | StepState::Refused
                    | StepState::SaidNo
                    | StepState::NobodyAnswered
                    | StepState::WouldDo => Some(true),
                }
            };
            // A path with no step in it is known by the other one.
            let (yes, no) = match (went(&fork.yes), went(&fork.no)) {
                (Some(taken), None) => (Some(taken), Some(!taken)),
                (None, Some(taken)) => (Some(!taken), Some(taken)),
                both => both,
            };
            for (lane, went) in [(&fork.yes, yes), (&fork.no, no)] {
                match went {
                    Some(true) => paths.taken.insert(lane.sequence.clone()),
                    Some(false) => paths.not_taken.insert(lane.sequence.clone()),
                    None => false,
                };
            }
        });
        paths.follow(&self.top, &states);
        paths
    }
}

/// The way a run went through a board ([`Board::way_of`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunPaths {
    /// The paths it went into.
    pub taken: BTreeSet<SequenceRef>,
    /// The paths it left out.
    pub not_taken: BTreeSet<SequenceRef>,
    /// The lists of steps it came to the end of.
    pub to_the_end: BTreeSet<SequenceRef>,
}

impl RunPaths {
    /// Notes `lane` and every path under it that the run came to the end of,
    /// and says whether it did for `lane`.
    fn follow(&mut self, lane: &Lane, states: &BTreeMap<&StepId, StepState>) -> bool {
        // Paths further up are noted too, not only those of the last card.
        let mut met = true;
        for card in &lane.cards {
            met = match &card.fork {
                Some(fork) => {
                    let yes = self.follow(&fork.yes, states);
                    let no = self.follow(&fork.no, states);
                    // Two empty paths: they come together with nothing done.
                    yes || no || (fork.yes.cards.is_empty() && fork.no.cards.is_empty())
                }
                None => true,
            } && states.get(&card.step) == Some(&StepState::Done);
        }
        let came = match lane.sequence {
            SequenceRef::Top => !lane.cards.is_empty(),
            SequenceRef::Then { .. } | SequenceRef::Otherwise { .. } => {
                self.taken.contains(&lane.sequence)
            }
        };
        let through = came && met;
        if through {
            self.to_the_end.insert(lane.sequence.clone());
        }
        through
    }
}

impl Card {
    /// How many cards are on the paths under this one.
    pub fn cards_inside(&self) -> usize {
        let mut count = 0;
        if let Some(fork) = &self.fork {
            fork.yes.walk(&mut |_, _| count += 1);
            fork.no.walk(&mut |_, _| count += 1);
        }
        count
    }

    /// Whether `sequence` is one of the paths under this card.
    fn holds(&self, sequence: &SequenceRef) -> bool {
        self.fork.as_ref().is_some_and(|fork| {
            fork.yes.lane(sequence).is_some() || fork.no.lane(sequence).is_some()
        })
    }
}

#[cfg(test)]
mod tests;
