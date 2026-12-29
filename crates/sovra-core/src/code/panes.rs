//! How the Code page shares its room: the sizes a person dragged its panes to, and
//! what each pane gets in the window there is. Sizes are in points, a sixteenth of
//! a rem, so they follow the text size; the page turns them into rems.

use serde::{Deserialize, Serialize};

/// Points in one rem.
pub const PER_REM: u16 = 16;
/// The least width the pane in the middle keeps while the others can still give way:
/// the design's `layout.content_min_width`.
pub const MAIN_WIDTH: u16 = 400;
/// The least height the session keeps above the terminal: a few lines of the
/// conversation and the message box. With the least terminal it fits the smallest
/// window, so nothing there has to be scrolled to.
pub const MAIN_HEIGHT: u16 = 180;
/// What one press of an arrow key moves an edge.
pub const STEP: u16 = 16;

/// A pane with an edge to drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pane {
    Projects,
    Files,
    /// The conversation beside an open file, or More beside the conversation.
    Chat,
    /// The project's own page while it runs, at the right.
    Live,
    /// The session's terminal, at the bottom.
    Terminal,
}

impl Pane {
    pub const ALL: [Self; 5] = [
        Self::Projects,
        Self::Files,
        Self::Chat,
        Self::Live,
        Self::Terminal,
    ];

    /// Its size until somebody drags it, and after a double click on its edge.
    pub const fn usual(self) -> u16 {
        match self {
            Self::Projects | Self::Files => 256,
            Self::Chat => 416,
            // Before the room is known; then half of it, see `PaneSizes::in_room`.
            Self::Live => 640,
            Self::Terminal => 288,
        }
    }

    pub const fn least(self) -> u16 {
        match self {
            Self::Projects | Self::Files => 176,
            // The page is one a phone could show.
            Self::Chat | Self::Live => 288,
            // Its buttons and the five lines a terminal has at least.
            Self::Terminal => 160,
        }
    }

    /// The most it can be dragged to, whatever the window.
    pub const fn most(self) -> u16 {
        match self {
            Self::Projects | Self::Files => 640,
            Self::Chat | Self::Live | Self::Terminal => 1_600,
        }
    }

    /// What the page and a screen reader call it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Projects => "Projects list",
            Self::Files => "Files",
            Self::Chat => "Side pane",
            Self::Live => "Running project",
            Self::Terminal => "Terminal",
        }
    }
}

/// The sizes a person chose; a pane that was never dragged keeps its usual one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneSizes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projects: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal: Option<u16>,
}

impl PaneSizes {
    fn slot(&mut self, pane: Pane) -> &mut Option<u16> {
        match pane {
            Pane::Projects => &mut self.projects,
            Pane::Files => &mut self.files,
            Pane::Chat => &mut self.chat,
            Pane::Live => &mut self.live,
            Pane::Terminal => &mut self.terminal,
        }
    }

    /// The size wanted for `pane`, within what it can ever have.
    pub fn wanted(mut self, pane: Pane) -> u16 {
        self.slot(pane)
            .unwrap_or(pane.usual())
            .clamp(pane.least(), pane.most())
    }

    /// The size wanted where the panes share `room`. A page that runs is looked at as
    /// much as the conversation, so it has half until its edge is moved.
    fn in_room(self, pane: Pane, room: Option<u16>) -> u16 {
        match (pane, room) {
            (Pane::Live, Some(room)) if self.live.is_none() => {
                (room / 2).clamp(pane.least(), pane.most())
            }
            _ => self.wanted(pane),
        }
    }

    /// `None` goes back to the usual size.
    pub fn set(&mut self, pane: Pane, size: Option<u16>) {
        *self.slot(pane) = size.map(|size| size.clamp(pane.least(), pane.most()));
    }
}

/// What each of `panes` gets when they share `room` with a main pane that should
/// keep `main`. They give way together, the ones with the most to spare the most,
/// and never below their least size. `None`: the room is not measured yet.
pub fn fit(sizes: PaneSizes, panes: &[Pane], room: Option<u16>, main: u16) -> Vec<u16> {
    let wanted: Vec<u16> = panes
        .iter()
        .map(|pane| sizes.in_room(*pane, room))
        .collect();
    let Some(room) = room else {
        return wanted;
    };
    let total: u32 = wanted.iter().map(|size| u32::from(*size)).sum();
    let mut over = (total + u32::from(main)).saturating_sub(u32::from(room));
    let mut spare: u32 = panes
        .iter()
        .zip(&wanted)
        .map(|(pane, size)| u32::from(size - pane.least()))
        .sum();
    over = over.min(spare);
    panes
        .iter()
        .zip(wanted)
        .map(|(pane, size)| {
            let own = u32::from(size - pane.least());
            // The last pane with something to spare takes what rounding left over.
            let gives = if spare == 0 {
                0
            } else {
                (over * own).div_ceil(spare)
            };
            over -= gives;
            spare -= own;
            size - u16::try_from(gives).unwrap_or(u16::MAX)
        })
        .collect()
}

