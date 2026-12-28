//! What a step does, in the words a person reads before they say yes to it.
//!
//! Each finishes a sentence such as "The first time it runs, this will:", so it
//! begins with what is done and names no step by a number: the picture has
//! none. `move "a.pdf" from "Downloads" into "Invoices"`.
//!
//! - **One thing is one sentence.** What an app is given stands in the sentence
//!   about the app, and a step reads the same whatever is new about it, so two
//!   steps that do the same thing in the same place are said once.
//! - **What has to be judged is there.** A place is never cut. A text or a list
//!   that is very long is cut, and how much more there is stands there as a
//!   number. What was agreed to is cut first: of a long text that changed, the
//!   part around the change is said, and of a long list the things that were not
//!   in it before. "As before" is only said of words that left Sovra before, since
//!   those are the ones a person was shown. When something else had to be left out,
//!   [`Says::has_cut`] tells.
//! - **Words of the workflow stand in quotes**, as everywhere.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use super::questions::{Questions, is_of_box};
use super::reach::Reach;
use crate::workflows::builtin::BuiltinAction;
use crate::workflows::connected::{LOOKING_FOR, app_with_address, connected_words};
use crate::workflows::definition::{
    ANSWERED, AskKind, AskStep, Comparison, Definition, DoStep, FieldKind, FormField, IfStep,
    Input, Part, Reference, Step, StepId, Template, Value, WaitFor, WaitStep, Who,
};
use crate::workflows::effects::{
    ActionCatalogue, ActionSpec, EffectClass, InputSpec, Phrase, PlaceKind,
};
use crate::workflows::shown::{in_quotes, inside_quotes, on_one_line};
use crate::workflows::summary::{
    Called, MadeBy, Said, action_words, all_of_words, any_of_words, capitalised, is_one_answer,
    not_known, people_words, span_words, value_in, value_words, which_words,
};

/// The most letters of a text that are said. It is no place: those are said
/// whole.
const MOST_LETTERS: usize = 400;
/// The most things of a list that are said one by one.
const MOST_THINGS: usize = 10;
/// How many letters that were there before are said before the first new one of a
/// long text, so that a person sees where it stands.
const LETTERS_BEFORE: usize = 40;
/// Where a place comes from that no person wrote down. The checker refuses it.
pub(super) const PLACE_NOT_WRITTEN: &str = "a place taken from an earlier step";
const PLACE_NOT_CHOSEN: &str = "a place still to be chosen";

/// How a folder is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Folders {
    /// Where it is, in full: nothing beside the sentence says it.
    InFull,
    /// By its last name: where it is stands beside the sentence, or it is the
    /// folder it was before.
    ByLastName,
}

/// How an answer of the person's is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answers {
    /// "your answer".
    Short,
    /// With what it answers, where a person says yes to handing it over: the question,
    /// and its choices or the words beside its box. The workflow wrote all of those.
    Full,
    /// The same, to stand in brackets.
    Bracketed,
}

/// Puts the steps of one workflow into words.
pub(super) struct Says<'a> {
    definition: &'a Definition,
    catalogue: &'a ActionCatalogue,
    steps: BTreeMap<&'a StepId, &'a Step>,
    reach: Reach,
    /// The steps that can do something for good, and could not before.
    for_good: BTreeSet<&'a StepId>,
    /// The same steps as they were, where the workflow was another one before.
    was: BTreeMap<&'a StepId, &'a DoStep>,
    /// The questions, beside the same ones as they were then.
    questions: Option<Questions<'a>>,
    /// What left Sovra then, and so was said.
    went: Option<Reach>,
    /// Something new was left out of the sentences since this was last asked.
    cut: Cell<bool>,
}

impl<'a> Says<'a> {
    pub(super) fn new(definition: &'a Definition, catalogue: &'a ActionCatalogue) -> Self {
        let mut steps = BTreeMap::new();
        for row in definition.outline() {
            steps.entry(row.step.id()).or_insert(row.step);
        }
        Self {
            definition,
            catalogue,
            steps,
            reach: Reach::of(definition),
            for_good: BTreeSet::new(),
            was: BTreeMap::new(),
            questions: None,
            went: None,
            cut: Cell::new(false),
        }
    }

    /// The same, where the workflow was `before` until now.
    pub(super) fn since(mut self, before: &'a Definition) -> Self {
        self.questions = Some(Questions::new(before, self.definition, &|_, _| false));
        self.went = Some(Reach::of(before));
        for (id, step) in &self.steps {
            if let Step::Do(step) = step
                && let Some(Step::Do(old)) = before.find(id)
            {
                if self.strictest(step) == EffectClass::Final
                    && self.strictest(old) != EffectClass::Final
                {
                    self.for_good.insert(*id);
                }
                if old.action == step.action {
                    self.was.insert(*id, old);
                }
            }
        }
        self
    }

