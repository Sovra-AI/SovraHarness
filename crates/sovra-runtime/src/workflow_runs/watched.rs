//! Which run the window watches: the one its person opened or started last.
//!
//! A start takes a while, and its answer is taken up after whatever the
//! person did in the meantime. So each opening and each start is numbered
//! when it is asked for, and a run that has started is watched only when
//! nothing asked for later is watched already.

use sovra_core::workflows::RunId;

/// When the person asked for a start, among everything they asked to see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) struct Turn(u64);

#[derive(Debug, Default)]
pub(super) struct Watched {
    run: Option<RunId>,
    /// Which turn set it. A start that came to nothing sets none, so it does
    /// not keep out the one before it.
    set_by: Turn,
    last: Turn,
}

impl Watched {
    pub(super) fn run(&self) -> Option<&RunId> {
        self.run.as_ref()
    }

    /// The person opened `run`.
    pub(super) fn open(&mut self, run: RunId) {
        self.set_by = self.start();
        self.run = Some(run);
    }

    /// The person started something at the window. Give the turn back to
    /// [`Self::started`] once there is a run.
    pub(super) fn start(&mut self) -> Turn {
        self.last = Turn(self.last.0 + 1);
        self.last
    }

    /// The start of `turn` gave `run`. Whether it is watched from now on.
    pub(super) fn started(&mut self, turn: Turn, run: RunId) -> bool {
        if turn < self.set_by {
            return false;
        }
        self.set_by = turn;
        self.run = Some(run);
        true
    }

    /// The watched run is not there any more.
    pub(super) fn gone(&mut self) {
        self.run = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str) -> RunId {
        RunId::from(name)
    }

    #[test]
    fn what_was_asked_for_last_is_watched_whichever_answer_comes_first() {
        // Two starts: the answers in the order of the presses, and the other
        // way round.
        for swapped in [false, true] {
            let mut watched = Watched::default();
            let (first, last) = (watched.start(), watched.start());
            let mut answers = [(first, run("first")), (last, run("last"))];
            if swapped {
                answers.reverse();
            }
            for (turn, run) in answers {
                watched.started(turn, run);
            }
            assert_eq!(watched.run(), Some(&run("last")), "swapped: {swapped}");
        }
        // A start, and then another run opened before it has started.
        let mut watched = Watched::default();
        let turn = watched.start();
        watched.open(run("opened"));
        assert!(!watched.started(turn, run("started")));
        assert_eq!(watched.run(), Some(&run("opened")));
        // A start after that is watched again.
        let turn = watched.start();
        assert!(watched.started(turn, run("started")));
        assert_eq!(watched.run(), Some(&run("started")));
    }

    #[test]
    fn a_start_that_comes_to_nothing_keeps_out_no_other() {
        let mut watched = Watched::default();
        let first = watched.start();
        let _skipped = watched.start();
        assert!(watched.started(first, run("first")));
        assert_eq!(watched.run(), Some(&run("first")));
    }

    #[test]
    fn a_run_that_is_gone_is_not_brought_back_by_an_older_start() {
        let mut watched = Watched::default();
        let older = watched.start();
        watched.open(run("opened"));
        watched.gone();
        assert!(!watched.started(older, run("older")));
        assert_eq!(watched.run(), None);
    }
}
