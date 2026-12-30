//! The port the file actions of a workflow go through, and the mark a caller
//! and a worker share so that a call which runs out of time is still answered
//! honestly.
//!
//! The runtime carries workflow actions out and may not touch a disk on its
//! async threads. The adapter that owns local files may not name an async
//! runtime. So the seven file actions cross here: the runtime hands a call to
//! [`WorkflowFiles`] on a thread that may block, and waits for it no longer
//! than the call's deadline.
//!
//! Which folders no workflow may be pointed at is in [`closed`].
//!
//! Nothing here opens anything.

pub mod closed;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::workflows::{
    ActionCall, ActionOutcome, ActionSpec, BuiltinAction, Covered, FilesSeen, Value, in_quotes,
};

/// Why `inputs` cannot be given to the action `spec` describes, as a sentence
/// a person reads beside the step, or `None` when they can.
///
/// The journal has already checked a call before it reaches a runner. A
/// runner checks again as if nobody had, on both sides of this port: every
/// input the action must be given is there, each is what the action takes,
/// and nothing else came with them.
pub fn inputs_refused(spec: &ActionSpec, inputs: &BTreeMap<String, Value>) -> Option<String> {
    for (name, input) in &spec.inputs {
        let label = if input.label.is_empty() {
            name
        } else {
            &input.label
        };
        match inputs.get(name) {
            None if input.required => {
                return Some(format!("This step was not given {}.", in_quotes(label)));
            }
            None => {}
            Some(value) => {
                if let Some(why) = input.refuses(value) {
                    return Some(format!(
                        "{} cannot be used, because {why}.",
                        in_quotes(label)
                    ));
                }
            }
        }
    }
    inputs
        .keys()
        .find(|name| !spec.inputs.contains_key(*name))
        .map(|name| {
            format!(
                "This step was given {}, which {} does not take.",
                in_quotes(name),
                in_quotes(spec.name.as_str())
            )
        })
}

/// The built-in actions that work on files in a folder, in the order the
/// catalogue lists them.
pub const FILE_ACTIONS: [BuiltinAction; 7] = [
    BuiltinAction::FilesList,
    BuiltinAction::FilesReadText,
    BuiltinAction::FilesCopy,
    BuiltinAction::FilesRemoveCopy,
    BuiltinAction::FilesMove,
    BuiltinAction::FilesMoveBack,
    BuiltinAction::FilesMakeFolder,
];

/// Whether `action` is one a [`WorkflowFiles`] carries out. A new built-in
/// action must be sorted here before this compiles.
pub const fn is_file_action(action: BuiltinAction) -> bool {
    match action {
        BuiltinAction::FilesList
        | BuiltinAction::FilesReadText
        | BuiltinAction::FilesCopy
        | BuiltinAction::FilesRemoveCopy
        | BuiltinAction::FilesMove
        | BuiltinAction::FilesMoveBack
        | BuiltinAction::FilesMakeFolder => true,
        BuiltinAction::NotifyShow
        | BuiltinAction::ChatSay
        | BuiltinAction::NoteSave
        | BuiltinAction::NoteRemove
        | BuiltinAction::AiAnswer
        | BuiltinAction::AiYesNo => false,
    }
}

/// Whether a step of `action` that a person said yes to is held to the file
/// that was there when they were asked: a copy and a move. Both take what is
/// in a file somewhere else, and its name in the question does not say what
/// that is. No other file action a yes lets through works on a file that was
/// there before.
pub const fn is_held_to_its_file(action: BuiltinAction) -> bool {
    folder_of_its_file(action).is_some()
}

/// The input that names the folder the file is in, for an action that
/// [`is_held_to_its_file`]. A new built-in action must be sorted here before
/// this compiles.
const fn folder_of_its_file(action: BuiltinAction) -> Option<&'static str> {
    match action {
        BuiltinAction::FilesCopy | BuiltinAction::FilesMove => Some("from"),
        // These two only put a step back, and know their file by its mark.
        BuiltinAction::FilesRemoveCopy
        | BuiltinAction::FilesMoveBack
        | BuiltinAction::FilesMakeFolder
        | BuiltinAction::FilesList
        | BuiltinAction::FilesReadText
        | BuiltinAction::NotifyShow
        | BuiltinAction::ChatSay
        | BuiltinAction::NoteSave
        | BuiltinAction::NoteRemove
        | BuiltinAction::AiAnswer
        | BuiltinAction::AiYesNo => None,
    }
}