    /// Whether a sentence said since this was last asked had to leave out
    /// something that was not there before.
    pub(super) fn has_cut(&self) -> bool {
        self.cut.replace(false)
    }

    fn strictest(&self, step: &DoStep) -> EffectClass {
        self.catalogue
            .facts(&step.action)
            .strictest_class(&step.inputs)
    }

    /// The sentence of `step`: what it does, and that it cannot be undone when
    /// that is what is new about it.
    pub(super) fn step(&self, step: &DoStep, folders: Folders) -> String {
        let mut words = self.does(step, folders);
        if self.for_good.contains(&step.id) {
            words.push_str(", and that cannot be undone");
        }
        sentence(&words)
    }

    /// What `step` does, as it goes on after "it will".
    pub(super) fn does(&self, step: &DoStep, folders: Folders) -> String {
        let spec = self
            .catalogue
            .get(&step.action)
            .filter(|spec| spec.declared_class.is_some());
        let mut words = match spec {
            None => self.does_nobody_knows_what(step),
            Some(spec) => match (connected_words(spec), BuiltinAction::named(&step.action)) {
                (Some((app, does)), _) => self.does_in_an_app(step, spec, app, does),
                (None, Some(BuiltinAction::AiAnswer | BuiltinAction::AiYesNo)) => {
                    self.asks_the_ai(step, spec, folders)
                }
                // Which chat that is depends on where it is run from.
                (None, Some(BuiltinAction::ChatSay)) => {
                    let text = self.handed(step, "text").unwrap_or_else(|| "…".to_owned());
                    format!("say {text} in a chat")
                }
                (
                    None,
                    Some(
                        BuiltinAction::NotifyShow
                        | BuiltinAction::NoteSave
                        | BuiltinAction::NoteRemove
                        | BuiltinAction::FilesList
                        | BuiltinAction::FilesReadText
                        | BuiltinAction::FilesCopy
                        | BuiltinAction::FilesRemoveCopy
                        | BuiltinAction::FilesMove
                        | BuiltinAction::FilesMoveBack
                        | BuiltinAction::FilesMakeFolder,
                    )
                    | None,
                ) => {
                    let apart = after_a_name_or_text(&spec.sentence);
                    action_words(&spec.sentence, |name| {
                        self.given(step, spec, name, folders, apart.contains(name))
                    })
                }
            },
        };
        // What the step names, and what its action works through.
        let through: BTreeSet<_> = step
            .connection
            .into_iter()
            .chain(spec.and_then(|spec| spec.connection))
            .collect();
        if let Some(spec) = spec
            && let Some(to) = spec.sends_to.as_deref()
            && !names_where_it_sends(spec)
            && through.is_empty()
        {
            words.push_str(", sending it to ");
            words.push_str(to);
        }
        for kind in through {
            words.push_str(" through ");
            words.push_str(kind.words());
        }
        words
    }

    /// Several steps: `move "a.pdf" into "Paid" and send "Hello" to "Family"`.
    pub(super) fn all_do(&self, steps: &[StepId]) -> String {
        let mut each: Vec<String> = Vec::new();
        for step in steps {
            if let Some(Step::Do(step)) = self.steps.get(step) {
                let does = self.does(step, Folders::ByLastName);
                if !each.contains(&does) {
                    each.push(does);
                }
            }
        }
        all_of_words(&self.counted(each, "more things"))
    }

    /// The same after "before": `it moves "a.pdf" into "Paid"`. `None` when no
    /// step does anything.
    pub(super) fn it_does(&self, steps: &[StepId]) -> Option<String> {
        let mut each: Vec<String> = Vec::new();
        for step in steps {
            if let Some(Step::Do(step)) = self.steps.get(step) {
                let does = self.does(step, Folders::ByLastName);
                let (verb, rest) = does.split_at(does.find(' ').unwrap_or(does.len()));
                let does = format!("{}{rest}", third_person(verb));
                if !each.contains(&does) {
                    each.push(does);
                }
            }
        }
        (!each.is_empty()).then(|| {
            let each = self.counted(each, "more things");
            format!("it {}", all_of_words(&each))
        })
    }

    /// Who a question goes to and what it asks: `you "Is this paid?"`.
    pub(super) fn asks(&self, ask: &AskStep) -> String {
        let (who, question) = (people_words(&ask.who), self.question(ask));
        if who.is_empty() {
            question
        } else {
            format!("{who} {question}")
        }
    }

