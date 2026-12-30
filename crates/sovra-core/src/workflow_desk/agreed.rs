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

use std::collections::BTreeMap;

use super::DeskRecord;
use crate::workflows::{
    ActionCatalogue, AskedFor, Asks, Definition, NewInWorkflow, StepId, When, new_outside,
};

/// Said under what is new when the workflow also starts by itself.
const LIVE_TOO: &str = "It will do this from now on when it starts by itself, too.";
/// The most letters a question holds on a phone.
const MOST_ON_A_PHONE: usize = 2_000;
/// Why a phone cannot say yes to something it cannot show in full.
pub const TOO_LONG_FOR_A_PHONE: &str =
    "What is new in it is too long for a phone. Read all of it on your computer first.";

/// What a person says yes to before a workflow runs, starts by itself or goes
/// live as it is now. There is none when nothing in it is new to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToAgree {
    /// They have never put this workflow to use.
    pub first: bool,
    /// It starts by itself already, so a yes also changes what does.
    pub goes_live: bool,
    /// What it will do that they have not agreed to, one sentence each, which
    /// goes on after the line over it. Never empty.
    pub sentences: Vec<String>,
    /// The folders and addresses those sentences have only the last name of,
    /// in full and in quotes.
    pub places: Vec<String>,
    /// A text or a list in the sentences was too long to be said whole. The
    /// sentence says how much of it is missing.
    pub shortened: bool,
    /// The step in which all of such a sentence can be read, by the place of the
    /// sentence in the list.
    pub whole_in: BTreeMap<usize, StepId>,
}

impl NewToAgree {
    /// The line over the sentences when **Run** or **Make it live** asks.
    pub const fn lead(&self) -> &'static str {
        if self.first {
            "The first time it runs, this will:"
        } else {
            "This will now also:"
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
        self.under(self.lead())
    }

    /// The same when the switch asks.
    pub fn words_of_the_switch(&self) -> String {
        self.under(self.lead_of_the_switch())
    }

    /// The same for a phone, or `None` when a phone cannot show all of it: a
    /// text in it is shortened, or it is longer than one question can be there.
    /// Nobody says yes to words they were not shown, so the yes is then given on
    /// the computer ([`TOO_LONG_FOR_A_PHONE`]).
    pub fn words_on_a_phone(&self, switch: bool) -> Option<String> {
        let words = if switch {
            self.words_of_the_switch()
        } else {
            self.words()
        };
        (!self.shortened && words.chars().count() <= MOST_ON_A_PHONE).then_some(words)
    }

    fn under(&self, lead: &str) -> String {
        let mut words = lead.to_owned();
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

impl<'a> Agreed<'a> {
    /// The workflow they agreed to, when it can be read. `now` is the workflow
    /// as it is.
    pub(super) const fn definition(self, now: &'a Definition) -> Option<&'a Definition> {
        match self {
            Self::Never | Self::NotKnown => None,
            Self::ToThis => Some(now),
            Self::To(agreed) => Some(agreed),
        }
    }
}

/// What to ask before `now` runs, for the workflow `record` is about.
pub(super) fn new_to_agree(
    agreed: Agreed<'_>,
    now: &Definition,
    record: &DeskRecord,
    catalogue: &ActionCatalogue,
) -> Option<NewToAgree> {
    if matches!(agreed, Agreed::ToThis) {
        return None;
    }
    let asks = Asks {
        about: AskedFor::Run,
        wrote: &|step, name| record.wrote(now, step, name),
    };
    let NewInWorkflow {
        sentences,
        places,
        cut,
        whole_in,
    } = new_outside(agreed.definition(now), now, catalogue, asks);
    (!sentences.is_empty()).then_some(NewToAgree {
        first: matches!(agreed, Agreed::Never),
        goes_live: record.on,
        sentences,
        places,
        shortened: cut,
        whole_in,
    })
}

/// Whether a clock starts this workflow.
pub const fn starts_by_itself(definition: &Definition) -> bool {
    match definition.when {
        When::ByHand => false,
        When::AtATime { .. } => true,
    }
}
