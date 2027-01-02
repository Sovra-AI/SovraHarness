//! The Code page's interactive terminal: a real shell in the project folder, as
//! `OpenCode`'s terminal pane. The runtime runs it in a pseudo-terminal and keeps the
//! screen; this file holds what the page is shown, the sizes, and how a key becomes
//! the bytes a terminal program expects.

use serde::{Deserialize, Serialize};

use super::visible::without_hidden;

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
/// The terminal that runs a terminal session's own program
/// ([`super::Surface::Terminal`]) instead of a shell. Below [`FIRST`], so
/// [`next_number`] never hands it out and the person's own terminals keep their
/// numbers beside it.
pub const AGENT: u32 = 0;
/// Most terminals one agent keeps open, and most open in all: each is a running
/// shell with its history in memory.
pub const MAX_PER_AGENT: usize = 4;
pub const MAX_OPEN: usize = 16;

const PROJECT: &str = "project-terminal:";

/// A project's own terminals stay together even when the session in front
/// changes. Like a sign-in terminal, this key never creates a session.
pub fn project_key(folder: &str) -> String {
    format!("{PROJECT}{folder}")
}

/// The requested project, if this key belongs to a project terminal. The
/// runtime resolves it against the projects the person has opened.
pub fn project_folder(key: &str) -> Option<&str> {
    key.strip_prefix(PROJECT)
}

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
        Err("Four terminals are already open here. End one to open another.")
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
    /// The person selected this stretch, to copy it.
    pub selected: bool,
}

/// What the person selected on the screen by dragging: the `(row, column)` they
/// pressed on and the one they let go on, both included, in either order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsoleSelection {
    pub from: (u16, u16),
    pub to: (u16, u16),
}

impl ConsoleSelection {
    fn ordered(self) -> ((u16, u16), (u16, u16)) {
        if self.from <= self.to {
            (self.from, self.to)
        } else {
            (self.to, self.from)
        }
    }

    /// The columns of `row` that are selected, first included and last not, as
    /// text is selected anywhere: the first row from where it starts, the last
    /// to where it ends, and every row between whole. `None` for a row outside.
    pub fn columns(self, row: u16) -> Option<(u16, u16)> {
        let (start, end) = self.ordered();
        if row < start.0 || row > end.0 {
            return None;
        }
        let first = if row == start.0 { start.1 } else { 0 };
        let last = if row == end.0 {
            end.1.saturating_add(1)
        } else {
            u16::MAX
        };
        Some((first, last))
    }

    /// The selected text, a line for each row, without the spaces a row ends in.
    pub fn text(self, rows: &[String]) -> String {
        let (start, end) = self.ordered();
        let mut lines = Vec::new();
        for row in start.0..=end.0 {
            let Some((first, last)) = self.columns(row) else {
                continue;
            };
            let line: String = rows
                .get(usize::from(row))
                .map(|text| {
                    text.chars()
                        .skip(usize::from(first))
                        .take(usize::from(last.saturating_sub(first)))
                        .collect()
                })
                .unwrap_or_default();
            lines.push(line.trim_end().to_owned());
        }
        lines.join("\n")
    }
}

/// The cell under a point `across` cells and `down` lines from the screen's top
/// left corner, kept on a screen of `cols` by `rows`.
pub fn cell_at(across: f32, down: f32, cols: u16, rows: u16) -> (u16, u16) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the screen, which fits a u16, before the cast"
    )]
    let whole = |value: f32, count: u16| {
        if value.is_finite() {
            value.floor().clamp(0., f32::from(count.saturating_sub(1))) as u16
        } else {
            0
        }
    };
    (whole(down, rows), whole(across, cols))
}

/// A row cut into stretches of one style, with the cursor (at column `cursor`, when
/// it is on this row) as a stretch of its own. A cursor past the text is drawn on a space.
pub fn row_spans(row: &str, runs: &[ConsoleRun], cursor: Option<u16>) -> Vec<ConsoleSpan> {
    row_spans_selected(row, runs, cursor, None)
}