    /// The same with what it takes for an answer, where the other question is `other`:
    /// `you "Which one?" ("rent" or "tax")`. `whom` says who it goes to as well. Both
    /// stand in one sentence, so of a long one the part is said that is not in the other.
    pub(super) fn asks_instead_of(&self, ask: &AskStep, other: &AskStep, whom: bool) -> String {
        let question = self.question_beside(ask, Some(other));
        let who = people_words(&ask.who);
        let asks = if whom && !who.is_empty() {
            format!("{who} {question}")
        } else {
            question
        };
        let takes = match (&ask.answer, &other.answer) {
            (AskKind::Approval, AskKind::Approval) => None,
            (AskKind::Approval, AskKind::Choice { .. } | AskKind::Form { .. }) => {
                Some("yes or no".to_owned())
            }
            (AskKind::Choice { options }, _) => Some(self.choices(options, Some(other))),
            (AskKind::Form { fields }, AskKind::Form { fields: others })
                if is_one_answer(fields) && is_one_answer(others) =>
            {
                let one = fields.first().filter(|one| takes_else_in(others, one));
                one.map(|one| takes_words(one.kind).to_owned())
            }
            (AskKind::Form { fields }, answer) => {
                let others = match answer {
                    AskKind::Form { fields } => fields.as_slice(),
                    AskKind::Approval | AskKind::Choice { .. } => &[],
                };
                Some(boxes(fields, |field| {
                    let words = self.words_beside(field, Some(other));
                    if takes_else_in(others, field) {
                        format!("{words} for {}", takes_words(field.kind))
                    } else {
                        words
                    }
                }))
            }
        };
        match takes {
            Some(takes) => format!("{asks} ({takes})"),
            None => asks,
        }
    }

    /// `"Is this paid?"`, with what is new in it said first.
    pub(super) fn question(&self, ask: &AskStep) -> String {
        self.question_beside(ask, self.said_before(ask, None))
    }

    fn question_beside(&self, ask: &AskStep, other: Option<&AskStep>) -> String {
        let before = other.map(|other| pieces(&other.question.0));
        match ask.question.0.as_slice() {
            [Part::From(reference)] => self.result(reference, Answers::Short),
            asks => self.a_text(&pieces(asks), before.as_deref(), Answers::Short),
        }
    }

