//! Text a person is asked to judge, with nothing hidden in it.
//!
//! An agent can be led by a file or a page it read to ask for something that does not
//! read the way it runs: characters that turn the writing direction round, that take
//! no room, or that a screen does not draw. They are written out here as `\u{202E}`.
//! Only what is shown changes, never what runs.

use std::borrow::Cow;
use std::fmt::Write as _;

/// Said beside text in which [`visible`] wrote something out.
pub const HIDDEN: &str =
    "It has hidden characters, written here as \\u{…}. Make sure you know why before you allow it.";

/// Whether `c`, which follows `before`, is drawn as nothing or changes how the text
/// around it is drawn. Line breaks and tabs are ordinary, and so are the marks that
/// make up an emoji.
fn hides(before: Option<char>, c: char) -> bool {
    if c == '\u{200D}' {
        return !matches!(
            before,
            Some('\u{FE0F}' | '\u{2600}'..='\u{27BF}' | '\u{1F000}'..='\u{1FAFF}')
        );
    }
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
            | '\u{3164}' | '\u{FE00}'..='\u{FE0E}' | '\u{FEFF}' | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E0FFF}')
}

/// `text` without anything that hides, for words quoted to a model instead of shown
/// to a person: nothing unseen rides along. Line breaks and tabs stay.
pub fn without_hidden(text: &str) -> String {
    let mut before = None;
    text.chars()
        .filter(|&c| !hides(before.replace(c), c))
        .collect()
}

/// Whether [`visible`] has anything to write out in `text`.
pub fn hides_something(text: &str) -> bool {
    let mut before = None;
    text.chars().any(|c| hides(before.replace(c), c))
}

/// `text` with everything that hides written out.
pub fn visible(text: &str) -> Cow<'_, str> {
    if hides_something(text) {
        Cow::Owned(visible_start(text, usize::MAX).0)
    } else {
        Cow::Borrowed(text)
    }
}

/// The start of `text` as [`visible`] writes it, in at most `max` bytes, and how many
/// characters of `text` there was no room for.
pub fn visible_start(text: &str, max: usize) -> (String, usize) {
    let mut shown = String::with_capacity(text.len().min(max));
    let mut before = None;
    let mut chars = text.chars();
    let mut rest = chars.clone();
    while let Some(c) = chars.next() {
        let end = shown.len();
        if hides(before.replace(c), c) {
            let _ = write!(shown, "\\u{{{:X}}}", u32::from(c));
        } else {
            shown.push(c);
        }
        if shown.len() > max {
            shown.truncate(end);
            return (shown, rest.count());
        }
        rest = chars.clone();
    }
    (shown, 0)
}

#[cfg(test)]
mod tests {
    use super::{hides_something, visible, visible_start};

    #[test]
    fn what_hides_is_written_out_and_the_rest_is_left_alone() {
        assert_eq!(
            visible("a\u{202E}b\u{2066}c\u{200B}d\u{1b}[0m\re\0"),
            "a\\u{202E}b\\u{2066}c\\u{200B}d\\u{1B}[0m\\u{D}e\\u{0}"
        );
        for plain in [
            "one\n\ttwo",
            "مرحبا שלום 中文",
            "é ✔\u{FE0F} 👍🏽 👩\u{200D}💻",
        ] {
            assert_eq!(visible(plain), plain);
            assert!(!hides_something(plain));
        }
        assert_eq!(visible_start("a\u{200B}b", 9), ("a\\u{200B}".to_owned(), 1));
        assert_eq!(visible_start("a\u{200B}b", 8), ("a".to_owned(), 2));
    }
}