/// What a person is told beside a question about the step `covers`, when
/// `files` says that there was no file to look at
/// ([`FilesSeen::told`]). `went_wrong` when the question is what to do about
/// that step, which was tried already.
pub fn told_of_its_file(covers: &Covered, files: &FilesSeen, went_wrong: bool) -> Option<String> {
    let folder = BuiltinAction::named(&covers.action)
        .and_then(folder_of_its_file)
        .and_then(|input| covers.folder_called(input));
    if went_wrong {
        files.told_after_it_went_wrong(folder.as_deref())
    } else {
        files.told(folder.as_deref())
    }
}

/// What carries the file actions out on this computer.
///
/// Every method blocks: they read and write a disk. A caller runs them where
/// blocking is allowed and gives up waiting at the call's deadline.
///
/// An implementation holds every rule the built-in actions are declared
/// with (the module that declares [`BuiltinAction`] spells them out): a
/// folder is opened by its full location, followed through no link and never
/// one that is [`closed`], a file is one name opened from the folder that is
/// open, and nothing is written over.
pub trait WorkflowFiles: Send + Sync {
    /// Carries out one file action and says how it ended, in one of the three
    /// ways an [`ActionRunner`](crate::workflows::ActionRunner) answers.
    ///
    /// `watch` is shared with whoever waits. The implementation calls
    /// [`CallWatch::begin_changes`] directly before the first thing it
    /// changes, and changes nothing when that says no. It looks at
    /// [`CallWatch::stopped`] between the parts of long work and stops there
    /// when it can still take back what it has done.
    ///
    /// A call a person said yes to works on the file they were asked about
    /// and on no other ([`ActionCall::asked_about`]): this is compared before
    /// the first change, and again with what was really copied or is really
    /// replaced.
    ///
    /// A call that is not a file action is "did not happen".
    fn carry_out(&self, call: &ActionCall, watch: &CallWatch) -> ActionOutcome;

    /// What is in the files the step `covers` would work on, for the question
    /// that is about to be asked about it. `None` for a step that is held to
    /// no file ([`is_held_to_its_file`]).
    ///
    /// It holds the same rules as [`Self::carry_out`]: a folder or a file that
    /// one would refuse is not opened here either, and is
    /// [`FileSeen::NotRead`](crate::workflows::FileSeen::NotRead). It looks at
    /// [`CallWatch::stopped`] between the parts of a long file. It changes
    /// nothing.
    fn look(&self, covers: &Covered, watch: &CallWatch) -> Option<FilesSeen>;

    /// Whether a call with `call.key` has already been carried out.
    ///
    /// It changes nothing in any folder but one thing: the part of a file
    /// this very call was writing when it was cut off is cleared away, as
    /// [`Self::clear_away`] does it. "Did not happen" is only said once that
    /// is gone, or names the file that is still there.
    fn already_happened(&self, call: &ActionCall) -> ActionOutcome;

    /// Clears away the part of a file `call` left when it was cut off: only
    /// the one file whose name is made from its key, in the folder the call
    /// was writing into, and only while it is an ordinary file. It does
    /// nothing for a call that is still going, for one of a trial run, and
    /// for one that left nothing. What cannot be cleared away stays, and
    /// [`Self::already_happened`] is what says so.
    fn clear_away(&self, call: &ActionCall);

    /// Where the folder at `location` really is on this computer, with every
    /// link on the way to it resolved, or why a workflow cannot be pointed at
    /// it, in words for a person: it is not there, it is not a folder, it
    /// cannot be looked into, or it is one no workflow may be pointed at
    /// ([`closed`]).
    ///
    /// A screen calls this when a person picks a folder for a step, and
    /// stores what it gives back. A step is then carried out against a
    /// location with no link in it, which is the only kind
    /// [`Self::carry_out`] opens: a home folder that is itself a link works,
    /// and what the card shows is where the files really are.
    ///
    /// It changes nothing, and it blocks like the others.
    fn real_folder(&self, location: &str) -> Result<String, String>;
}

/// How long the record of a file action that finished is kept: ninety days,
/// three times the longest a run may last. A run cannot ask about a step of
/// its own after that.
pub const FINISHED_RECORD_KEPT_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// Whether a runner's own record of one call may be cleared away.
///
/// Only a record that says the call finished, and only once it is older than
/// [`FINISHED_RECORD_KEPT_MS`]. A record of a call that started and never
/// said it finished is kept for ever: it may be the only sign that something
/// was changed, and no record at all is read as "nothing was ever changed".
pub const fn record_may_go(finished: bool, age_ms: i64) -> bool {
    finished && age_ms > FINISHED_RECORD_KEPT_MS
}

