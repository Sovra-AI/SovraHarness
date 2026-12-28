//! What a step is doing, as the picture shows it: an icon and a word, never a
//! colour alone.

use gpui_kit::assets::IconName;
// The state of a step in a run, as `sovra-core` reads it from the journal.
// Named apart from this module's own `StepState`, which has the same states
// and adds how each one looks.
use sovra_core::workflows::StepState as RunStepState;
use sovra_core::workflows::{BoxKind, Mark, StepApp};

/// How one step stands in a run, or in a **Try it**. The page that owns the
/// picture works this out from the run; the picture only shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepState {
    /// The run is going and has not got this far.
    NotYet,
    /// The run is over and never got this far.
    NotReached,
    /// Its turn has come and it is waiting, for a time or for something else.
    Waiting,
    Running,
    Done,
    Failed,
    /// It is waiting for the person to answer.
    NeedsYou,
    /// **Try it** only: what the step would do, without doing it.
    WouldDo,
    /// It was done and then undone.
    PutBack,
    /// Sovra cannot tell whether this happened.
    CannotTell,
    /// Sovra did not allow it.
    Refused,
    /// A person said no.
    SaidNo,
    /// Nobody answered in time.
    NobodyAnswered,
    /// The run went another way and passed this step by.
    Skipped,
}

impl StepState {
    /// Every state, in the order a run usually meets them.
    pub const ALL: [Self; 14] = [
        Self::NotYet,
        Self::NotReached,
        Self::Waiting,
        Self::Running,
        Self::Done,
        Self::Failed,
        Self::NeedsYou,
        Self::WouldDo,
        Self::PutBack,
        Self::CannotTell,
        Self::Refused,
        Self::SaidNo,
        Self::NobodyAnswered,
        Self::Skipped,
    ];

    /// The word on screen beside the state's icon. Every state has the words
    /// the run's own view gives it, so the picture and the list of runs
    /// cannot name one state two ways.
    #[must_use]
    pub fn words(self) -> &'static str {
        self.in_a_run().words()
    }

    /// This state as the run view in `sovra-core` names it. Every state has
    /// one there: "would do" is the state of a step a trial run only showed.
    const fn in_a_run(self) -> RunStepState {
        match self {
            Self::NotYet => RunStepState::NotYet,
            Self::NotReached => RunStepState::NotReached,
            Self::Waiting => RunStepState::Waiting,
            Self::Running => RunStepState::Running,
            Self::Done => RunStepState::Done,
            Self::Failed => RunStepState::Failed,
            Self::NeedsYou => RunStepState::NeedsYou,
            Self::WouldDo => RunStepState::WouldDo,
            Self::PutBack => RunStepState::PutBack,
            Self::CannotTell => RunStepState::CannotTell,
            Self::Refused => RunStepState::Refused,
            Self::SaidNo => RunStepState::SaidNo,
            Self::NobodyAnswered => RunStepState::NobodyAnswered,
            Self::Skipped => RunStepState::Skipped,
        }
    }

    pub(in crate::workflow_panel) const fn icon(self) -> IconName {
        match self {
            Self::NotYet | Self::NotReached => IconName::CircleDashed,
            Self::Waiting => IconName::Clock,
            // The turning loader means "busy" everywhere in Sovra.
            Self::Running => IconName::LoaderCircle,
            Self::Done => IconName::CircleCheck,
            Self::Failed => IconName::CircleX,
            Self::NeedsYou => IconName::Hand,
            Self::WouldDo => IconName::Eye,
            Self::PutBack => IconName::Undo2,
            Self::CannotTell => IconName::CircleQuestionMark,
            Self::Refused => IconName::Ban,
            Self::SaidNo => IconName::ThumbsDown,
            Self::NobodyAnswered => IconName::MessageCircleOff,
            Self::Skipped => IconName::SkipForward,
        }
    }

    /// Which of the theme's meanings the icon takes its colour from. The word
    /// beside it always says the same thing in plain text.
    pub(super) const fn tone(self) -> Tone {
        match self {
            // A person's own no is their choice and no fault.
            Self::NotYet
            | Self::NotReached
            | Self::Skipped
            | Self::WouldDo
            | Self::PutBack
            | Self::SaidNo => Tone::Quiet,
            Self::Waiting | Self::Running => Tone::Active,
            Self::Done => Tone::Good,
            Self::Failed | Self::Refused => Tone::Bad,
            Self::NeedsYou | Self::CannotTell | Self::NobodyAnswered => Tone::Attention,
        }
    }
}

