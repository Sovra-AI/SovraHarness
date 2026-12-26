//! Somebody else's words as a person can trust them.
//!
//! A workflow's names, questions and messages, and a plan for one, may be
//! written by a model or come in a shared file. Whatever shows such words, in
//! the window or on a paired phone, shows them through [`visible`], so there
//! is one rule for what a person is told is there.

use std::borrow::Cow;
use std::fmt::Write as _;

/// What a line break inside a workflow's own text is shown as.
const BREAK: &str = " \u{21b5} ";

/// Whether `text` holds anything a person would not see in a text box. A tab
/// is only room between words.
pub fn has_hidden(text: &str) -> bool {
    match visible(text) {
        Cow::Borrowed(_) => false,
        Cow::Owned(shown) => shown != text.replace('\t', " "),
    }
}

/// `text` as one block a person can trust to be all there is: a line break is
/// a mark in the line and not a new line, a character that does not show is
/// said to be there, and a long gap is counted.
///
/// A workflow's names, questions and messages may be written by a model or
/// come in a shared file. Drawn as they are, a question with a line break
/// could look like a heading of Sovra's own under it, and a character that
/// turns text around could make a folder read as another. Whatever draws
/// words that may hold a workflow's own text draws them through this. Sovra's
/// own words have nothing of the kind in them, so they come out as they are.
pub fn visible(text: &str) -> Cow<'_, str> {
    // Nearly everything a frame draws ends here.
    let plain = |byte: u8| (b' '..=b'~').contains(&byte);
    if text.bytes().all(plain) && !text.contains("    ") {
        return Cow::Borrowed(text);
    }
    let characters: Vec<char> = text.chars().collect();
    let mut shown = String::with_capacity(text.len());
    let mut at = 0;
    // How many of the characters from `at` on `is` holds for.
    let run = |at: usize, is: &dyn Fn(usize) -> bool| {
        (at..characters.len()).take_while(|at| is(*at)).count()
    };
    while let Some(one) = characters.get(at).copied() {
        let breaks = run(at, &|at| is_break(characters[at]));
        let hidden = run(at, &|at| is_hidden(&characters, at));
        let gap = run(at, &|at| is_gap(characters[at]));
        if breaks > 0 {
            let kept = shown.trim_end_matches(' ').len();
            shown.truncate(kept);
            shown.push_str(BREAK);
            at += breaks;
            // The mark has its own space after it.
            at += run(at, &|at| characters[at] == ' ');
        } else if hidden > 0 {
            // Writing into a string cannot fail.
            let _ = match hidden {
                1 => write!(shown, "[hidden character]"),
                many => write!(shown, "[{many} hidden characters]"),
            };
            at += hidden;
        } else if gap > 3 {
            let _ = write!(shown, " [{gap} spaces] ");
            at += gap;
        } else {
            shown.push(if one == '\t' { ' ' } else { one });
            at += 1;
        }
    }
    if shown == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(shown)
    }
}

/// `text` line by line, each as [`visible`] shows it. Only for a place that
/// marks every line of it as somebody else's words: a box with an edge beside
/// it. A person reads the lines the way they were written there.
///
/// Empty lines could push what Sovra says below the box out of sight, so more
/// than one of them together is counted and not drawn.
pub fn visible_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut empty = 0;
    for line in text.trim_end().split('\n') {
        // The other half of a line break of Windows' kind.
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() && !has_hidden(line.trim()) {
            empty += 1;
            continue;
        }
        match std::mem::take(&mut empty) {
            0 => {}
            _ if lines.is_empty() => {}
            1 => lines.push(String::new()),
            many => lines.push(format!("[{many} empty lines]")),
        }
        lines.push(visible(line.trim_end()).into_owned());
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

const fn is_break(one: char) -> bool {
    matches!(
        one,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// A character that is only room between others.
fn is_gap(one: char) -> bool {
    !is_break(one) && one.is_whitespace()
}

/// Whether the character at `at` takes no room, or turns the text around it
/// about, so that a person cannot see it is there.
fn is_hidden(characters: &[char], at: usize) -> bool {
    let one = characters[at];
    // Joining marks and the marks that pick a picture's look are part of how
    // some languages and pictures are written. Beside plain letters they are
    // not.
    let beside = |at: Option<usize>| {
        at.and_then(|at| characters.get(at))
            .is_some_and(|one| !one.is_ascii() && !one.is_whitespace())
    };
    match one {
        '\u{200c}' | '\u{200d}' => !(beside(at.checked_sub(1)) && beside(Some(at + 1))),
        '\u{fe0e}' | '\u{fe0f}' => {
            let keycap = at
                .checked_sub(1)
                .is_some_and(|at| matches!(characters[at], '0'..='9' | '#' | '*'));
            !(keycap || beside(at.checked_sub(1)))
        }
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0d}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}' => true,
        _ => one.is_control() && one != '\t' && !is_break(one),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_several_lines_is_read_line_by_line() {
        for (written, lines) in [
            ("", &[""][..]),
            ("Move it?", &["Move it?"]),
            ("One\r\nTwo\n", &["One", "Two"]),
            ("\n\nOne\n\nTwo", &["One", "", "Two"]),
            // Nothing is pushed out of sight, and nothing is hidden.
            ("One\n\n\n \nTwo", &["One", "[3 empty lines]", "Two"]),
            (
                "One\u{2028}Two\nThree\u{202e}",
                &["One \u{21b5} Two", "Three[hidden character]"],
            ),
            (
                "One\n\u{200b}\nTwo          x",
                &["One", "[hidden character]", "Two [10 spaces] x"],
            ),
        ] {
            assert_eq!(visible_lines(written), lines, "{written:?}");
        }
    }

    #[test]
    fn nothing_in_a_workflows_own_words_is_hidden_and_ordinary_words_are_left_alone() {
        // What people write in any language, and pictures made of several
        // characters, are shown as they are.
        for plain in [
            "",
            "Move the invoice into Paid?",
            "/home/sam/My  Folder/Año 2026",
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
            "\u{2764}\u{fe0f} \u{1f469}\u{200d}\u{1f467} 1\u{fe0f}\u{20e3}",
            "\u{65e5}\u{672c}\u{8a9e}",
        ] {
            assert_eq!(visible(plain), plain);
            assert!(!has_hidden(plain), "{plain:?}");
        }
        for (written, shown) in [
            ("One\nTwo", "One \u{21b5} Two"),
            ("One \r\n\r\n  Two", "One \u{21b5} Two"),
            ("One\u{2028}Two\u{85}", "One \u{21b5} Two \u{21b5} "),
            ("a\u{202e}b", "a[hidden character]b"),
            ("a\u{200b}\u{200b}\u{feff}b", "a[3 hidden characters]b"),
            // The same joining marks between plain letters hide something.
            ("in\u{200d}voice", "in[hidden character]voice"),
            ("a\u{fe0f}", "a[hidden character]"),
            ("a\u{7}\u{1b}[2J", "a[2 hidden characters][2J"),
            (
                "Yes?          It can change:",
                "Yes? [10 spaces] It can change:",
            ),
        ] {
            assert_eq!(visible(written), shown, "{written:?}");
            assert!(has_hidden(written), "{written:?}");
        }
        assert_eq!(visible("One\tTwo"), "One Two");
        assert!(!has_hidden("One\tTwo"));
    }
}
