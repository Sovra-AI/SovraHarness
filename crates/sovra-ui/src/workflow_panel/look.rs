//! How a workflow looks, wherever it is drawn: the tile and the colour of each
//! kind of step, the chip for something an earlier step gives, and the sign of
//! how a step went.
//!
//! One table each, so that a step looks the same on the board, in the list it
//! is chosen from, in the chat and on the Workflows page. A colour is never
//! the only sign: the icon and the words beside it say the same.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div,
};
use sovra_core::workflows::{CardKind, Hue, Piece, StepState};

use super::parts::shown;
use crate::design::{self, KindTone, SovraStyled as _, TextRole};

/// The icon of a kind of step.
pub(crate) const fn card_icon(kind: CardKind) -> IconName {
    match kind {
        CardKind::Say => IconName::MessageCircle,
        CardKind::Ask => IconName::MessageCircleQuestionMark,
        CardKind::Note => IconName::StickyNote,
        CardKind::Notify => IconName::Bell,
        CardKind::AskAi => IconName::Sparkles,
        CardKind::AiDecides => IconName::Bot,
        CardKind::ReadFile => IconName::FileText,
        CardKind::LookInFolder => IconName::FolderOpen,
        CardKind::CopyFile => IconName::Copy,
        CardKind::MoveFile => IconName::FolderInput,
        CardKind::MakeFolder => IconName::FolderPlus,
        CardKind::App => IconName::Plug,
        CardKind::Path => IconName::Split,
        CardKind::Wait => IconName::Hourglass,
        CardKind::Stop => IconName::OctagonX,
        CardKind::Unknown => IconName::CircleQuestionMark,
    }
}

/// The icon of what starts a workflow.
pub(crate) const fn start_icon(by_hand: bool) -> IconName {
    if by_hand {
        IconName::Hand
    } else {
        IconName::CalendarClock
    }
}

pub(crate) fn tone(hue: Hue, cx: &App) -> KindTone {
    let kinds = design::tokens(cx).board.kinds;
    match hue {
        Hue::Talk => kinds.talk,
        Hue::Ask => kinds.ask,
        Hue::Ai => kinds.ai,
        Hue::File => kinds.file,
        Hue::App => kinds.app,
        Hue::Flow => kinds.flow,
        Hue::Start => kinds.start,
        Hue::Stop => kinds.stop,
    }
}

/// What a tile shows: an icon, or the first letter of a connected app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Face {
    Icon(IconName),
    Letter(SharedString),
}

impl Face {
    /// The face of a step of `kind`, which is in the app `app` when it is in one.
    pub(crate) fn of(kind: CardKind, app: Option<&str>) -> Self {
        if kind == CardKind::App
            && let Some(letter) = app.and_then(first_letter)
        {
            return Self::Letter(letter);
        }
        Self::Icon(card_icon(kind))
    }
}

