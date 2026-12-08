//! Long tool output, cut the way `OpenCode` cuts it (`tool-output.ts`): at 2,000
//! lines or 50 KiB, whichever comes first, with a marker telling the helper where
//! the full text was saved so it can read or search the rest. The runtime writes the
//! file and removes saved files after seven days.

/// Lines shown inline, as `OpenCode`.
pub const MAX_OUTPUT_LINES: usize = 2_000;
/// Bytes shown inline, as `OpenCode` (50 KiB).
pub const MAX_OUTPUT_BYTES: usize = 50 * 1024;
/// How long saved full output is kept.
pub const OUTPUT_RETENTION_DAYS: u64 = 7;
/// The folder (under the app's data folder) holding saved output.
pub const OUTPUT_DIRECTORY: &str = "tool-output";

/// Output that went over a limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The start that fits, never ending on a line break.
    pub shown: String,
    pub shown_lines: usize,
    pub total_lines: usize,
    /// Whether the last shown line stops mid-line.
    pub last_line_cut: bool,
}

/// `None` when `text` fits within `max_lines` and `max_bytes`.
pub fn cut(text: &str, max_lines: usize, max_bytes: usize) -> Option<Cut> {
    let total_lines = count_lines(text);
    if total_lines <= max_lines && text.len() <= max_bytes {
        return None;
    }
    let end = after_lines(text, max_lines).min(byte_boundary(text, max_bytes));
    let head = &text[..end];
    let shown = head
        .strip_suffix("\r\n")
        .or_else(|| head.strip_suffix('\n'))
        .unwrap_or(head);
    // Counted before the final line break is stripped, so a blank last line counts.
    let shown_lines = count_lines(head);
    let rest = &text[shown.len()..];
    let last_line_cut = shown_lines > 0
        && shown.len() < text.len()
        && !rest.starts_with('\n')
        && !rest.starts_with("\r\n");
    Some(Cut {
        shown: shown.to_owned(),
        shown_lines,
        total_lines,
        last_line_cut,
    })
}

/// The note that follows a cut: where the rest is, or why it couldn't be saved.
pub fn marker(cut: &Cut, saved: Result<&str, &str>) -> String {
    let range = if cut.shown_lines == 0 {
        "0 lines".to_owned()
    } else {
        format!("lines 1-{}", cut.shown_lines)
    };
    let cut_note = if cut.last_line_cut {
        " (last line cut)"
    } else {
        ""
    };
    let place = match saved {
        Ok(path) => format!("full output saved to {path}"),
        Err(reason) => format!("full output could not be saved: {reason}"),
    };
    format!(
        "[showing {range} of {}{cut_note}; {place}]",
        cut.total_lines
    )
}

/// What the helper reads: the shown start, then the marker on its own line.
pub fn bounded(cut: &Cut, saved: Result<&str, &str>) -> String {
    let marker = marker(cut, saved);
    if cut.shown.is_empty() {
        marker
    } else {
        format!("{}\n{marker}", cut.shown)
    }
}

/// A saved output file's name: `tool_` and twelve or more hex digits, the pattern
/// cleanup removes, so nothing else in the folder is ever deleted.
pub fn output_file_name(unique: u64) -> String {
    format!("tool_{unique:012x}")
}

/// Whether `name` is a saved output file that cleanup may remove.
pub fn is_output_file(name: &str) -> bool {
    name.strip_prefix("tool_").is_some_and(|rest| {
        (12..=16).contains(&rest.len()) && rest.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// Lines in `text`, not counting an empty one after a final line break.
fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let breaks = text.bytes().filter(|byte| *byte == b'\n').count();
    if text.ends_with('\n') {
        breaks
    } else {
        breaks + 1
    }
}

/// Where the line after the first `count` lines starts, or the end of `text`.
fn after_lines(text: &str, count: usize) -> usize {
    let mut index = 0;
    for _ in 0..count {
        match text[index..].find('\n') {
            Some(offset) => index += offset + 1,
            None => return text.len(),
        }
    }
    index
}

/// The longest start of `text` within `budget` bytes that doesn't split a character
/// or a `\r\n` pair.
fn byte_boundary(text: &str, budget: usize) -> usize {
    if budget >= text.len() {
        return text.len();
    }
    let mut index = budget;
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    if index > 0
        && text.as_bytes()[index - 1] == b'\r'
        && text.as_bytes().get(index) == Some(&b'\n')
    {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::{Cut, bounded, cut, is_output_file, marker, output_file_name};

    #[test]
    fn short_output_is_left_alone() {
        assert_eq!(cut("one\ntwo\n", 10, 100), None);
        assert_eq!(cut("", 10, 100), None);
    }

    #[test]
    fn the_line_limit_cuts_at_a_line_end() {
        let text = "a\nb\nc\nd\n";
        let result = cut(text, 2, 1_000).expect("cut");
        assert_eq!(
            result,
            Cut {
                shown: "a\nb".to_owned(),
                shown_lines: 2,
                total_lines: 4,
                last_line_cut: false,
            }
        );
        assert_eq!(
            bounded(&result, Ok("/data/tool-output/tool_0000000000ab")),
            "a\nb\n[showing lines 1-2 of 4; full output saved to /data/tool-output/tool_0000000000ab]"
        );
    }

    #[test]
    fn the_byte_limit_can_cut_mid_line_without_splitting_a_character() {
        let text = "héllo wörld\nnext\n";
        let result = cut(text, 100, 3).expect("cut");
        // `é` is two bytes, so three bytes end after it.
        assert_eq!(result.shown, "hé");
        assert!(result.last_line_cut);
        assert_eq!(
            marker(&result, Err("no space left on device")),
            "[showing lines 1-1 of 2 (last line cut); full output could not be saved: no space left on device]"
        );
        let crlf = cut("ab\r\ncd", 100, 3).expect("cut");
        assert_eq!(crlf.shown, "ab");
        assert!(!crlf.last_line_cut);
    }

    #[test]
    fn nothing_fits() {
        let result = cut("abcdef", 100, 0).expect("cut");
        assert_eq!(result.shown, "");
        assert_eq!(result.shown_lines, 0);
        assert_eq!(
            bounded(&result, Ok("/x")),
            "[showing 0 lines of 1; full output saved to /x]"
        );
    }

    #[test]
    fn only_saved_output_files_are_cleaned_up() {
        let name = output_file_name(0xab);
        assert_eq!(name, "tool_0000000000ab");
        assert!(is_output_file(&name));
        assert!(is_output_file("tool_0123456789abcdef"));
        assert!(!is_output_file("tool_123"));
        assert!(!is_output_file("notes.txt"));
        assert!(!is_output_file("tool_zzzzzzzzzzzz"));
        assert!(!is_output_file("tool_0123456789ab/../../secret"));
        assert!(!is_output_file("tool_0123456789ab.txt"));
    }
}
