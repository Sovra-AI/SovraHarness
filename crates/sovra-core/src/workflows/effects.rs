//! What an action declares about itself: what it takes, what it gives back, and
//! how far its effect reaches.
//!
//! The class belongs to the action, never to the person who writes a workflow,
//! and it is worked out for each call: an action names the cases where one call
//! is stricter than usual. An action Sovra knows nothing about is treated as the
//! strictest case: it cannot be put back, and it leaves this computer.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::WorkflowError;
use super::connected::MAX_OWN_FORM_BYTES;
use super::definition::{ConnectionKind, Input, Shape, Value, text_id, unique_map};
use super::shown::in_quotes;
use super::summary::field_words;

text_id!(
    /// The name of an action, such as `files.read`.
    ActionName
);

/// How far an action's effect reaches, and so what is safe after a crash in
/// the middle of it. Ordered from the mildest to the strictest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectClass {
    /// Changes nothing.
    Reads,
    /// Doing it twice equals doing it once.
    RepeatSafe,
    /// Has a declared opposite action.
    CanBeUndone,
    /// Cannot be undone or safely repeated: a sent message, a payment.
    Final,
}

impl EffectClass {
    /// Whether Sovra may run the step again by itself when it never heard back.
    pub const fn may_repeat(self) -> bool {
        match self {
            Self::Reads | Self::RepeatSafe => true,
            Self::CanBeUndone | Self::Final => false,
        }
    }

    /// Whether the action changes anything.
    pub const fn changes(self) -> bool {
        match self {
            Self::Reads => false,
            Self::RepeatSafe | Self::CanBeUndone | Self::Final => true,
        }
    }
}

/// The longest location of a folder Sovra takes, in bytes. Longer than any
/// folder a person picks, and short enough to be shown and read in full.
pub const MAX_FOLDER_LOCATION_BYTES: usize = 1024;

/// What a piece of text must be before it is handed to an action. Text that
/// came from an earlier step is checked at the moment it is used, so a file
/// name read from an email cannot climb out of its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextRule {
    /// One file name, with no folder in it.
    FileName,
    /// One email address.
    EmailAddress,
    /// The full location of one folder on this computer, as this operating
    /// system writes it: `/home/sam/Invoices`, or `C:\Users\Sam\Invoices` on
    /// Windows. Every part of it is a plain name: no ".", no "..", and no
    /// empty part, so the text names one folder and cannot be read as a way
    /// from some other one.
    FolderLocation,
    /// Something a connected app takes in no simpler form, written as the app
    /// itself writes it: a list or a group in JSON. Like a place it is written
    /// in the workflow, because nobody could tell a person what an earlier step
    /// would put into it.
    OwnForm,
}

impl TextRule {
    /// Why `text` is not acceptable, in words that finish "because …".
    ///
    /// A workflow made on one computer runs on another, so a file name is
    /// judged by the rules of every operating system at once: what leaves its
    /// folder on Windows is refused on a Mac too. A folder's location is the
    /// other way round: it is where a folder is on *this* computer, so only
    /// this operating system's own form is taken, and a workflow that comes
    /// from another kind of computer has its folders picked again.
    pub fn check(self, text: &str) -> Result<(), &'static str> {
        if text.chars().any(does_not_show) {
            // What a person is shown in a question must be what the action is
            // given, and these characters change one without changing the other.
            return Err("it holds characters that do not show");
        }
        let plain = !text.chars().any(char::is_control);
        match self {
            Self::OwnForm => {
                if text.len() > MAX_OWN_FORM_BYTES {
                    return Err("it is longer than Sovra can hand to an app");
                }
                match serde_json::from_str::<serde_json::Value>(text) {
                    Ok(serde_json::Value::Array(_) | serde_json::Value::Object(_)) => Ok(()),
                    Ok(_) | Err(_) => Err("it is not a list or a group in JSON"),
                }
            }
            Self::FileName => {
                // ":" names a drive or a hidden stream on Windows and was the
                // folder separator on older Macs.
                let separators = text.contains(['/', '\\', ':']);
                // "." and ".." are folders, and so is any run of dots once
                // Windows has dropped the dots and spaces a name ends with.
                let only_dots = text
                    .trim_end_matches(|letter: char| letter == '.' || letter.is_whitespace())
                    .is_empty();
                if !plain || separators || only_dots {
                    return Err("a file name may not be empty or name a folder");
                }
                // Ordinary letters on a Mac and on Linux. Windows has no
                // file of such a name, and reads some of them as a pattern.
                if text.contains(['*', '?', '"', '<', '>', '|']) {
                    return Err(NOT_ON_EVERY_COMPUTER);
                }
                if text.ends_with('.') || text.ends_with(char::is_whitespace) {
                    return Err("a file name may not end with a dot or a space");
                }
                if is_device_name(text) {
                    return Err("that name is kept by the computer for itself");
                }
                Ok(())
            }
            Self::EmailAddress => {
                let one_address = text.split_once('@').is_some_and(|(name, place)| {
                    !name.is_empty()
                        && !place.contains('@')
                        && place.contains('.')
                        && !place.starts_with('.')
                        && !place.ends_with('.')
                });
                let nothing_else = !text.contains([',', ';', '<', '>', '"'])
                    && !text.contains(char::is_whitespace);
                if plain && one_address && nothing_else && text.len() <= 254 {
                    Ok(())
                } else {
                    Err("it is not one email address")
                }
            }
            Self::FolderLocation => {
                if !plain {
                    return Err("a folder's location may not hold a line break or a tab");
                }
                if text.len() > MAX_FOLDER_LOCATION_BYTES {
                    return Err("that folder's location is too long for Sovra to keep");
                }
                // Each system takes only its own form. On a computer that is
                // neither, Sovra has no folder it could open.
                if cfg!(windows) {
                    windows_location(text)
                } else if cfg!(unix) {
                    unix_location(text)
                } else {
                    Err("this computer has no folders Sovra can open")
                }
            }
        }
    }
}

const NOT_ON_EVERY_COMPUTER: &str =
    "a file name may not hold * ? \" < > or |, which some computers cannot use";

const NOT_PLAIN_PARTS: &str = "a folder's location may not hold \".\", \"..\" or an empty part";