fn first_letter(name: &str) -> Option<SharedString> {
    let letter = name.chars().find(|letter| letter.is_alphanumeric())?;
    Some(SharedString::from(
        letter.to_uppercase().collect::<String>(),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TileSize {
    /// On a card.
    Card,
    /// In a list, a pill or a row of them.
    Small,
}

/// The rounded square that stands for a kind of step.
pub(crate) fn tile(face: &Face, hue: Hue, size: TileSize, cx: &App) -> Div {
    let t = design::tokens(cx);
    let tone = tone(hue, cx);
    let (side, radius, icon) = match size {
        TileSize::Card => (t.board.tile, t.board.tile_radius, t.board.icon),
        TileSize::Small => (
            t.board.tile_small,
            t.board.tile_small_radius,
            t.board.icon_small,
        ),
    };
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(side)
        .rounded(radius)
        .bg(tone.tile)
        .text_color(tone.ink)
        .child(match face {
            Face::Icon(name) => Icon::new(*name)
                .size(icon)
                .text_color(tone.ink)
                .into_any_element(),
            Face::Letter(letter) => div()
                .sovra_text(
                    match size {
                        TileSize::Card => TextRole::Item,
                        TileSize::Small => TextRole::Detail,
                    },
                    cx,
                )
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone.ink)
                .child(letter.clone())
                .into_any_element(),
        })
}

/// The sign of a workflow that speaks in a chat, where a helper has its face.
pub(crate) fn speaker(cx: &App) -> Div {
    let t = design::tokens(cx);
    div()
        .flex()
        .flex_shrink_0()
        .justify_center()
        .w(t.chat.avatar)
        // Round, as every mark in a conversation is.
        .child(
            tile(
                &Face::Icon(IconName::Workflow),
                Hue::Start,
                TileSize::Small,
                cx,
            )
            .rounded(t.radius.pill),
        )
}

/// A card about a workflow in a chat: what is planned, and what it needs.
pub(crate) fn chat_card(cx: &App) -> Div {
    let t = design::tokens(cx);
    let b = &t.board;
    v_flex()
        .w_full()
        .min_w_0()
        .max_w(t.layout.card_max_width)
        .gap(t.space.medium)
        .p(t.space.medium)
        .rounded(b.card_radius)
        .border_1()
        .border_color(b.line)
        .bg(b.surface)
        .shadow(b.card_shadow.clone())
}

/// Something an earlier step gives, inside a line of words.
pub(crate) fn chip(words: impl Into<SharedString>, hue: Hue, cx: &App) -> Div {
    let t = design::tokens(cx);
    let tone = tone(hue, cx);
    div()
        .min_w_0()
        .max_w_full()
        .truncate()
        .px(t.space.compact)
        .rounded(t.board.chip_radius)
        .bg(tone.chip)
        .text_color(tone.ink)
        .child(shown(words))
}

/// A line of words with its chips. It wraps between words, as one sentence.
pub(crate) fn line(pieces: &[Piece], cx: &App) -> Vec<AnyElement> {
    let mut parts = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Words(words) => {
                let words = shown(words.clone());
                parts.extend(words.split_inclusive(char::is_whitespace).map(|word| {
                    // A space at the end of a word is drawn: it is all
                    // that keeps two words apart here.
                    div()
                        .child(SharedString::from(
                            word.replace(char::is_whitespace, "\u{a0}"),
                        ))
                        .into_any_element()
                }));
            }
            Piece::Chip { words, hue } => {
                parts.push(chip(words.clone(), *hue, cx).into_any_element());
            }
        }
    }
    parts
}

/// The same on one row: what has no room there ends in "…".
pub(crate) fn short_line(pieces: &[Piece], cx: &App) -> Vec<AnyElement> {
    let on_the_row = |piece: &Piece| match piece {
        // A space at either end is drawn: it is all that keeps words and a chip apart.
        Piece::Words(words) => div()
            .min_w_0()
            .truncate()
            .child(SharedString::from(
                shown(words.clone()).replace(char::is_whitespace, "\u{a0}"),
            ))
            .into_any_element(),
        Piece::Chip { words, hue } => chip(words.clone(), *hue, cx).into_any_element(),
    };
    pieces.iter().map(on_the_row).collect()
}

/// The sign of how a step stands in a run. The words beside it are the run's
/// own ([`StepState::words`]).
pub(crate) const fn state_icon(state: StepState) -> IconName {
    match state {
        StepState::NotYet | StepState::NotReached => IconName::CircleDashed,
        StepState::Waiting => IconName::Clock,
        // The turning loader means "busy" everywhere in Sovra.
        StepState::Running => IconName::LoaderCircle,
        StepState::Done => IconName::Check,
        StepState::Failed => IconName::X,
        StepState::NeedsYou => IconName::Hand,
        StepState::WouldDo => IconName::Eye,
        StepState::PutBack => IconName::Undo2,
        StepState::CannotTell => IconName::CircleQuestionMark,
        StepState::Refused => IconName::Ban,
        StepState::SaidNo => IconName::ThumbsDown,
        StepState::NobodyAnswered => IconName::MessageCircleOff,
        StepState::Skipped => IconName::SkipForward,
    }
}

/// How a step stands, in one of a few meanings the theme has a colour for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    Quiet,
    Active,
    Good,
    Bad,
    /// The person has to look, or to answer.
    You,
}

pub(crate) const fn meaning(state: StepState) -> Meaning {
    match state {
        // A person's own no is their choice and no fault.
        StepState::NotYet
        | StepState::NotReached
        | StepState::Skipped
        | StepState::WouldDo
        | StepState::PutBack
        | StepState::SaidNo => Meaning::Quiet,
        StepState::Waiting | StepState::Running => Meaning::Active,
        StepState::Done => Meaning::Good,
        StepState::Failed | StepState::Refused => Meaning::Bad,
        StepState::NeedsYou | StepState::CannotTell | StepState::NobodyAnswered => Meaning::You,
    }
}

