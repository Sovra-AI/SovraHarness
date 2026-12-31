//! Tokens for the picture of a workflow: cards joined by a line with a **+** on
//! it. Rules and reasons: `docs/styling.md` → *Workflow picture*.

use gpui_kit::component::ThemeMode;
use gpui_kit::{
    Background, Bounds, BoxShadow, Hsla, IntoElement, Pixels, Rems, Styled as _, canvas, fill,
    linear_color_stop, linear_gradient, point, px, size,
};

use super::palette::{
    self, BLACK, INDIGO, INDIGO_FILL, LILAC, VIOLET, VIOLET_DEEP, VIOLET_LIGHT, WHITE, colour,
};

/// Authored in the 16px reference pixels of the source design, stored as rems.
fn rem(reference_px: f32) -> Rems {
    Rems(reference_px / 16.)
}

/// The colour of one kind of step. A person learns to tell steps apart by it,
/// so a kind has the same one in the board, the step list, the chat and on the
/// Workflows page. The words and the icon always say the same thing too.
#[derive(Debug, Clone, Copy)]
pub struct KindTone {
    /// The icon in a tile, and the words of a chip.
    pub ink: Hsla,
    /// Behind the icon of a card.
    pub tile: Hsla,
    /// Behind a value that comes from a step of this kind.
    pub chip: Hsla,
}

/// The colours that tell the kinds of step apart.
#[derive(Debug, Clone, Copy)]
pub struct KindTones {
    /// Says something to a person, or writes something down for them.
    pub talk: KindTone,
    /// Asks a person.
    pub ask: KindTone,
    /// Asks the AI.
    pub ai: KindTone,
    pub file: KindTone,
    /// A connected app.
    pub app: KindTone,
    /// Chooses a path, or waits.
    pub flow: KindTone,
    /// What starts the workflow.
    pub start: KindTone,
    pub stop: KindTone,
}