/// Whether `text` is the full location of a folder as a Mac or a Linux
/// computer writes it: a "/", then names with one "/" between them.
fn unix_location(text: &str) -> Result<(), &'static str> {
    let Some(rest) = text.strip_prefix('/') else {
        return Err("a folder is given by its full location, which starts with \"/\"");
    };
    // "/" alone is the top folder, which has no parts.
    if rest.is_empty() {
        return Ok(());
    }
    if rest
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(NOT_PLAIN_PARTS);
    }
    Ok(())
}

/// Whether `text` is the full location of a folder as Windows writes it: a
/// drive, then names with one "\" between them.
///
/// A folder on another computer (`\\server\share`) is not taken: an action
/// that says it stays on this computer must not be handed one.
fn windows_location(text: &str) -> Result<(), &'static str> {
    let mut letters = text.chars();
    let drive = letters
        .next()
        .is_some_and(|letter| letter.is_ascii_alphabetic());
    let colon = letters.next() == Some(':');
    let slash = letters.next() == Some('\\');
    if !(drive && colon && slash) {
        return Err(
            "a folder is given by its full location, which starts with a drive such as \"C:\\\"",
        );
    }
    let rest = letters.as_str();
    // "C:\" alone is the top folder of a drive, which has no parts.
    if rest.is_empty() {
        return Ok(());
    }
    for part in rest.split('\\') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(NOT_PLAIN_PARTS);
        }
        // What Windows would read as something other than this name: another
        // separator, a drive or a hidden stream, a pattern, a device, or a
        // name whose last dots and spaces it quietly drops.
        let odd = part.contains(['/', ':', '*', '?', '"', '<', '>', '|'])
            || part.ends_with('.')
            || part.ends_with(char::is_whitespace)
            || is_device_name(part);
        if odd {
            return Err("a folder's location holds a name this computer cannot use");
        }
    }
    Ok(())
}

/// The last name in a folder's location, which is how a sentence shows a
/// folder: `Paid` for `/home/sam/Paid`. The whole text for the top folder,
/// which has no name of its own, and for text that is not a folder's location
/// at all, so that a wrong value is seen for what it is.
pub(super) fn folder_name(location: &str) -> &str {
    if TextRule::FolderLocation.check(location).is_err() {
        return location;
    }
    let separator = if cfg!(windows) { '\\' } else { '/' };
    match location.rsplit(separator).next() {
        Some(name) if !name.is_empty() => name,
        Some(_) | None => location,
    }
}

/// Characters that take no room on screen or change the order the others are
/// shown in: zero-width marks and joiners, direction overrides and isolates,
/// soft hyphens, fillers, variation selectors, tags and the like.
///
/// Core carries no Unicode tables, so these are the ranges themselves. A
/// character that is added to Unicode later is not here until it is added.
pub(super) fn does_not_show(letter: char) -> bool {
    matches!(
        u32::from(letter),
        0x00AD
            | 0x034F
            | 0x061C
            | 0x070F
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFFB
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

/// Whether Windows keeps `name` for a device: `CON`, `NUL`, `COM1` and the
/// rest, in any mix of capitals and with or without an ending such as `.txt`.
fn is_device_name(name: &str) -> bool {
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_lowercase();
    if DEVICES.contains(&stem.as_str()) {
        return true;
    }
    // COM and LPT take one digit, and Windows counts ¹, ² and ³ as digits here.
    ["com", "lpt"].iter().any(|port| {
        stem.strip_prefix(port).is_some_and(|rest| {
            let mut rest = rest.chars();
            let digit = rest.next();
            rest.next().is_none()
                && digit.is_some_and(|digit| digit.is_ascii_digit() || "¹²³".contains(digit))
        })
    })
}

/// What an action does at a place one of its inputs names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceKind {
    /// It reads from the place and changes nothing there.
    ReadsFrom,
    /// It changes things in the place.
    Changes,
    /// It sends to the place: a person, an address, another computer.
    SendsTo,
}

impl PlaceKind {
    /// "read from", "change things in", "send to": what an action can do at
    /// such a place, to go after "can" and before the place.
    pub const fn words(self) -> &'static str {
        match self {
            Self::ReadsFrom => "read from",
            Self::Changes => "change things in",
            Self::SendsTo => "send to",
        }
    }
}

/// One input an action takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSpec {
    pub shape: Shape,
    pub required: bool,
    /// What the text must be, when the input is text with a meaning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<TextRule>,
    /// What the action does at the place this input names, when it names
    /// one: the folder it reads from, the folder it changes, who it sends to.
    ///
    /// A place is written in the workflow and never worked out during a run:
    /// the checker refuses a step that takes one from an earlier step, and a
    /// run refuses to start one. So where a workflow can reach is fixed
    /// before it reads anything from outside, and a person is shown all of
    /// it before they turn it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<PlaceKind>,
    /// A person really writes several lines here: the text of a note, a line
    /// in a chat. The words of every other input stand on one line, and the
    /// checker refuses a line break in them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub several_lines: bool,
    /// The only texts it takes, when there is a list of them to pick from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// A few words for a picker: "Folder to move into".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// One line on what to give, for a picker and for telling a model what
    /// the input is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
}

impl InputSpec {
    pub const fn required(shape: Shape) -> Self {
        Self {
            shape,
            required: true,
            rule: None,
            place: None,
            several_lines: false,
            choices: Vec::new(),
            label: String::new(),
            help: String::new(),
        }
    }

    pub const fn optional(shape: Shape) -> Self {
        Self {
            shape,
            required: false,
            rule: None,
            place: None,
            several_lines: false,
            choices: Vec::new(),
            label: String::new(),
            help: String::new(),
        }
    }

    #[must_use]
    pub fn with_rule(mut self, rule: TextRule) -> Self {
        self.rule = Some(rule);
        self
    }

    /// Says that this input names a place, and what the action does there.
    #[must_use]
    pub fn with_place(mut self, place: PlaceKind) -> Self {
        self.place = Some(place);
        self
    }

    /// Says that a person really writes several lines here.
    #[must_use]
    pub const fn with_several_lines(mut self) -> Self {
        self.several_lines = true;
        self
    }

    /// Gives the input its label and its one line of help.
    #[must_use]
    pub fn described(mut self, label: &str, help: &str) -> Self {
        label.clone_into(&mut self.label);
        help.clone_into(&mut self.help);
        self
    }

