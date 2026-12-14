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
/// Most bytes one keystroke or paste may send.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

/// What the terminal shows now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleScreen {
    /// One line of text per row, top to bottom, without trailing spaces.
    pub rows: Vec<String>,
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
    fn sizes_and_pastes_stay_in_bounds() {
        assert_eq!(clamp_size(1, 1), (MIN_COLS, MIN_ROWS));
        assert_eq!(clamp_size(1_000, 1_000), (MAX_COLS, MAX_ROWS));
        assert_eq!(paste_bytes("ls\nwc -l\r\n"), "ls\rwc -l\r");
        assert!(paste_bytes(&"é".repeat(MAX_INPUT_BYTES)).len() <= MAX_INPUT_BYTES);
    }
}