/// The board a workflow is on: cards one under the other, joined by a line
/// with a **+** on it. Behaviour and visuals are documented in
/// `docs/workflows.md`, `docs/workflow-internals.md`, and `docs/styling.md`
/// (*Workflow picture*).
#[derive(Debug, Clone)]
pub struct BoardTokens {
    pub kinds: KindTones,
    /// The widest the Workflows page and two paths side by side get.
    pub page_width: Rems,
    /// The room over the first line of the Workflows page.
    pub page_top: Rems,
    pub card_width: Rems,
    /// A card with a table or a longer text on it, and two paths of which one has such
    /// a card.
    pub card_wide: Rems,
    pub page_wide: Rems,
    /// A card that is open has its fields in it.
    pub card_open_width: Rems,
    pub card_radius: Rems,
    pub card_padding: Rems,
    /// Between the tile of a card and its words.
    pub card_gap: Rems,
    /// Two lines of the small words under a title.
    pub line_two: Rems,
    /// Round the card that is open, being done, or waiting for the person.
    pub ring: Pixels,
    pub tile: Rems,
    pub tile_small: Rems,
    pub tile_radius: Rems,
    pub tile_small_radius: Rems,
    /// How far each tile of a row lies over the one before it.
    pub tile_overlap: Rems,
    /// The ring that sets tiles apart that lie over each other.
    pub tile_ring: Pixels,
    /// How wide the first tiles of a workflow are together in a list.
    pub trail_width: Rems,
    /// The button that sends what is in the field on the Workflows page.
    pub send: Rems,
    pub icon: Rems,
    pub icon_small: Rems,
    /// The round sign at the end of a card that says how its step went.
    pub mark: Rems,
    pub chip_radius: Rems,
    /// The line between two cards.
    pub wire: Pixels,
    /// Half of it, to set the middle of the line on the middle of a card.
    pub wire_half: Pixels,
    pub wire_height: Rems,
    /// Before the empty place at the end of a path.
    pub wire_short: Rems,
    /// Before a fork.
    pub wire_fork: Rems,
    pub fork_gap: Rems,
    /// The corner where a line turns into a path.
    pub fork_corner: Rems,
    /// The room from the fork's line down to the first card of a path.
    pub fork_drop: Rems,
    /// How far the paths of a fork sit in where they are one under the other.
    pub fork_indent: Rems,
    /// Where the line down the side of such paths is, and how far down it
    /// turns to one of them.
    pub fork_rail: Rems,
    pub fork_elbow: Rems,
    pub plus: Rems,
    /// How large the **+** is to press, which is more than it looks.
    pub plus_hit: Rems,
    /// The soft ring round the **+** that was pressed, or is under the pointer, from side
    /// to side.
    pub plus_halo: Rems,
    pub dot_step: Rems,
    pub dot: Pixels,
    /// How visible the path is that a run did not take.
    pub faded: f32,
    /// How visible a button is that cannot be pressed now. Its words can still
    /// be read.
    pub rests: f32,
    /// How far the pointer moves with the button held before a press is a drag.
    pub drag_slop: Rems,
    pub drag_origin_opacity: f32,
    pub field_radius: Rems,
    pub field_height: Rems,
    /// Between the fields of an open card.
    pub fields_gap: Rems,
    /// How much room the fields of an open card have side by side.
    pub fields_width: Rems,
    /// The tallest a list inside an open card grows before it scrolls.
    pub sources_height: Rems,
    /// The room a number takes to type, and the least its units take beside it.
    pub count_width: Rems,
    pub units_width: Rems,
    /// The least one of the choices in the step list is wide: two stand beside
    /// each other where there is room.
    pub option_width: Rems,
    pub option_height: Rems,
    pub picker_width: Rems,
    pub picker_height: Rems,
    /// The least room the step list can be used in: the field over it, and
    /// some of the choices.
    pub picker_least: Rems,
    pub picker_radius: Rems,
    pub menu_width: Rems,
    pub menu_radius: Rems,
    /// Between a popup and what opened it.
    pub popup_gap: Rems,
    /// Between a popup and the edge of the pane.
    pub popup_margin: Rems,
    pub action: Rems,
    /// The same where there is room for little else, and still a full target for a finger.
    pub action_low: Rems,
    pub action_radius: Rems,
    /// The least one of the answers to a question is wide.
    pub answer_width: Rems,
    pub hero_radius: Rems,
    /// The least of the board that stays in sight under what is said over it.
    pub board_least: Rems,
    /// One line of what is read over buttons that stay in sight, and the round button that
    /// leads down it while there is more.
    pub words_least: Rems,
    pub read_on: Rems,
    /// The widest a workflow is beside the chat. On a very wide screen the rest
    /// is the chat's.
    pub pane_width: Rems,
    /// Where a workflow is only read, as a list: how far the steps on a path
    /// sit in, for each path they are on, and the room a step's number takes.
    pub list_indent: Rems,
    pub list_number: Rems,
    /// How far down the soft light at the top of the pane reaches.
    pub glow_height: Rems,
    /// The question under **Run**.
    pub asking_width: Rems,
    /// The least room a workflow's name takes before its buttons go under it.
    pub name_least: Rems,
    pub canvas: Hsla,
    pub surface: Hsla,
    /// A surface over the others: the step list, a menu, a card under the pointer.
    pub raise: Hsla,
    pub hover: Hsla,
    /// Hairlines, and the edge of a card. What a card is, its words and its
    /// place on the line say.
    pub line: Hsla,
    pub wire_ink: Hsla,
    /// The line up to a step that was done.
    pub wire_done: Hsla,
    pub dots: Hsla,
    /// The top of the soft light behind the board, and what it ends in.
    pub glow: Background,
    pub accent: Hsla,
    /// Behind white: the **+** that was pressed.
    pub accent_fill: Hsla,
    /// The same while it is pressed.
    pub accent_deep: Hsla,
    pub accent_soft: Hsla,
    pub accent_glow: Hsla,
    /// The card that waits for the person.
    pub you: Hsla,
    pub you_soft: Hsla,
    pub you_glow: Hsla,
    pub done: Hsla,
    pub done_soft: Hsla,
    pub failed: Hsla,
    pub failed_soft: Hsla,
    /// The colours of the one button that matters most.
    pub action_fill: Background,
    pub action_ink: Hsla,
    pub card_shadow: Vec<BoxShadow>,
    /// Round a card that is open.
    pub open_shadow: Vec<BoxShadow>,
    pub popup_shadow: Vec<BoxShadow>,
    pub action_shadow: Vec<BoxShadow>,
    /// Round the field on the Workflows page.
    pub hero_shadow: Vec<BoxShadow>,
    pub hero_edge: Hsla,
}