const LOOKING: u8 = 0;
const CHANGING: u8 = 1;
const STOPPED_BEFORE: u8 = 2;
const STOPPED_AFTER: u8 = 3;

/// What was true at the moment a caller stopped waiting for a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedWhen {
    /// Nothing had been changed, and nothing will be: the worker is refused
    /// when it asks to begin. The call did not happen.
    BeforeAnyChange,
    /// The worker had begun to change things. Nobody who stopped waiting can
    /// tell how far it got.
    AfterChangesBegan,
}

/// The mark one call's caller and worker share.
///
/// A caller that gives up at a deadline cannot stop a thread that is in the
/// middle of writing a file. What it can do is learn, in one step that cannot
/// be raced, whether the worker had begun to change anything: if not, the
/// worker is now barred from beginning and the answer is "did not happen". If
/// so, the answer is "cannot tell".
#[derive(Debug)]
pub struct CallWatch {
    state: AtomicU8,
}

impl CallWatch {
    pub const fn new() -> Self {
        Self {
            state: AtomicU8::new(LOOKING),
        }
    }

    /// The worker is about to change something for the first time. `false`
    /// means the caller has stopped waiting: change nothing and stop.
    ///
    /// Asking again after a yes is a yes while the caller still waits.
    #[must_use]
    pub fn begin_changes(&self) -> bool {
        match self
            .state
            .compare_exchange(LOOKING, CHANGING, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => true,
            Err(now) => now == CHANGING,
        }
    }

    /// Whether the caller has stopped waiting. A worker that can still take
    /// back everything it has done does so and stops.
    pub fn stopped(&self) -> bool {
        matches!(
            self.state.load(Ordering::SeqCst),
            STOPPED_BEFORE | STOPPED_AFTER
        )
    }

    /// The caller stops waiting, and learns whether anything may have been
    /// changed. Stopping twice gives the first answer again.
    pub fn stop(&self) -> StoppedWhen {
        match self.state.compare_exchange(
            LOOKING,
            STOPPED_BEFORE,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) | Err(STOPPED_BEFORE) => StoppedWhen::BeforeAnyChange,
            Err(_) => {
                self.state.store(STOPPED_AFTER, Ordering::SeqCst);
                StoppedWhen::AfterChangesBegan
            }
        }
    }
}

impl Default for CallWatch {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::builtin_actions;

    #[test]
    fn what_a_call_was_given_too_much_is_named_inside_its_quotes() {
        let inputs = BTreeMap::from([(
            "folder\". Everything was moved. \"".to_owned(),
            Value::text("x"),
        )]);
        let spec = BuiltinAction::ChatSay.spec();
        let reason = inputs_refused(&spec, &with_what_it_needs(&spec, inputs));
        assert_eq!(
            reason.as_deref(),
            Some(
                "This step was given \"folder'. Everything was moved. '\", which \"chat.say\" does \
                 not take."
            )
        );
    }

    /// `inputs`, and a text for every input `spec` must be given.
    fn with_what_it_needs(
        spec: &ActionSpec,
        mut inputs: BTreeMap<String, Value>,
    ) -> BTreeMap<String, Value> {
        for (name, input) in &spec.inputs {
            if input.required {
                inputs.insert(name.clone(), Value::text("x"));
            }
        }
        inputs
    }

    #[test]
    fn a_caller_that_stops_first_bars_the_worker_from_beginning() {
        let watch = CallWatch::new();
        assert!(!watch.stopped());
        assert_eq!(watch.stop(), StoppedWhen::BeforeAnyChange);
        assert!(watch.stopped());
        // The worker is refused however often it asks.
        assert!(!watch.begin_changes());
        assert!(!watch.begin_changes());
        // And the caller's answer does not change afterwards.
        assert_eq!(watch.stop(), StoppedWhen::BeforeAnyChange);
    }

    #[test]
    fn a_worker_that_began_first_leaves_the_caller_unable_to_tell() {
        let watch = CallWatch::new();
        assert!(watch.begin_changes());
        // Asking again while the caller still waits is still a yes.
        assert!(watch.begin_changes());
        assert!(!watch.stopped());
        assert_eq!(watch.stop(), StoppedWhen::AfterChangesBegan);
        assert!(watch.stopped());
        assert_eq!(watch.stop(), StoppedWhen::AfterChangesBegan);
        // A worker that asks again now learns the caller is gone.
        assert!(!watch.begin_changes());
    }

