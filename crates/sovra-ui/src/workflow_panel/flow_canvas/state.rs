//! What a step is doing, as the picture shows it: an icon and a word, never a
//! colour alone.

use gpui_kit::assets::IconName;
use sovra_core::workflows::{BoxKind, Mark};

/// How one step stands in a run, or in a **Try it**. The page that owns the
/// picture works this out from the run; the picture only shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepState {
    /// The run has not got this far.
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
    /// The person said no, or nobody answered in time.
    Refused,
    /// The run went another way and passed this step by.
    Skipped,
}

impl StepState {
    /// Every state, in the order a run usually meets them.
    pub const ALL: [Self; 11] = [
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
        Self::Skipped,
    ];

    /// The word on screen beside the state's icon.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::NotReached => "Not reached",
            Self::Waiting => "Waiting",
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::NeedsYou => "Needs you",
            Self::WouldDo => "Would do",
            Self::PutBack => "Put back",
            Self::CannotTell => "Cannot tell",
            Self::Refused => "Refused",
            Self::Skipped => "Skipped",
        }
    }

    pub(super) const fn icon(self) -> IconName {
        match self {
            Self::NotReached => IconName::CircleDashed,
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
            Self::Skipped => IconName::SkipForward,
        }
    }

    /// Which of the theme's meanings the icon takes its colour from. The word
    /// beside it always says the same thing in plain text.
    pub(super) const fn tone(self) -> Tone {
        match self {
            Self::NotReached | Self::Skipped | Self::WouldDo | Self::PutBack => Tone::Quiet,
            Self::Waiting | Self::Running => Tone::Active,
            Self::Done => Tone::Good,
            Self::Failed | Self::Refused => Tone::Bad,
            Self::NeedsYou | Self::CannotTell => Tone::Attention,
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

pub(super) const fn mark_icon(mark: Mark) -> IconName {
    match mark {
        Mark::CannotBeUndone => IconName::TriangleAlert,
        Mark::LeavesThisComputer => IconName::Globe,
        Mark::AsksYouFirst => IconName::UserCheck,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_state_has_its_own_word_and_its_own_icon() {
        let words: HashSet<&str> = StepState::ALL.iter().map(|state| state.words()).collect();
        assert_eq!(words.len(), StepState::ALL.len());
        let icons: HashSet<String> = StepState::ALL
            .iter()
            .map(|state| state.icon().path().to_string())
            .collect();
        assert_eq!(icons.len(), StepState::ALL.len());
        assert!(words.iter().all(|word| !word.is_empty()));
    }
}
