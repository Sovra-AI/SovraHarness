//! Which helpers a sign-in is under way for, and which were turned away by a real
//! request. Every word about a helper's account passes through here before it is
//! shown, so a routine look at the helpers can neither end a sign-in the person
//! is in the middle of nor call a helper ready that has just refused a request.

use std::collections::{HashMap, HashSet};

use sovra_core::code::engine::EngineSignIn;
use tokio::task::AbortHandle;

/// What the page is told after something was learnt about a helper's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Show {
    /// Nothing new: what is shown stays.
    Nothing,
    /// Where its sign-in stands now; `None` when somebody is signed in.
    Stands(Option<EngineSignIn>),
}

/// One press of **Sign in**, told apart from an earlier one for the same helper.
pub(super) type Press = u64;

#[derive(Default)]
pub(super) struct SignIns {
    /// Helpers a sign-in is under way for, with the task that asks the helper
    /// itself while that part runs.
    running: HashMap<&'static str, (Press, Option<AbortHandle>)>,
    /// Helpers that turned a real request away because nobody is signed in. That
    /// says more than an empty conversation the helper agreed to open.
    refused: HashSet<&'static str>,
    presses: Press,
}

impl SignIns {
    /// A press of **Sign in**. `None` when one is under way already.
    pub(super) fn begin(&mut self, engine: &'static str) -> Option<Press> {
        if self.running.contains_key(engine) {
            return None;
        }
        self.presses += 1;
        self.running.insert(engine, (self.presses, None));
        Some(self.presses)
    }

    /// The task that asks the helper, so [`Self::cancel`] can stop it.
    pub(super) fn asking(&mut self, engine: &'static str, press: Press, task: AbortHandle) {
        match self.running.get_mut(engine) {
            Some((current, handle)) if *current == press => *handle = Some(task),
            // Stopped before the task was known: it must not run on.
            Some(_) | None => task.abort(),
        }
    }

    /// Whether `press` is the sign-in under way for `engine`. Word from one the
    /// person stopped is not acted on.
    pub(super) fn current(&self, engine: &str, press: Press) -> bool {
        self.running
            .get(engine)
            .is_some_and(|(current, _)| *current == press)
    }

    pub(super) fn under_way(&self, engine: &str) -> Option<Press> {
        self.running.get(engine).map(|(press, _)| *press)
    }

