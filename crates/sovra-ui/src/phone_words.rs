//! Words a paired phone left in a message box: an example or the name of a shortcut
//! after a press, or what Sovra did not carry out of a message the phone sent. Nobody
//! at the computer typed them, so they are no draft, and the next message from a phone
//! may take their place. Which phone it was does not matter.

use std::collections::HashMap;

/// What was put into the message box of each conversation, word for word. The words are
/// kept, not only that there were some: a box is free only while it still holds exactly
/// them, so a letter typed at the computer makes the text somebody's draft.
#[derive(Debug, Default)]
pub(crate) struct PhoneWords(HashMap<String, String>);

impl PhoneWords {
    /// Whether nobody typed what the box of `conversation` holds: nothing at all, or
    /// what a phone left there and nobody has touched since.
    pub(crate) fn free(&self, conversation: &str, held: &str) -> bool {
        held.is_empty() || self.0.get(conversation).is_some_and(|words| words == held)
    }

    /// Notes what was just put into the box. `free` is false for a press at the
    /// computer, and when the box held somebody's words, which may be part of the new
    /// text: it is their draft then.
    pub(crate) fn put(&mut self, conversation: &str, words: &str, free: bool) {
        if free && !words.is_empty() {
            self.0.insert(conversation.to_owned(), words.to_owned());
        } else {
            self.forget(conversation);
        }
    }

    /// The box holds `now`. Once it has said anything else it is somebody's, and stays
    /// theirs when the old words come back.
    pub(crate) fn changed(&mut self, conversation: &str, now: &str) {
        if self.0.get(conversation).is_some_and(|words| words != now) {
            self.forget(conversation);
        }
    }

    pub(crate) fn forget(&mut self, conversation: &str) {
        self.0.remove(conversation);
    }
}

/// The beginning of `words` on one line, for a sentence that names them.
pub(crate) fn quoted(words: &str) -> String {
    const SHOWN: usize = 60;
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= SHOWN {
        return line;
    }
    let start: String = line.chars().take(SHOWN).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::PhoneWords;

    #[test]
    fn only_what_a_phone_put_there_and_nobody_touched_is_free() {
        let mut words = PhoneWords::default();
        assert!(words.free("a", ""), "an empty box is nobody's");
        assert!(!words.free("a", "/write "), "typed at the computer");

        words.put("a", "/write ", true);
        assert!(words.free("a", "/write "));
        assert!(!words.free("a", "/write x"), "one letter makes it theirs");
        assert!(!words.free("b", "/write "), "another conversation");

        words.changed("a", "/write ");
        assert!(words.free("a", "/write "), "nothing changed");
        words.changed("a", "/write x");
        assert!(
            !words.free("a", "/write "),
            "taking the letter out again does not give it back"
        );
    }

    #[test]
    fn a_long_message_is_named_by_its_beginning() {
        assert_eq!(super::quoted(" /goal   pause\n"), "/goal pause");
        let long = "plant ".repeat(40);
        assert_eq!(super::quoted(&long).chars().count(), 60);
        assert!(
            super::quoted(&long).ends_with("plant…"),
            "{}",
            super::quoted(&long)
        );
    }

    #[test]
    fn a_press_at_the_computer_or_over_somebodys_words_is_never_free() {
        let mut words = PhoneWords::default();
        words.put("a", "/write ", true);
        words.put("a", "/write ", false);
        assert!(!words.free("a", "/write "));
        words.put("a", "/write ", true);
        words.forget("a");
        assert!(!words.free("a", "/write "));
    }
}