/// The colour of a meaning and the soft one behind it.
pub(crate) fn meaning_ink(meaning: Meaning, cx: &App) -> (Hsla, Hsla) {
    let t = design::tokens(cx);
    let b = &t.board;
    match meaning {
        Meaning::Quiet => (t.text_secondary, b.hover),
        Meaning::Active => (cx.theme().link, b.accent_soft),
        Meaning::Good => (b.done, b.done_soft),
        Meaning::Bad => (b.failed, b.failed_soft),
        Meaning::You => (b.you, b.you_soft),
    }
}

/// The small round sign at the end of a card.
pub(crate) fn state_mark(state: StepState, cx: &App) -> AnyElement {
    round_sign(state_icon(state), meaning(state), cx).into_any_element()
}

/// A round sign with an icon in it. What turns has no disc behind it.
pub(crate) fn round_sign(icon: IconName, meaning: Meaning, cx: &App) -> Div {
    let t = design::tokens(cx);
    let (ink, behind) = meaning_ink(meaning, cx);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(t.board.mark)
        .rounded_full()
        .bg(if icon == IconName::LoaderCircle {
            cx.theme().transparent
        } else {
            behind
        })
        .child(design::status_icon(icon, |icon| {
            icon.size(t.board.icon_small)
                .flex_shrink_0()
                .text_color(ink)
        }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const STATES: [StepState; 14] = [
        StepState::NotYet,
        StepState::NotReached,
        StepState::Waiting,
        StepState::Running,
        StepState::Done,
        StepState::Failed,
        StepState::NeedsYou,
        StepState::WouldDo,
        StepState::PutBack,
        StepState::CannotTell,
        StepState::Refused,
        StepState::SaidNo,
        StepState::NobodyAnswered,
        StepState::Skipped,
    ];

    const KINDS: [CardKind; 16] = [
        CardKind::Say,
        CardKind::Ask,
        CardKind::Note,
        CardKind::Notify,
        CardKind::AskAi,
        CardKind::AiDecides,
        CardKind::ReadFile,
        CardKind::LookInFolder,
        CardKind::CopyFile,
        CardKind::MoveFile,
        CardKind::MakeFolder,
        CardKind::App,
        CardKind::Path,
        CardKind::Wait,
        CardKind::Stop,
        CardKind::Unknown,
    ];

    #[test]
    fn no_two_things_look_the_same_without_their_colour() {
        let kinds: HashSet<String> = KINDS
            .iter()
            .map(|kind| format!("{:?}", card_icon(*kind)))
            .collect();
        assert_eq!(kinds.len(), KINDS.len());
        let words: HashSet<&str> = STATES.iter().map(|state| state.words()).collect();
        assert_eq!(words.len(), STATES.len());
        // The two states nothing has happened in are told apart by their words.
        let signs: HashSet<String> = STATES
            .iter()
            .map(|state| format!("{:?}", state_icon(*state)))
            .collect();
        assert_eq!(signs.len(), STATES.len() - 1);
    }

    #[test]
    fn a_persons_own_no_is_not_marked_as_something_that_went_wrong() {
        for state in [StepState::SaidNo, StepState::Skipped, StepState::NotReached] {
            assert_eq!(meaning(state), Meaning::Quiet, "{state:?}");
        }
        for state in [StepState::Failed, StepState::Refused] {
            assert_eq!(meaning(state), Meaning::Bad, "{state:?}");
        }
    }

    #[test]
    fn an_app_is_known_by_its_first_letter() {
        let letter = |app| Face::of(CardKind::App, app);
        assert_eq!(letter(Some("notion")), Face::Letter("N".into()));
        assert_eq!(
            letter(Some("  \u{201c}éclair\u{201d}")),
            Face::Letter("É".into())
        );
        // An app that is not here, or with no letter in its name, has the plug.
        assert_eq!(letter(None), Face::Icon(IconName::Plug));
        assert_eq!(letter(Some("***")), Face::Icon(IconName::Plug));
        // The letter is for apps alone.
        assert_eq!(
            Face::of(CardKind::Say, Some("Notion")),
            Face::Icon(IconName::MessageCircle)
        );
    }
}
