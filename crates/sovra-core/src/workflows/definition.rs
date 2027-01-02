//! A workflow as data: what starts it, a tree of steps, and its limits.
//!
//! The stored form is JSON. Loading refuses anything it does not know, so a file
//! from a newer Sovra is never half-read, and nothing in the format can hold a
//! password, a key or the name of a saved sign-in: a step names the *kind* of
//! connection it needs and the person links their own.
//!
//! There is no expression language. A step uses an earlier result through a
//! [`Reference`], and text is a [`Template`] of fixed words and references.
//!
//! Two rules keep a stored workflow's identity steady as the format grows:
//!
//! - A new kind of step, of **When** or of wait is a new named variant. Stored
//!   workflows never hold it, so they read and hash as before.
//! - A new field must be optional and left out of the saved form when it holds
//!   its default. The canonical form then stays the same for every workflow
//!   that does not use it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::de::{Error as _, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::WorkflowError;
use super::connected::connected_tool;
use super::effects::{ActionCatalogue, ActionName, EffectClass};
use super::shown::in_quotes;
use super::start_time::StartTime;
use crate::Timestamp;
use crate::connection_catalogue::CatalogueKind;
use crate::group::ContentHash;

/// The stored format this Sovra reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// The largest workflow file Sovra reads.
pub const MAX_DEFINITION_BYTES: usize = 256 * 1024;
/// The most one step's result may hold, counted as the letters in it plus a
/// little for every value. A driver checks a result with
/// [`Value::check_size`] before it writes it, and the journal refuses a
/// larger one.
pub const MAX_RESULT_BYTES: usize = 256 * 1024;
/// How many lists and groups may sit inside one another in a step's result.
pub const MAX_RESULT_DEPTH: usize = 16;
/// The longest reason a run's history keeps for a step that did not work, in
/// bytes. A longer one is cut here and ends in "…"; it is never refused,
/// because a failure must always be able to be written down.
pub const MAX_REASON_BYTES: usize = 2_000;
/// The longest question a run asks and the longest message a **Stop** ends
/// with, in bytes, once every earlier result is dropped in. A person reads
/// these in full.
pub const MAX_SAID_BYTES: usize = 16 * 1024;
/// The most one entry of a run's history may take, counted as the bytes of
/// its saved form ([`JournalEntry::saved_size`](super::JournalEntry::saved_size)).
///
/// Everything that goes into an entry is bounded before it gets there: what a
/// step is given and gives back, what a run is started with, a question, a
/// reason. The largest of those is 256 KiB of letters, which saved as JSON is
/// at most about six times as much, so no entry the engine itself writes
/// comes near this. The journal refuses a larger one in plain words, so a
/// store never has to. It is well under the 4 MiB a store keeps for one
/// entry.
pub const MAX_ENTRY_BYTES: usize = 3 * 1024 * 1024;
/// The most steps a workflow may hold, and the highest its own limit may be set.
pub const MAX_STEPS: u32 = 200;
/// How many **If** steps may sit inside one another.
pub const MAX_DEPTH: usize = 5;
/// How far into **If** steps Sovra follows a file before it stops reading.
///
/// The checker refuses the first step past [`MAX_DEPTH`]; this only keeps a
/// hostile file from being walked without end. The outline, the checker, the
/// picture and every edit read exactly this far, so they all see the same
/// steps: a step one of them could reach and another could not would be a
/// step a person is shown and cannot change, or can change and is not shown.
pub const MAX_READ_DEPTH: usize = MAX_DEPTH * 4;
/// The most letters a step's short name may have. The checker refuses a
/// longer one, and [`Definition::new_step_id`] never makes one.
pub const MAX_STEP_NAME_CHARS: usize = 40;
/// The longest one step may be given.
pub const MAX_STEP_TIME_MS: u64 = 3_600_000;
/// The longest one run may be given.
pub const MAX_RUN_TIME_MS: u64 = 30 * 86_400_000;
/// The longest a **Wait** or an **Ask me first** may wait.
pub const MAX_WAIT_MS: u64 = 30 * 86_400_000;
/// The most tries one step may be given.
pub const MAX_TRIES: u32 = 5;
/// The most times one action may be used in a run.
pub const MAX_ACTION_CALLS: u32 = 100;
/// The most times a run may make a call that leaves this computer.
pub const MAX_SENDS: u32 = 100;
/// The most runs one workflow may start in a day.
pub const MAX_RUNS_PER_DAY: u32 = 1_000;
/// The most runs that may wait their turn behind one that is still going.
pub const MAX_QUEUE: u32 = 100;

/// A short name kept as text. What it may contain is the checker's business, so
/// a bad one is reported in plain words and not as a parse failure.
macro_rules! text_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash,
            serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(text: impl Into<String>) -> Self {
                Self(text.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                Self(text.to_owned())
            }
        }
    };
}
pub(super) use text_id;

/// Reads a group of named things and refuses a name that is written twice.
///
/// A plain map keeps the last one and says nothing. Another reader of the same
/// file (a phone, a person, a tool that checks what was approved) may keep the
/// first, and the two would then disagree about what the workflow does. Every
/// map this module reads goes through here.
pub(super) fn unique_map<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Deserialize<'de> + Ord + fmt::Display,
    V: Deserialize<'de>,
{
    struct Unique<K, V>(PhantomData<(K, V)>);

    impl<'de, K, V> Visitor<'de> for Unique<K, V>
    where
        K: Deserialize<'de> + Ord + fmt::Display,
        V: Deserialize<'de>,
    {
        type Value = BTreeMap<K, V>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a group of named things")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut found = BTreeMap::new();
            while let Some(name) = access.next_key::<K>()? {
                if found.contains_key(&name) {
                    // Worded like serde's own refusal of a repeated field, so
                    // `plain_reason` reads both the same way.
                    return Err(A::Error::custom(format!("duplicate field `{name}`")));
                }
                let value = access.next_value()?;
                found.insert(name, value);
            }
            Ok(found)
        }
    }

    deserializer.deserialize_map(Unique(PhantomData))
}

/// Starts a refusal that is already written for a person. `plain_reason`
/// shows what follows it as it is.
pub(super) const PLAIN: &str = "plain words: ";

text_id!(
    /// The name a workflow is kept under.
    WorkflowId
);

text_id!(
    /// The short name of one step, unique in its workflow.
    StepId
);

/// Where a step sits in the tree: the **If** steps around it, outermost first,
/// then the step itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StepPath(pub Vec<StepId>);

impl fmt::Display for StepPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, id) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str("/")?;
            }
            f.write_str(id.as_str())?;
        }
        Ok(())
    }
}

/// The hash of a definition's canonical form: its identity. A run records the
/// one it started with.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DefinitionHash(pub ContentHash);