    /// The question as it was, where the person was shown it when they said yes to handing
    /// its answer over. `of_box` is the box whose words are wanted, when it is about one:
    /// a sentence says no other box than the one whose answer it hands over.
    fn said_before(&self, ask: &AskStep, of_box: Option<&str>) -> Option<&'a AskStep> {
        let old = self.questions.as_ref()?.before(&ask.id)?;
        let handed = self.went.iter().flat_map(|went| went.handed(&ask.id));
        handed
            .filter(|from| from.field != [ANSWERED])
            .any(|from| of_box.is_none_or(|name| is_of_box(from, name)))
            .then_some(old)
    }

    /// `"rent" or "tax"`, said beside those of `other`.
    fn choices(&self, options: &[String], other: Option<&AskStep>) -> String {
        let old = match other.map(|other| &other.answer) {
            Some(AskKind::Choice { options }) => options.as_slice(),
            Some(AskKind::Approval | AskKind::Form { .. }) | None => &[],
        };
        // The same choice, or the one whose place it took.
        let each = options.iter().enumerate().map(|(at, option)| {
            let as_before = old.iter().find(|old| *old == option);
            self.words(option, as_before.or_else(|| old.get(at)))
        });
        any_of_words(&each.collect::<Vec<_>>())
    }

    /// What stands beside the box `field`: `"Topic"`. Said beside the same one of `other`.
    fn words_beside(&self, field: &FormField, other: Option<&AskStep>) -> String {
        let old = match other.map(|other| &other.answer) {
            Some(AskKind::Form { fields }) => fields.iter().find(|old| old.name == field.name),
            Some(AskKind::Approval | AskKind::Choice { .. }) | None => None,
        };
        self.words(&field.label, old.map(|old| &old.label))
    }

    /// Words of the workflow, which were `before` until now.
    fn words(&self, words: &str, before: Option<&String>) -> String {
        let words = Value::text(words);
        self.value(&words, before.map(Value::text).as_ref())
    }

    /// What the person answered in `field` of the question `ask`, with what they were
    /// shown. `None` for whether it was answered at all, and for a box it does not have.
    fn answer(&self, ask: &AskStep, field: &[String], how: Answers) -> Option<String> {
        if field == [ANSWERED] {
            return None;
        }
        let beside =
            |field: &FormField| self.words_beside(field, self.said_before(ask, Some(&field.name)));
        let (answers, shown) = match (&ask.answer, field) {
            (AskKind::Approval, _) => ("answer", None),
            (AskKind::Choice { options }, _) => (
                "answer",
                Some(self.choices(options, self.said_before(ask, None))),
            ),
            (AskKind::Form { fields }, []) => ("answers", Some(boxes(fields, beside))),
            (AskKind::Form { fields }, [name, ..]) => {
                let field = fields.iter().find(|field| field.name == *name)?;
                let shown = (!is_one_answer(fields)).then(|| {
                    // Two with the same words are told apart by where they stand.
                    let alike = fields.iter().filter(|one| one.label == field.label);
                    let at = alike.clone().position(|one| one.name == *name);
                    match at.filter(|_| alike.count() > 1) {
                        Some(at) => format!("the {} box {}", which_words(at), beside(field)),
                        None => format!("the box {}", beside(field)),
                    }
                });
                ("answer", shown)
            }
        };
        let whose = if ask.who == [Who::Me] { "your" } else { "the" };
        let said = format!("{whose} {answers} to {}", self.question(ask));
        Some(match (shown, how) {
            (None, _) | (Some(_), Answers::Short) => said,
            (Some(shown), Answers::Full) => format!("{said} ({shown})"),
            (Some(shown), Answers::Bracketed) => format!("{said}: {shown}"),
        })
    }

    /// `"Paid: [the text]"`, with what an earlier step gives in square brackets.
    fn text(&self, template: &Template, answers: Answers) -> String {
        if let [Part::From(reference)] = template.0.as_slice() {
            return self.result(reference, answers);
        }
        self.a_text(&pieces(&template.0), None, answers)
    }

    /// `text`, where the same input was `before` until now. A long one is said
    /// from where it is another one on.
    fn a_text(&self, text: &[Piece<'_>], before: Option<&[Piece<'_>]>, answers: Answers) -> String {
        let new = before.map_or(0..text.len(), |before| otherwise_than(before, text));
        let start = if text.len() <= MOST_LETTERS || new.is_empty() {
            0
        } else {
            // The first letters are not worth counting instead of saying.
            let start = new.start.saturating_sub(LETTERS_BEFORE);
            if start > LETTERS_BEFORE { start } else { 0 }
        };
        let is_letter = |piece: &&Piece<'_>| matches!(piece, Piece::Letter(_));
        let (mut said, mut words) = (String::new(), String::new());
        let mut room = MOST_LETTERS;
        let mut left_out = 0;
        let mut new_left_out = false;
        let mut later: Vec<String> = Vec::new();
        for (at, piece) in text.iter().enumerate().skip(start) {
            match piece {
                Piece::Letter(letter) => {
                    if room > 0 {
                        words.push(*letter);
                        room -= 1;
                    } else {
                        left_out += 1;
                        new_left_out |= new.contains(&at);
                    }
                }
                Piece::From(reference) => {
                    let result = self.result(reference, answers);
                    if left_out == 0 {
                        room = room.saturating_sub(result.chars().count());
                        said.push_str(&inside_quotes(&words));
                        words.clear();
                        said.push('[');
                        // A name in quotes inside it must not end these.
                        said.push_str(&inside_quotes(&result));
                        said.push(']');
                    } else if !later.contains(&result) {
                        later.push(result);
                    }
                }
            }
        }
        if left_out > 0 {
            left_out += words.chars().count() - words.trim_end().chars().count();
            words.truncate(words.trim_end().len());
        }
        said.push_str(&inside_quotes(&words));
        let mut told = Vec::new();
        let as_before = text.iter().take(start).filter(is_letter).count();
        if as_before > 0 {
            told.push(self.as_before(letters(as_before)));
        }
        told.push(format!("\"{said}\""));
        if left_out > 0 {
            told.push(if new_left_out {
                self.cut.set(true);
                more_letters(left_out)
            } else {
                self.as_before(more_letters(left_out))
            });
        }
        told.extend(later);
        all_of_words(&told)
    }

    /// What is left out of a text because it is no news: `12 letters as before`. Of the
    /// workflow as it was, which stands beside the one there is now, only how much.
    fn as_before(&self, letters: String) -> String {
        if self.questions.is_some() {
            format!("{letters} as before")
        } else {
            letters
        }
    }

    /// What an **If** looks at: `whether the total is more than 300`.
    pub(super) fn whether(&self, step: &IfStep, answers: Answers) -> String {
        let test = self.test(step, answers);
        if test.starts_with("whether ") {
            test
        } else {
            format!("whether {test}")
        }
    }

    fn test(&self, step: &IfStep, answers: Answers) -> String {
        let left = self.result(&step.left, answers);
        let plain = |value: &Input| self.plain(value, answers);
        let test = match &step.test {
            // "whether the folder was new" says a yes by itself.
            Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            } if left.starts_with("whether ") => return left,
            Comparison::Equals { value } => format!("is {}", plain(value)),
            Comparison::Contains { value } => format!("contains {}", plain(value)),
            Comparison::IsMoreThan { value } => format!("is more than {}", plain(value)),
            Comparison::IsEmpty => "is empty".to_owned(),
            Comparison::IsOneOf { values } => {
                let values = values.iter().map(|value| self.value(value, None));
                let values = self.counted(values.collect(), "more");
                format!("is {}", any_of_words(&values))
            }
        };
        format!("{left} {test}")
    }

    fn does_in_an_app(&self, step: &DoStep, spec: &ActionSpec, app: &str, does: &str) -> String {
        let place = app_with_address(spec).unwrap_or_else(|| app.to_owned());
        let mut gives: Vec<Phrase> = spec.sentence.iter().skip(2).cloned().collect();
        let looks = self.strictest(step) == EffectClass::Reads;
        let start = if !looks {
            format!("change things in {place} with {}", in_quotes(does))
        } else if let Some(looks_for) = self.looks_for(step, &mut gives) {
            format!("look for {looks_for} in {place}")
        } else {
            format!("use {} in {place}", in_quotes(does))
        };
        let gives = action_words(&gives, |name| {
            self.given(step, spec, name, Folders::InFull, true)
        });
        let apart = if gives.is_empty() || gives.starts_with(',') {
            ""
        } else {
            " "
        };
        format!("{start}{apart}{gives}")
    }

    /// The words an app looks for, taken out of the rest it is given.
    fn looks_for(&self, step: &DoStep, gives: &mut Vec<Phrase>) -> Option<String> {
        let (at, takes, name) = gives.iter().enumerate().find_map(|(at, phrase)| {
            match (phrase, gives.get(at + 1)) {
                (Phrase::Words(lead), Some(Phrase::Input(name))) if lead == LOOKING_FOR => {
                    Some((at, 2, name.clone()))
                }
                (Phrase::WhenGiven { input, words }, _) if words == LOOKING_FOR => {
                    Some((at, 1, input.clone()))
                }
                (
                    Phrase::Words(_)
                    | Phrase::Input(_)
                    | Phrase::WhenGiven { .. }
                    | Phrase::WhenYes { .. },
                    _,
                ) => None,
            }
        })?;
        let looks_for = self.handed(step, &name)?;
        gives.drain(at..at + takes);
        Some(looks_for)
    }

    /// What is asked of the AI, or, when it is given something that was read
    /// outside Sovra, what that is. What it is asked about that stands there too
    /// when it is not what it was, and when the answer goes on to a step that
    /// reaches outside Sovra: whoever writes the question then writes what does.
    fn asks_the_ai(&self, step: &DoStep, spec: &ActionSpec, folders: Folders) -> String {
        let ai = spec.sends_to.as_deref().unwrap_or("the AI");
        let mut read: Vec<String> = Vec::new();
        for from in self.reach.given_to(&step.id) {
            let what = self.what_was_read(from, folders);
            if !read.contains(&what) {
                read.push(what);
            }
        }
        let question = if read.is_empty() { " " } else { ", asking " };
        let mut words = if read.is_empty() {
            format!("ask {ai}")
        } else {
            let read = self.counted(read.clone(), "more things");
            format!("give {} to {ai}", all_of_words(&read))
        };
        let is_new = self.was.get(&step.id);
        let is_new = is_new.is_some_and(|old| old.inputs != step.inputs)
            || self
                .questions
                .as_ref()
                .is_some_and(|questions| questions.hands_another_answer(step));
        if !read.is_empty() && !is_new && !self.reach.goes_on(&step.id) {
            return words;
        }
        for (lead, name) in [(question, "question"), (" about ", "text")] {
            // What was read is said already. What a person answered is not.
            let said = !read.is_empty()
                && step.inputs.get(name).is_some_and(|input| {
                    a_result(input).is_some_and(|from| !self.is_a_question(&from.step))
                });
            if !said && let Some(handed) = self.handed(step, name) {
                words.push_str(lead);
                words.push_str(&handed);
            }
        }
        words
    }

    fn is_a_question(&self, step: &StepId) -> bool {
        matches!(self.steps.get(step), Some(Step::AskMeFirst(_)))
    }

    /// The steps that read what the question to the AI `step` is given.
    pub(super) fn read_for(&self, step: &DoStep) -> Vec<&'a DoStep> {
        let from = self.reach.given_to(&step.id).into_iter();
        from.filter_map(|from| match self.steps.get(from)? {
            Step::Do(step) => Some(step),
            Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        })
        .collect()
    }

    /// What the step `from` read outside Sovra.
    fn what_was_read(&self, from: &StepId, folders: Folders) -> String {
        let Some(Step::Do(step)) = self.steps.get(from) else {
            return "what an earlier step gave".to_owned();
        };
        if let Some(app) = self.what_an_app_gave(step) {
            return app;
        }
        let folder = || {
            let about = self.catalogue.get(&step.action);
            let about = about.and_then(|spec| spec.inputs.get("folder"));
            match step.inputs.get("folder") {
                Some(Input::Value(location)) => place(location, about, folders),
                Some(_) | None => "a folder".to_owned(),
            }
        };
        match BuiltinAction::named(&step.action) {
            Some(BuiltinAction::FilesReadText) => match step.inputs.get("file") {
                Some(Input::Value(file)) => {
                    format!("the text of {} in {}", value_words(file), folder())
                }
                Some(_) | None => format!("the text of files in {}", folder()),
            },
            Some(BuiltinAction::FilesList) => format!("the names of the files in {}", folder()),
            Some(
                BuiltinAction::FilesCopy
                | BuiltinAction::FilesRemoveCopy
                | BuiltinAction::FilesMove
                | BuiltinAction::FilesMoveBack
                | BuiltinAction::FilesMakeFolder,
            ) => "the names of your files".to_owned(),
            Some(
                BuiltinAction::NotifyShow
                | BuiltinAction::ChatSay
                | BuiltinAction::NoteSave
                | BuiltinAction::NoteRemove
                | BuiltinAction::AiAnswer
                | BuiltinAction::AiYesNo,
            )
            | None => format!("what {} gave back", in_quotes(step.action.as_str())),
        }
    }

    fn what_an_app_gave(&self, step: &DoStep) -> Option<String> {
        let spec = self.catalogue.get(&step.action)?;
        let (app, _) = connected_words(spec)?;
        Some(if self.strictest(step) == EffectClass::Reads {
            format!("what it found in {app}")
        } else {
            format!("what {app} answered")
        })
    }

    /// An action nobody has described may do anything with what it is given, so
    /// all of that is said.
    fn does_nobody_knows_what(&self, step: &DoStep) -> String {
        let mut words = if self.catalogue.get(&step.action).is_some() {
            format!(
                "use {}, and Sovra was not told what that does",
                in_quotes(step.action.as_str())
            )
        } else {
            not_known(&step.action)
        };
        let gives = step.inputs.iter();
        let gives: Vec<String> = gives
            .filter_map(|(name, _)| {
                let given = self.handed(step, name)?;
                Some(format!("{}: {given}", in_quotes(name)))
            })
            .collect();
        if !gives.is_empty() {
            words.push_str(", giving it ");
            words.push_str(&gives.join(", "));
        }
        words
    }

    /// What an action is given. `apart` puts what an earlier step gave in
    /// brackets, where it would run on from the words before it: "with the text
    /// (the AI's answer)".
    fn given(
        &self,
        step: &DoStep,
        spec: &ActionSpec,
        name: &str,
        folders: Folders,
        apart: bool,
    ) -> Option<Said> {
        let input = step.inputs.get(name)?;
        let about = spec.inputs.get(name);
        let yes = match input {
            Input::Value(Value::YesNo(yes)) => Some(*yes),
            Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. } => None,
        };
        let is_place = spec.places().any(|(place, _)| place == name);
        let words = match (input, is_place) {
            (Input::Value(value), true) => place(value, about, folders),
            (Input::From(_) | Input::Template(_), true) => PLACE_NOT_WRITTEN.to_owned(),
            (Input::Blank { .. }, true) => PLACE_NOT_CHOSEN.to_owned(),
            (_, false) if apart && a_result(input).is_some() => {
                format!("({})", self.plain(input, Answers::Bracketed))
            }
            (_, false) => self.handed(step, name)?,
        };
        Some(Said::given(words, yes))
    }

    /// What `step` hands over as `name`, with what is new in it said first.
    fn handed(&self, step: &DoStep, name: &str) -> Option<String> {
        let input = step.inputs.get(name)?;
        // What it was given and nobody was told of is as new to them as the rest.
        let was_said = self.went.as_ref().is_some_and(|it| it.tells_all(&step.id));
        let before = self.was.get(&step.id).filter(|_| was_said);
        let before = before.and_then(|old| old.inputs.get(name));
        Some(match (input, before) {
            (Input::Value(value), Some(Input::Value(before))) => self.value(value, Some(before)),
            (Input::Value(Value::Text(text)), Some(Input::Template(before))) => {
                let text = [Part::Text(text.clone())];
                self.a_text(&pieces(&text), Some(&pieces(&before.0)), Answers::Full)
            }
            (Input::Template(template), Some(before)) if a_result(input).is_none() => {
                let old: Option<Vec<Piece<'_>>> = match before {
                    Input::Template(before) => Some(pieces(&before.0)),
                    Input::Value(Value::Text(before)) => {
                        Some(before.chars().map(Piece::Letter).collect())
                    }
                    Input::Value(_) | Input::From(_) | Input::Blank { .. } => None,
                };
                self.a_text(&pieces(&template.0), old.as_deref(), Answers::Full)
            }
            (
                Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
                Some(_) | None,
            ) => self.plain(input, Answers::Full),
        })
    }

    fn plain(&self, input: &Input, answers: Answers) -> String {
        match input {
            Input::Value(value) => self.value(value, None),
            Input::From(reference) => self.result(reference, answers),
            Input::Template(template) => self.text(template, answers),
            Input::Blank { ask } => format!("(to fill in: {})", in_quotes(ask.trim())),
        }
    }

    /// A value that is no place, where it was `before` until now.
    fn value(&self, value: &Value, before: Option<&Value>) -> String {
        match value {
            Value::Text(text) if text.len() <= MOST_LETTERS => in_quotes(text),
            Value::Text(text) => {
                let text: Vec<Piece<'_>> = text.chars().map(Piece::Letter).collect();
                let before: Option<Vec<Piece<'_>>> = match before {
                    Some(Value::Text(before)) => Some(before.chars().map(Piece::Letter).collect()),
                    Some(
                        Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_),
                    )
                    | None => None,
                };
                self.a_text(&text, before.as_deref(), Answers::Full)
            }
            Value::List(items) => {
                // Each thing that was there counts for one that is there now.
                let mut there: BTreeMap<String, usize> = BTreeMap::new();
                if let Some(Value::List(before)) = before {
                    for item in before {
                        *there.entry(format!("{item:?}")).or_default() += 1;
                    }
                }
                let each = items.iter().map(|item| {
                    let left = there.get_mut(&format!("{item:?}"));
                    let left = left.filter(|left| **left > 0);
                    let as_before = left.map(|left| *left -= 1).is_some();
                    (as_before, (None, item, as_before.then_some(item)))
                });
                let each = each.collect();
                all_of_words(&self.things(each))
            }
            Value::Record(parts) if parts.is_empty() => "no details".to_owned(),
            Value::Record(parts) => {
                let old = match before {
                    Some(Value::Record(before)) => Some(before),
                    Some(Value::Text(_) | Value::Number(_) | Value::YesNo(_) | Value::List(_))
                    | None => None,
                };
                let each = parts.iter().map(|(name, value)| {
                    let old = old.and_then(|old| old.get(name));
                    (old == Some(value), (Some(name.as_str()), value, old))
                });
                let each = each.collect();
                format!("({})", self.things(each).join(", "))
            }
            Value::Number(_) | Value::YesNo(_) => value_words(value),
        }
    }

    /// The parts of a list or a group, each with its name when it has one, its
    /// value now and its value before. Of many, those that are not as before
    /// (`true` when one is) come first.
    fn things(&self, mut each: Vec<(bool, Thing<'_>)>) -> Vec<String> {
        let mut left_out = 0;
        let mut new_left_out = false;
        if each.len() > MOST_THINGS + 1 {
            each.sort_by_key(|(as_before, _)| *as_before);
            left_out = each.len() - MOST_THINGS;
            new_left_out = each
                .iter()
                .skip(MOST_THINGS)
                .any(|(as_before, _)| !as_before);
            each.truncate(MOST_THINGS);
        }
        let mut said: Vec<String> = each
            .into_iter()
            .map(|(_, (name, value, before))| {
                let value = self.value(value, before);
                name.map_or_else(
                    || value.clone(),
                    |name| format!("{}: {value}", in_quotes(name)),
                )
            })
            .collect();
        if new_left_out {
            self.cut.set(true);
            said.push(format!("{left_out} more"));
        } else if left_out > 0 {
            said.push(format!("{left_out} more as before"));
        }
        said
    }

    /// `items`, or the first of them and how many more there are.
    fn counted(&self, mut items: Vec<String>, more: &str) -> Vec<String> {
        if items.len() > MOST_THINGS + 1 {
            let left = items.len() - MOST_THINGS;
            items.truncate(MOST_THINGS);
            items.push(format!("{left} {more}"));
            self.cut.set(true);
        }
        items
    }

    /// What an earlier step gives, without its number: "the AI's answer".
    fn result(&self, reference: &Reference, answers: Answers) -> String {
        let step = self.steps.get(&reference.step).copied();
        let field = reference.field.as_slice();
        if answers != Answers::Short
            && let Some(Step::AskMeFirst(ask)) = step
            && let Some(answer) = self.answer(ask, field, answers)
        {
            return answer;
        }
        if let Some(Step::AskMeFirst(ask)) = step
            && ask.who == [Who::Me]
            && let [name] = field
            && name != ANSWERED
        {
            let the_only_one = match &ask.answer {
                AskKind::Approval | AskKind::Choice { .. } => true,
                AskKind::Form { fields } => fields.len() == 1,
            };
            if the_only_one {
                return "your answer".to_owned();
            }
        }
        if let Some(Step::Do(step)) = step
            && let Some(app) = self.what_an_app_gave(step)
        {
            return app;
        }
        on_one_line(&Called::of(MadeBy::step(step), field).alone())
    }
}