/// The most `pane` can be dragged to now: what it has, and what the main pane can
/// give up.
pub fn most_now(pane: Pane, shown: u16, room: Option<u16>, others: u16, main: u16) -> u16 {
    room.map_or(pane.most(), |room| {
        room.saturating_sub(others)
            .saturating_sub(main)
            .max(shown)
            .clamp(pane.least(), pane.most())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_have_the_size_they_were_dragged_to_where_it_fits() {
        let mut sizes = PaneSizes::default();
        assert_eq!(
            fit(
                sizes,
                &[Pane::Projects, Pane::Chat],
                Some(1_600),
                MAIN_WIDTH
            ),
            [256, 416]
        );
        sizes.set(Pane::Chat, Some(700));
        assert_eq!(
            fit(
                sizes,
                &[Pane::Projects, Pane::Chat],
                Some(1_600),
                MAIN_WIDTH
            ),
            [256, 700]
        );
        sizes.set(Pane::Chat, None);
        assert_eq!(sizes, PaneSizes::default());
    }

    #[test]
    fn a_running_page_has_half_until_its_edge_is_moved() {
        let mut sizes = PaneSizes::default();
        for (room, half) in [(900, 450), (1_600, 800), (2_560, 1_280), (6_000, 1_600)] {
            assert_eq!(fit(sizes, &[Pane::Live], Some(room), MAIN_WIDTH), [half]);
        }
        assert_eq!(
            fit(sizes, &[Pane::Files, Pane::Live], Some(1_200), MAIN_WIDTH),
            [244, 556],
            "both make room for the conversation"
        );
        sizes.set(Pane::Live, Some(500));
        assert_eq!(fit(sizes, &[Pane::Live], Some(1_600), MAIN_WIDTH), [500]);
        assert_eq!(
            serde_json::to_string(&sizes).expect("plain numbers"),
            r#"{"live":500}"#
        );
    }

    #[test]
    fn panes_give_way_together_before_the_middle_is_squeezed() {
        let mut sizes = PaneSizes::default();
        sizes.set(Pane::Chat, Some(1_000));
        for room in 0..2_400 {
            let all = [Pane::Projects, Pane::Files, Pane::Chat];
            let got = fit(sizes, &all, Some(room), MAIN_WIDTH);
            let total: u16 = got.iter().sum();
            for (pane, size) in all.iter().zip(&got) {
                assert!(*size >= pane.least() && *size <= sizes.wanted(*pane));
            }
            let least: u16 = all.iter().map(|pane| pane.least()).sum();
            if room >= least + MAIN_WIDTH {
                assert!(room - total >= MAIN_WIDTH, "{room}: {got:?}");
            } else {
                assert_eq!(total, least, "{room}: {got:?}");
            }
        }
    }

    #[test]
    fn an_edge_stops_where_the_middle_would_become_too_narrow() {
        assert_eq!(
            most_now(Pane::Files, 256, Some(1_200), 416, MAIN_WIDTH),
            384
        );
        // Already squeezed: it can stay as it is, and not grow.
        assert_eq!(most_now(Pane::Files, 256, Some(900), 416, MAIN_WIDTH), 256);
        assert_eq!(most_now(Pane::Files, 256, None, 0, MAIN_WIDTH), 640);
    }

    #[test]
    fn a_size_from_a_bigger_window_or_a_broken_file_is_brought_into_range() {
        let sizes: PaneSizes = serde_json::from_str(r#"{"files":65000,"chat":1}"#).unwrap();
        assert_eq!(sizes.wanted(Pane::Files), Pane::Files.most());
        assert_eq!(sizes.wanted(Pane::Chat), Pane::Chat.least());
        assert_eq!(sizes.wanted(Pane::Terminal), Pane::Terminal.usual());
        assert_eq!(
            serde_json::to_string(&PaneSizes::default()).unwrap(),
            "{}",
            "nothing is saved until an edge is dragged"
        );
    }
}