impl fmt::Debug for DefinitionHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DefinitionHash({})", self.0.to_hex())
    }
}

impl fmt::Display for DefinitionHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_hex())
    }
}

/// The kind of connection a step needs, never which one. It is saved as the
/// kind's own short word (`google`), so a file cannot carry the name of a
/// sign-in or a key in this place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionKind(pub CatalogueKind);

impl ConnectionKind {
    /// "a Google account": the words a person reads on the card.
    pub fn words(self) -> &'static str {
        match self.0 {
            CatalogueKind::OnlineAi => "an online AI service",
            CatalogueKind::LocalAi => "an AI on this computer",
            CatalogueKind::CompatibleService => "a compatible AI service",
            CatalogueKind::WhatsApp => "WhatsApp",
            CatalogueKind::Telegram => "Telegram",
            CatalogueKind::Google => "a Google account",
            CatalogueKind::GitHub => "a GitHub account",
            CatalogueKind::Microsoft => "a Microsoft account",
            CatalogueKind::NotebookLm => "a NotebookLM account",
            CatalogueKind::Storage => "online storage",
            CatalogueKind::WebAddress => "a web address",
        }
    }
}

impl Serialize for ConnectionKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.slug())
    }
}

impl<'de> Deserialize<'de> for ConnectionKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        CatalogueKind::ALL
            .into_iter()
            .find(|kind| kind.slug() == text)
            .map(Self)
            // Worded like serde's own refusal so `plain_reason` reads it the same way.
            .ok_or_else(|| D::Error::custom(format!("unknown variant `{text}`")))
    }
}

/// An exact decimal number. Saved as text (`"499.5"`) with trailing zeros
/// removed, so `500` and `500.0` are one value with one hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Number(Decimal);

impl Number {
    /// `None` unless `text` is a plain decimal number such as `12`, `-3` or `499.50`.
    pub fn parse(text: &str) -> Option<Self> {
        Decimal::from_str_exact(text.trim())
            .ok()
            .map(|number| Self(number.normalize()))
    }

    pub fn words(self) -> String {
        self.0.normalize().to_string()
    }
}

impl From<i64> for Number {
    fn from(number: i64) -> Self {
        Self(Decimal::from(number))
    }
}

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.words())
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not a number"))
    }
}

/// A value a step is given or gives back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Text(String),
    Number(Number),
    YesNo(bool),
    List(Vec<Self>),
    Record(#[serde(deserialize_with = "unique_map")] BTreeMap<String, Self>),
}

impl Value {
    /// Whether this value is small and shallow enough to be kept as a step's
    /// result: no more than [`MAX_RESULT_BYTES`] in all and no more than
    /// [`MAX_RESULT_DEPTH`] lists or groups inside one another.
    ///
    /// What an action gives back comes from outside. A driver calls this
    /// before it writes a result, and the journal refuses one that fails it.
    pub fn check_size(&self) -> Result<(), WorkflowError> {
        let mut left = MAX_RESULT_BYTES;
        if self.spend(&mut left, 1) {
            Ok(())
        } else {
            Err(WorkflowError::ResultTooLarge)
        }
    }

    /// Whether a group of named values is small and shallow enough to be
    /// written into a run's history: what a step is given, what a run is
    /// started with. The rule is the one for a result ([`Self::check_size`]),
    /// with the names counted too: no more than [`MAX_RESULT_BYTES`] in all,
    /// and no more than [`MAX_RESULT_DEPTH`] deep.
    ///
    /// What a step is given can come from outside, through an earlier
    /// result. Without this bound an oversize one would only be refused by
    /// the database under the journal, in words nobody can act on, and the
    /// run would be stuck.
    pub fn check_named(values: &BTreeMap<String, Self>) -> Result<(), WorkflowError> {
        let mut left = MAX_RESULT_BYTES;
        let fits = values.iter().all(|(name, value)| {
            let Some(rest) = left.checked_sub(name.len()) else {
                return false;
            };
            left = rest;
            // A named value sits one deeper than a value alone, as a field
            // of a group does.
            value.spend(&mut left, 2)
        });
        if fits {
            Ok(())
        } else {
            Err(WorkflowError::InputTooLarge)
        }
    }

    /// Takes this value's size out of `left`. False as soon as there is not
    /// enough left or the value sits too deep, so a huge value is never
    /// walked to its end.
    fn spend(&self, left: &mut usize, depth: usize) -> bool {
        // Every value costs a little, so a long list of empty lists is not free.
        const EACH: usize = 8;
        if depth > MAX_RESULT_DEPTH {
            return false;
        }
        let own = match self {
            Self::Text(text) => text.len(),
            Self::Number(_) | Self::YesNo(_) | Self::List(_) => 0,
            Self::Record(fields) => fields.keys().map(String::len).sum(),
        };
        let Some(rest) = own
            .checked_add(EACH)
            .and_then(|cost| left.checked_sub(cost))
        else {
            return false;
        };
        *left = rest;
        match self {
            Self::Text(_) | Self::Number(_) | Self::YesNo(_) => true,
            Self::List(items) => items.iter().all(|item| item.spend(left, depth + 1)),
            Self::Record(fields) => fields.values().all(|field| field.spend(left, depth + 1)),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    pub fn number(number: i64) -> Self {
        Self::Number(Number::from(number))
    }

    /// A group of named values.
    pub fn record<const N: usize>(fields: [(&str, Self); N]) -> Self {
        Self::Record(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        )
    }

    /// The value at `path`, one field name at a time. The empty path is the value.
    pub fn at(&self, path: &[String]) -> Option<&Self> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Self::Record(fields) => fields.get(first)?.at(rest),
            Self::Text(_) | Self::Number(_) | Self::YesNo(_) | Self::List(_) => None,
        }
    }

    /// Whether this value is of `shape`. An empty list fits any list.
    pub fn fits(&self, shape: &Shape) -> bool {
        match (self, shape) {
            (Self::Text(_), Shape::Text)
            | (Self::Number(_), Shape::Number)
            | (Self::YesNo(_), Shape::YesNo) => true,
            (Self::List(items), Shape::List(of)) => items.iter().all(|item| item.fits(of)),
            (Self::Record(fields), Shape::Record(shapes)) => {
                fields.len() == shapes.len()
                    && fields.iter().all(|(name, value)| {
                        shapes.get(name).is_some_and(|shape| value.fits(shape))
                    })
            }
            (
                Self::Text(_) | Self::Number(_) | Self::YesNo(_) | Self::List(_) | Self::Record(_),
                _,
            ) => false,
        }
    }