/// One part of a value: its name when it has one, what it is, and what it was.
type Thing<'a> = (Option<&'a str>, &'a Value, Option<&'a Value>);

/// `the boxes "Topic" and "Amount"`, each as `said`.
fn boxes(fields: &[FormField], said: impl Fn(&FormField) -> String) -> String {
    let each: Vec<String> = fields.iter().map(said).collect();
    let boxes = if fields.len() == 1 { "box" } else { "boxes" };
    format!("the {boxes} {}", all_of_words(&each))
}

/// Whether the box with the words of `one` beside it takes something else in `others`.
fn takes_else_in(others: &[FormField], one: &FormField) -> bool {
    let mut same = others.iter().filter(|other| other.label == one.label);
    let first = same.next();
    first.is_some_and(|first| first.kind != one.kind) && same.all(|other| other.kind != one.kind)
}

/// What is written into a box.
const fn takes_words(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Text => "any text",
        FieldKind::Number => "a number",
        FieldKind::YesNo => "yes or no",
    }
}

/// One piece of a text: a letter, or what an earlier step gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece<'a> {
    Letter(char),
    From(&'a Reference),
}

fn pieces(parts: &[Part]) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    for part in parts {
        match part {
            Part::Text(words) => pieces.extend(words.chars().map(Piece::Letter)),
            Part::From(reference) => pieces.push(Piece::From(reference)),
        }
    }
    pieces
}