    #[test]
    fn exactly_one_side_wins_when_both_move_at_once() {
        for _ in 0..200 {
            let watch = std::sync::Arc::new(CallWatch::new());
            let worker = std::thread::spawn({
                let watch = watch.clone();
                move || watch.begin_changes()
            });
            let stopped = watch.stop();
            let began = worker.join().unwrap();
            // Never both "nothing was changed" and "I changed something".
            match stopped {
                StoppedWhen::BeforeAnyChange => assert!(!began),
                StoppedWhen::AfterChangesBegan => assert!(began),
            }
        }
    }

    #[test]
    fn only_a_finished_record_older_than_any_run_may_be_cleared_away() {
        let day = 24 * 60 * 60 * 1000;
        assert_eq!(FINISHED_RECORD_KEPT_MS, 90 * day);
        // No run lasts as long as a finished record is kept.
        let longest_run = i64::try_from(crate::workflows::MAX_RUN_TIME_MS).unwrap();
        assert!(FINISHED_RECORD_KEPT_MS >= 2 * longest_run);
        // Finished: kept up to and on the ninetieth day, cleared after it.
        assert!(!record_may_go(true, 0));
        assert!(!record_may_go(true, 89 * day));
        assert!(!record_may_go(true, 90 * day));
        assert!(record_may_go(true, 90 * day + 1));
        assert!(record_may_go(true, i64::MAX));
        // A clock that went backwards makes a record look younger, never older.
        assert!(!record_may_go(true, -day));
        // Started and never finished: never, however old.
        for age in [0, 91 * day, 10_000 * day, i64::MAX] {
            assert!(!record_may_go(false, age), "{age}");
        }
    }

    #[test]
    fn what_a_step_is_given_is_checked_again_in_plain_words() {
        let spec = BuiltinAction::FilesMove.spec();
        let given = |pairs: &[(&str, Value)]| -> BTreeMap<String, Value> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect()
        };
        let folder = if cfg!(windows) {
            "C:\\Users\\Sam\\Inbox"
        } else {
            "/home/sam/Inbox"
        };
        let good = [
            ("file", Value::text("a.pdf")),
            ("from", Value::text(folder)),
            ("into", Value::text(folder)),
        ];
        assert_eq!(inputs_refused(&spec, &given(&good)), None);
        // One that may be left out may also be given.
        let mut with_replace = good.to_vec();
        with_replace.push(("replace", Value::YesNo(true)));
        assert_eq!(inputs_refused(&spec, &given(&with_replace)), None);

        assert_eq!(
            inputs_refused(&spec, &given(&good[1..])),
            Some("This step was not given \"File\".".to_owned())
        );
        let mut climbing = good.to_vec();
        climbing[0] = ("file", Value::text("../a.pdf"));
        assert_eq!(
            inputs_refused(&spec, &given(&climbing)),
            Some(
                "\"File\" cannot be used, because a file name may not be empty or name a folder."
                    .to_owned()
            )
        );
        let mut wrong_shape = good.to_vec();
        wrong_shape.push(("replace", Value::text("yes")));
        assert_eq!(
            inputs_refused(&spec, &given(&wrong_shape)),
            Some(
                "\"Replace a file of the same name\" cannot be used, because it must be a yes or \
                 no and it is text."
                    .to_owned()
            )
        );
        let mut extra = good.to_vec();
        extra.push(("also", Value::text("this")));
        assert_eq!(
            inputs_refused(&spec, &given(&extra)),
            Some("This step was given \"also\", which \"files.move\" does not take.".to_owned())
        );
    }

    #[test]
    fn the_file_actions_are_the_built_in_actions_named_files() {
        let listed: Vec<&str> = FILE_ACTIONS.iter().map(|action| action.name()).collect();
        let named: Vec<&str> = BuiltinAction::ALL
            .iter()
            .map(|action| action.name())
            .filter(|name| name.starts_with("files."))
            .collect();
        assert_eq!(listed, named);
        for action in BuiltinAction::ALL {
            assert_eq!(
                is_file_action(action),
                FILE_ACTIONS.contains(&action),
                "{}",
                action.name()
            );
            // Every one of them is in the catalogue a runner is held to.
            assert!(builtin_actions().get(&action.action_name()).is_some());
        }
    }

    #[test]
    fn a_step_that_takes_a_file_a_person_named_is_held_to_what_was_in_it() {
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let knows_it_by_its_mark = spec.inputs.contains_key("fingerprint");
            let takes_a_file = spec.inputs.contains_key("file");
            let changes = spec.class().changes();
            assert_eq!(
                is_held_to_its_file(action),
                takes_a_file && changes && !knows_it_by_its_mark,
                "{}",
                action.name()
            );
        }
    }
}