    /// This input as a run records it: what it must be and whether it is a
    /// place, without the words a picker shows and without what only the
    /// checker asks of the words in a workflow. Those are no part of what a
    /// run keeps to, so changing one never changes a journal.
    fn as_recorded(&self) -> Self {
        Self {
            shape: self.shape.clone(),
            required: self.required,
            rule: self.rule,
            place: self.place,
            several_lines: false,
            choices: self.choices.clone(),
            label: String::new(),
            help: String::new(),
        }
    }

    /// Why `value` cannot be given to this input, or `None` when it can.
    pub fn refuses(&self, value: &Value) -> Option<String> {
        if let Some(why) = self.refuses_kind(value) {
            return Some(why);
        }
        if let Value::Text(text) = value
            && !self.choices.is_empty()
            && !self.choices.contains(text)
        {
            return Some("it is not one of the choices there are".to_owned());
        }
        let rule = self.rule?;
        rule_refuses(rule, value).map(str::to_owned)
    }

    /// Why `value` is the wrong kind of value for this input, or `None` when
    /// it is the right kind. What its text must be is not looked at.
    ///
    /// A trial run asks this of a stand-in: a value that takes the place of
    /// what a step would have given back is of the right kind, and whether
    /// the real one will be a usable file name cannot be known yet.
    pub(super) fn refuses_kind(&self, value: &Value) -> Option<String> {
        (!value.fits(&self.shape)).then(|| {
            format!(
                "it must be {} and it is {}",
                self.shape.words(),
                value.shape().words()
            )
        })
    }
}

/// Why `rule` refuses `value`. A rule on a list is a rule on every item of it,
/// so one item cannot carry a second address past the check.
fn rule_refuses(rule: TextRule, value: &Value) -> Option<&'static str> {
    match value {
        Value::Text(text) => rule.check(text).err(),
        Value::List(items) => items.iter().find_map(|item| rule_refuses(rule, item)),
        Value::Number(_) | Value::YesNo(_) | Value::Record(_) => None,
    }
}

/// One piece of the sentence that describes an action.
///
/// A sentence must say everything a call will do, because it is what a person
/// reads before they say yes. So an input that changes what a call does is
/// read out whenever it is given, and never only when the action's author
/// remembered to: [`Self::WhenGiven`] and [`Self::WhenYes`] are for the
/// inputs a step may leave out.
///
/// Pieces are joined with one space. A piece that starts with a comma or
/// another mark that belongs to the word before it is joined with none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phrase {
    /// Fixed words: "move the email".
    Words(String),
    /// Where the value of this input is read out. An input that is not given
    /// reads as "…", so this is for an input a step must give.
    Input(String),
    /// Words that are said only when this input is given, followed by its
    /// value: `whose names end in` and then `".pdf"`. Nothing is said when
    /// the input is left out.
    WhenGiven { input: String, words: String },
    /// Words that are said only when this yes-or-no input is yes:
    /// `, replacing any file of that name already there`. Nothing is said
    /// when it is no or left out. When the answer is only known once the
    /// workflow runs, the words are said with "if … is yes" after them, so
    /// what could happen is never left out.
    WhenYes { input: String, words: String },
}

/// Where one input of an undo action comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoSource {
    /// The same-named or another input the original step was given.
    Input(String),
    /// A field of what the original step gave back.
    Result(Vec<String>),
}

/// The opposite action an action declares: "delete the draft" for "create a
/// draft". A workflow never invents one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoDeclaration {
    pub action: ActionName,
    #[serde(deserialize_with = "unique_map")]
    pub inputs: BTreeMap<String, UndoSource>,
}

impl UndoDeclaration {
    /// What the undo action is called with: each input taken from where the
    /// declaration says, and checked against what the undo action takes.
    ///
    /// `given` is what the step itself was given, every reference looked up.
    /// `result` is what the step gave back, and `None` when nobody ever
    /// learnt that. `rules` is what each input of the undo action must be.
    ///
    /// An undo is never filled in by hand and never guessed at. When a part
    /// it needs is not there, or is not what the undo action takes, the step
    /// cannot be put back by Sovra, and the reason says so in plain words.
    pub fn fill(
        &self,
        given: &BTreeMap<String, Value>,
        result: Option<&Value>,
        rules: &BTreeMap<String, InputSpec>,
    ) -> Result<BTreeMap<String, Value>, WorkflowError> {
        let cannot = |why: String| {
            WorkflowError::CannotPutBack(format!("Sovra cannot put this step back: {why}."))
        };
        let mut filled = BTreeMap::new();
        for (name, source) in &self.inputs {
            let value = match source {
                UndoSource::Input(input) => given.get(input).ok_or_else(|| {
                    cannot(format!(
                        "the step was not given its {}, and putting it back needs that",
                        in_quotes(input)
                    ))
                })?,
                UndoSource::Result(field) => {
                    let result = result.ok_or_else(|| {
                        cannot(
                            "Sovra never learnt what the step gave back, and putting it back \
                             needs that"
                                .to_owned(),
                        )
                    })?;
                    result.at(field).ok_or_else(|| {
                        cannot(format!(
                            "what the step gave back does not hold {}, and putting it back \
                             needs that",
                            field_words(field)
                        ))
                    })?
                }
            };
            filled.insert(name.clone(), value.clone());
        }
        for (name, rule) in rules {
            match filled.get(name) {
                Some(value) => {
                    if let Some(why) = rule.refuses(value) {
                        return Err(cannot(format!(
                            "what it would be given for {} cannot be used, because {why}",
                            in_quotes(name)
                        )));
                    }
                }
                None if rule.required => {
                    return Err(cannot(format!(
                        "nothing says where the {} it needs comes from",
                        in_quotes(name)
                    )));
                }
                None => {}
            }
        }
        // An undo that takes the whole of a large result several times over
        // would be more than a run keeps for one step.
        Value::check_named(&filled).map_err(|_| {
            cannot("it would be given more than Sovra can keep in a run's history".to_owned())
        })?;
        Ok(filled)
    }
}

/// What makes one call of an action stricter than the action usually is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallTest {
    /// This input is given this exact value: "replace what is there" is yes.
    InputIs { input: String, value: Value },
    /// This input is given at all.
    InputGiven { input: String },
}

impl CallTest {
    /// Whether a call with these inputs is the stricter case.
    fn holds(&self, inputs: &BTreeMap<String, Value>) -> bool {
        match self {
            Self::InputIs { input, value } => inputs.get(input) == Some(value),
            Self::InputGiven { input } => inputs.contains_key(input),
        }
    }