/// What `sovra_core::workflows::run_view` says of a step, as the picture
/// shows it. Every state of a run has a state here with the same words.
impl From<RunStepState> for StepState {
    fn from(state: RunStepState) -> Self {
        match state {
            RunStepState::NotYet => Self::NotYet,
            RunStepState::NotReached => Self::NotReached,
            RunStepState::Waiting => Self::Waiting,
            RunStepState::Running => Self::Running,
            RunStepState::Done => Self::Done,
            RunStepState::Failed => Self::Failed,
            RunStepState::NeedsYou => Self::NeedsYou,
            RunStepState::WouldDo => Self::WouldDo,
            RunStepState::PutBack => Self::PutBack,
            RunStepState::CannotTell => Self::CannotTell,
            RunStepState::Refused => Self::Refused,
            RunStepState::SaidNo => Self::SaidNo,
            RunStepState::NobodyAnswered => Self::NobodyAnswered,
            RunStepState::Skipped => Self::Skipped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Quiet,
    Active,
    Good,
    Bad,
    Attention,
}

pub(super) const fn kind_icon(kind: BoxKind) -> IconName {
    match kind {
        BoxKind::When => IconName::Zap,
        BoxKind::Do => IconName::Play,
        BoxKind::AskMeFirst => IconName::MessageCircleQuestionMark,
        BoxKind::If => IconName::Split,
        BoxKind::Wait => IconName::Hourglass,
        BoxKind::Stop => IconName::CircleStop,
    }
}

/// The sign of a step in a connected app: a plug, which no kind of step has. One whose
/// app is not here has its own, so that the two are told apart without their words.
pub(super) const fn app_icon(app: &StepApp) -> IconName {
    match app {
        StepApp::Named(_) => IconName::Plug,
        StepApp::NotHere => IconName::Unplug,
    }
}

pub(super) const fn mark_icon(mark: Mark) -> IconName {
    match mark {
        Mark::CannotBeUndone => IconName::TriangleAlert,
        Mark::LeavesThisComputer => IconName::Globe,
        Mark::ReadByYourAi => IconName::Bot,
        Mark::AsksYouFirst => IconName::UserCheck,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_state_has_its_own_word_and_every_two_seen_together_their_own_icon() {
        let words: HashSet<&str> = StepState::ALL.iter().map(|state| state.words()).collect();
        assert_eq!(words.len(), StepState::ALL.len());
        let icons: HashSet<String> = StepState::ALL
            .iter()
            .map(|state| state.icon().path().to_string())
            .collect();
        // One icon stands for a step the run has not come to, whether it
        // still may or never will. A run is going or it is over, so the two
        // are never in one picture.
        let path = |state: StepState| state.icon().path().to_string();
        assert_eq!(path(StepState::NotYet), path(StepState::NotReached));
        assert_eq!(icons.len(), StepState::ALL.len() - 1);
        assert!(words.iter().all(|word| !word.is_empty()));
    }

    #[test]
    fn every_state_of_a_run_is_shown_as_the_state_with_the_same_words() {
        let of_a_run = [
            RunStepState::NotYet,
            RunStepState::NotReached,
            RunStepState::Waiting,
            RunStepState::Running,
            RunStepState::Done,
            RunStepState::Failed,
            RunStepState::NeedsYou,
            // The state of a step a trial run showed and did not do.
            RunStepState::WouldDo,
            RunStepState::PutBack,
            RunStepState::CannotTell,
            RunStepState::Refused,
            RunStepState::SaidNo,
            RunStepState::NobodyAnswered,
            RunStepState::Skipped,
        ];
        let mut shown = HashSet::new();
        for state in of_a_run {
            let here = StepState::from(state);
            assert_eq!(here.words(), state.words(), "{state:?}");
            assert_eq!(here.in_a_run(), state);
            shown.insert(here);
        }
        // Each state of a run is shown as its own, and the picture has no
        // state a run cannot be in.
        assert_eq!(shown.len(), of_a_run.len());
        let only_here: Vec<StepState> = StepState::ALL
            .into_iter()
            .filter(|state| !shown.contains(state))
            .collect();
        assert_eq!(only_here, []);
        assert_eq!(StepState::from(RunStepState::WouldDo), StepState::WouldDo);
        assert_eq!(StepState::WouldDo.words(), "Would do");
        assert_eq!(StepState::Failed.words(), "Did not work");
    }
}
