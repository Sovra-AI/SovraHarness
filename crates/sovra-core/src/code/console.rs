//! The Code page's interactive terminal: a real shell in the project folder, as
//! `OpenCode`'s terminal pane. The runtime runs it in a pseudo-terminal and keeps the
//! screen; this file holds what the page is shown, the sizes, and how a key becomes
//! the bytes a terminal program expects.

use serde::{Deserialize, Serialize};

/// Columns and rows a terminal starts with and is kept within.
pub const MIN_COLS: u16 = 20;
pub const MAX_COLS: u16 = 400;
pub const MIN_ROWS: u16 = 5;
pub const MAX_ROWS: u16 = 200;
/// Rows the pane shows.
pub const PANE_ROWS: u16 = 20;
/// The number of an agent's first terminal. Terminals are numbered from here and a
/// closed one's number is given to the next that opens.
pub const FIRST: u32 = 1;
/// Most terminals one agent keeps open, and most open in all: each is a running
/// shell with its history in memory.
pub const MAX_PER_AGENT: usize = 4;
pub const MAX_OPEN: usize = 16;

/// The number for an agent's next terminal: the lowest one not in `open`.
pub fn next_number(open: impl IntoIterator<Item = u32>) -> u32 {
    let open: std::collections::BTreeSet<u32> = open.into_iter().collect();
    (FIRST..=u32::MAX)
        .find(|number| !open.contains(number))
        .unwrap_or(FIRST)
}

/// Whether another terminal may open for an agent that has `for_agent` of the
/// `in_all` open ones, and what to tell the person when it may not.
pub fn may_open(for_agent: usize, in_all: usize) -> Result<(), &'static str> {
    if for_agent >= MAX_PER_AGENT {
        Err("This agent already has four terminals open. End one to open another.")
    } else if in_all >= MAX_OPEN {
        Err("Sixteen terminals are open, which is the most Sovra keeps. End one to open another.")
    } else {
        Ok(())
    }
}

/// Columns and rows for a box that has room for `across` characters and `down`
/// lines, within the limits.
pub fn fit(across: f32, down: f32) -> (u16, u16) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the terminal limits, which fit a u16, before the cast"
    )]
    let whole = |value: f32, least: u16, most: u16| {
        if value.is_finite() {
            value.floor().clamp(f32::from(least), f32::from(most)) as u16
        } else {
            least
        }
    };
    (
        whole(across, MIN_COLS, MAX_COLS),
        whole(down, MIN_ROWS, MAX_ROWS),
    )
}

/// Most bytes one keystroke or paste may send.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

/// Lines of earlier output a terminal keeps above its screen. Each kept line holds
/// every cell of its width (about 4 KB at 120 columns), so this bounds one
/// terminal's history near 8 MB however long Sovra runs.
pub const HISTORY_LINES: usize = 2_000;

/// A colour a terminal program asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConsoleColor {
    /// The pane's own text or background colour.
    #[default]
    Default,
    /// One of the 256 numbered colours. The first sixteen are the theme's to choose
    /// ([`ConsoleColor::rgb`] gives the rest).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl ConsoleColor {
    /// The fixed colour this stands for: `None` for the default and for the sixteen
    /// named colours, which follow the theme so they stay readable in light and dark.
    pub fn rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            Self::Default | Self::Indexed(0..=15) => None,
            Self::Rgb(red, green, blue) => Some((red, green, blue)),
            // The 6x6x6 cube every 256-colour terminal uses.
            Self::Indexed(index @ 16..=231) => {
                let level = |step: u8| if step == 0 { 0 } else { 55 + step * 40 };
                let cube = index - 16;
                Some((level(cube / 36), level(cube / 6 % 6), level(cube % 6)))
            }
            // Twenty-four greys from near black to near white.
            Self::Indexed(index) => {
                let grey = 8 + (index - 232) * 10;
                Some((grey, grey, grey))
            }
        }
    }
}