    /// The shape of this value. A list takes the shape of its first item, and an
    /// empty list is a list of text.
    pub fn shape(&self) -> Shape {
        match self {
            Self::Text(_) => Shape::Text,
            Self::Number(_) => Shape::Number,
            Self::YesNo(_) => Shape::YesNo,
            Self::List(items) => {
                Shape::List(Box::new(items.first().map_or(Shape::Text, Self::shape)))
            }
            Self::Record(fields) => Shape::Record(
                fields
                    .iter()
                    .map(|(name, value)| (name.clone(), value.shape()))
                    .collect(),
            ),
        }
    }
}

/// What kind of value something is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Text,
    Number,
    YesNo,
    List(Box<Self>),
    Record(#[serde(deserialize_with = "unique_map")] BTreeMap<String, Self>),
}

impl Shape {
    /// A group of named shapes.
    pub fn record<const N: usize>(fields: [(&str, Self); N]) -> Self {
        Self::Record(
            fields
                .into_iter()
                .map(|(name, shape)| (name.to_owned(), shape))
                .collect(),
        )
    }

    /// The shape at `path`. The empty path is the shape itself.
    pub fn at(&self, path: &[String]) -> Option<&Self> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Self::Record(fields) => fields.get(first)?.at(rest),
            Self::Text | Self::Number | Self::YesNo | Self::List(_) => None,
        }
    }

    /// "a number": how a finding names this kind of value.
    pub fn words(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "a number",
            Self::YesNo => "a yes or no",
            Self::List(_) => "a list",
            Self::Record(_) => "a group of details",
        }
    }

    /// Whether a value of this shape can be put into a sentence.
    pub fn is_plain(&self) -> bool {
        match self {
            Self::Text | Self::Number | Self::YesNo => true,
            Self::List(_) | Self::Record(_) => false,
        }
    }
}

/// An earlier step's result, or one part of it: which step, which field. Stored
/// as data and looked up; nothing is evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub step: StepId,
    /// Field names from the result inwards. Empty means the whole result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub field: Vec<String>,
}

impl Reference {
    pub fn new<const N: usize>(step: &str, field: [&str; N]) -> Self {
        Self {
            step: StepId::from(step),
            field: field.into_iter().map(str::to_owned).collect(),
        }
    }
}

/// One piece of a [`Template`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Text(String),
    From(Reference),
}

/// Text with earlier results dropped into it. Each piece is either fixed words
/// or a reference, so there is no syntax to escape and nothing to run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Template(pub Vec<Part>);

impl Template {
    /// Fixed words only.
    pub fn plain(text: impl Into<String>) -> Self {
        Self(vec![Part::Text(text.into())])
    }

    /// Whether it has no words and no earlier result in it.
    pub(crate) fn says_nothing(&self) -> bool {
        self.0.iter().all(|part| match part {
            Part::Text(words) => words.trim().is_empty(),
            Part::From(_) => false,
        })
    }
}

/// What a step is given for one of its inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    /// A fixed value.
    Value(Value),
    /// An earlier step's result.
    From(Reference),
    /// Text with earlier results dropped in.
    Template(Template),
    /// A value whoever built the workflow could not know, with the question to
    /// put to the person ("Which folder?"). It is part of the stored form and
    /// of the hash. A workflow that still holds one is never ready: the
    /// checker reports each blank and [`start`](super::start) refuses it.
    ///
    /// Only an input can be blank. A [`Reference`] and a [`Template`] resolve
    /// to a [`Value`], and no value is a blank, so nothing can turn into one
    /// while a run is going.
    Blank { ask: String },
}

/// What starts a run. Other ways to start arrive in later phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum When {
    /// The person presses **Run**.
    ByHand,
    /// At a time on the clock. The timing is kept in this module's own form
    /// (see [`StartTime`]), so nothing added to Schedules can change a
    /// workflow's hash.
    AtATime { cadence: StartTime },
}

/// One step. Steps form a tree: only **If** holds other steps.
///
/// Saved as the kind's name around the step (`{"do": {…}}`). The kinds still to
/// come (Ask a helper, Decide, Team, Code, For each, At the same time, Run
/// another workflow) each take a new name here, so a workflow saved today reads
/// and hashes the same after they arrive. Every `match` on this type is
/// exhaustive, so the compiler lists each place a new kind must be handled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Do(DoStep),
    AskMeFirst(AskStep),
    If(IfStep),
    Wait(WaitStep),
    Stop(StopStep),
}

impl Step {
    pub fn id(&self) -> &StepId {
        match self {
            Self::Do(step) => &step.id,
            Self::AskMeFirst(step) => &step.id,
            Self::If(step) => &step.id,
            Self::Wait(step) => &step.id,
            Self::Stop(step) => &step.id,
        }
    }
}

/// **Do**: one named action with its inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoStep {
    pub id: StepId,
    pub action: ActionName,
    /// The kind of connection the action works through, when it needs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionKind>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub inputs: BTreeMap<String, Input>,
}

/// Someone who may answer a question.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Who {
    /// The person this Sovra belongs to.
    Me,
    /// Someone else, by the name the person knows them by.
    Person { name: String },
}

impl Who {
    /// The name as the workflow holds it, to fill in a box or to compare. A
    /// sentence of Sovra's puts it in quotes instead (`summary::named_in`).
    pub fn words(&self) -> &str {
        match self {
            Self::Me => "me",
            Self::Person { name } => name,
        }
    }
}

/// What kind of answer a question takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AskKind {
    /// Yes or no.
    Approval,
    /// One of a few choices.
    Choice { options: Vec<String> },
    /// A few things to fill in.
    Form { fields: Vec<FormField> },
}

impl AskKind {
    /// What the step gives back once it is answered. `answered` is always there;
    /// it is "no" when the question ran out of time and the run carried on.
    pub fn result_shape(&self) -> Shape {
        let mut fields = BTreeMap::from([(ANSWERED.to_owned(), Shape::YesNo)]);
        match self {
            Self::Approval => {
                fields.insert(APPROVED.to_owned(), Shape::YesNo);
            }
            Self::Choice { .. } => {
                fields.insert(CHOICE.to_owned(), Shape::Text);
            }
            Self::Form { fields: form } => {
                for field in form {
                    fields.insert(field.name.clone(), field.kind.shape());
                }
            }
        }
        Shape::Record(fields)
    }
}

/// The field every answered question carries.
pub(super) const ANSWERED: &str = "answered";
pub(super) const APPROVED: &str = "approved";
pub(super) const CHOICE: &str = "choice";

/// One thing to fill in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormField {
    /// The name later steps use.
    pub name: String,
    /// The words beside the box.
    pub label: String,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Number,
    YesNo,
}

impl FieldKind {
    pub fn shape(self) -> Shape {
        match self {
            Self::Text => Shape::Text,
            Self::Number => Shape::Number,
            Self::YesNo => Shape::YesNo,
        }
    }
}