    /// Whether a call with these inputs could be the stricter case, when the
    /// inputs `unsure` names hold a stand-in whose real value nobody knows
    /// yet. Such an input could turn out to be anything.
    fn could_hold(&self, inputs: &BTreeMap<String, Value>, unsure: &impl Fn(&str) -> bool) -> bool {
        match self {
            Self::InputIs { input, .. } if inputs.contains_key(input) && unsure(input) => true,
            Self::InputIs { .. } | Self::InputGiven { .. } => self.holds(inputs),
        }
    }

    /// Whether a step written with these inputs could be the stricter case.
    /// An input filled in from an earlier step could turn out to be anything.
    fn may_hold(&self, inputs: &BTreeMap<String, Input>) -> bool {
        match self {
            Self::InputIs { input, value } => match inputs.get(input) {
                Some(Input::Value(fixed)) => fixed == value,
                // A blank is filled in later, with anything.
                Some(Input::From(_) | Input::Template(_) | Input::Blank { .. }) => true,
                None => false,
            },
            Self::InputGiven { input } => inputs.contains_key(input),
        }
    }
}

/// A case in which a call is stricter than the action's usual class: moving a
/// file can be undone, and moving it onto a file that is already there cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StricterCall {
    pub when: CallTest,
    pub class: EffectClass,
}

/// What an action catalogue holds for one action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub name: ActionName,
    /// The action as a sentence without its first word: "move the email", an
    /// input, "to", another input. Read after **Do**.
    pub sentence: Vec<Phrase>,
    /// What it reads or changes, for the card: "email in your Google account".
    pub touches: String,
    /// Where a call goes when it leaves this computer. A look-up on another
    /// computer hands over what it asks for, so reading from a service counts
    /// as much as sending to one. `None` means the call stays here.
    pub sends_to: Option<String>,
    /// The kind of connection it works through.
    pub connection: Option<ConnectionKind>,
    #[serde(deserialize_with = "unique_map")]
    pub inputs: BTreeMap<String, InputSpec>,
    /// The named values it gives back.
    #[serde(deserialize_with = "unique_map")]
    pub output: BTreeMap<String, Shape>,
    /// What the action says its usual class is. `None` means nobody has said.
    pub declared_class: Option<EffectClass>,
    /// The calls that are stricter than the usual class.
    pub stricter: Vec<StricterCall>,
    pub undo: Option<UndoDeclaration>,
}

impl ActionSpec {
    /// The class Sovra acts on for an ordinary call. Nothing declared means
    /// [`EffectClass::Final`], and so does "can be undone" with no undo named:
    /// a missing undo is never assumed away.
    pub fn class(&self) -> EffectClass {
        match self.declared_class {
            None => EffectClass::Final,
            Some(EffectClass::CanBeUndone) if self.undo.is_none() => EffectClass::Final,
            Some(class) => class,
        }
    }

    /// Whether a call leaves this computer. An action with no declared class
    /// is assumed to.
    pub fn leaves_computer(&self) -> bool {
        self.declared_class.is_none() || self.sends_to.is_some()
    }

    /// The facts a run records about this action when it starts.
    pub fn facts(&self) -> ActionFacts {
        ActionFacts {
            class: self.class(),
            leaves_computer: self.leaves_computer(),
            undo: self.undo.clone(),
            stricter: self.stricter.clone(),
            inputs: self
                .inputs
                .iter()
                .map(|(name, input)| (name.clone(), input.as_recorded()))
                .collect(),
        }
    }

    /// The inputs of this action that name a place, with what it does there,
    /// in the order of their names.
    pub fn places(&self) -> impl Iterator<Item = (&str, PlaceKind)> {
        self.inputs
            .iter()
            .filter_map(|(name, input)| Some((name.as_str(), input.place?)))
    }

    pub fn output_shape(&self) -> Shape {
        Shape::Record(self.output.clone())
    }
}

/// What a run needs to know about an action to treat a crash honestly. A run
/// records these when it starts and keeps to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionFacts {
    /// The class of an ordinary call.
    pub class: EffectClass,
    pub leaves_computer: bool,
    pub undo: Option<UndoDeclaration>,
    /// The calls that are stricter than `class`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stricter: Vec<StricterCall>,
    /// What each input must be, checked again when a step is about to run.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub inputs: BTreeMap<String, InputSpec>,
}

impl ActionFacts {
    /// What Sovra assumes about an action it knows nothing about.
    pub const UNKNOWN: Self = Self {
        class: EffectClass::Final,
        leaves_computer: true,
        undo: None,
        stricter: Vec::new(),
        inputs: BTreeMap::new(),
    };

    /// The class of one call with these inputs: the usual class, or a stricter
    /// one the action names for this case. Never milder than the usual class.
    pub fn class_of_call(&self, inputs: &BTreeMap<String, Value>) -> EffectClass {
        let named = self
            .stricter
            .iter()
            .filter(|case| case.when.holds(inputs))
            .map(|case| case.class)
            .fold(self.class, EffectClass::max);
        self.with_no_undo_assumed(named)
    }

    /// The class of one call with these inputs when some of them hold a
    /// stand-in: the strictest the call could be once the real values are
    /// there. `unsure` says which inputs those are, by name.
    ///
    /// A trial run judges a step by this. With no unsure input it is
    /// [`Self::class_of_call`] exactly.
    pub(super) fn class_of_unsure_call(
        &self,
        inputs: &BTreeMap<String, Value>,
        unsure: impl Fn(&str) -> bool,
    ) -> EffectClass {
        let named = self
            .stricter
            .iter()
            .filter(|case| case.when.could_hold(inputs, &unsure))
            .map(|case| case.class)
            .fold(self.class, EffectClass::max);
        self.with_no_undo_assumed(named)
    }

    /// The strictest class a step written with these inputs could have when it
    /// runs. The checker judges a step by this, before any value is known.
    pub fn strictest_class(&self, inputs: &BTreeMap<String, Input>) -> EffectClass {
        let named = self
            .stricter
            .iter()
            .filter(|case| case.when.may_hold(inputs))
            .map(|case| case.class)
            .fold(self.class, EffectClass::max);
        self.with_no_undo_assumed(named)
    }