/// How a stretch of a row is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "these are the independent on/off text attributes a terminal has"
)]
pub struct ConsoleStyle {
    pub fg: ConsoleColor,
    pub bg: ConsoleColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    /// Text and background swap places.
    pub inverse: bool,
}

/// `chars` characters of a row drawn in one style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleRun {
    pub chars: u16,
    pub style: ConsoleStyle,
}

/// Adds `chars` characters in `style` to a row's runs, joining a run of the same style.
pub fn push_run(runs: &mut Vec<ConsoleRun>, chars: u16, style: ConsoleStyle) {
    if chars == 0 {
        return;
    }
    match runs.last_mut() {
        Some(last) if last.style == style => last.chars = last.chars.saturating_add(chars),
        _ => runs.push(ConsoleRun { chars, style }),
    }
}

/// A row's runs as they are sent: nothing after the last styled character, and
/// nothing at all for a row in the plain style, which is most rows.
pub fn trim_runs(mut runs: Vec<ConsoleRun>) -> Vec<ConsoleRun> {
    while runs
        .last()
        .is_some_and(|run| run.style == ConsoleStyle::default())
    {
        runs.pop();
    }
    runs
}

/// A stretch of a row to draw in one go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleSpan {
    pub text: String,
    pub style: ConsoleStyle,
    /// The cursor is on this (one-character) span.
    pub cursor: bool,
}

/// A row cut into stretches of one style, with the cursor (at column `cursor`, when
/// it is on this row) as a stretch of its own. A cursor past the text is drawn on a space.
pub fn row_spans(row: &str, runs: &[ConsoleRun], cursor: Option<u16>) -> Vec<ConsoleSpan> {
    let chars: Vec<char> = row.chars().collect();
    let styled: usize = runs.iter().map(|run| usize::from(run.chars)).sum();
    let cursor = cursor.map(usize::from);
    let width = chars
        .len()
        .max(styled)
        .max(cursor.map_or(0, |column| column + 1));
    let mut styles = runs
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.style, usize::from(run.chars)));
    let mut spans: Vec<ConsoleSpan> = Vec::new();
    for column in 0..width {
        let style = styles.next().unwrap_or_default();
        let on_cursor = cursor == Some(column);
        let character = chars.get(column).copied().unwrap_or(' ');
        match spans.last_mut() {
            Some(last) if last.style == style && !last.cursor && !on_cursor => {
                last.text.push(character);
            }
            _ => spans.push(ConsoleSpan {
                text: character.to_string(),
                style,
                cursor: on_cursor,
            }),
        }
    }
    spans
}

/// How far back the screen is scrolled after moving `lines` (up is positive) from
/// `scrolled`, with `history` lines above the screen.
pub fn scroll_to(scrolled: u32, lines: i32, history: u32) -> u32 {
    let moved = i64::from(scrolled) + i64::from(lines);
    u32::try_from(moved.clamp(0, i64::from(history))).unwrap_or(0)
}

/// What the terminal shows now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleScreen {
    /// One line of text per row, top to bottom, without trailing spaces.
    pub rows: Vec<String>,
    /// The colours of each row, in step with `rows`. A row in the plain style has
    /// none; characters after a row's last run are plain.
    #[serde(default)]
    pub styles: Vec<Vec<ConsoleRun>>,
    /// Lines of earlier output above the screen.
    #[serde(default)]
    pub history: u32,
    /// How many of those lines the screen is scrolled back by; 0 shows the newest.
    #[serde(default)]
    pub scrolled: u32,
    /// `(row, column)` of the cursor, when it is shown.
    pub cursor: Option<(u16, u16)>,
    pub cols: u16,
    /// The title the shell gave the terminal, if any.
    pub title: String,
    /// How the shell ended, once it has: `None` while it runs.
    pub ended: Option<String>,
}