/// What happens when nobody answers in time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OnExpiry {
    /// The answer is no and the run stops. The default, because silence must
    /// never count as a yes.
    #[default]
    Refuse,
    /// The run carries on without an answer.
    Skip,
    /// The question goes to someone else once. If they do not answer either,
    /// the answer is no.
    AskSomeoneElse {
        who: Vec<Who>,
        expires_after_ms: u64,
    },
}

impl OnExpiry {
    fn is_refuse(&self) -> bool {
        matches!(self, Self::Refuse)
    }
}

/// **Ask me first**: an approval, a choice or a short form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskStep {
    pub id: StepId,
    pub question: Template,
    pub answer: AskKind,
    pub who: Vec<Who>,
    pub expires_after_ms: u64,
    #[serde(default, skip_serializing_if = "OnExpiry::is_refuse")]
    pub on_expiry: OnExpiry,
}

/// The fixed set of comparisons an **If** offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Comparison {
    Equals {
        value: Input,
    },
    /// Text holds these words (upper and lower case count as the same), or a
    /// list holds this item.
    Contains {
        value: Input,
    },
    IsMoreThan {
        value: Input,
    },
    IsEmpty,
    IsOneOf {
        values: Vec<Value>,
    },
}

/// **If** / **Otherwise**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IfStep {
    pub id: StepId,
    /// The earlier result that is looked at.
    pub left: Reference,
    pub test: Comparison,
    pub then: Vec<Step>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<Step>,
}

/// How long a **Wait** lasts. Both forms are bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WaitFor {
    /// For this long.
    Duration { ms: u64 },
    /// Until this instant, and never longer than `at_most_ms`. A run whose
    /// wait is cut short by that limit stops and says so.
    Until { at: Timestamp, at_most_ms: u64 },
}

/// **Wait**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitStep {
    pub id: StepId,
    pub wait: WaitFor,
}

/// **Stop**: ends the run with a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopStep {
    pub id: StepId,
    pub message: Template,
}

/// What happens when a run is due while an earlier one is still going.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overlap {
    /// The new run does not happen.
    Skip,
    /// The new run waits its turn.
    Queue,
}

/// How much one run may spend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    /// How many times one action may be used in a run.
    pub calls_per_action: u32,
    /// How many times a run may make a call that leaves this computer: a send,
    /// and a look-up on another computer too. It counts calls, not how much
    /// any one of them carries.
    pub sends_per_run: u32,
}

/// The limits every workflow has. A run that reaches one stops and says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Steps started in one run, counting every try.
    pub max_steps: u32,
    pub step_time_ms: u64,
    pub run_time_ms: u64,
    pub tries_per_step: u32,
    pub overlap: Overlap,
    /// How many runs may wait their turn when `overlap` is queue. One more is
    /// not run, and is kept on a list the person can see.
    pub queue_at_most: u32,
    /// How many runs may start in one day. A per-run limit does not stop a
    /// flood of runs; this one does.
    pub runs_per_day: u32,
    pub budgets: Budgets,
}

impl Limits {
    /// The low limits a new workflow starts with.
    ///
    /// A run may take a day, because a new question already waits an hour for
    /// its answer. What ends a workflow that would go on and on is the number
    /// of steps and the time for one step.
    pub const fn starter() -> Self {
        Self {
            max_steps: 20,
            step_time_ms: 60_000,
            run_time_ms: 86_400_000,
            tries_per_step: 3,
            overlap: Overlap::Skip,
            queue_at_most: 5,
            runs_per_day: 50,
            budgets: Budgets {
                calls_per_action: 10,
                sends_per_run: 3,
            },
        }
    }
}

/// What only the editor uses: the labels and notes a person pins to steps. It
/// is saved with the workflow and is never part of its canonical form, so a
/// note cannot change what was approved or disturb a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedEditor")]
pub struct EditorOnly {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<StepId, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<StepId, String>,
}

impl EditorOnly {
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.notes.is_empty()
    }
}

/// [`EditorOnly`] as it can stand in a file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedEditor {
    /// Where boxes sat, from before the picture laid itself out. It is read, so
    /// that a workflow from then still opens, and goes with its next change.
    #[serde(default, rename = "places")]
    _places: IgnoredAny,
    #[serde(default, deserialize_with = "unique_map")]
    labels: BTreeMap<StepId, String>,
    #[serde(default, deserialize_with = "unique_map")]
    notes: BTreeMap<StepId, String>,
}

impl From<SavedEditor> for EditorOnly {
    fn from(saved: SavedEditor) -> Self {
        Self {
            labels: saved.labels,
            notes: saved.notes,
        }
    }
}

/// A workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub schema_version: u32,
    pub id: WorkflowId,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub when: When,
    pub steps: Vec<Step>,
    pub limits: Limits,
    /// Outside the canonical form and the hash.
    #[serde(default, skip_serializing_if = "EditorOnly::is_empty")]
    pub editor: EditorOnly,
}

impl Definition {
    /// Reads a stored workflow. Anything Sovra does not know is refused, never
    /// skipped.
    pub fn from_json(text: &str) -> Result<Self, WorkflowError> {
        if text.len() > MAX_DEFINITION_BYTES {
            return Err(WorkflowError::Unreadable(
                "This workflow is too large for Sovra to read.".to_owned(),
            ));
        }
        serde_json::from_str(text).map_err(|error| WorkflowError::Unreadable(plain_reason(&error)))
    }

    /// The one way this workflow is written down: every name in order, no
    /// spacing, defaults left out, and nothing that only the editor uses. Two
    /// files that mean the same workflow give the same text.
    pub fn canonical_json(&self) -> String {
        let mut written = as_written(self);
        if let Some(parts) = written.as_object_mut() {
            parts.remove("editor");
        }
        in_one_order(written)
    }

    /// The workflow's identity: the BLAKE3 hash of [`Self::canonical_json`].
    pub fn hash(&self) -> DefinitionHash {
        DefinitionHash(ContentHash::of(self.canonical_json().as_bytes()))
    }

    /// The step called `id`, wherever it sits in the tree.
    pub fn find(&self, id: &StepId) -> Option<&Step> {
        each_step(&self.steps, 0, &mut |step| step.id() == id)
    }

    /// Every step in reading order with its number ("2", "2.1") and where it sits.
    pub fn outline(&self) -> Vec<OutlineRow<'_>> {
        let mut rows = Vec::new();
        outline_into(&self.steps, None, &[], Branch::Main, &mut rows);
        rows
    }

    /// The number a person sees for each step: "1", "2", "2.1". When two steps
    /// share a name, the first one keeps it.
    pub fn numbers(&self) -> BTreeMap<StepId, String> {
        let mut numbers = BTreeMap::new();
        for row in self.outline() {
            numbers
                .entry(row.step.id().clone())
                .or_insert_with(|| row.number.clone());
        }
        numbers
    }

    /// Every action this workflow names.
    pub fn actions(&self) -> BTreeSet<&ActionName> {
        self.outline()
            .into_iter()
            .filter_map(|row| match row.step {
                Step::Do(step) => Some(&step.action),
                Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
            })
            .collect()
    }

    /// Whether any step uses a result of the step called `id`.
    pub fn uses_result_of(&self, id: &StepId) -> bool {
        each_step(&self.steps, 0, &mut |step| {
            references_of(step).iter().any(|used| &used.step == id)
        })
        .is_some()
    }
}