impl BoardTokens {
    /// How far in a step sits in a list when it is on a path of a path, `depth`
    /// deep. A list has room for eight.
    pub(crate) fn list_inset(&self, depth: usize) -> Rems {
        let depth = u8::try_from(depth.min(8)).map_or(8., f32::from);
        Rems(self.list_indent.0 * depth)
    }

    /// The line between two cards, once a run has come along it or not.
    pub(crate) const fn wire_shade(&self, done: bool) -> Hsla {
        if done { self.wire_done } else { self.wire_ink }
    }

    /// An edge round a tile in the colour of what it stands on, which keeps it
    /// apart from the tile it covers.
    pub(crate) fn edged(&self, ink: Hsla) -> Vec<BoxShadow> {
        vec![cast(ink, 0., 0., f32::from(self.tile_ring))]
    }

    /// The shadow of a card with a ring round it in `ink`, and `glow` round
    /// the ring. It takes no room, so a card stays where it is.
    #[must_use]
    pub fn ringed(&self, ink: Hsla, glow: Option<Hsla>) -> Vec<BoxShadow> {
        let ring = f32::from(self.ring);
        glow.map(|glow| cast(glow, 0., 0., ring + 5.))
            .into_iter()
            .chain([cast(ink, 0., 0., ring)])
            .chain(self.card_shadow.iter().cloned())
            .collect()
    }
}

