//! Keeps a message Sovra refused to send, so it is not lost.
//!
//! The box empties itself as soon as Send is pressed and saves that empty draft.
//! When the message was refused before sending (its picture cannot be passed to
//! that helper), the words would be gone. The refused words are held here, by
//! session, and saved as the draft in place of the box's empty one.

use std::collections::HashMap;

/// The last refused message of each session, until its draft is next saved.
#[derive(Default)]
pub(super) struct Unsent(HashMap<String, String>);

impl Unsent {
    /// A typed message was refused before sending.
    pub(super) fn refused(&mut self, session_id: &str, prompt: &str) {
        self.0.insert(session_id.to_owned(), prompt.to_owned());
    }

    /// What to save when the box reports `draft`: the refused message when the
    /// box only emptied itself, otherwise what the person has typed since.
    pub(super) fn draft(&mut self, session_id: &str, draft: String) -> String {
        match self.0.remove(session_id) {
            Some(refused) if draft.is_empty() => refused,
            Some(_) | None => draft,
        }
    }

    /// A later message was accepted, or the agent is gone: nothing to keep.
    pub(super) fn forget(&mut self, session_id: &str) {
        self.0.remove(session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_message_replaces_only_the_empty_draft_that_follows_it() {
        let mut unsent = Unsent::default();
        assert_eq!(unsent.draft("a", String::new()), "");
        unsent.refused("a", "Fix this");
        assert_eq!(unsent.draft("b", String::new()), "", "another agent's box");
        assert_eq!(unsent.draft("a", String::new()), "Fix this");
        assert_eq!(unsent.draft("a", String::new()), "", "kept once");

        // What the person typed afterwards wins over the refused words.
        unsent.refused("a", "Fix this");
        assert_eq!(unsent.draft("a", "Fix that".into()), "Fix that");
        assert_eq!(unsent.draft("a", String::new()), "");

        unsent.refused("a", "Fix this");
        unsent.forget("a");
        assert_eq!(unsent.draft("a", String::new()), "");
    }
}