/// The first step, in reading order, that `wanted` says yes to. It looks as
/// deep as [`Definition::outline`] does and writes no numbers down.
fn each_step<'a>(
    steps: &'a [Step],
    depth: usize,
    wanted: &mut impl FnMut(&Step) -> bool,
) -> Option<&'a Step> {
    steps.iter().find_map(|step| {
        if wanted(step) {
            return Some(step);
        }
        match step {
            Step::If(inner) if depth < MAX_READ_DEPTH => each_step(&inner.then, depth + 1, wanted)
                .or_else(|| each_step(&inner.otherwise, depth + 1, wanted)),
            Step::If(_) | Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => None,
        }
    })
}

/// Which part of its parent a step sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Branch {
    Main,
    Then,
    Otherwise,
}

/// One step in reading order.
#[derive(Debug, Clone)]
pub struct OutlineRow<'a> {
    pub step: &'a Step,
    /// "1", "2", "2.1": steps under an **If** count on through **Otherwise**.
    pub number: String,
    /// How many **If** steps are around this one.
    pub depth: usize,
    pub path: StepPath,
    pub(super) branch: Branch,
    /// The first step of its branch, where a heading such as "Otherwise:" goes.
    pub(super) first_in_branch: bool,
}

fn outline_into<'a>(
    steps: &'a [Step],
    parent: Option<&str>,
    around: &[StepId],
    branch: Branch,
    rows: &mut Vec<OutlineRow<'a>>,
) {
    outline_from(steps, parent, around, branch, 0, rows);
}

fn outline_from<'a>(
    steps: &'a [Step],
    parent: Option<&str>,
    around: &[StepId],
    branch: Branch,
    offset: usize,
    rows: &mut Vec<OutlineRow<'a>>,
) {
    for (index, step) in steps.iter().enumerate() {
        let position = offset + index + 1;
        let number = parent.map_or_else(
            || position.to_string(),
            |parent| format!("{parent}.{position}"),
        );
        let mut path = around.to_vec();
        path.push(step.id().clone());
        rows.push(OutlineRow {
            step,
            number: number.clone(),
            depth: around.len(),
            path: StepPath(path.clone()),
            branch,
            first_in_branch: index == 0,
        });
        // The tree is bounded by the checker, but a file is outlined before it
        // is checked, so stop descending well past any depth Sovra accepts.
        if let Step::If(inner) = step
            && around.len() < MAX_READ_DEPTH
        {
            outline_from(&inner.then, Some(&number), &path, Branch::Then, 0, rows);
            outline_from(
                &inner.otherwise,
                Some(&number),
                &path,
                Branch::Otherwise,
                inner.then.len(),
                rows,
            );
        }
    }
}

/// Every reference a step itself makes (not the steps inside it).
pub(super) fn references_of(step: &Step) -> Vec<&Reference> {
    let mut found = Vec::new();
    match step {
        Step::Do(step) => {
            for input in step.inputs.values() {
                input_references(input, &mut found);
            }
        }
        Step::AskMeFirst(step) => template_references(&step.question, &mut found),
        Step::If(step) => {
            found.push(&step.left);
            match &step.test {
                Comparison::Equals { value }
                | Comparison::Contains { value }
                | Comparison::IsMoreThan { value } => input_references(value, &mut found),
                Comparison::IsEmpty | Comparison::IsOneOf { .. } => {}
            }
        }
        Step::Wait(_) => {}
        Step::Stop(step) => template_references(&step.message, &mut found),
    }
    found
}

/// The steps that only read something, and whose result no other step uses: they
/// do nothing for anybody. In reading order.
pub fn unused_results(definition: &Definition, catalogue: &ActionCatalogue) -> Vec<StepId> {
    let rows = definition.outline();
    let used: BTreeSet<&StepId> = rows
        .iter()
        .flat_map(|row| references_of(row.step))
        .map(|reference| &reference.step)
        .collect();
    let only_reads = |step: &Step| match step {
        Step::Do(step) => catalogue
            .get(&step.action)
            .is_some_and(|spec| spec.class() == EffectClass::Reads),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => false,
    };
    rows.iter()
        .filter(|row| only_reads(row.step) && !used.contains(row.step.id()))
        .map(|row| row.step.id().clone())
        .collect()
}

/// The earlier steps whose results `step` hands to a connected app they did not come
/// from, each once, in the order of its inputs. None for an action of Sovra's own.
///
/// What came from the very app it goes back to is known there already, and an answer a
/// person gave was theirs to give, so neither counts.
pub(super) fn carried_out<'a>(definition: &'a Definition, step: &'a DoStep) -> Vec<&'a StepId> {
    let Some((goes_to, _)) = connected_tool(&step.action) else {
        return Vec::new();
    };
    let mut used = Vec::new();
    for input in step.inputs.values() {
        input_references(input, &mut used);
    }
    let mut carried: Vec<&StepId> = Vec::new();
    for reference in used {
        let stays = match definition.find(&reference.step) {
            Some(Step::Do(earlier)) => {
                connected_tool(&earlier.action).is_some_and(|(service, _)| service == goes_to)
            }
            Some(Step::AskMeFirst(_)) => true,
            Some(Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => false,
        };
        if !stays && !carried.contains(&&reference.step) {
            carried.push(&reference.step);
        }
    }
    carried
}

/// Whether `input` is taken from what `step` gives back, or from text built
/// round it.
pub(super) fn takes_from(input: &Input, step: &StepId) -> bool {
    let mut found = Vec::new();
    input_references(input, &mut found);
    found.iter().any(|reference| reference.step == *step)
}

pub(super) fn input_references<'a>(input: &'a Input, found: &mut Vec<&'a Reference>) {
    match input {
        Input::Value(_) | Input::Blank { .. } => {}
        Input::From(reference) => found.push(reference),
        Input::Template(template) => template_references(template, found),
    }
}

fn template_references<'a>(template: &'a Template, found: &mut Vec<&'a Reference>) {
    for part in &template.0 {
        match part {
            Part::Text(_) => {}
            Part::From(reference) => found.push(reference),
        }
    }
}

/// `value` written the one canonical way: names sorted, no spacing. Used for
/// every hash in this module, so a hash never depends on the order a file or a
/// struct happens to list its names in.
pub(super) fn canonical_json(value: &impl Serialize) -> String {
    in_one_order(as_written(value))
}

