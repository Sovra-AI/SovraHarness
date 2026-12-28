//! The question before a test run.
//!
//! A test run changes and sends nothing, and it really looks: it reads the files and
//! folders a workflow names, looks things up in connected apps, and gives the AI what
//! was read. So the person is asked first about what of that is new to them, from the
//! same list as before a **Run** ([`WorkflowView::new_to_agree`]), cut down to what a
//! test run does.
//!
//! - Whatever they agreed to by putting the workflow to use is not asked again.
//! - A yes covers a test run of the workflow exactly as it was read. After any change
//!   to it, what is new is asked about again.
//! - A yes to a test run is no yes to a run: it puts nothing to use, and **Run** asks
//!   its own question all the same.
//!
//! The yes is kept in the [`DeskRecord`]. [`DeskCommand::LetTryRead`] is the only way to
//! give it, and that is a person's command. Whatever starts a test run asks
//! [`may_try_now`](crate::workflow_runs::may_try_now), which refuses one while
//! [`WorkflowView::ask_before_try`] holds anything.

use super::DeskRecord;
use super::agreed::Agreed;
#[cfg(doc)]
use super::{DeskCommand, WorkflowView};
use crate::workflows::{ActionCatalogue, AskedFor, Asks, Definition, new_outside};

/// The line over [`WorkflowView::ask_before_try`](super::WorkflowView::ask_before_try).
pub const TEST_RUN_WILL: &str = "This test run will:";
/// The most letters of those sentences that are said where nothing can be agreed to.
const MOST_IN_A_REASON: usize = 600;

impl DeskRecord {
    /// What the person has to say yes to before a test run of `now`, one sentence
    /// each. Empty when there is nothing to ask.
    pub(super) fn asks_before_try(
        &self,
        now: &Definition,
        agreed: Agreed<'_>,
        catalogue: &ActionCatalogue,
    ) -> Vec<String> {
        if matches!(agreed, Agreed::ToThis) || self.test_allowed == Some(now.hash()) {
            return Vec::new();
        }
        let asks = Asks {
            about: AskedFor::TestRun,
            wrote: &|step, name| self.wrote(now, step, name),
        };
        new_outside(agreed.definition(now), now, catalogue, asks).sentences
    }

    /// The person said yes to all that [`WorkflowView::ask_before_try`] says of
    /// `now`. `agreed` is the version they last put to use, when there is one and it
    /// can be read. Returns whether that is news.
    ///
    /// [`WorkflowView::ask_before_try`]: super::WorkflowView::ask_before_try
    pub fn let_try_read(
        &mut self,
        now: &Definition,
        agreed: Option<&Definition>,
        catalogue: &ActionCatalogue,
    ) -> bool {
        let agreed = agreed.map_or(Agreed::NotKnown, Agreed::To);
        let news = !self.asks_before_try(now, agreed, catalogue).is_empty();
        if news {
            self.test_allowed = Some(now.hash());
        }
        news
    }

    /// Notes nothing any more: a test run asks about every folder that is new,
    /// whoever chose it.
    // Only so that the window's tests from before still compile.
    pub const fn note_folders_chosen(
        &mut self,
        _before: &Definition,
        _after: &Definition,
        _catalogue: &ActionCatalogue,
    ) -> bool {
        false
    }
}

/// Why a test run waits for the person's yes to `ask`, where that yes cannot be
/// given: on a phone. `None` when nothing is asked.
pub fn waits_for_a_yes(ask: &[String]) -> Option<String> {
    if ask.is_empty() {
        return None;
    }
    let mut words = TEST_RUN_WILL.to_owned();
    let mut left = MOST_IN_A_REASON;
    let mut said = 0;
    for sentence in ask {
        let Some(after) = left.checked_sub(sentence.chars().count()) else {
            break;
        };
        left = after;
        said += 1;
        words.push(' ');
        words.push_str(sentence);
    }
    Some(match (said, ask.len() - said) {
        (_, 0) => format!("{words} Say yes to that on your computer first."),
        (0, _) => "This test run will do more than fits here. Read it and say yes to it on your \
                   computer first."
            .to_owned(),
        (_, 1) => format!("{words} And 1 more thing. Say yes to that on your computer first."),
        (_, more) => {
            format!("{words} And {more} more things. Say yes to that on your computer first.")
        }
    })
}

#[cfg(test)]
#[path = "first_try_tests.rs"]
mod tests;