    /// "Can be undone" with no undo declared is Final, for a stricter case as
    /// much as for the action's usual class: a missing undo is never assumed
    /// away.
    fn with_no_undo_assumed(&self, class: EffectClass) -> EffectClass {
        match class {
            EffectClass::CanBeUndone if self.undo.is_none() => EffectClass::Final,
            EffectClass::Reads
            | EffectClass::RepeatSafe
            | EffectClass::CanBeUndone
            | EffectClass::Final => class,
        }
    }

    /// The way back for a call of `class`. A call that is Final has none,
    /// whatever the action declares for its ordinary calls.
    pub fn undo_of_call(&self, class: EffectClass) -> Option<UndoDeclaration> {
        match class {
            EffectClass::Final => None,
            EffectClass::Reads | EffectClass::RepeatSafe | EffectClass::CanBeUndone => {
                self.undo.clone()
            }
        }
    }
}

/// The actions Sovra has: those a person may pick for a step, and those that
/// exist only to put another action back. The app's real list is built
/// elsewhere; this is only the shape of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionCatalogue {
    actions: BTreeMap<ActionName, ActionSpec>,
    /// The actions that exist only to put another one back.
    undo_only: BTreeSet<ActionName>,
    /// The actions that may not be used now, each with why.
    closed: BTreeMap<ActionName, String>,
}

impl ActionCatalogue {
    /// A catalogue of actions a person may pick for a step.
    pub fn new(actions: impl IntoIterator<Item = ActionSpec>) -> Self {
        Self {
            actions: actions
                .into_iter()
                .map(|action| (action.name.clone(), action))
                .collect(),
            undo_only: BTreeSet::new(),
            closed: BTreeMap::new(),
        }
    }

    /// Adds actions a person may pick for a step. One of the same name is replaced.
    #[must_use]
    pub fn with(mut self, actions: impl IntoIterator<Item = ActionSpec>) -> Self {
        for action in actions {
            self.actions.insert(action.name.clone(), action);
        }
        self
    }

    /// Adds actions that may not be used now, each with a sentence that says why.
    ///
    /// They are here so that a workflow that uses one still reads as what it does.
    /// The checker refuses a step that uses one, a run does not start it, and no
    /// picker offers it.
    #[must_use]
    pub fn with_closed(mut self, actions: impl IntoIterator<Item = (ActionSpec, String)>) -> Self {
        for (action, why) in actions {
            self.closed.insert(action.name.clone(), why);
            self.actions.insert(action.name.clone(), action);
        }
        self
    }

    /// Why `name` may not be used now, when it is here and may not.
    pub fn why_closed(&self, name: &ActionName) -> Option<&str> {
        self.closed.get(name).map(String::as_str)
    }

    /// Adds actions that exist only to put another action back, such as
    /// "move the file back".
    ///
    /// Such an action is given what its own step recorded: the file that
    /// step moved, the note it saved. Written as a step of its own it would
    /// be given whatever a workflow says, so the checker refuses a step that
    /// uses one and no picker offers it. An action added here replaces one of
    /// the same name that could be picked.
    #[must_use]
    pub fn with_undo_only(mut self, actions: impl IntoIterator<Item = ActionSpec>) -> Self {
        for action in actions {
            self.undo_only.insert(action.name.clone());
            self.actions.insert(action.name.clone(), action);
        }
        self
    }

    pub fn get(&self, name: &ActionName) -> Option<&ActionSpec> {
        self.actions.get(name)
    }

    /// The name of every action in the catalogue, in the order of the names.
    /// Whatever carries actions out is compared with exactly this list (see
    /// [`runner_gaps`](super::runner_gaps)).
    pub fn names(&self) -> impl Iterator<Item = &ActionName> {
        self.actions.keys()
    }

    /// Whether `name` exists only to put another action back, and so may not
    /// be a step of its own.
    pub fn is_undo_only(&self, name: &ActionName) -> bool {
        self.undo_only.contains(name)
    }

    /// The actions a person may pick for a step, in the order of their names.
    pub fn pickable(&self) -> impl Iterator<Item = &ActionSpec> {
        self.actions.values().filter(|action| {
            !self.undo_only.contains(&action.name) && !self.closed.contains_key(&action.name)
        })
    }

