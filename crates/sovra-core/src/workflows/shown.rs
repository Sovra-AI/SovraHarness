//! Text as a person sees it.
//!
//! Much of what Sovra says about a workflow has the workflow's own words in
//! it: a question, a title, a file's name. Those words must never read as
//! Sovra's. Two things could make them: a line break, after which they stand
//! where a line of Sovra's would, and characters that do not show, which
//! make what is read another thing than what is there. A quote inside quoted
//! words is a third: it reads as the end of them.
//!
//! This is held twice, each without the other. The checker refuses a workflow
//! that holds such text ([`unseen_in`]), and every sentence is written so
//! that none of it can do harm ([`on_one_line`], [`in_quotes`]), because a
//! sentence also holds what a step read, which no checker has seen.

use super::effects::does_not_show;

/// The mark that stands where a line break was.
const LINE_BREAK: char = '\u{21B5}';

/// What is wrong with a piece of text a workflow holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Unseen {
    /// It holds characters that do not show, or that no text needs.
    Hidden,
    /// It goes on to another line where one line is wanted.
    LineBreak,
}

/// Whether `text` is nothing but ordinary letters, digits and marks of an
/// English keyboard. Nearly every word a workflow holds is, all of them show,
/// and none of them needs to be looked at beside its neighbours. A sentence
/// goes through here several times, and every screen is full of them.
fn is_plain(text: &str) -> bool {
    text.bytes().all(|letter| matches!(letter, b' '..=b'~'))
}

/// Why `text` may not stand in a workflow, when it may not. `several_lines`
/// says that a person really writes several lines there.
pub(super) fn unseen_in(text: &str, several_lines: bool) -> Option<Unseen> {
    if is_plain(text) {
        return None;
    }
    let mut broken = false;
    let mut before = None;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match kind_of(before, letter, letters.peek().copied()) {
            Letter::Shows => {}
            Letter::LineBreak => broken = true,
            Letter::Hidden => return Some(Unseen::Hidden),
        }
        before = Some(letter);
    }
    (broken && !several_lines).then_some(Unseen::LineBreak)
}

/// `text` on one line, with a mark that shows where each line ended and where
/// each character was that does not show. Text that is on one line already
/// comes back as it is.
pub(super) fn on_one_line(text: &str) -> String {
    if is_plain(text) {
        return text.to_owned();
    }
    let mut line = String::with_capacity(text.len());
    let mut before = None;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match (kind_of(before, letter, letters.peek().copied()), letter) {
            (Letter::Shows, letter) => line.push(letter),
            // The first half of a line break; the second writes the mark.
            (Letter::LineBreak, '\r') => {}
            (Letter::Hidden, '\t') => line.push(' '),
            (Letter::LineBreak, _)
            | (Letter::Hidden, '\r' | '\u{B}' | '\u{C}' | '\u{85}' | '\u{2028}' | '\u{2029}') => {
                line.push(' ');
                line.push(LINE_BREAK);
                line.push(' ');
            }
            (Letter::Hidden, _) => line.push(char::REPLACEMENT_CHARACTER),
        }
        before = Some(letter);
    }
    line
}