/// `(cols, rows)` kept within the limits.
pub fn clamp_size(cols: u16, rows: u16) -> (u16, u16) {
    (
        cols.clamp(MIN_COLS, MAX_COLS),
        rows.clamp(MIN_ROWS, MAX_ROWS),
    )
}

/// How wide the terminal's pane is, in the page's own width classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneWidth {
    Narrow,
    Middle,
    Wide,
}

/// Columns for a pane of this width. A program that draws wider scrolls.
pub fn pane_cols(width: PaneWidth) -> u16 {
    match width {
        PaneWidth::Narrow => 60,
        PaneWidth::Middle => 90,
        PaneWidth::Wide => 120,
    }
}

/// The bytes a key sends to a terminal program: `key` is the key's name as the
/// window reports it (`enter`, `left`, `a`), `typed` what it would type. `None`
/// for keys a terminal has no use for (a lone modifier, a function key Sovra keeps).
pub fn key_bytes(key: &str, typed: Option<&str>, ctrl: bool, alt: bool) -> Option<String> {
    let named = match key {
        "enter" => Some("\r"),
        "backspace" => Some("\u{7f}"),
        "tab" => Some("\t"),
        "escape" => Some("\u{1b}"),
        "up" => Some("\u{1b}[A"),
        "down" => Some("\u{1b}[B"),
        "right" => Some("\u{1b}[C"),
        "left" => Some("\u{1b}[D"),
        "home" => Some("\u{1b}[H"),
        "end" => Some("\u{1b}[F"),
        "delete" => Some("\u{1b}[3~"),
        "pageup" => Some("\u{1b}[5~"),
        "pagedown" => Some("\u{1b}[6~"),
        "space" if !ctrl => Some(" "),
        _ => None,
    };
    if let Some(sequence) = named {
        return Some(if alt {
            format!("\u{1b}{sequence}")
        } else {
            sequence.to_owned()
        });
    }
    if ctrl {
        // Ctrl with a letter is that letter's control code (Ctrl+C is 0x03).
        let mut chars = key.chars();
        let (Some(letter), None) = (chars.next(), chars.next()) else {
            return match key {
                "space" => Some("\u{0}".to_owned()),
                _ => None,
            };
        };
        return match letter.to_ascii_lowercase() {
            letter @ 'a'..='z' => {
                let code = char::from(letter as u8 - b'a' + 1);
                Some(if alt {
                    format!("\u{1b}{code}")
                } else {
                    code.to_string()
                })
            }
            '[' => Some("\u{1b}".to_owned()),
            '\\' => Some("\u{1c}".to_owned()),
            ']' => Some("\u{1d}".to_owned()),
            _ => None,
        };
    }
    let typed = typed.filter(|text| !text.is_empty())?;
    Some(if alt {
        format!("\u{1b}{typed}")
    } else {
        typed.to_owned()
    })
}