fn cast(ink: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color: ink,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// About how much of a line one letter of small text takes, with a little to
/// spare, so that whole words fit.
const LETTER: f32 = 0.46;

/// How many answers to a question stand beside each other: all of them where
/// their words fit, else as many as leave no row with one alone.
pub(crate) fn choices_in_a_row(words: &[String], room: Rems) -> usize {
    let longest = words.iter().map(|words| words.chars().count()).max();
    #[expect(clippy::cast_precision_loss, reason = "a few letters")]
    let each = longest.unwrap_or(0) as f32 * LETTER + 1.;
    let count = words.len();
    [count, 3, 2]
        .into_iter()
        .filter(|row| count.is_multiple_of(*row))
        .find(|row| {
            #[expect(clippy::cast_precision_loss, reason = "a few answers")]
            let row = *row as f32;
            row * each <= room.0
        })
        .unwrap_or(1)
}

/// How wide the column `at` is with its whole words, up to `most` letters.
fn column(columns: &[String], rows: &[Vec<String>], at: usize, most: usize) -> f32 {
    let longest = rows
        .iter()
        .filter_map(|row| row.get(at))
        .chain(columns.get(at))
        .map(|cell| cell.chars().count())
        .max()
        .unwrap_or(0)
        .min(most);
    #[expect(clippy::cast_precision_loss, reason = "a few letters")]
    let wide = longest as f32 * LETTER + 0.75;
    wide
}

/// The most letters a column after the first gets room for.
const LONGEST: usize = 20;

/// How wide the columns after the first are, for as many of them as fit with
/// their whole words. The first one has what is left, and always enough to be
/// read, so the last columns are the ones that go.
pub(crate) fn whole_columns(columns: &[String], rows: &[Vec<String>], room: Rems) -> Vec<Rems> {
    const LEAST_FIRST: f32 = 8.;
    let mut left = room.0 - LEAST_FIRST;
    (1..columns.len())
        .map_while(|at| {
            let wide = column(columns, rows, at, LONGEST);
            left -= wide;
            (left >= 0.).then_some(rem(wide * 16.))
        })
        .collect()
}

/// How wide a table is with every one of its words on one line, `gap` apart.
pub(crate) fn whole_table(columns: &[String], rows: &[Vec<String>], gap: Rems) -> Rems {
    const LONGEST_FIRST: usize = 34;
    (1..columns.len()).fold(
        rem(column(columns, rows, 0, LONGEST_FIRST) * 16.),
        |wide, at| wide + rem(column(columns, rows, at, LONGEST) * 16.) + gap,
    )
}

/// The quiet grid of dots behind a board.
pub fn dots(step: Rems, dot: Pixels, ink: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |area, (), window, _| {
            let step = step.to_pixels(window.rem_size());
            if step <= dot {
                return;
            }
            let half = step / 2.;
            let mut y = area.top() + half;
            while y < area.bottom() {
                let mut x = area.left() + half;
                while x < area.right() {
                    window.paint_quad(
                        fill(Bounds::new(point(x, y), size(dot, dot)), ink).corner_radii(dot * 0.5),
                    );
                    x += step;
                }
                y += step;
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The eight kinds, in the order of [`KindTones`]: (dark, light).
const KINDS: [(u32, u32); 8] = [
    (LILAC, VIOLET),
    (0xf7_b9_55, 0xa8_4c_08),
    (0x8f_9b_ff, 0x44_56_d6),
    (0x5c_c3_f5, 0x0a_70_a3),
    (0xf5_8f_b4, 0xbe_2f_66),
    (0x56_d6_b4, 0x0a_75_5b),
    (0x5f_dc_8c, 0x12_75_36),
    (0xff_8a_80, 0xc8_32_2a),
];

pub(super) fn board(mode: ThemeMode) -> BoardTokens {
    let p = palette::palette(mode);
    let dark = mode.is_dark();
    let pick = |in_dark: f32, in_light: f32| if dark { in_dark } else { in_light };
    let canvas = colour(p.canvas);
    // Cards here are full of small coloured words, which read best on white.
    let surface = colour(if dark { p.surface } else { WHITE });
    let kinds = KINDS.map(|(in_dark, in_light)| {
        let ink = colour(if dark { in_dark } else { in_light });
        KindTone {
            ink,
            tile: surface.blend(ink.alpha(pick(0.17, 0.11))),
            chip: surface.blend(ink.alpha(pick(0.15, 0.10))),
        }
    });
    let [talk, ask, ai, file, app, flow, start, stop] = kinds;
    let accent = colour(if dark { VIOLET_LIGHT } else { VIOLET_DEEP });
    // The light theme's shadows are tinted, as light through violet glass.
    let shade = |in_dark: f32, in_light: f32| {
        if dark {
            colour(BLACK).alpha(in_dark)
        } else {
            colour(0x32_1e_5a).alpha(in_light)
        }
    };
    let edge = |in_dark: f32, in_light: f32| {
        if dark {
            colour(WHITE).alpha(in_dark)
        } else {
            colour(0x3c_28_78).alpha(in_light)
        }
    };
    BoardTokens {
        kinds: KindTones {
            talk,
            ask,
            ai,
            file,
            app,
            flow,
            start,
            stop,
        },
        page_width: rem(760.),
        page_top: rem(76.),
        card_wide: rem(439.),
        page_wide: rem(900.),
        card_width: rem(348.),
        card_open_width: rem(400.),
        card_radius: rem(16.),
        card_padding: rem(11.),
        card_gap: rem(12.),
        line_two: rem(39.5),
        ring: px(1.5),
        tile: rem(36.),
        tile_small: rem(28.),
        tile_radius: rem(11.),
        tile_small_radius: rem(9.),
        tile_overlap: rem(6.),
        tile_ring: px(3.),
        trail_width: rem(96.),
        send: rem(40.),
        icon: rem(18.),
        icon_small: rem(15.),
        mark: rem(22.),
        chip_radius: rem(6.),
        wire: px(2.),
        wire_half: px(1.),
        wire_height: rem(36.),
        wire_short: rem(22.),
        wire_fork: rem(18.),
        fork_gap: rem(22.),
        fork_corner: rem(16.),
        fork_drop: rem(26.),
        fork_indent: rem(26.),
        fork_rail: rem(8.),
        fork_elbow: rem(26.),
        plus: rem(24.),
        plus_hit: rem(44.),
        plus_halo: rem(34.),
        dot_step: rem(24.),
        dot: px(2.),
        faded: 0.42,
        rests: pick(0.5, 0.62),
        drag_slop: rem(4.),
        drag_origin_opacity: 0.35,
        field_radius: rem(11.),
        field_height: rem(42.),
        fields_gap: rem(13.),
        fields_width: rem(366.),
        sources_height: rem(240.),
        count_width: rem(84.),
        units_width: rem(210.),
        option_width: rem(150.),
        option_height: rem(41.),
        picker_width: rem(372.),
        picker_height: rem(560.),
        picker_least: rem(240.),
        picker_radius: rem(18.),
        menu_width: rem(262.),
        menu_radius: rem(15.),
        popup_gap: rem(12.),
        popup_margin: rem(12.),
        action: rem(36.),
        action_low: rem(30.),
        action_radius: rem(11.),
        answer_width: rem(88.),
        hero_radius: rem(18.),
        board_least: rem(72.),
        words_least: rem(22.),
        read_on: rem(28.),
        pane_width: rem(1280.),
        list_indent: rem(10.),
        list_number: rem(40.),
        glow_height: rem(260.),
        asking_width: rem(340.),
        name_least: rem(150.),
        canvas,
        surface,
        raise: if dark { colour(0x0025_2132) } else { surface },
        hover: colour(if dark { p.hover } else { p.side }),
        line: edge(0.09, 0.11),
        wire_ink: edge(0.17, 0.22),
        wire_done: colour(if dark { 0x5f_dc_8c } else { 0x12_75_36 }).alpha(pick(0.55, 0.5)),
        dots: if dark {
            colour(WHITE).alpha(0.045)
        } else {
            colour(0x4c_1d_95).alpha(0.07)
        },
        glow: linear_gradient(
            180.,
            linear_color_stop(canvas.blend(colour(INDIGO).alpha(pick(0.08, 0.055))), 0.),
            linear_color_stop(canvas, 0.7),
        ),
        accent,
        accent_fill: colour(VIOLET),
        accent_deep: colour(VIOLET_DEEP),
        accent_soft: accent.alpha(pick(0.2, 0.1)),
        accent_glow: accent.alpha(0.18),
        you: ask.ink,
        you_soft: surface.blend(ask.ink.alpha(pick(0.16, 0.11))),
        you_glow: ask.ink.alpha(0.14),
        done: start.ink,
        done_soft: surface.blend(start.ink.alpha(pick(0.2, 0.12))),
        failed: stop.ink,
        failed_soft: surface.blend(stop.ink.alpha(pick(0.18, 0.1))),
        action_fill: linear_gradient(
            102.,
            linear_color_stop(colour(VIOLET), 0.),
            linear_color_stop(colour(INDIGO_FILL), 1.),
        ),
        action_ink: colour(WHITE),
        card_shadow: vec![
            cast(shade(0.35, 0.07), 1., 2., 0.),
            cast(shade(0.55, 0.2), 8., pick(24., 22.), pick(-10., -12.)),
        ],
        open_shadow: vec![
            cast(accent.alpha(pick(0.5, 0.45)), 0., 0., 1.5),
            cast(shade(0.75, 0.32), 24., pick(64., 60.), pick(-12., -14.)),
        ],
        popup_shadow: vec![
            cast(shade(0.75, 0.32), 24., pick(64., 60.), pick(-12., -14.)),
            cast(shade(0.4, 0.1), pick(4., 3.), pick(16., 12.), 0.),
        ],
        action_shadow: vec![cast(colour(VIOLET).alpha(pick(0.9, 0.55)), 8., 22., -10.)],
        hero_shadow: vec![
            cast(colour(VIOLET).alpha(0.09), 0., 0., 5.),
            cast(colour(VIOLET).alpha(pick(0.9, 0.5)), 18., 60., -22.),
        ],
        hero_edge: colour(VIOLET).alpha(0.45),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::Rgba;

    use super::*;

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let luminance = |shade: Hsla| {
            let shade = Rgba::from(shade);
            let linear = |v: f32| {
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(shade.r) + 0.7152 * linear(shade.g) + 0.0722 * linear(shade.b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn answers_stand_evenly_and_never_one_alone() {
        let named = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let room = rem(366.);
        let ways = named(&["Yes or no", "Your own words", "A choice", "Your go-ahead"]);
        assert_eq!(choices_in_a_row(&ways, room), 2, "two by two in a card");
        assert_eq!(
            choices_in_a_row(&ways, rem(520.)),
            4,
            "one row where it fits"
        );
        assert_eq!(choices_in_a_row(&ways[..3], room), 3);
        assert_eq!(choices_in_a_row(&named(&["Words"; 5]), room), 5);
        let long = "Whatever was found in the first of the two folders";
        assert_eq!(choices_in_a_row(&named(&[long; 5]), room), 1);
    }

    #[test]
    fn a_column_is_whole_or_not_there() {
        let of = |cells: &[&str]| cells.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
        let columns = of(&["Title", "Due", "Status"]);
        let rows = [
            of(&["Send the invoice to Acme", "Tue 29 Dec", "Not started"]),
            of(&["Book the train to Leeds", "Wed 30 Dec", "In progress"]),
        ];
        let all = whole_columns(&columns, &rows, rem(316.));
        assert_eq!(all.len(), 2, "a card has room for all three");
        assert!(all.iter().all(|wide| wide.0 > 10. * LETTER));
        // In a narrow one the last column goes and the date stays whole.
        assert_eq!(whole_columns(&columns, &rows, rem(260.)), all[..1]);
        assert_eq!(whole_columns(&columns, &rows, rem(160.)), []);
        // The widest card has room for every one of its words on one line.
        let whole = whole_table(&columns, &rows, rem(8.));
        assert!(whole.0 < 439. / 16. - 2., "{whole:?}");
        let beside: f32 = whole_columns(&columns, &rows, whole)
            .iter()
            .map(|w| w.0 + 0.5)
            .sum();
        assert!(whole.0 - beside >= 24. * LETTER);
    }

    #[test]
    fn every_kind_of_step_can_be_read_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let t = board(mode);
            let k = t.kinds;
            for (name, tone) in [
                ("talk", k.talk),
                ("ask", k.ask),
                ("ai", k.ai),
                ("file", k.file),
                ("app", k.app),
                ("flow", k.flow),
                ("start", k.start),
                ("stop", k.stop),
            ] {
                // A tile can hold the first letter of an app, and a chip holds
                // words, so both are held to the contrast of text.
                for (on, ground) in [
                    ("its tile", tone.tile),
                    ("its chip", tone.chip),
                    ("a card", t.surface),
                    ("the step list", t.raise),
                ] {
                    let ratio = contrast(tone.ink, ground);
                    assert!(ratio >= 4.5, "{mode:?}: {name} on {on} is {ratio}");
                }
            }
        }
    }

    #[test]
    fn what_a_run_says_can_be_read_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let t = board(mode);
            let words = colour(palette::palette(mode).secondary_text);
            for (name, ink, ground) in [
                ("done", t.done, t.done_soft),
                ("your turn", t.you, t.you_soft),
                ("failed", t.failed, t.failed_soft),
                ("words on a card", words, t.surface),
                ("words on the list", words, t.raise),
                ("words under the pointer", words, t.hover),
                ("words on the board", words, t.canvas),
            ] {
                let ratio = contrast(ink, ground);
                assert!(ratio >= 4.5, "{mode:?}: {name} is {ratio}");
            }
            // A ring round a card only has to be seen.
            for (name, ink) in [("chosen", t.accent), ("your turn", t.you)] {
                let ratio = contrast(ink, t.canvas);
                assert!(ratio >= 3., "{mode:?}: the ring of {name} is {ratio}");
            }
        }
    }

    /// What the tests of the window read off the screen, for the colours themselves: every
    /// round sign at rest, under the mouse, pressed, and while what it opened is open.
    #[test]
    fn every_round_sign_can_be_read_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let t = board(mode);
            let quiet = colour(palette::palette(mode).secondary_text);
            let words = colour(palette::palette(mode).text);
            let link = colour(palette::palette(mode).link);
            let soft = |on: Hsla| on.blend(t.accent_soft);
            for (name, ink, ground) in [
                ("a sign that is lit", t.action_ink, t.accent_fill),
                ("a sign that is pressed", t.action_ink, t.accent_deep),
                ("the + at rest", quiet, t.surface),
                ("the arrow at rest", quiet, t.raise),
                ("Run at rest", link, soft(t.canvas)),
                ("Run in a row under the mouse", link, soft(t.surface)),
                ("purple words on a card", link, t.surface),
                ("purple words on the list", link, t.raise),
                ("Add a step at rest", quiet, t.canvas),
                ("Add a step while it is lit", words, soft(t.canvas)),
                ("its words before the mouse moved", quiet, soft(t.canvas)),
            ] {
                let ratio = contrast(ink, ground);
                assert!(ratio >= 4.5, "{mode:?}: {name} is {ratio}");
            }
        }
    }

    #[test]
    fn a_plus_is_easier_to_press_than_it_looks() {
        let t = board(ThemeMode::Dark);
        // The size WCAG 2.5.5 asks for.
        assert!(t.plus_hit.0 * 16. >= 44.);
        assert!(t.plus_hit.0 > t.plus_halo.0 && t.plus_halo.0 > t.plus.0);
    }
}