/// `text` as it is, line for line, with a mark where each character was that does not
/// show: for a box that holds somebody else's text and nothing of Sovra's.
pub(super) fn with_nothing_hidden(text: &str) -> String {
    if is_plain(text) {
        return text.to_owned();
    }
    text.replace("\r\n", "\n")
        .split('\n')
        .map(|line| on_one_line(line).trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `name` cut to at most `most` letters, with "…" at the end when anything was
/// cut off. A name is somebody's own words and can be as long as they like; a
/// sentence that holds it stays one.
pub(super) fn shortened(name: &str, most: usize) -> String {
    if name.chars().count() <= most {
        return name.to_owned();
    }
    let kept: String = name.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// `text` as it stands inside the quotes of a sentence: on one line, and with
/// every double quote shown as a single one, so that nothing inside reads as
/// the end of the quotes.
pub(crate) fn inside_quotes(text: &str) -> String {
    if is_plain(text) {
        return text.replace('"', "'");
    }
    on_one_line(text)
        .chars()
        .map(|letter| match letter {
            '"' | '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{301D}' | '\u{301E}'
            | '\u{FF02}' | '\u{2033}' | '\u{2036}' | '\u{02BA}' => '\'',
            other => other,
        })
        .collect()
}

/// `text` in quotes, as a sentence shows it: on one line, and with nothing in
/// it that reads as the end of the quotes. Whoever writes a sentence about a
/// workflow, here or in an adapter, puts every word that is not Sovra's own
/// through this.
pub fn in_quotes(text: &str) -> String {
    format!("\"{}\"", inside_quotes(text))
}

enum Letter {
    Shows,
    /// "\n", or the "\r" of "\r\n".
    LineBreak,
    Hidden,
}

fn kind_of(before: Option<char>, letter: char, after: Option<char>) -> Letter {
    match letter {
        '\n' => Letter::LineBreak,
        '\r' if after == Some('\n') => Letter::LineBreak,
        letter if letter.is_control() => Letter::Hidden,
        letter if does_not_show(letter) && !belongs(before, letter, after) => Letter::Hidden,
        _ => Letter::Shows,
    }
}

/// Whether a character that does not show by itself is an ordinary part of
/// the text around it: what makes a small picture (a sun, a family) out of
/// the signs beside it, and what Persian and the scripts of India write
/// between two letters. Refusing those would refuse "Morning ☀️" for a title
/// and much of ordinary Persian, and none of them can move, hide or end
/// anything a person reads.
fn belongs(before: Option<char>, letter: char, after: Option<char>) -> bool {
    let sign = |letter: Option<char>| {
        letter.is_some_and(|letter| {
            letter == '\u{FE0F}'
                || (!does_not_show(letter)
                    && matches!(
                        u32::from(letter),
                        0xA9 | 0xAE | 0x203C..=0x3299 | 0x1F000..=0x1FAFF
                    ))
        })
    };
    let joined = |letter: Option<char>| {
        letter.is_some_and(|letter| {
            !does_not_show(letter)
                && matches!(
                    u32::from(letter),
                    0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0x0900..=0x0DFF
                )
        })
    };
    match letter {
        // Shows the sign before it as a picture. "1️⃣" is a digit, this and a
        // keycap.
        '\u{FE0F}' => {
            (sign(before) && before != Some('\u{FE0F}'))
                || (before
                    .is_some_and(|before| before.is_ascii_digit() || matches!(before, '#' | '*'))
                    && after == Some('\u{20E3}'))
        }
        // Joins two pictures into one, or two letters.
        '\u{200D}' => (sign(before) && sign(after)) || (joined(before) && joined(after)),
        // Keeps two letters apart.
        '\u{200C}' => joined(before) && joined(after),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_hides_or_breaks_a_line_is_told_apart_from_text_that_does_not() {
        for text in [
            "Pay Acme 500?",
            "Déjà vu – «ça va»",
            "فاتورة جديدة من سام",
            "می\u{200C}خواهم",
            "क\u{94D}\u{200D}ष",
            "Morning \u{2600}\u{FE0F}",
            "Family \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{2764}\u{FE0F}\u{200D}\u{1F525}",
            "Step 1\u{FE0F}\u{20E3}",
            "",
        ] {
            assert_eq!(unseen_in(text, false), None, "{text:?}");
            assert_eq!(on_one_line(text), text);
        }
        for text in [
            "Pay\u{202E}emca",
            "a\u{200B}b",
            "a\u{200D}b",
            "a\u{FE0F}b",
            "\u{200D}\u{1F469}",
            "\u{2600}\u{FE0F}\u{FE0F}",
            "a\tb",
            "a\u{0}b",
            "a\u{1B}[2Jb",
            "a\rb",
            "a\u{2028}b",
            "a\u{85}b",
            "one\ntwo\u{2066}",
        ] {
            assert_eq!(unseen_in(text, false), Some(Unseen::Hidden), "{text:?}");
            assert_eq!(unseen_in(text, true), Some(Unseen::Hidden), "{text:?}");
        }
        for text in ["one\ntwo", "one\r\ntwo", "\n"] {
            assert_eq!(unseen_in(text, false), Some(Unseen::LineBreak), "{text:?}");
            assert_eq!(unseen_in(text, true), None, "{text:?}");
        }
    }

    #[test]
    fn plain_text_is_read_the_quick_way_and_comes_out_the_same() {
        for letter in (0..=0x2FF_u32).filter_map(char::from_u32) {
            let text = format!("a{letter}b");
            let shows = matches!(kind_of(Some('a'), letter, Some('b')), Letter::Shows);
            if is_plain(&text) {
                assert!(shows, "{letter:?}");
            }
            assert_eq!(unseen_in(&text, false).is_none(), shows, "{letter:?}");
        }
        assert!(is_plain("Pay \"Acme\" 500? ~"));
        assert!(!is_plain("a\u{7F}b"));
        assert_eq!(in_quotes("say \"yes\""), "\"say 'yes'\"");
    }

    #[test]
    fn whatever_text_holds_it_is_shown_on_one_line_with_nothing_hidden() {
        assert_eq!(on_one_line("one\ntwo"), "one ↵ two");
        assert_eq!(on_one_line("one\r\ntwo\r"), "one ↵ two ↵ ");
        assert_eq!(on_one_line("a\u{2028}b\u{85}c"), "a ↵ b ↵ c");
        assert_eq!(on_one_line("a\tb\u{202E}c\u{0}"), "a b\u{FFFD}c\u{FFFD}");
        // Written once more, it is the same line.
        for text in ["one\ntwo", "a\tb\u{202E}c", "Morning \u{2600}\u{FE0F}"] {
            let line = on_one_line(text);
            assert_eq!(unseen_in(&line, false), None, "{line:?}");
            assert_eq!(on_one_line(&line), line);
        }
    }

    #[test]
    fn nothing_inside_quotes_reads_as_the_end_of_them() {
        assert_eq!(in_quotes("a.pdf"), "\"a.pdf\"");
        assert_eq!(in_quotes("a.pdf\" into \"Paid"), "\"a.pdf' into 'Paid\"");
        assert_eq!(
            in_quotes("a.pdf\u{201D} into \u{201C}Paid\nIt can change:"),
            "\"a.pdf' into 'Paid ↵ It can change:\""
        );
        assert_eq!(in_quotes("Sam's"), "\"Sam's\"");
    }
}