/// Pasted text as the shell should get it: line breaks as Enter, and within the
/// input limit.
pub fn paste_bytes(text: &str) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    let mut end = text.len().min(MAX_INPUT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_what_terminal_programs_expect() {
        assert_eq!(
            key_bytes("a", Some("a"), false, false).as_deref(),
            Some("a")
        );
        assert_eq!(
            key_bytes("enter", None, false, false).as_deref(),
            Some("\r")
        );
        assert_eq!(
            key_bytes("c", Some("c"), true, false).as_deref(),
            Some("\u{3}")
        );
        assert_eq!(
            key_bytes("D", Some("D"), true, false).as_deref(),
            Some("\u{4}")
        );
        assert_eq!(
            key_bytes("left", None, false, false).as_deref(),
            Some("\u{1b}[D")
        );
        assert_eq!(
            key_bytes("b", Some("b"), false, true).as_deref(),
            Some("\u{1b}b")
        );
        assert_eq!(
            key_bytes("backspace", None, false, false).as_deref(),
            Some("\u{7f}")
        );
        assert_eq!(key_bytes("shift", None, false, false), None);
        assert_eq!(key_bytes("f5", None, false, false), None);
        assert_eq!(
            key_bytes("1", Some("!"), false, false).as_deref(),
            Some("!")
        );
    }

    #[test]
    fn numbered_colours_have_their_usual_values() {
        assert_eq!(ConsoleColor::Default.rgb(), None);
        // The sixteen named colours are the theme's.
        assert_eq!(ConsoleColor::Indexed(1).rgb(), None);
        assert_eq!(ConsoleColor::Indexed(15).rgb(), None);
        assert_eq!(ConsoleColor::Indexed(16).rgb(), Some((0, 0, 0)));
        assert_eq!(ConsoleColor::Indexed(196).rgb(), Some((255, 0, 0)));
        assert_eq!(ConsoleColor::Indexed(46).rgb(), Some((0, 255, 0)));
        assert_eq!(ConsoleColor::Indexed(21).rgb(), Some((0, 0, 255)));
        assert_eq!(ConsoleColor::Indexed(231).rgb(), Some((255, 255, 255)));
        assert_eq!(ConsoleColor::Indexed(232).rgb(), Some((8, 8, 8)));
        assert_eq!(ConsoleColor::Indexed(255).rgb(), Some((238, 238, 238)));
        assert_eq!(ConsoleColor::Rgb(1, 2, 3).rgb(), Some((1, 2, 3)));
    }

    #[test]
    fn runs_join_and_plain_rows_send_nothing() {
        let plain = ConsoleStyle::default();
        let red = ConsoleStyle {
            fg: ConsoleColor::Indexed(1),
            ..plain
        };
        let mut runs = Vec::new();
        push_run(&mut runs, 2, plain);
        push_run(&mut runs, 1, plain);
        push_run(&mut runs, 0, red);
        push_run(&mut runs, 4, red);
        push_run(&mut runs, 3, plain);
        assert_eq!(
            runs,
            [
                ConsoleRun {
                    chars: 3,
                    style: plain
                },
                ConsoleRun {
                    chars: 4,
                    style: red
                },
                ConsoleRun {
                    chars: 3,
                    style: plain
                },
            ]
        );
        assert_eq!(trim_runs(runs).len(), 2);
        let mut only_plain = Vec::new();
        push_run(&mut only_plain, 80, plain);
        assert_eq!(trim_runs(only_plain), []);
    }

    #[test]
    fn a_row_is_cut_where_its_style_changes_and_at_the_cursor() {
        let plain = ConsoleStyle::default();
        let red = ConsoleStyle {
            fg: ConsoleColor::Indexed(1),
            ..plain
        };
        let runs = [ConsoleRun {
            chars: 2,
            style: red,
        }];
        let texts = |spans: &[ConsoleSpan]| {
            spans
                .iter()
                .map(|span| (span.text.clone(), span.style == red, span.cursor))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(&row_spans("ok then", &runs, None)),
            [
                ("ok".to_owned(), true, false),
                (" then".to_owned(), false, false)
            ]
        );
        // The cursor splits a stretch and keeps its colour.
        assert_eq!(
            texts(&row_spans("ok then", &runs, Some(1))),
            [
                ("o".to_owned(), true, false),
                ("k".to_owned(), true, true),
                (" then".to_owned(), false, false)
            ]
        );
        // Past the end of the text it sits on a space, after the gap.
        assert_eq!(
            texts(&row_spans("$", &[], Some(3))),
            [
                ("$  ".to_owned(), false, false),
                (" ".to_owned(), false, true)
            ]
        );
        // A coloured bar is as long as its colour, not as its text.
        let bar = ConsoleStyle {
            bg: ConsoleColor::Indexed(4),
            ..plain
        };
        assert_eq!(
            row_spans(
                "ab",
                &[ConsoleRun {
                    chars: 5,
                    style: bar
                }],
                None
            )[0]
            .text,
            "ab   "
        );
        assert_eq!(row_spans("", &[], None), []);
    }

    #[test]
    fn scrolling_stays_within_the_history() {
        assert_eq!(scroll_to(0, 3, 10), 3);
        assert_eq!(scroll_to(8, 5, 10), 10);
        assert_eq!(scroll_to(2, -5, 10), 0);
        assert_eq!(scroll_to(0, i32::MAX, u32::MAX), 2_147_483_647);
        assert_eq!(scroll_to(5, 1, 0), 0);
    }

    #[test]
    fn a_screen_saved_before_colours_still_reads() {
        let old = r#"{"rows":["$ ls"],"cursor":[0,4],"cols":80,"title":"","ended":null}"#;
        let screen: ConsoleScreen = serde_json::from_str(old).expect("an older screen");
        assert_eq!(screen.rows, ["$ ls"]);
        assert_eq!(screen.styles, Vec::<Vec<ConsoleRun>>::new());
        assert_eq!((screen.history, screen.scrolled), (0, 0));
    }

    #[test]
    fn each_of_an_agents_terminals_is_kept_until_it_is_closed() {
        use crate::code::{CodeEvent, CodeState};
        let shows = |console, text: &str| CodeEvent::Console {
            session_id: "a".into(),
            console,
            screen: Some(ConsoleScreen {
                rows: vec![text.to_owned()],
                ..ConsoleScreen::default()
            }),
        };
        let closed = |console| CodeEvent::Console {
            session_id: "a".into(),
            console,
            screen: None,
        };
        let mut state = CodeState::default();
        state.apply(&shows(1, "one"));
        state.apply(&shows(2, "two"));
        state.apply(&shows(1, "one again"));
        assert_eq!(state.consoles["a"][&1].rows, ["one again"]);
        assert_eq!(state.consoles["a"][&2].rows, ["two"]);
        state.apply(&closed(1));
        assert_eq!(state.consoles["a"].keys().copied().collect::<Vec<_>>(), [2]);
        // Closing one that is not open changes nothing; the last one clears the agent.
        state.apply(&closed(7));
        state.apply(&closed(2));
        assert_eq!(state.consoles.get("a"), None);
    }

    #[test]
    fn terminals_are_numbered_from_one_and_reuse_a_closed_number() {
        assert_eq!(next_number([]), 1);
        assert_eq!(next_number([1, 2]), 3);
        assert_eq!(next_number([1, 3]), 2);
        assert_eq!(next_number([2, 3]), 1);
    }

    #[test]
    fn opening_stops_at_the_limits_with_what_to_do() {
        assert_eq!(may_open(0, 0), Ok(()));
        assert_eq!(may_open(MAX_PER_AGENT - 1, MAX_OPEN - 1), Ok(()));
        assert!(may_open(MAX_PER_AGENT, 4).is_err_and(|say| say.contains("End one")));
        assert!(may_open(1, MAX_OPEN).is_err_and(|say| say.contains("End one")));
    }

    #[test]
    fn a_box_is_given_the_characters_that_fit_it() {
        assert_eq!(fit(100.9, 30.2), (100, 30));
        assert_eq!(fit(3., 1.), (MIN_COLS, MIN_ROWS));
        assert_eq!(fit(9_999., 9_999.), (MAX_COLS, MAX_ROWS));
        assert_eq!(fit(f32::NAN, f32::INFINITY), (MIN_COLS, MIN_ROWS));
        assert_eq!(fit(-5., -5.), (MIN_COLS, MIN_ROWS));
    }

    #[test]
    fn sizes_and_pastes_stay_in_bounds() {
        assert_eq!(clamp_size(1, 1), (MIN_COLS, MIN_ROWS));
        assert_eq!(clamp_size(1_000, 1_000), (MAX_COLS, MAX_ROWS));
        assert_eq!(paste_bytes("ls\nwc -l\r\n"), "ls\rwc -l\r");
        assert!(paste_bytes(&"é".repeat(MAX_INPUT_BYTES)).len() <= MAX_INPUT_BYTES);
    }
}
