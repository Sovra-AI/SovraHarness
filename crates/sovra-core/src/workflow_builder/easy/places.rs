//! Which folder is meant, when a step does not name one in full.
//!
//! Only the person knows where their folders are. A small AI that was not told writes the
//! name alone, or the folder of an example, and goes on doing so however often that is
//! refused. So what is certain is done here: a location the person wrote is taken when it
//! ends in that name, and a folder nobody gave is left blank for them. Nothing is worked
//! out, and nothing is looked up on the computer.

use super::read::NOBODYS_HOME;
use crate::workflows::{TextRule, in_quotes};

/// The longest name of a folder that is said back in a question.
const MAX_NAME: usize = 60;
const WHICH: &str = "Which folder?";

/// Which folder a step is to have.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Folder {
    /// The one at this location.
    Is(String),
    /// Nobody said. The person is asked with these words.
    Blank(String),
    /// The person may have said it. The helper is told to look again.
    LookAgain,
}

/// What the person told, as far as it says where folders are.
#[derive(Debug, Clone, Default)]
pub(super) struct Told {
    /// In small letters. `None` when it is not known what they wrote.
    words: Option<String>,
    /// Every location in it.
    places: Vec<String>,
    /// Whether one of those is used nowhere yet.
    one_is_left: bool,
}

impl Told {
    /// `words` is what the person wrote and what is on their plan, and `used` is all that
    /// is in the call and in the workflow, as JSON.
    pub(super) fn new(words: Option<&str>, used: &str) -> Self {
        // The folder of an example says nothing of theirs, not even its name.
        let words = words.map(|words| {
            let theirs = words.lines().map(|line| named(line, |_| ""));
            theirs.collect::<Vec<_>>().join("\n")
        });
        let words = words.as_deref();
        let places = words.map(places_in).unwrap_or_default();
        let is_used = |place: &String| used.contains(&place.replace('\\', "\\\\"));
        Self {
            words: words.map(str::to_lowercase),
            one_is_left: places.iter().any(|place| !is_used(place)),
            places,
        }
    }

    /// Whether the person wrote nothing of `ending`, a kind of file like ".pdf".
    pub(super) fn never_said(&self, ending: &str) -> bool {
        let words = self.words.as_deref();
        words.is_some_and(|words| !words.contains(ending.trim_start_matches('.')))
    }

    /// The folder for a step that was given `given`, which is no location of a folder, or
    /// nothing. `now` is the one it has.
    pub(super) fn folder(&self, given: Option<&str>, now: Option<&str>) -> Folder {
        let Some(words) = &self.words else {
            return Folder::LookAgain;
        };
        // A name the person did not write is out of an example, or made up.
        let name = given
            .map(last_part)
            .filter(|name| !name.is_empty() && name.chars().count() <= MAX_NAME)
            .filter(|name| !name.contains(['{', '}']) && words.contains(&name.to_lowercase()));
        let Some(name) = name else {
            return if self.one_is_left || now.is_some() {
                Folder::LookAgain
            } else {
                Folder::Blank(WHICH.to_owned())
            };
        };
        let is_called = |place: &str| last_part(place).to_lowercase() == name.to_lowercase();
        if let Some(now) = now.filter(|now| is_called(now)) {
            return Folder::Is(now.to_owned());
        }
        let mut called = self.places.iter().filter(|place| is_called(place));
        match (called.next(), called.next()) {
            (Some(place), None) => Folder::Is(place.clone()),
            (Some(_), Some(_)) => Folder::LookAgain,
            (None, _) => Folder::Blank(format!("Which folder is {}?", in_quotes(name))),
        }
    }
}

/// `line` with the name alone of every folder out of an example, and whether it held one.
pub(in crate::workflow_builder) fn without_examples(line: &str) -> (String, bool) {
    let told = named(line, last_part);
    let held = told != line;
    (told, held)
}

/// `line` with `name` of each folder in it that is out of an example, in its place.
fn named(line: &str, name: impl Fn(&str) -> &str) -> String {
    let mut told = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(NOBODYS_HOME) {
        let (before, place) = rest.split_at(at);
        let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '”' | '’' | ',' | ')');
        let (place, after) = place.split_at(place.find(ends).unwrap_or(place.len()));
        let whole = place.trim_end_matches(['.', ':', ';', '!', '?']);
        told.push_str(before);
        told.push_str(name(whole.strip_prefix(NOBODYS_HOME).unwrap_or_default()));
        told.push_str(&place[whole.len()..]);
        rest = after;
    }
    told + rest
}

/// "Invoices" of "/home/sam/Invoices/".
fn last_part(place: &str) -> &str {
    place
        .rsplit(['/', '\\'])
        .map(str::trim)
        .find(|part| !part.is_empty())
        .unwrap_or_default()
}