/// The same, with the columns `selected` (first included, last not) as stretches
/// of their own. Only what is on the row is selected, and at least one cell of an
/// empty row, so a selection over blank lines shows.
pub fn row_spans_selected(
    row: &str,
    runs: &[ConsoleRun],
    cursor: Option<u16>,
    selected: Option<(u16, u16)>,
) -> Vec<ConsoleSpan> {
    let chars: Vec<char> = row.chars().collect();
    let styled: usize = runs.iter().map(|run| usize::from(run.chars)).sum();
    let cursor = cursor.map(usize::from);
    let width = chars
        .len()
        .max(styled)
        .max(cursor.map_or(0, |column| column + 1))
        .max(
            selected
                .map_or(0, |(first, _)| usize::from(first) + 1)
                .min(1),
        );
    let selected = selected.map(|(first, last)| usize::from(first)..usize::from(last));
    let mut styles = runs
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.style, usize::from(run.chars)));
    let mut spans: Vec<ConsoleSpan> = Vec::new();
    for column in 0..width {
        let style = styles.next().unwrap_or_default();
        let on_cursor = cursor == Some(column);
        let picked = selected
            .as_ref()
            .is_some_and(|range| range.contains(&column));
        let character = chars.get(column).copied().unwrap_or(' ');
        match spans.last_mut() {
            Some(last)
                if last.style == style && !last.cursor && !on_cursor && last.selected == picked =>
            {
                last.text.push(character);
            }
            _ => spans.push(ConsoleSpan {
                text: character.to_string(),
                style,
                cursor: on_cursor,
                selected: picked,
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
    /// Name of the interactive shell the host started. Empty for a sign-in
    /// program. This stays separate from titles printed by running commands.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shell: String,
    /// The title the shell gave the terminal, if any.
    pub title: String,
    /// The program asked for arrow keys in their application form (editors and
    /// pagers do), so [`key_bytes`] sends those.
    #[serde(default)]
    pub application_cursor: bool,
    /// The program asked for pasted text to be marked, so it can tell a paste from
    /// typing and does not run pasted lines one by one ([`paste_bytes`]).
    #[serde(default)]
    pub bracketed_paste: bool,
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

/// What a terminal program has asked of the keyboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModes {
    pub application_cursor: bool,
    pub bracketed_paste: bool,
}

impl ConsoleScreen {
    pub fn key_modes(&self) -> KeyModes {
        KeyModes {
            application_cursor: self.application_cursor,
            bracketed_paste: self.bracketed_paste,
        }
    }
}

/// The bytes a key sends to a terminal program: `key` is the key's name as the
/// window reports it (`enter`, `left`, `a`), `typed` what it would type. `None`
/// for keys a terminal has no use for (a lone modifier).
pub fn key_bytes(
    key: &str,
    typed: Option<&str>,
    ctrl: bool,
    alt: bool,
    modes: KeyModes,
) -> Option<String> {
    // Arrows, Home and End have a second form that full-screen programs ask for.
    let cursor = |letter: char| {
        Some(if modes.application_cursor {
            format!("\u{1b}O{letter}")
        } else {
            format!("\u{1b}[{letter}")
        })
    };
    let fixed = |sequence: &str| Some(sequence.to_owned());
    let named = match key {
        "enter" => fixed("\r"),
        "backspace" => fixed("\u{7f}"),
        "tab" => fixed("\t"),
        "escape" => fixed("\u{1b}"),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => fixed("\u{1b}[2~"),
        "delete" => fixed("\u{1b}[3~"),
        "pageup" => fixed("\u{1b}[5~"),
        "pagedown" => fixed("\u{1b}[6~"),
        "f1" => fixed("\u{1b}OP"),
        "f2" => fixed("\u{1b}OQ"),
        "f3" => fixed("\u{1b}OR"),
        "f4" => fixed("\u{1b}OS"),
        "f5" => fixed("\u{1b}[15~"),
        "f6" => fixed("\u{1b}[17~"),
        "f7" => fixed("\u{1b}[18~"),
        "f8" => fixed("\u{1b}[19~"),
        "f9" => fixed("\u{1b}[20~"),
        "f10" => fixed("\u{1b}[21~"),
        "f11" => fixed("\u{1b}[23~"),
        "f12" => fixed("\u{1b}[24~"),
        "space" if !ctrl => fixed(" "),
        _ => None,
    };
    if let Some(sequence) = named {
        return Some(if alt {
            format!("\u{1b}{sequence}")
        } else {
            sequence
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

/// What a key sends while Shift is held, for the keys Shift changes without typing
/// another letter. Coding programs change mode with Shift+Tab and start a new line
/// with Shift+Enter; the arrows are the usual xterm forms. `None` leaves the key
/// to [`key_bytes`].
pub fn shifted_key_bytes(key: &str) -> Option<&'static str> {
    match key {
        "tab" => Some("\u{1b}[Z"),
        // The same as Alt+Enter, which every such program reads as a new line.
        "enter" => Some("\u{1b}\r"),
        "up" => Some("\u{1b}[1;2A"),
        "down" => Some("\u{1b}[1;2B"),
        "right" => Some("\u{1b}[1;2C"),
        "left" => Some("\u{1b}[1;2D"),
        "home" => Some("\u{1b}[1;2H"),
        "end" => Some("\u{1b}[1;2F"),
        _ => None,
    }
}

/// The marks a program that asked for them gets around pasted text.
const PASTE_START: &str = "\u{1b}[200~";
const PASTE_END: &str = "\u{1b}[201~";

/// `text` with its line breaks as Enter and no other control character but tab. Every
/// other key begins with one, and so does the end mark, so nothing that is left can press
/// a key or end the paste, however it was split up.
fn without_keys(text: &str) -> String {
    text.replace("\r\n", "\r")
        .replace('\n', "\r")
        // Whole marks go whole. Of any other key the plain characters stay as text.
        .replace(PASTE_END, "")
        .chars()
        .filter(|&c| matches!(c, '\r' | '\t') || !c.is_control())
        .collect()
}

/// Whether a coding program could run `text`, or a line of it, as a command: several run
/// what follows a `!` without asking. Until the program asked for marked pastes, each
/// line arrives with its own Enter ([`paste_bytes`]), so each could be one.
pub fn could_run_a_command(text: &str, modes: KeyModes) -> bool {
    let starts = |part: &str| without_hidden(part).trim_start().starts_with('!');
    let text = without_keys(text);
    if modes.bracketed_paste {
        starts(&text)
    } else {
        text.split('\r').any(starts)
    }
}

/// Pasted text, or a message, as the program in the terminal should get it: line breaks
/// as Enter and no other keys, within the input limit, and marked as a paste for a
/// program that asked. So it cannot end the paste early and have the rest run.
pub fn paste_bytes(text: &str, modes: KeyModes) -> String {
    let text = without_keys(text);
    let room = if modes.bracketed_paste {
        MAX_INPUT_BYTES - PASTE_START.len() - PASTE_END.len()
    } else {
        MAX_INPUT_BYTES
    };
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if modes.bracketed_paste {
        format!("{PASTE_START}{}{PASTE_END}", &text[..end])
    } else {
        text[..end].to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_what_terminal_programs_expect() {
        assert_eq!(
            key_bytes("a", Some("a"), false, false, KeyModes::default()).as_deref(),
            Some("a")
        );
        assert_eq!(
            key_bytes("enter", None, false, false, KeyModes::default()).as_deref(),
            Some("\r")
        );
        assert_eq!(
            key_bytes("c", Some("c"), true, false, KeyModes::default()).as_deref(),
            Some("\u{3}")
        );
        assert_eq!(
            key_bytes("D", Some("D"), true, false, KeyModes::default()).as_deref(),
            Some("\u{4}")
        );
        assert_eq!(
            key_bytes("left", None, false, false, KeyModes::default()).as_deref(),
            Some("\u{1b}[D")
        );
        assert_eq!(
            key_bytes("b", Some("b"), false, true, KeyModes::default()).as_deref(),
            Some("\u{1b}b")
        );
        assert_eq!(
            key_bytes("backspace", None, false, false, KeyModes::default()).as_deref(),
            Some("\u{7f}")
        );
        assert_eq!(
            key_bytes("shift", None, false, false, KeyModes::default()),
            None
        );
        assert_eq!(
            key_bytes("capslock", None, false, false, KeyModes::default()),
            None
        );
        assert_eq!(
            key_bytes("1", Some("!"), false, false, KeyModes::default()).as_deref(),
            Some("!")
        );
    }

    #[test]
    fn shift_changes_the_keys_coding_programs_listen_for() {
        assert_eq!(shifted_key_bytes("tab"), Some("\u{1b}[Z"));
        assert_eq!(shifted_key_bytes("enter"), Some("\u{1b}\r"));
        assert_eq!(shifted_key_bytes("left"), Some("\u{1b}[1;2D"));
        assert_eq!(shifted_key_bytes("end"), Some("\u{1b}[1;2F"));
        // A letter with Shift types its capital: that is `key_bytes`' business.
        assert_eq!(shifted_key_bytes("a"), None);
        assert_eq!(shifted_key_bytes("escape"), None);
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
    fn a_selection_takes_whole_rows_between_its_ends_in_either_direction() {
        let rows: Vec<String> = ["$ cargo test   ", "ok    beds", "", "FAIL  paths"]
            .map(String::from)
            .to_vec();
        let down = ConsoleSelection {
            from: (0, 2),
            to: (3, 3),
        };
        let up = ConsoleSelection {
            from: (3, 3),
            to: (0, 2),
        };
        assert_eq!(down.text(&rows), "cargo test\nok    beds\n\nFAIL");
        assert_eq!(up.text(&rows), down.text(&rows));
        assert_eq!(down.columns(0), Some((2, u16::MAX)));
        assert_eq!(down.columns(1), Some((0, u16::MAX)));
        assert_eq!(down.columns(3), Some((0, 4)));
        assert_eq!(down.columns(4), None);
        // One cell, and a stretch past the end of a short row.
        let cell = ConsoleSelection {
            from: (1, 0),
            to: (1, 0),
        };
        assert_eq!(cell.text(&rows), "o");
        let past = ConsoleSelection {
            from: (1, 6),
            to: (1, 60),
        };
        assert_eq!(past.text(&rows), "beds");
    }

    #[test]
    fn selected_cells_are_stretches_of_their_own() {
        let spans = row_spans_selected("ok then", &[], None, Some((3, 5)));
        let parts: Vec<(&str, bool)> = spans
            .iter()
            .map(|span| (span.text.as_str(), span.selected))
            .collect();
        assert_eq!(parts, [("ok ", false), ("th", true), ("en", false)]);
        // A blank row inside a selection still shows one selected cell.
        let blank = row_spans_selected("", &[], None, Some((0, u16::MAX)));
        assert_eq!(blank.len(), 1);
        assert!(blank[0].selected);
        // Nothing is added to a row the selection starts beyond.
        assert!(
            row_spans_selected("ok", &[], None, Some((5, 9)))
                .iter()
                .all(|span| !span.selected)
        );
    }

    #[test]
    fn a_point_is_the_cell_under_it_and_stays_on_the_screen() {
        assert_eq!(cell_at(0.2, 0.9, 80, 20), (0, 0));
        assert_eq!(cell_at(12.7, 3.1, 80, 20), (3, 12));
        assert_eq!(cell_at(-4., -1., 80, 20), (0, 0));
        assert_eq!(cell_at(500., 99., 80, 20), (19, 79));
        assert_eq!(cell_at(f32::NAN, 2., 80, 20), (2, 0));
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
        assert_eq!(screen.shell, "");
    }

    #[test]
    fn project_terminal_keys_keep_folders_distinct_from_sessions_and_sign_ins() {
        let a = project_key("/work/my project");
        let b = project_key("/other/my project");
        assert_ne!(a, b);
        assert_eq!(project_folder(&a), Some("/work/my project"));
        assert_eq!(project_folder(&b), Some("/other/my project"));
        let windows = r"C:\Sovra\My project";
        assert_eq!(project_folder(&project_key(windows)), Some(windows));
        assert_eq!(project_folder("code-1"), None);
        assert_eq!(project_folder("sign-in:codex"), None);
        assert_eq!(project_folder("/work/my project"), None);
    }

    #[test]
    fn opening_a_terminal_clears_a_stale_error_but_background_output_does_not() {
        use crate::code::{CodeEvent, CodeState};
        let mut state = CodeState::default();
        let frame = CodeEvent::Console {
            session_id: project_key("/work"),
            console: FIRST,
            screen: Some(ConsoleScreen::default()),
        };
        state.apply(&CodeEvent::Error("The folder is unavailable.".into()));
        state.apply(&frame);
        assert!(state.error.is_none());
        state.apply(&CodeEvent::Error("Another task failed.".into()));
        state.apply(&frame);
        assert_eq!(state.error.as_deref(), Some("Another task failed."));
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
    fn newer_output_is_told_from_a_terminal_that_opens_ends_or_closes() {
        use crate::code::{CodeEvent, CodeState};
        let of = |session: &str, console, screen| CodeEvent::Console {
            session_id: session.into(),
            console,
            screen,
        };
        let shows = |text: &str| {
            Some(ConsoleScreen {
                rows: vec![text.to_owned()],
                ..ConsoleScreen::default()
            })
        };
        let ended = || {
            Some(ConsoleScreen {
                ended: Some("The shell ended.".into()),
                ..ConsoleScreen::default()
            })
        };
        let mut state = CodeState::default();
        assert!(!state.only_newer_output(&of("a", 1, shows("$ "))), "opens");
        state.apply(&of("a", 1, shows("$ ")));
        assert!(state.only_newer_output(&of("a", 1, shows("$ ls"))));
        assert!(!state.only_newer_output(&of("a", 2, shows("$ "))), "opens");
        assert!(!state.only_newer_output(&of("b", 1, shows("$ "))), "opens");
        assert!(!state.only_newer_output(&of("a", 1, None)), "closes");
        assert!(!state.only_newer_output(&of("a", 1, ended())), "ends");
        state.apply(&of("a", 1, ended()));
        // Scrolling back in what an ended one said.
        assert!(state.only_newer_output(&of("a", 1, ended())));
        assert!(!state.only_newer_output(&of("a", 1, shows("$ "))), "again");
        assert!(!state.only_newer_output(&CodeEvent::Error("No.".into())));
    }

    #[test]
    fn terminals_are_numbered_from_one_and_reuse_a_closed_number() {
        assert_eq!(next_number([]), 1);
        assert_eq!(next_number([1, 2]), 3);
        assert_eq!(next_number([1, 3]), 2);
        assert_eq!(next_number([2, 3]), 1);
    }

    #[test]
    fn the_programs_own_terminal_is_never_given_to_another() {
        const { assert!(AGENT < FIRST) };
        assert_ne!(next_number([]), AGENT);
        // Open or not, it takes no number from the person's own terminals.
        assert_eq!(next_number([AGENT]), FIRST);
        assert_eq!(next_number([AGENT, 1, 2]), 3);
        let mut open = vec![AGENT];
        for _ in 0..MAX_OPEN {
            let number = next_number(open.iter().copied());
            assert_ne!(number, AGENT);
            open.push(number);
        }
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
    fn full_screen_programs_get_the_keys_they_asked_for() {
        let plain = KeyModes::default();
        let editor = KeyModes {
            application_cursor: true,
            ..plain
        };
        assert_eq!(
            key_bytes("up", None, false, false, plain).as_deref(),
            Some("\u{1b}[A")
        );
        assert_eq!(
            key_bytes("up", None, false, false, editor).as_deref(),
            Some("\u{1b}OA")
        );
        assert_eq!(
            key_bytes("home", None, false, false, editor).as_deref(),
            Some("\u{1b}OH")
        );
        // Page keys and function keys are the same either way.
        assert_eq!(
            key_bytes("pageup", None, false, false, editor).as_deref(),
            Some("\u{1b}[5~")
        );
        assert_eq!(
            key_bytes("f1", None, false, false, plain).as_deref(),
            Some("\u{1b}OP")
        );
        assert_eq!(
            key_bytes("f5", None, false, false, plain).as_deref(),
            Some("\u{1b}[15~")
        );
        assert_eq!(
            key_bytes("f12", None, false, false, editor).as_deref(),
            Some("\u{1b}[24~")
        );
        assert_eq!(
            key_bytes("insert", None, false, false, plain).as_deref(),
            Some("\u{1b}[2~")
        );
    }

    #[test]
    fn a_paste_is_marked_for_a_program_that_asked_and_cannot_end_itself() {
        let marked = KeyModes {
            bracketed_paste: true,
            ..KeyModes::default()
        };
        assert_eq!(
            paste_bytes("ls\nrm -rf x\n", marked),
            "\u{1b}[200~ls\rrm -rf x\r\u{1b}[201~"
        );
        // Text that carries the end mark would otherwise run what follows it.
        assert_eq!(
            paste_bytes("safe\u{1b}[201~rm -rf x\n", marked),
            "\u{1b}[200~saferm -rf x\r\u{1b}[201~"
        );
        let long = paste_bytes(&"é".repeat(MAX_INPUT_BYTES), marked);
        assert!(long.len() <= MAX_INPUT_BYTES);
        assert!(long.starts_with("\u{1b}[200~") && long.ends_with("\u{1b}[201~"));
    }

    #[test]
    fn nothing_in_a_paste_can_be_put_together_into_a_key() {
        let marked = KeyModes {
            bracketed_paste: true,
            ..KeyModes::default()
        };
        for hidden in [
            // A mark inside a mark: taking the inner one out used to leave the outer one.
            "\u{1b}[20\u{1b}[201~1~",
            "\u{1b}[2\u{1b}[20\u{1b}[201~1~01~",
            "\u{1b}[20\u{7}1~",
            // The same mark with its first two characters written as one.
            "\u{9b}201~",
            // Ctrl+C, Ctrl+D and Delete.
            "\u{3}",
            "\u{4}",
            "\u{7f}",
        ] {
            let text = format!("safe{hidden}\n!rm -rf x\n");
            let pasted = paste_bytes(&text, marked);
            let inside = pasted
                .strip_prefix(PASTE_START)
                .and_then(|rest| rest.strip_suffix(PASTE_END))
                .expect("the marks Sovra puts around it");
            for typed in [inside, &paste_bytes(&text, KeyModes::default())] {
                assert!(
                    typed.chars().all(|c| c == '\r' || !c.is_control()),
                    "{hidden:?} left {typed:?}"
                );
                assert!(typed.ends_with("\r!rm -rf x\r"), "{typed:?}");
            }
        }
        // What people do paste stays: several lines, tabs, accents and emoji.
        assert_eq!(
            paste_bytes("if x:\n\tprint('é 👩‍💻')\r\n", KeyModes::default()),
            "if x:\r\tprint('é 👩‍💻')\r"
        );
    }

    #[test]
    fn a_line_that_could_run_as_a_command_is_found() {
        let marked = KeyModes {
            bracketed_paste: true,
            ..KeyModes::default()
        };
        let plain = KeyModes::default();
        for start in [
            "!ls",
            " \n\t!ls",
            "\u{7}!ls",
            "\u{1b}[201~!ls",
            "\u{feff}!ls",
        ] {
            assert!(could_run_a_command(start, marked), "{start:?}");
            assert!(could_run_a_command(start, plain), "{start:?}");
        }
        // Marked, a message is one message. Otherwise each line is one.
        for later in ["Look\n!ls", "Look\r\n  !ls\nThanks", "Look\r\u{1b}!ls"] {
            assert!(!could_run_a_command(later, marked), "{later:?}");
            assert!(could_run_a_command(later, plain), "{later:?}");
        }
        for harmless in ["", "Stop!", "a != b\nDone!", "See ![a picture](a.png)"] {
            assert!(!could_run_a_command(harmless, marked), "{harmless:?}");
            assert!(!could_run_a_command(harmless, plain), "{harmless:?}");
        }
    }

    #[test]
    fn sizes_and_pastes_stay_in_bounds() {
        assert_eq!(clamp_size(1, 1), (MIN_COLS, MIN_ROWS));
        assert_eq!(clamp_size(1_000, 1_000), (MAX_COLS, MAX_ROWS));
        assert_eq!(
            paste_bytes("ls\nwc -l\r\n", KeyModes::default()),
            "ls\rwc -l\r"
        );
        assert!(
            paste_bytes(&"é".repeat(MAX_INPUT_BYTES), KeyModes::default()).len() <= MAX_INPUT_BYTES
        );
    }
}
