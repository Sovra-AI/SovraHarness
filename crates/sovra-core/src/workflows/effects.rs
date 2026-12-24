//! What an action declares about itself: what it takes, what it gives back, and
//! how far its effect reaches.
//!
//! The class belongs to the action, never to the person who writes a workflow,
//! and it is worked out for each call: an action names the cases where one call
//! is stricter than usual. An action Sovra knows nothing about is treated as the
//! strictest case: it cannot be put back, and it leaves this computer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::definition::{ConnectionKind, Input, Shape, Value, text_id};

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
}

impl TextRule {
    /// Why `text` is not acceptable, in words that finish "because …".
    pub fn check(self, text: &str) -> Result<(), &'static str> {
        let plain = !text.chars().any(char::is_control);
        match self {
            Self::FileName => {
                let name_only = !text.contains(['/', '\\']) && text != "." && text != "..";
                if plain && name_only && !text.trim().is_empty() {
                    Ok(())
                } else {
                    Err("a file name may not be empty or name a folder")
                }
            }
            Self::EmailAddress => {
                let one_address = text.split_once('@').is_some_and(|(name, place)| {
                    !name.is_empty()
                        && !place.contains('@')
                        && place.contains('.')
                        && !place.starts_with('.')
                        && !place.ends_with('.')
                });
                let nothing_else = !text.contains([' ', ',', ';', '<', '>', '"']);
                if plain && one_address && nothing_else && text.len() <= 254 {
                    Ok(())
                } else {
                    Err("it is not one email address")
                }
            }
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
}

impl InputSpec {
    pub const fn required(shape: Shape) -> Self {
        Self {
            shape,
            required: true,
            rule: None,
        }
    }

    pub const fn optional(shape: Shape) -> Self {
        Self {
            shape,
            required: false,
            rule: None,
        }
    }

    #[must_use]
    pub fn with_rule(mut self, rule: TextRule) -> Self {
        self.rule = Some(rule);
        self
    }

    /// Why `value` cannot be given to this input, or `None` when it can.
    pub fn refuses(&self, value: &Value) -> Option<String> {
        if !value.fits(&self.shape) {
            return Some(format!(
                "it must be {} and it is {}",
                self.shape.words(),
                value.shape().words()
            ));
        }
        match (self.rule, value) {
            (Some(rule), Value::Text(text)) => rule.check(text).err().map(str::to_owned),
            (
                Some(_) | None,
                Value::Text(_)
                | Value::Number(_)
                | Value::YesNo(_)
                | Value::List(_)
                | Value::Record(_),
            ) => None,
        }
    }
}

/// One piece of the sentence that describes an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phrase {
    /// Fixed words: "move the email".
    Words(String),
    /// Where the value of this input is read out.
    Input(String),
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
    pub inputs: BTreeMap<String, UndoSource>,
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

    /// Whether a step written with these inputs could be the stricter case.
    /// An input filled in from an earlier step could turn out to be anything.
    fn may_hold(&self, inputs: &BTreeMap<String, Input>) -> bool {
        match self {
            Self::InputIs { input, value } => match inputs.get(input) {
                Some(Input::Value(fixed)) => fixed == value,
                Some(Input::From(_) | Input::Template(_)) => true,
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
    pub inputs: BTreeMap<String, InputSpec>,
    /// The named values it gives back.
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
            inputs: self.inputs.clone(),
        }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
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
        self.stricter
            .iter()
            .filter(|case| case.when.holds(inputs))
            .map(|case| case.class)
            .fold(self.class, EffectClass::max)
    }

    /// The strictest class a step written with these inputs could have when it
    /// runs. The checker judges a step by this, before any value is known.
    pub fn strictest_class(&self, inputs: &BTreeMap<String, Input>) -> EffectClass {
        self.stricter
            .iter()
            .filter(|case| case.when.may_hold(inputs))
            .map(|case| case.class)
            .fold(self.class, EffectClass::max)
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

/// The actions a workflow may name. The app's real list is built elsewhere;
/// this is only the shape of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionCatalogue {
    actions: BTreeMap<ActionName, ActionSpec>,
}

impl ActionCatalogue {
    pub fn new(actions: impl IntoIterator<Item = ActionSpec>) -> Self {
        Self {
            actions: actions
                .into_iter()
                .map(|action| (action.name.clone(), action))
                .collect(),
        }
    }

    pub fn get(&self, name: &ActionName) -> Option<&ActionSpec> {
        self.actions.get(name)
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
}
