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
//! Nothing here opens anything.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::workflows::{ActionCall, ActionOutcome, ActionSpec, BuiltinAction, Value};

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
                return Some(format!("This step was not given \"{label}\"."));
            }
            None => {}
            Some(value) => {
                if let Some(why) = input.refuses(value) {
                    return Some(format!("\"{label}\" cannot be used, because {why}."));
                }
            }
        }
    }
    inputs
        .keys()
        .find(|name| !spec.inputs.contains_key(*name))
        .map(|name| {
            format!(
                "This step was given \"{name}\", which \"{}\" does not take.",
                spec.name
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
        | BuiltinAction::NoteRemove => false,
    }
}

/// What carries the file actions out on this computer.
///
/// Both methods block: they read and write a disk. A caller runs them where
/// blocking is allowed and gives up waiting at the call's deadline.
///
/// An implementation holds every rule the built-in actions are declared
/// with (the module that declares [`BuiltinAction`] spells them out): a
/// folder is opened by its full location and followed through no link, a file
/// is one name opened from the folder that is open, and nothing is written
/// over.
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
    /// A call that is not a file action is "did not happen".
    fn carry_out(&self, call: &ActionCall, watch: &CallWatch) -> ActionOutcome;

    /// Whether a call with `call.key` has already been carried out. It
    /// changes nothing in any folder.
    fn already_happened(&self, call: &ActionCall) -> ActionOutcome;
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
}