fn as_written(value: &impl Serialize) -> serde_json::Value {
    serde_json::to_value(value)
        .expect("workflow types hold only text names and exact numbers, which always serialise")
}

/// `written` as text, every name in the order of the alphabet. `serde_json`
/// does both by itself, and it is built to be fast in the build a developer
/// runs too.
fn in_one_order(mut written: serde_json::Value) -> String {
    written.sort_all_objects();
    written.to_string()
}

/// A parse failure in words a person can act on.
fn plain_reason(error: &serde_json::Error) -> String {
    let detail = error.to_string();
    if let Some(written) = detail.strip_prefix(PLAIN) {
        // The reader adds where in the file it stopped; a person has no use for it.
        let end = written.rfind(" at line ").unwrap_or(written.len());
        return written.get(..end).unwrap_or(written).to_owned();
    }
    let named = detail
        .split_once('`')
        .and_then(|(_, rest)| rest.split_once('`'))
        // It is whatever the file says, so it cannot end its own quotes.
        .map(|(name, _)| in_quotes(name));
    match named {
        Some(name) if detail.starts_with("unknown field") => format!(
            "This workflow has a part Sovra does not know: {name}. Sovra does not load a \
             workflow it cannot read in full."
        ),
        Some(name) if detail.starts_with("unknown variant") => format!(
            "This workflow uses {name} in a way this Sovra does not know. It may have been \
             made with a newer Sovra."
        ),
        Some(name) if detail.starts_with("missing field") => {
            format!("This workflow is missing its {name}.")
        }
        Some(name) if detail.starts_with("duplicate field") => format!(
            "This workflow says two things about {name}. Sovra does not load a workflow \
             that gives one name twice."
        ),
        Some(_) | None => format!(
            "This is not a workflow Sovra can read (line {}, column {}).",
            error.line(),
            error.column()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::testing::{invoice_json, invoices, morning};

    #[test]
    fn a_definition_round_trips_through_json() {
        for definition in [invoices(), morning()] {
            let text = serde_json::to_string_pretty(&definition).unwrap();
            let back = Definition::from_json(&text).unwrap();
            assert_eq!(back, definition);
            assert_eq!(back.hash(), definition.hash());
            // The canonical form is itself a readable workflow.
            let canonical = Definition::from_json(&definition.canonical_json()).unwrap();
            assert_eq!(canonical, definition);
        }
    }

    /// The canonical form as the first Sovra with workflows wrote it. Every
    /// hash that is kept was made of it, so what is written now must be the
    /// same to the last byte.
    fn first_written(value: &serde_json::Value, text: &mut String) {
        match value {
            serde_json::Value::Null
            | serde_json::Value::Bool(_)
            | serde_json::Value::Number(_)
            | serde_json::Value::String(_) => text.push_str(&value.to_string()),
            serde_json::Value::Array(items) => {
                text.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    first_written(item, text);
                }
                text.push(']');
            }
            serde_json::Value::Object(fields) => {
                let mut names: Vec<&String> = fields.keys().collect();
                names.sort();
                text.push('{');
                for (index, name) in names.into_iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    text.push_str(&serde_json::Value::String(name.clone()).to_string());
                    text.push(':');
                    first_written(&fields[name], text);
                }
                text.push('}');
            }
        }
    }

    #[test]
    fn the_canonical_form_is_the_same_to_the_byte_as_when_the_first_hashes_were_kept() {
        let odd: serde_json::Value = serde_json::from_str(
            r#"{"z":[1,-2,3.5,1e300,0.1,18446744073709551615,-9223372036854775808],
                "a":{"\u00e9":null,"e":true,"\"":[],"\n":{},"B":"b","b":"B","":"\u0000\u001f\u007f"},
                "\u6f22":"\u2028 / \\ \ud83d\ude00","aa":[{"y":1,"x":[{"d":1,"c":2}]}]}"#,
        )
        .unwrap();
        let mut before = String::new();
        first_written(&odd, &mut before);
        assert_eq!(canonical_json(&odd), before);

        for definition in [invoices(), morning()] {
            let mut before = String::new();
            first_written(&serde_json::to_value(&definition).unwrap(), &mut before);
            assert_eq!(definition.canonical_json(), before);
            // What the editor keeps for itself is not in it.
            let mut moved = definition.clone();
            let id = moved.steps[0].id().clone();
            moved.editor.labels.insert(id, "Mine".to_owned());
            assert_ne!(moved, definition);
            assert_eq!(moved.canonical_json(), before);
        }
    }

    #[test]
    fn the_stored_example_is_the_built_example() {
        assert_eq!(Definition::from_json(invoice_json()).unwrap(), invoices());
    }

    /// Reverses the order of every object's names, at every depth.
    fn reversed(value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::Object(fields) => {
                let mut parts: Vec<String> = fields
                    .iter()
                    .map(|(name, field)| {
                        format!(
                            "{}:{}",
                            serde_json::to_string(name).unwrap(),
                            reversed(field)
                        )
                    })
                    .collect();
                parts.reverse();
                format!("{{{}}}", parts.join(","))
            }
            serde_json::Value::Array(items) => {
                let parts: Vec<String> = items.iter().map(reversed).collect();
                format!("[{}]", parts.join(","))
            }
            other => other.to_string(),
        }
    }

    #[test]
    fn the_hash_does_not_depend_on_the_order_of_names() {
        let definition = invoices();
        let value = serde_json::to_value(&definition).unwrap();
        let shuffled = reversed(&value);
        assert_ne!(shuffled, definition.canonical_json());
        let back = Definition::from_json(&shuffled).unwrap();
        assert_eq!(back.hash(), definition.hash());
        assert_eq!(back.canonical_json(), definition.canonical_json());
    }

    #[test]
    fn the_hash_is_the_same_whether_a_default_is_written_or_left_out() {
        let with = r#"{"schema_version":1,"id":"a","title":"A","description":"",
            "when":"by_hand","steps":[{"stop":{"id":"end","message":[{"text":"Done"}]}}],
            "limits":{"max_steps":5,"step_time_ms":1000,"run_time_ms":2000,"tries_per_step":1,
            "overlap":"skip","queue_at_most":0,"runs_per_day":1,
            "budgets":{"calls_per_action":1,"sends_per_run":0}},"editor":{}}"#;
        let without = with
            .replace(r#""description":"","#, "")
            .replace(r#","editor":{}"#, "");
        assert_ne!(with, without);
        let written = Definition::from_json(with).unwrap();
        assert_eq!(
            written.hash(),
            Definition::from_json(&without).unwrap().hash()
        );
        // A default is never written into the canonical form, so a field added
        // to the format later leaves every older workflow's hash alone.
        let canonical = written.canonical_json();
        for absent in ["description", "editor", "otherwise", "on_expiry"] {
            assert!(!canonical.contains(absent), "{absent} in {canonical}");
        }
    }

    #[test]
    fn labels_and_notes_are_outside_the_hash() {
        let plain = invoices();
        let mut tidied = plain.clone();
        tidied
            .editor
            .labels
            .insert(StepId::from("file"), "Filing".to_owned());
        tidied
            .editor
            .notes
            .insert(StepId::from("large"), "Ask Sam about this".to_owned());
        assert_ne!(tidied, plain);
        assert_eq!(tidied.hash(), plain.hash());
        assert_eq!(tidied.canonical_json(), plain.canonical_json());
        // They are still saved with the workflow and read back.
        let saved = serde_json::to_string(&tidied).unwrap();
        assert!(saved.contains(r#""editor""#));
        let back = Definition::from_json(&saved).unwrap();
        assert_eq!(back, tidied);
        // The editor's part refuses what it does not know, like the rest.
        let odd = saved.replacen(r#""labels""#, r#""wires""#, 1);
        assert!(Definition::from_json(&odd).is_err());
    }

    /// Boxes once stood where a person had put them.
    #[test]
    fn a_workflow_saved_with_the_places_of_its_boxes_opens_as_before() {
        let mut now = invoices();
        now.editor
            .notes
            .insert(StepId::from("large"), "Ask Sam about this".to_owned());
        let saved = serde_json::to_string(&now).unwrap();
        let then = saved.replacen(
            r#""editor":{"#,
            r#""editor":{"places":{"read":{"x":4,"y":-2},"gone":{"x":0,"y":9}},"#,
            1,
        );
        assert_ne!(then, saved);
        let opened = Definition::from_json(&then).unwrap();
        assert_eq!(opened, now);
        assert_eq!(opened.hash(), invoices().hash());
        // Nothing else was pinned, so nothing of the editor's is left.
        let only = then.replacen(r#","notes":{"large":"Ask Sam about this"}"#, "", 1);
        assert_ne!(only, then);
        assert_eq!(Definition::from_json(&only).unwrap(), invoices());
        // It is not written again.
        assert_eq!(serde_json::to_string(&opened).unwrap(), saved);
    }

    #[test]
    fn a_kind_of_step_added_later_leaves_stored_workflows_alone() {
        // Today's file holds only today's kinds, each under its own name, so a
        // new name beside them cannot change how this file reads or hashes.
        let value: serde_json::Value = serde_json::from_str(invoice_json()).unwrap();
        let kinds: Vec<&str> = value["steps"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|step| step.as_object().unwrap().keys())
            .map(String::as_str)
            .collect();
        assert_eq!(kinds, ["do", "if", "do"]);
        // A kind this Sovra does not have yet is refused whole, never skipped.
        let newer = invoice_json().replacen(r#""do""#, r#""ask_a_helper""#, 1);
        assert!(Definition::from_json(&newer).is_err());
    }

    #[test]
    fn any_change_gives_another_hash() {
        let first = invoices();
        let mut second = first.clone();
        second.limits.max_steps += 1;
        assert_ne!(first.hash(), second.hash());
        let mut third = first.clone();
        third.title.push('!');
        assert_ne!(first.hash(), third.hash());
    }

    #[test]
    fn numbers_keep_one_form() {
        assert_eq!(Number::parse("500.00"), Number::parse("500"));
        assert_eq!(Number::parse("500.00").unwrap().words(), "500");
        assert_eq!(Number::parse(" 499.50 ").unwrap().words(), "499.5");
        assert_eq!(
            serde_json::to_string(&Value::Number(Number::parse("12.0").unwrap())).unwrap(),
            r#"{"number":"12"}"#
        );
        for bad in ["", "twelve", "1e3", "1,5", "0x10"] {
            assert_eq!(Number::parse(bad), None, "{bad}");
        }
    }

    /// The example with `extra` added to the object found by walking `path`.
    fn with_unknown(path: &[&str]) -> String {
        let mut value: serde_json::Value = serde_json::from_str(invoice_json()).unwrap();
        let mut at = &mut value;
        for name in path {
            at = match name.parse::<usize>() {
                Ok(index) => at.get_mut(index).unwrap(),
                Err(_) => at.get_mut(*name).unwrap(),
            };
        }
        at.as_object_mut()
            .unwrap()
            .insert("extra".to_owned(), serde_json::Value::Bool(true));
        value.to_string()
    }

    #[test]
    fn unknown_fields_are_refused_wherever_they_sit() {
        let places: [&[&str]; 9] = [
            &[],
            &["limits"],
            &["limits", "budgets"],
            &["when", "at_a_time"],
            &["when", "at_a_time", "cadence", "weekdays"],
            &["steps", "0", "do"],
            &["steps", "1", "if"],
            &["steps", "1", "if", "left"],
            &["steps", "1", "if", "then", "0", "ask_me_first"],
        ];
        for path in places {
            let error = Definition::from_json(&with_unknown(path)).unwrap_err();
            let WorkflowError::Unreadable(reason) = error else {
                panic!("{path:?}: {error:?}");
            };
            assert!(
                reason.contains("a part Sovra does not know"),
                "{path:?}: {reason}"
            );
        }
    }

    #[test]
    fn unknown_kinds_of_step_and_of_value_are_refused() {
        let run_code = invoice_json().replacen(r#""do""#, r#""run_code""#, 1);
        let WorkflowError::Unreadable(reason) = Definition::from_json(&run_code).unwrap_err()
        else {
            panic!("expected a reason");
        };
        assert_eq!(
            reason,
            "This workflow uses \"run_code\" in a way this Sovra does not know. It may have been \
             made with a newer Sovra."
        );
        let formula = invoice_json().replacen(r#""from""#, r#""formula""#, 1);
        assert!(Definition::from_json(&formula).is_err());
    }

    #[test]
    fn a_missing_part_is_named() {
        let mut value: serde_json::Value = serde_json::from_str(invoice_json()).unwrap();
        value.as_object_mut().unwrap().remove("limits");
        assert_eq!(
            Definition::from_json(&value.to_string()),
            Err(WorkflowError::Unreadable(
                "This workflow is missing its \"limits\".".to_owned()
            ))
        );
        assert!(matches!(
            Definition::from_json("not json"),
            Err(WorkflowError::Unreadable(reason)) if reason.starts_with("This is not a workflow")
        ));
    }

    #[test]
    fn a_connection_is_a_kind_and_never_a_name() {
        let named = invoice_json().replacen(r#""google""#, r#""my-work-sign-in""#, 1);
        assert_ne!(named, invoice_json());
        assert!(Definition::from_json(&named).is_err());
        assert_eq!(
            serde_json::to_string(&ConnectionKind(CatalogueKind::Google)).unwrap(),
            r#""google""#
        );
        // Every kind Sovra links has words and survives a round trip.
        for kind in CatalogueKind::ALL {
            let kind = ConnectionKind(kind);
            assert_ne!(kind.words(), "");
            let text = serde_json::to_string(&kind).unwrap();
            assert_eq!(serde_json::from_str::<ConnectionKind>(&text).unwrap(), kind);
        }
    }

    #[test]
    fn a_file_that_is_too_large_is_refused() {
        let huge = " ".repeat(MAX_DEFINITION_BYTES + 1);
        assert_eq!(
            Definition::from_json(&huge),
            Err(WorkflowError::Unreadable(
                "This workflow is too large for Sovra to read.".to_owned()
            ))
        );
    }

    #[test]
    fn steps_are_numbered_in_reading_order() {
        let definition = invoices();
        let rows: Vec<(String, String, usize)> = definition
            .outline()
            .into_iter()
            .map(|row| (row.number, row.path.to_string(), row.depth))
            .collect();
        assert_eq!(
            rows,
            [
                ("1".to_owned(), "read".to_owned(), 0),
                ("2".to_owned(), "large".to_owned(), 0),
                ("2.1".to_owned(), "large/approve".to_owned(), 1),
                ("2.2".to_owned(), "large/tell".to_owned(), 1),
                ("3".to_owned(), "file".to_owned(), 0),
            ]
        );
        assert!(definition.uses_result_of(&StepId::from("read")));
        assert!(!definition.uses_result_of(&StepId::from("file")));
        assert!(definition.find(&StepId::from("approve")).is_some());
        assert!(definition.find(&StepId::from("nowhere")).is_none());
    }

    #[test]
    fn values_are_found_by_field_and_matched_by_shape() {
        let value = Value::record([
            ("total", Value::number(12)),
            ("from", Value::record([("name", Value::text("Acme"))])),
        ]);
        let path = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            value.at(&path(&["from", "name"])),
            Some(&Value::text("Acme"))
        );
        assert_eq!(value.at(&path(&["total", "name"])), None);
        assert_eq!(value.at(&[]), Some(&value));
        assert!(value.fits(&value.shape()));
        assert!(!value.fits(&Shape::record([("total", Shape::Number)])));
        assert!(Value::List(Vec::new()).fits(&Shape::List(Box::new(Shape::Number))));
        assert!(!Value::List(vec![Value::text("a")]).fits(&Shape::List(Box::new(Shape::Number))));
        assert_eq!(
            value.shape().at(&path(&["from", "name"])),
            Some(&Shape::Text)
        );
    }

    #[test]
    fn a_name_written_twice_is_refused_wherever_names_are_read() {
        let twice = |old: &str, new: &str| {
            let text = invoice_json().replacen(old, new, 1);
            assert_ne!(text, invoice_json(), "the example has moved: {old}");
            Definition::from_json(&text)
        };
        let says_two_things = |name: &str| {
            Err(WorkflowError::Unreadable(format!(
                "This workflow says two things about \"{name}\". Sovra does not load a \
                 workflow that gives one name twice."
            )))
        };
        // An input of a step.
        assert_eq!(
            twice(
                r#""inputs": {"label": {"value": {"text": "Invoices"}}}"#,
                r#""inputs": {"label": {"value": {"text": "Invoices"}}, "label": {"value": {"text": "Private"}}}"#,
            ),
            says_two_things("label")
        );
        // A part of the workflow itself, and of a step.
        assert_eq!(
            twice(
                r#""id": "invoices","#,
                r#""id": "invoices", "id": "other","#
            ),
            says_two_things("id")
        );
        assert_eq!(
            twice(
                r#""action": "mail.newest_invoice","#,
                r#""action": "mail.newest_invoice", "action": "message.send","#,
            ),
            says_two_things("action")
        );
        // What only the editor uses.
        assert_eq!(
            twice(
                r#""schema_version": 1,"#,
                r#""schema_version": 1, "editor": {"notes": {"read": "a", "read": "b"}},"#,
            ),
            says_two_things("read")
        );
        // A group of named values, and a group of named kinds of value.
        let value = r#"{"record":{"a":{"text":"1"},"a":{"text":"2"}}}"#;
        assert!(serde_json::from_str::<Value>(value).is_err());
        let shape = r#"{"record":{"a":"text","a":"number"}}"#;
        assert!(serde_json::from_str::<Shape>(shape).is_err());
        // Written once, both read.
        let value = r#"{"record":{"a":{"text":"1"},"b":{"text":"2"}}}"#;
        assert!(serde_json::from_str::<Value>(value).is_ok());
    }

    #[test]
    fn a_start_time_that_cannot_be_read_is_named_for_what_it_is() {
        let weekdays =
            r#""when": {"at_a_time": {"cadence": {"weekdays": {"hour": 9, "minute": 0}}}}"#;
        let long = "9".repeat(60);
        let cases = [
            ("2026-12-8T9:00", "2026-12-8T9:00"),
            (
                "9223372036854775807-01-01T00:00",
                "9223372036854775807-01-01T00:00",
            ),
            ("next Tuesday", "next Tuesday"),
            // Only the start of what was written is repeated back.
            (long.as_str(), &long[..40]),
        ];
        for (written, shown) in cases {
            let when = format!(
                r#""when": {{"at_a_time": {{"cadence": {{"once_at": {{"at": "{written}"}}}}}}}}"#
            );
            let text = invoice_json().replacen(weekdays, &when, 1);
            assert_ne!(text, invoice_json());
            assert_eq!(
                Definition::from_json(&text),
                Err(WorkflowError::Unreadable(format!(
                    "This workflow's start time (\"{shown}\") is not a time Sovra can read. \
                     Write it like 2026-12-08T09:00."
                )))
            );
        }
        // One that can be read is read, and written back the same way.
        let when = r#""when": {"at_a_time": {"cadence": {"once_at": {"at": "2026-12-08T09:00"}}}}"#;
        let text = invoice_json().replacen(weekdays, when, 1);
        let definition = Definition::from_json(&text).unwrap();
        assert!(
            definition.canonical_json().contains(
                r#""when":{"at_a_time":{"cadence":{"once_at":{"at":"2026-12-08T09:00"}}}}"#
            )
        );
    }

    #[test]
    fn a_blank_is_part_of_the_stored_form() {
        let blank = Input::Blank {
            ask: "Which folder?".to_owned(),
        };
        let saved = serde_json::to_string(&blank).unwrap();
        assert_eq!(saved, r#"{"blank":{"ask":"Which folder?"}}"#);
        assert_eq!(serde_json::from_str::<Input>(&saved).unwrap(), blank);
        // It refers to nothing.
        let mut definition = invoices();
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs.insert("label".to_owned(), blank);
        assert_eq!(references_of(&definition.steps[0]), [] as [&Reference; 0]);
        assert_ne!(definition.hash(), invoices().hash());
    }
}
