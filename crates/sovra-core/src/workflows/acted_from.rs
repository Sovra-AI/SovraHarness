//! Where a person was when they acted: at this computer, or on a paired phone.
//!
//! A run's history says who answered a question, stopped a run or started one
//! ([`Who`](super::Who)) and, beside that, where they were ([`ActedFrom`]).
//! The two are kept apart on purpose. Who may answer a question is a matter
//! of the person alone, so a phone is never a kind of `Who`: the person this
//! Sovra belongs to is the same person on their phone, and a run that called
//! them by the phone's name would say that a stranger had acted.
//!
//! It is saved as `from`, beside `by`, and left out when it is this computer.
//! So every history written before this was recorded reads as it always did,
//! and keeps its hash.

use serde::{Deserialize, Serialize};

use super::effects::does_not_show;
use super::shown::in_quotes;

/// The longest name of a phone a run's history keeps, in letters.
pub const MAX_PHONE_NAME_CHARS: usize = 60;

/// Where a person was when they answered, stopped a run or started one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ActedFrom {
    #[default]
    ThisComputer,
    /// A paired phone, by the name the person gave it. Build it with
    /// [`ActedFrom::phone`].
    Phone { device: PhoneName },
}

impl ActedFrom {
    /// The paired phone called `name`, which is tidied as [`PhoneName::new`]
    /// says.
    pub fn phone(name: &str) -> Self {
        Self::Phone {
            device: PhoneName::new(name),
        }
    }

    pub fn is_this_computer(&self) -> bool {
        match self {
            Self::ThisComputer => true,
            Self::Phone { .. } => false,
        }
    }

    /// `from "Sam's phone"`, to be put into a sentence about what the person
    /// did. `None` at this computer, where there is nothing to add. The name
    /// comes from another device, so it stands in quotes it cannot end.
    pub fn words(&self) -> Option<String> {
        match self {
            Self::ThisComputer => None,
            Self::Phone { device } if device.as_str().is_empty() => Some("from a phone".to_owned()),
            Self::Phone { device } => Some(format!("from {}", in_quotes(device.as_str()))),
        }
    }
}

/// The name of a paired phone, as a run's history keeps it.
///
/// It comes from another device, so it is made fit to be read inside one of
/// Sovra's own sentences before it goes anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// Read back exactly as it was written. An entry of a history is named by the
// hash of what it holds, so tidying a name on the way in would make a sound
// history look like one that was changed.
#[serde(transparent)]
pub struct PhoneName(String);

impl PhoneName {
    /// `name` on one line, without characters that do not show, and cut to
    /// [`MAX_PHONE_NAME_CHARS`] letters with "…" at the end when anything was
    /// cut off. It is never refused: what a person did is written down
    /// whatever their phone is called.
    pub fn new(name: &str) -> Self {
        let shown: String = name
            .chars()
            .filter(|letter| !does_not_show(*letter))
            .map(|letter| if letter.is_control() { ' ' } else { letter })
            .collect();
        let mut tidy = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        if tidy.chars().count() > MAX_PHONE_NAME_CHARS {
            let kept: String = tidy.chars().take(MAX_PHONE_NAME_CHARS - 1).collect();
            tidy = format!("{}…", kept.trim_end());
        }
        Self(tidy)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phones_name_is_made_fit_to_read_and_never_refused() {
        let named = |name: &str| PhoneName::new(name).as_str().to_owned();
        assert_eq!(named("Sam's phone"), "Sam's phone");
        assert_eq!(named("هاتف سام"), "هاتف سام");
        // One line, and nothing that does not show: no hidden letters, and
        // nothing that would turn the words after it round.
        assert_eq!(named("  Sam's\n\tphone \u{0} "), "Sam's phone");
        assert_eq!(
            named("Sam\u{200B}'s \u{202E}phone\u{2066}\u{FEFF}"),
            "Sam's phone"
        );
        // Cut on a whole letter, never refused.
        let long = named(&"é".repeat(500));
        assert_eq!(long.chars().count(), MAX_PHONE_NAME_CHARS);
        assert!(long.ends_with("é…"));
        let exact = "x".repeat(MAX_PHONE_NAME_CHARS);
        assert_eq!(named(&exact), exact);
        // No space is left hanging before the mark that something was cut.
        let spaced = format!("{} and more", "x".repeat(MAX_PHONE_NAME_CHARS - 2));
        assert_eq!(
            named(&spaced),
            format!("{}…", "x".repeat(MAX_PHONE_NAME_CHARS - 2))
        );
        // Tidying a tidy name changes nothing, so a name that went through
        // more than one hand reads the same.
        for name in ["Sam's phone", &long, "", " \u{200B} "] {
            let once = named(name);
            assert_eq!(named(&once), once, "{name:?}");
        }
    }

    #[test]
    fn where_a_person_was_reads_in_words_and_saves_under_plain_names() {
        assert_eq!(ActedFrom::default(), ActedFrom::ThisComputer);
        assert_eq!(ActedFrom::ThisComputer.words(), None);
        let phone = ActedFrom::phone("Sam's phone");
        assert_eq!(phone.words().as_deref(), Some("from \"Sam's phone\""));
        assert!(!phone.is_this_computer());
        // A phone with no name that shows is still said to be a phone.
        assert_eq!(
            ActedFrom::phone("\u{200B}\n").words().as_deref(),
            Some("from a phone")
        );
        let saved = serde_json::to_string(&phone).unwrap();
        assert_eq!(saved, r#"{"phone":{"device":"Sam's phone"}}"#);
        assert_eq!(serde_json::from_str::<ActedFrom>(&saved).unwrap(), phone);
        assert_eq!(
            serde_json::to_string(&ActedFrom::ThisComputer).unwrap(),
            r#""this_computer""#
        );
        // A name that got into a history some other way is read as it is.
        let odd: ActedFrom =
            serde_json::from_str("{\"phone\":{\"device\":\"a\u{200B}b\"}}").unwrap();
        assert_eq!(
            serde_json::to_string(&odd).unwrap(),
            "{\"phone\":{\"device\":\"a\u{200B}b\"}}"
        );
        // It is made fit to read only where it is shown.
        assert_eq!(odd.words().as_deref(), Some("from \"a\u{FFFD}b\""));
        assert!(serde_json::from_str::<ActedFrom>(r#"{"tablet":{"device":"x"}}"#).is_err());
    }
}
