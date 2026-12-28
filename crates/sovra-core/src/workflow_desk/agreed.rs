//! What a person has agreed to, and what they are asked before something new
//! runs.
//!
//! A workflow runs only as a person last put it to use. Pressing **Run**,
//! switching it on and **Make it live** each put it to use as it is now. When
//! it can then do something outside Sovra that the person has not agreed to,
//! the button asks once, with this.
//!
//! What is compared is the workflow as it is now with the version last agreed
//! to, and never with the change before it, so many small changes cannot add up
//! to something nobody was asked about.

use crate::time_zone::LocalZone;
use crate::workflows::{
    ActionCatalogue, Definition, NewInWorkflow, When, all_that_reaches_outside, new_outside_since,
};

/// Said under what is new when the workflow also starts by itself.
const LIVE_TOO: &str = "It will do this from now on when it starts by itself, too.";

/// What a person says yes to before a workflow runs, starts by itself or goes
/// live as it is now. There is none when nothing in it is new to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToAgree {
    /// They have never put this workflow to use.
    pub first: bool,
    /// It starts by itself already, so a yes also changes what does.
    pub goes_live: bool,
    /// What it will do that they have not agreed to, one sentence each. Never
    /// empty.
    pub sentences: Vec<String>,
    /// The folders and addresses those sentences have only the last name of,
    /// in full and in quotes.
    pub places: Vec<String>,
}

impl NewToAgree {
    /// The line over the sentences when **Run** or **Make it live** asks.
    pub const fn lead(&self) -> &'static str {
        if self.first {
            "The first time it runs, this will:"
        } else {
            "This is new since you last said yes:"
        }
    }

    /// The line over the sentences when the switch asks.
    pub const fn lead_of_the_switch(&self) -> &'static str {
        if self.first {
            "When it starts by itself, this will:"
        } else {
            self.lead()
        }
    }

    /// The line under the sentences, when there is one.
    pub fn also(&self) -> Option<&'static str> {
        self.goes_live.then_some(LIVE_TOO)
    }

    /// All of it on one line, for a chat and for a phone.
    pub fn words(&self) -> String {
        let mut words = self.lead().to_owned();
        for sentence in &self.sentences {
            words.push(' ');
            words.push_str(sentence);
        }
        if !self.places.is_empty() {
            words.push_str(" In full: ");
            words.push_str(&self.places.join(", "));
            words.push('.');
        }
        if let Some(also) = self.also() {
            words.push(' ');
            words.push_str(also);
        }
        words
    }
}

/// What the person agreed to, as far as it can be read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Agreed<'a> {
    /// They have never put it to use.
    Never,
    /// They have, and that version cannot be read any more. Nobody can say what
    /// is new, so all of it is.
    NotKnown,
    /// The workflow exactly as it is now.
    ToThis,
    To(&'a Definition),
}

/// What to ask before `now` runs. `on` says whether it starts by itself.
pub(super) fn new_to_agree(
    agreed: Agreed<'_>,
    now: &Definition,
    on: bool,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Option<NewToAgree> {
    let (first, new) = match agreed {
        Agreed::ToThis => return None,
        Agreed::Never => (true, all_that_reaches_outside(now, catalogue, zone)),
        Agreed::NotKnown => (false, all_that_reaches_outside(now, catalogue, zone)),
        Agreed::To(before) => (false, new_outside_since(before, now, catalogue, zone)),
    };
    let NewInWorkflow { sentences, places } = new;
    (!sentences.is_empty()).then_some(NewToAgree {
        first,
        goes_live: on,
        sentences,
        places,
    })
}

/// Whether a clock starts this workflow.
pub const fn starts_by_itself(definition: &Definition) -> bool {
    match definition.when {
        When::ByHand => false,
        When::AtATime { .. } => true,
    }
}