/// The part of `text` that is not as in `before`: what is left between the start
/// and the end they share.
fn otherwise_than(before: &[Piece<'_>], text: &[Piece<'_>]) -> Range<usize> {
    let same = |(one, other): &(&Piece<'_>, &Piece<'_>)| one == other;
    let start = text.iter().zip(before).take_while(same).count();
    let both_left = text.len().min(before.len()) - start;
    let end = text.iter().rev().zip(before.iter().rev()).take(both_left);
    start..text.len() - end.take_while(same).count()
}

/// What an earlier step gave, when that is all of `input`.
fn a_result(input: &Input) -> Option<&Reference> {
    match input {
        Input::From(reference) => Some(reference),
        Input::Template(template) => match template.0.as_slice() {
            [Part::From(reference)] => Some(reference),
            _ => None,
        },
        Input::Value(_) | Input::Blank { .. } => None,
    }
}

/// The inputs `sentence` leads to with "called", "as" or "text": a name or a
/// text comes after those, and "called the subject" would be read as one.
fn after_a_name_or_text(sentence: &[Phrase]) -> BTreeSet<&str> {
    sentence
        .windows(2)
        .filter_map(|two| match two {
            [Phrase::Words(lead), Phrase::Input(name)] => {
                let last = lead.trim_end().rsplit(' ').next();
                matches!(last, Some("called" | "as" | "text")).then_some(name.as_str())
            }
            _ => None,
        })
        .collect()
}