    /// What Sovra acts on for `name`: its own facts, or the strictest ones when
    /// the catalogue has never heard of it.
    pub fn facts(&self, name: &ActionName) -> ActionFacts {
        self.get(name)
            .map_or(ActionFacts::UNKNOWN, ActionSpec::facts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::testing::catalogue;

    #[test]
    fn an_unknown_action_is_final_and_leaves_this_computer() {
        let catalogue = catalogue();
        let facts = catalogue.facts(&ActionName::from("nobody.knows"));
        assert_eq!(facts, ActionFacts::UNKNOWN);
        assert_eq!(facts.class, EffectClass::Final);
        assert!(facts.leaves_computer);
        assert_eq!(facts.class_of_call(&BTreeMap::new()), EffectClass::Final);
        assert_eq!(facts.undo_of_call(EffectClass::Final), None);
    }

    #[test]
    fn an_action_with_no_declared_class_is_final_and_leaves_this_computer() {
        let catalogue = catalogue();
        let mystery = catalogue.get(&ActionName::from("mystery.tool")).unwrap();
        assert_eq!(mystery.declared_class, None);
        assert_eq!(mystery.sends_to, None);
        assert_eq!(mystery.class(), EffectClass::Final);
        assert!(mystery.leaves_computer());
    }

    #[test]
    fn a_look_up_on_another_computer_leaves_this_one() {
        let catalogue = catalogue();
        let weather = catalogue.get(&ActionName::from("weather.today")).unwrap();
        assert_eq!(weather.class(), EffectClass::Reads);
        assert!(weather.leaves_computer());
        let notify = catalogue.get(&ActionName::from("notify.show")).unwrap();
        assert!(!notify.leaves_computer());
    }

    #[test]
    fn can_be_undone_needs_a_declared_undo() {
        let catalogue = catalogue();
        let mut moved = catalogue
            .get(&ActionName::from("mail.move"))
            .unwrap()
            .clone();
        assert_eq!(moved.class(), EffectClass::CanBeUndone);
        assert!(moved.facts().undo.is_some());
        moved.undo = None;
        assert_eq!(moved.class(), EffectClass::Final);
    }

    #[test]
    fn the_class_belongs_to_the_call() {
        let catalogue = catalogue();
        let facts = catalogue.facts(&ActionName::from("files.move"));
        assert_eq!(facts.class, EffectClass::CanBeUndone);
        let call = |replace: Option<bool>| {
            let mut inputs = BTreeMap::from([
                ("name".to_owned(), Value::text("a.pdf")),
                ("folder".to_owned(), Value::text("Archive")),
            ]);
            if let Some(replace) = replace {
                inputs.insert("replace".to_owned(), Value::YesNo(replace));
            }
            inputs
        };
        // An ordinary move can be put back.
        assert_eq!(facts.class_of_call(&call(None)), EffectClass::CanBeUndone);
        assert_eq!(
            facts.class_of_call(&call(Some(false))),
            EffectClass::CanBeUndone
        );
        assert!(facts.undo_of_call(EffectClass::CanBeUndone).is_some());
        // Moving onto a file that is already there cannot.
        assert_eq!(facts.class_of_call(&call(Some(true))), EffectClass::Final);
        assert_eq!(facts.undo_of_call(EffectClass::Final), None);

        // Before the values are known, a step is judged by the worst it could be.
        let written = |replace: Input| {
            BTreeMap::from([
                ("name".to_owned(), Input::Value(Value::text("a.pdf"))),
                ("replace".to_owned(), replace),
            ])
        };
        assert_eq!(
            facts.strictest_class(&written(Input::Value(Value::YesNo(false)))),
            EffectClass::CanBeUndone
        );
        assert_eq!(
            facts.strictest_class(&written(Input::Value(Value::YesNo(true)))),
            EffectClass::Final
        );
        let from_earlier = Input::From(crate::workflows::Reference::new("ask", ["replace"]));
        assert_eq!(
            facts.strictest_class(&written(from_earlier)),
            EffectClass::Final
        );
        assert_eq!(
            facts.strictest_class(&BTreeMap::new()),
            EffectClass::CanBeUndone
        );
    }

    #[test]
    fn a_stricter_case_never_makes_a_call_milder() {
        let facts = ActionFacts {
            stricter: vec![StricterCall {
                when: CallTest::InputGiven {
                    input: "note".to_owned(),
                },
                class: EffectClass::Reads,
            }],
            ..ActionFacts::UNKNOWN
        };
        let inputs = BTreeMap::from([("note".to_owned(), Value::text("x"))]);
        assert_eq!(facts.class_of_call(&inputs), EffectClass::Final);
    }

    #[test]
    fn text_with_a_meaning_is_checked() {
        for good in ["invoice.pdf", "My file (2).txt", "..hidden"] {
            assert_eq!(TextRule::FileName.check(good), Ok(()), "{good}");
        }
        for bad in ["", " ", ".", "..", "../x", "a/b", "a\\b", "a\nb", "a\0"] {
            assert!(TextRule::FileName.check(bad).is_err(), "{bad:?}");
        }
        for good in ["sam@example.com", "a.b+c@mail.example.org"] {
            assert_eq!(TextRule::EmailAddress.check(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "sam",
            "sam@",
            "@example.com",
            "sam@example",
            "sam@example.",
            "sam@.example.com",
            "a@b@c.com",
            "sam@example.com, eve@evil.example",
            "Sam <sam@example.com>",
            "sam@exa mple.com",
        ] {
            assert!(TextRule::EmailAddress.check(bad).is_err(), "{bad:?}");
        }
        let spec = InputSpec::required(Shape::Text).with_rule(TextRule::FileName);
        assert_eq!(spec.refuses(&Value::text("a.pdf")), None);
        assert_eq!(
            spec.refuses(&Value::text("../a.pdf")).as_deref(),
            Some("a file name may not be empty or name a folder")
        );
        assert_eq!(
            spec.refuses(&Value::number(3)).as_deref(),
            Some("it must be text and it is a number")
        );
    }

    #[test]
    fn only_reading_and_repeat_safe_actions_may_run_again_alone() {
        assert!(EffectClass::Reads.may_repeat());
        assert!(EffectClass::RepeatSafe.may_repeat());
        assert!(!EffectClass::CanBeUndone.may_repeat());
        assert!(!EffectClass::Final.may_repeat());
        assert!(!EffectClass::Reads.changes());
        assert!(EffectClass::Final > EffectClass::Reads);
    }

    #[test]
    fn the_class_is_saved_in_plain_words() {
        assert_eq!(
            serde_json::to_string(&EffectClass::CanBeUndone).unwrap(),
            r#""can_be_undone""#
        );
    }

    #[test]
    fn a_file_name_is_judged_by_every_computers_rules() {
        let folder = "a file name may not be empty or name a folder";
        let ending = "a file name may not end with a dot or a space";
        let kept = "that name is kept by the computer for itself";
        let hidden = "it holds characters that do not show";
        let not_everywhere =
            "a file name may not hold * ? \" < > or |, which some computers cannot use";
        let cases = [
            ("*.pdf", not_everywhere),
            ("invoice?.pdf", not_everywhere),
            ("the \"final\" one.pdf", not_everywhere),
            ("<new>.txt", not_everywhere),
            ("a>b.txt", not_everywhere),
            ("in|out.csv", not_everywhere),
            ("*", not_everywhere),
            ("C:evil.txt", folder),
            ("notes.txt:hidden", folder),
            ("a:b", folder),
            (".. ", folder),
            ("...", folder),
            (". .", folder),
            ("report.", ending),
            ("report ", ending),
            ("report.pdf ", ending),
            ("report\u{00A0}", ending),
            ("CON", kept),
            ("nul", kept),
            ("NUL.txt", kept),
            ("Aux.tar.gz", kept),
            ("com1", kept),
            ("LPT9.doc", kept),
            ("COM\u{00B9}", kept),
            ("invoice\u{202E}fdp.exe", hidden),
            ("in\u{200B}voice.pdf", hidden),
            ("\u{FEFF}invoice.pdf", hidden),
            ("invoice\u{00AD}.pdf", hidden),
            ("invoice\u{2066}.pdf", hidden),
            ("invoice\u{E0041}.pdf", hidden),
        ];
        for (name, why) in cases {
            assert_eq!(TextRule::FileName.check(name), Err(why), "{name:?}");
        }
        for good in [
            "console.txt",
            "com10.txt",
            "communication.doc",
            "nullable.rs",
            "r\u{00E9}sum\u{00E9}.pdf",
            "\u{8ACB}\u{6C42}\u{66F8}.pdf",
            "a b.txt",
            ".hidden",
            // Marks every computer takes.
            "Sam's notes (2), final & signed; 100% + #1 @home = {ok} [new]!.txt",
            "\u{201C}quoted\u{201D}.txt",
        ] {
            assert_eq!(TextRule::FileName.check(good), Ok(()), "{good:?}");
        }
        // An address holds no hidden characters and no spaces of any kind.
        for bad in [
            "sam@exa\u{200B}mple.com",
            "sam@example.com\u{202E}",
            "sam\u{00A0}@example.com",
            "sam@example.com\u{3000}",
            "sam\u{2060}@example.com",
        ] {
            assert!(TextRule::EmailAddress.check(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_folder_is_a_full_location_in_the_form_of_one_computer() {
        let not_plain = Err("a folder's location may not hold \".\", \"..\" or an empty part");
        // A Mac or a Linux computer.
        let not_full = Err("a folder is given by its full location, which starts with \"/\"");
        for good in [
            "/",
            "/home/sam/Invoices",
            "/home/sam/My invoices (2026)",
            "/Users/sam/r\u{00E9}sum\u{00E9}s",
            // Dots in a name are not a way up, and neither is a name that
            // only starts with them.
            "/home/sam/.config",
            "/home/sam/a..b",
            "/home/sam/...",
            // What Windows would not take is an ordinary name here.
            "/home/sam/a:b",
            "/home/sam/back\\slash",
        ] {
            assert_eq!(unix_location(good), Ok(()), "{good:?}");
        }
        for (bad, why) in [
            ("", not_full),
            ("Invoices", not_full),
            ("home/sam", not_full),
            ("~/Invoices", not_full),
            ("./Invoices", not_full),
            ("../Invoices", not_full),
            ("C:\\Users\\Sam", not_full),
            ("\\\\server\\share", not_full),
            ("/home/sam/..", not_plain),
            ("/home/../etc", not_plain),
            ("/home/./sam", not_plain),
            ("/home//sam", not_plain),
            ("//home/sam", not_plain),
            ("/home/sam/", not_plain),
        ] {
            assert_eq!(unix_location(bad), why, "{bad:?}");
        }
        // Windows.
        let not_full = Err(
            "a folder is given by its full location, which starts with a drive such as \"C:\\\"",
        );
        let odd = Err("a folder's location holds a name this computer cannot use");
        for good in [
            "C:\\",
            "d:\\Invoices",
            "C:\\Users\\Sam\\My invoices (2026)",
            "C:\\Users\\Sam\\.config",
            "C:\\Users\\Sam\\a..b",
        ] {
            assert_eq!(windows_location(good), Ok(()), "{good:?}");
        }
        for (bad, why) in [
            ("", not_full),
            ("Invoices", not_full),
            ("C:", not_full),
            ("C:Invoices", not_full),
            ("C:/Users/Sam", not_full),
            ("\\Users\\Sam", not_full),
            ("/home/sam", not_full),
            // A folder on another computer is not on this one.
            ("\\\\server\\share\\Invoices", not_full),
            ("\\\\?\\C:\\Users", not_full),
            ("1:\\Users", not_full),
            ("C:\\Users\\..", not_plain),
            ("C:\\Users\\..\\Windows", not_plain),
            ("C:\\Users\\.\\Sam", not_plain),
            ("C:\\Users\\\\Sam", not_plain),
            ("C:\\Users\\Sam\\", not_plain),
            ("C:\\Users/Sam", odd),
            ("C:\\Users\\Sam:hidden", odd),
            ("C:\\Users\\*", odd),
            ("C:\\Users\\Sam.", odd),
            ("C:\\Users\\Sam ", odd),
            ("C:\\Users\\NUL", odd),
            ("C:\\Users\\com1.txt\\x", odd),
        ] {
            assert_eq!(windows_location(bad), why, "{bad:?}");
        }
        // This computer takes its own form and not the other one.
        let (ours, theirs) = if cfg!(windows) {
            ("C:\\Users\\Sam\\Paid", "/home/sam/Paid")
        } else {
            ("/home/sam/Paid", "C:\\Users\\Sam\\Paid")
        };
        let rule = TextRule::FolderLocation;
        assert_eq!(rule.check(ours), Ok(()));
        assert!(rule.check(theirs).is_err());
        // In either form: nothing that does not show, no line break, and a
        // bounded length.
        assert_eq!(
            rule.check(&format!("{ours}\u{202E}")),
            Err("it holds characters that do not show")
        );
        assert_eq!(
            rule.check(&format!("{ours}\t")),
            Err("a folder's location may not hold a line break or a tab")
        );
        let long = format!("{ours}{}", "x".repeat(MAX_FOLDER_LOCATION_BYTES));
        assert_eq!(
            rule.check(&long),
            Err("that folder's location is too long for Sovra to keep")
        );
        // A sentence shows a folder by its last name. The top folder has
        // none, and text that is not a location is shown as it is.
        assert_eq!(folder_name(ours), "Paid");
        let top = if cfg!(windows) { "C:\\" } else { "/" };
        assert_eq!(folder_name(top), top);
        assert_eq!(folder_name("Paid"), "Paid");
        assert_eq!(folder_name(theirs), theirs);
        assert_eq!(
            serde_json::to_string(&rule).unwrap(),
            r#""folder_location""#
        );
    }

    #[test]
    fn an_input_says_whether_it_is_a_place_and_what_is_done_there() {
        let folder = InputSpec::required(Shape::Text)
            .with_rule(TextRule::FolderLocation)
            .with_place(PlaceKind::Changes)
            .described("Folder to move into", "The folder the file is moved to.");
        assert_eq!(folder.place, Some(PlaceKind::Changes));
        assert_eq!(
            serde_json::to_string(&folder).unwrap(),
            r#"{"shape":"text","required":true,"rule":"folder_location","place":"changes","label":"Folder to move into","help":"The folder the file is moved to."}"#
        );
        // An input written before places were declared still reads, as one
        // that is no place and has no words.
        let older: InputSpec =
            serde_json::from_str(r#"{"shape":"text","required":true,"rule":"file_name"}"#).unwrap();
        assert_eq!(
            older,
            InputSpec::required(Shape::Text).with_rule(TextRule::FileName)
        );
        assert_eq!(
            serde_json::to_string(&older).unwrap(),
            r#"{"shape":"text","required":true,"rule":"file_name"}"#
        );
        assert_eq!(
            [PlaceKind::ReadsFrom, PlaceKind::Changes, PlaceKind::SendsTo].map(PlaceKind::words),
            ["read from", "change things in", "send to"]
        );
        assert_eq!(
            serde_json::to_string(&[PlaceKind::ReadsFrom, PlaceKind::Changes, PlaceKind::SendsTo])
                .unwrap(),
            r#"["reads_from","changes","sends_to"]"#
        );
        // An action lists the places among its inputs.
        let catalogue = catalogue();
        let send = catalogue.get(&ActionName::from("message.send")).unwrap();
        assert_eq!(
            send.places().collect::<Vec<_>>(),
            [("to", PlaceKind::SendsTo)]
        );
    }

    #[test]
    fn the_pieces_of_a_sentence_are_saved_under_plain_names() {
        let sentence = vec![
            Phrase::Words("move".to_owned()),
            Phrase::Input("file".to_owned()),
            Phrase::WhenGiven {
                input: "ending".to_owned(),
                words: "whose names end in".to_owned(),
            },
            Phrase::WhenYes {
                input: "replace".to_owned(),
                words: ", replacing any file of that name already there".to_owned(),
            },
        ];
        let saved = serde_json::to_string(&sentence).unwrap();
        assert_eq!(
            saved,
            r#"[{"words":"move"},{"input":"file"},{"when_given":{"input":"ending","words":"whose names end in"}},{"when_yes":{"input":"replace","words":", replacing any file of that name already there"}}]"#
        );
        assert_eq!(
            serde_json::from_str::<Vec<Phrase>>(&saved).unwrap(),
            sentence
        );
    }

    #[test]
    fn the_catalogue_says_which_actions_only_put_another_back() {
        let catalogue = catalogue();
        let name = |text: &str| ActionName::from(text);
        assert!(catalogue.is_undo_only(&name("mail.move_back")));
        assert!(catalogue.is_undo_only(&name("files.move_back")));
        assert!(!catalogue.is_undo_only(&name("mail.move")));
        // An action the catalogue has never heard of is not one of them: it
        // is refused as unknown.
        assert!(!catalogue.is_undo_only(&name("nobody.knows")));
        // It lists every name, the undo-only ones included, in order.
        let names: Vec<&str> = catalogue.names().map(ActionName::as_str).collect();
        assert_eq!(
            names,
            [
                "files.move",
                "files.move_back",
                "mail.move",
                "mail.move_back",
                "mail.newest_invoice",
                "message.send",
                "mystery.tool",
                "notify.show",
                "weather.today",
            ]
        );
        let pickable: Vec<&str> = catalogue
            .pickable()
            .map(|spec| spec.name.as_str())
            .collect();
        assert_eq!(
            pickable,
            [
                "files.move",
                "mail.move",
                "mail.newest_invoice",
                "message.send",
                "mystery.tool",
                "notify.show",
                "weather.today",
            ]
        );
        // The facts of an undo-only action are still there for the run that
        // puts a step back.
        assert_eq!(
            catalogue.facts(&name("mail.move_back")).class,
            EffectClass::RepeatSafe
        );
        // Added as undo-only, an action of the same name is no longer one a
        // person may pick.
        let moved = catalogue.get(&name("mail.move")).unwrap().clone();
        let stricter = catalogue.clone().with_undo_only([moved]);
        assert!(stricter.is_undo_only(&name("mail.move")));
        assert_eq!(stricter.names().count(), catalogue.names().count());
    }

    #[test]
    fn a_rule_on_a_list_is_a_rule_on_every_item() {
        let to = InputSpec::required(Shape::List(Box::new(Shape::Text)))
            .with_rule(TextRule::EmailAddress);
        let list =
            |items: &[&str]| Value::List(items.iter().map(|item| Value::text(*item)).collect());
        assert_eq!(
            to.refuses(&list(&["sam@example.com", "kim@example.org"])),
            None
        );
        assert_eq!(to.refuses(&list(&[])), None);
        assert_eq!(
            to.refuses(&list(&[
                "sam@example.com",
                "kim@example.org, eve@evil.example"
            ]))
            .as_deref(),
            Some("it is not one email address")
        );
        // Lists inside lists are checked to the bottom.
        let nested = InputSpec::required(Shape::List(Box::new(Shape::List(Box::new(Shape::Text)))))
            .with_rule(TextRule::FileName);
        let inner = Value::List(vec![list(&["a.pdf"]), list(&["b.pdf", "../c.pdf"])]);
        assert_eq!(
            nested.refuses(&inner).as_deref(),
            Some("a file name may not be empty or name a folder")
        );
    }

    #[test]
    fn a_stricter_case_with_no_undo_is_final_before_and_after_the_values_are_known() {
        let facts = ActionFacts {
            class: EffectClass::RepeatSafe,
            leaves_computer: false,
            undo: None,
            stricter: vec![StricterCall {
                when: CallTest::InputGiven {
                    input: "copy".to_owned(),
                },
                class: EffectClass::CanBeUndone,
            }],
            inputs: BTreeMap::new(),
        };
        let given = BTreeMap::from([("copy".to_owned(), Value::YesNo(true))]);
        assert_eq!(facts.class_of_call(&given), EffectClass::Final);
        assert_eq!(
            facts.class_of_call(&BTreeMap::new()),
            EffectClass::RepeatSafe
        );
        let written = BTreeMap::from([("copy".to_owned(), Input::Value(Value::YesNo(true)))]);
        assert_eq!(facts.strictest_class(&written), EffectClass::Final);
        // A blank could be filled in with anything, so it is judged at its worst.
        let catalogue = catalogue();
        let moving = catalogue.facts(&ActionName::from("files.move"));
        let blank = BTreeMap::from([(
            "replace".to_owned(),
            Input::Blank {
                ask: "Replace a file that is there?".to_owned(),
            },
        )]);
        assert_eq!(moving.strictest_class(&blank), EffectClass::Final);
        // With an undo declared, the stricter case is what it says it is.
        let with_undo = ActionFacts {
            undo: moving.undo,
            ..facts
        };
        assert_eq!(with_undo.class_of_call(&given), EffectClass::CanBeUndone);
    }
}