    pub(super) fn busy(&self) -> Vec<&'static str> {
        self.running.keys().copied().collect()
    }

    /// Whether a real request was turned away and no sign-in has worked since.
    pub(super) fn was_refused(&self, engine: &str) -> bool {
        self.refused.contains(engine)
    }

    /// A routine look asked the helper whether somebody is signed in. Returns what
    /// to show.
    pub(super) fn checked(&self, engine: &str, sign_in: Option<EngineSignIn>) -> Show {
        if self.running.contains_key(engine) {
            // The sign-in under way says how it ended by itself.
            return Show::Nothing;
        }
        if sign_in.is_none() && self.refused.contains(engine) {
            // It opened an empty conversation, and refused real work before.
            return Show::Nothing;
        }
        Show::Stands(sign_in)
    }

    /// A real request ended: `refused` when the helper turned it away because
    /// nobody is signed in. Returns what to show.
    pub(super) fn request(&mut self, engine: &'static str, refused: bool) -> Show {
        if refused {
            self.refused.insert(engine);
        } else {
            self.refused.remove(engine);
        }
        if self.running.contains_key(engine) {
            return Show::Nothing;
        }
        Show::Stands(refused.then_some(EngineSignIn::Needed))
    }

    /// The sign-in `press` came to an end. Returns whether it was still the one
    /// under way; `signed_in` clears the mark a refused request left.
    pub(super) fn ended(&mut self, engine: &'static str, press: Press, signed_in: bool) -> bool {
        if !self.current(engine, press) {
            return false;
        }
        self.running.remove(engine);
        if signed_in {
            self.refused.remove(engine);
        }
        true
    }

    /// The person stopped the sign-in. Returns whether one was under way.
    pub(super) fn cancel(&mut self, engine: &str) -> bool {
        let Some((_, task)) = self.running.remove(engine) else {
            return false;
        };
        if let Some(task) = task {
            // Dropping what it holds stops the helper's program too.
            task.abort();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routine_look_cannot_end_a_sign_in_that_is_under_way() {
        let mut sign_ins = SignIns::default();
        // Before the press, what the look found is shown.
        assert_eq!(
            sign_ins.checked("codex", Some(EngineSignIn::Needed)),
            Show::Stands(Some(EngineSignIn::Needed))
        );
        let press = sign_ins.begin("codex").expect("the first press");
        assert_eq!(sign_ins.begin("codex"), None, "a second press waits");
        // The look started earlier answers now: it must not close the terminal.
        assert_eq!(
            sign_ins.checked("codex", Some(EngineSignIn::Needed)),
            Show::Nothing
        );
        assert_eq!(sign_ins.checked("codex", None), Show::Nothing);
        assert_eq!(sign_ins.request("codex", true), Show::Nothing);
        // Another helper is not held up by it.
        assert_eq!(sign_ins.checked("grok", None), Show::Stands(None));
        assert!(sign_ins.ended("codex", press, false));
        assert_eq!(
            sign_ins.checked("codex", Some(EngineSignIn::Needed)),
            Show::Stands(Some(EngineSignIn::Needed))
        );
    }

    #[test]
    fn a_helper_that_refused_real_work_is_not_called_ready_by_a_look() {
        let mut sign_ins = SignIns::default();
        assert_eq!(
            sign_ins.request("claude", true),
            Show::Stands(Some(EngineSignIn::Needed))
        );
        assert!(sign_ins.was_refused("claude"));
        // It agrees to open an empty conversation: that proves nothing.
        assert_eq!(sign_ins.checked("claude", None), Show::Nothing);
        assert_eq!(
            sign_ins.checked("claude", Some(EngineSignIn::Needed)),
            Show::Stands(Some(EngineSignIn::Needed))
        );
        // A sign-in that did not work leaves the mark.
        let press = sign_ins.begin("claude").unwrap();
        assert!(sign_ins.ended("claude", press, false));
        assert!(sign_ins.was_refused("claude"));
        // One that worked clears it, and so does a request the helper took.
        let press = sign_ins.begin("claude").unwrap();
        assert!(sign_ins.ended("claude", press, true));
        assert!(!sign_ins.was_refused("claude"));
        assert_eq!(sign_ins.checked("claude", None), Show::Stands(None));
        sign_ins.request("claude", true);
        assert_eq!(sign_ins.request("claude", false), Show::Stands(None));
        assert!(!sign_ins.was_refused("claude"));
    }

    #[tokio::test]
    async fn a_stopped_sign_in_ends_its_task_and_can_be_started_again() {
        let mut sign_ins = SignIns::default();
        assert!(!sign_ins.cancel("grok"), "nothing to stop");
        let first = sign_ins.begin("grok").unwrap();
        let waiting = tokio::runtime::Handle::current().spawn(std::future::pending::<()>());
        sign_ins.asking("grok", first, waiting.abort_handle());
        assert_eq!(sign_ins.under_way("grok"), Some(first));
        assert!(sign_ins.cancel("grok"));
        assert!(
            waiting.await.is_err_and(|error| error.is_cancelled()),
            "the helper is no longer waited for"
        );
        assert_eq!(sign_ins.under_way("grok"), None);
        // Word from the stopped one is not taken for the next.
        let second = sign_ins.begin("grok").expect("it can be pressed again");
        assert_ne!(first, second);
        assert!(!sign_ins.current("grok", first));
        assert!(!sign_ins.ended("grok", first, true));
        assert_eq!(sign_ins.under_way("grok"), Some(second));
        // A task that turns up for a stopped press is ended at once.
        let late = tokio::runtime::Handle::current().spawn(std::future::pending::<()>());
        sign_ins.asking("grok", first, late.abort_handle());
        assert!(late.await.is_err_and(|error| error.is_cancelled()));
    }

    #[tokio::test]
    async fn a_login_command_that_ends_badly_says_so_and_one_the_person_closed_does_not() {
        use crate::code::{LoginEnd, engine::Reach, sign_in_after};
        let engine = &sovra_core::code::engine::ENGINES[2];
        let reach = Reach {
            environment: None,
            home: None,
            spawner: tokio::runtime::Handle::current(),
            version: "test",
        };
        // The helper's own word is not asked for here: no program is started.
        let end = |worked, closed| LoginEnd {
            worked,
            closed,
            ask_helper: false,
        };
        let failed = sign_in_after(engine, &reach, end(false, false)).await;
        assert_eq!(
            failed,
            Some(EngineSignIn::Failed(
                sovra_core::code::engine::SIGN_IN_ENDED_EARLY.to_owned()
            ))
        );
        assert_eq!(
            failed.map(|failed| failed.words(engine)).as_deref(),
            Some(
                "Signing in to Grok didn't work: its sign-in ended before it was finished. Press Sign in to try again."
            )
        );
        assert_eq!(
            sign_in_after(engine, &reach, end(false, true)).await,
            Some(EngineSignIn::Needed),
            "closing it is the person's own choice, not a failure"
        );
        assert_eq!(sign_in_after(engine, &reach, end(true, false)).await, None);
    }
}