/// Every location of a folder in `words`, each once. Of one with a space in its name this
/// is the part before the space.
fn places_in(words: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in words.lines() {
        for (at, word) in line.split_whitespace().enumerate() {
            let word = word.trim_matches(|c: char| {
                c.is_ascii_punctuation() && !matches!(c, '/' | '\\' | '~' | '_' | '-')
                    || matches!(c, '“' | '”' | '‘' | '’' | '«' | '»' | '…')
            });
            let place = if word.len() > 1 {
                word.trim_end_matches(['/', '\\'])
            } else {
                word
            };
            // "/workflows" at the start of a message is a shortcut.
            let is_a_shortcut = at == 0 && place.matches('/').count() == 1;
            if place.len() > 1
                && !is_a_shortcut
                && TextRule::FolderLocation.check(place).is_ok()
                && !found.iter().any(|known| known == place)
            {
                found.push(place.to_owned());
            }
        }
    }
    found
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn told(words: &str, used: &str) -> Told {
        Told::new(Some(words), used)
    }

    fn blank(ask: &str) -> Folder {
        Folder::Blank(ask.to_owned())
    }

    #[test]
    fn a_folder_nobody_gave_is_left_blank_under_the_name_the_person_has_for_it() {
        let told = told(
            "/workflows Every Monday, count the files in my Invoices folder.",
            "",
        );
        for given in ["Invoices", "~/Invoices", "/home/somebody/invoices/"] {
            let name = last_part(given);
            assert_eq!(
                told.folder(Some(given), None),
                blank(&format!("Which folder is \"{name}\"?")),
                "{given}"
            );
        }
        // Out of the example, worked out, or not said: no name of theirs.
        for given in [
            Some("/home/somebody/letters"),
            Some("{ask}"),
            Some("/"),
            None,
        ] {
            assert_eq!(told.folder(given, None), blank(WHICH), "{given:?}");
        }
    }

    #[test]
    fn the_folder_of_an_example_is_nobodys_even_when_it_stands_on_the_plan() {
        let told = told(
            "Count the files in my Invoices folder\nInvoices folder is /home/somebody/letters",
            "",
        );
        for given in [Some("/home/somebody/letters"), Some("letters"), None] {
            assert_eq!(told.folder(given, None), blank(WHICH), "{given:?}");
        }
        for (line, now) in [
            (
                "Copy \"/home/somebody/letters\" into /home/somebody/backup.",
                Some("Copy \"letters\" into backup."),
            ),
            ("Count the files in /home/sam/letters", None),
        ] {
            let (told, held) = without_examples(line);
            assert_eq!((told.as_str(), held), (now.unwrap_or(line), now.is_some()));
        }
    }

    #[test]
    fn a_location_the_person_wrote_is_used_and_never_a_blank_in_its_place() {
        let words = "Copy a.pdf from \"/home/sam/Work\", into my Backup folder.";
        let first = told(words, "");
        assert_eq!(
            first.folder(Some("work"), None),
            Folder::Is("/home/sam/Work".to_owned())
        );
        assert_eq!(first.folder(None, None), Folder::LookAgain);
        assert_eq!(
            first.folder(Some("/home/somebody/letters"), None),
            Folder::LookAgain
        );
        assert_eq!(
            first.folder(Some("Backup"), None),
            blank("Which folder is \"Backup\"?")
        );
        // Once it is used it says nothing of the other folder.
        let then = told(words, r#"{"from":"/home/sam/Work"}"#);
        assert_eq!(then.folder(None, None), blank(WHICH));
        // Two of one name.
        let two = told("From /home/sam/Paid to /srv/Paid", "");
        assert_eq!(two.folder(Some("Paid"), None), Folder::LookAgain);
    }

    #[test]
    fn a_step_never_loses_the_folder_it_has_to_a_slip() {
        let words = "Use the files in Paid instead of Invoices";
        let told = told(words, "");
        let now = Some("/home/sam/Invoices");
        assert_eq!(
            told.folder(Some("Invoices"), now),
            Folder::Is("/home/sam/Invoices".to_owned())
        );
        assert_eq!(
            told.folder(Some("Paid"), now),
            blank("Which folder is \"Paid\"?")
        );
        for given in [Some("/home/somebody/letters"), Some("{list}"), None] {
            assert_eq!(told.folder(given, now), Folder::LookAgain, "{given:?}");
        }
    }

    #[test]
    fn nothing_is_decided_when_nobody_knows_what_the_person_wrote() {
        let told = Told::new(None, "");
        assert_eq!(told.folder(Some("Invoices"), None), Folder::LookAgain);
    }
}