fn names_where_it_sends(spec: &ActionSpec) -> bool {
    connected_words(spec).is_some()
        || BuiltinAction::named(&spec.name).is_some()
        || spec.places().any(|(_, kind)| kind == PlaceKind::SendsTo)
}

/// A phrase as a sentence of its own.
pub(super) fn sentence(words: &str) -> String {
    format!("{}.", capitalised(words))
}

/// How long a **Wait** holds a run up, after "waiting".
pub(super) fn waits(step: &WaitStep) -> String {
    match step.wait {
        WaitFor::Duration { ms } => span_words(ms),
        WaitFor::Until { .. } => "for its date".to_owned(),
    }
}

/// A place that is written in the workflow. It is never cut.
fn place(value: &Value, about: Option<&InputSpec>, folders: Folders) -> String {
    match folders {
        Folders::InFull => value_words(value),
        Folders::ByLastName => value_in(value, about),
    }
}

fn more_letters(more: usize) -> String {
    match more {
        1 => "1 more letter".to_owned(),
        more => format!("{more} more letters"),
    }
}

fn letters(count: usize) -> String {
    match count {
        1 => "1 letter".to_owned(),
        count => format!("{count} letters"),
    }
}

/// "move" as in "it moves". Every sentence of an action begins with a verb of
/// Sovra's own.
fn third_person(verb: &str) -> String {
    let hisses = ["s", "x", "z", "ch", "sh", "o"]
        .iter()
        .any(|end| verb.ends_with(end));
    if hisses {
        return format!("{verb}es");
    }
    match verb.strip_suffix('y') {
        Some(start) if !start.ends_with(['a', 'e', 'i', 'o', 'u']) => format!("{start}ies"),
        Some(_) | None => format!("{verb}s"),
    }
}

#[cfg(test)]
mod tests;
