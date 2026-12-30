//! Reader notes: what a document reader left out, said in a bounded number of words.
//!
//! An archive can hold thousands of parts with the same limitation. One line for each
//! made notes of several hundred kilobytes, and nobody reads those.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The most bytes one file's note takes.
pub(crate) const MAX_NOTE_BYTES: usize = 2_048;

/// Ends the general part of a note; one line per detail follows.
const DETAILS: &str = "Reader details:\n";

const INCOMPLETE: &str =
    "Reading may be incomplete. Check the original before relying on this file. ";

/// How many parts are named for one kind of problem.
const NAMED: usize = 3;
const NAME_BYTES: usize = 96;
const MESSAGE_BYTES: usize = 480;

/// Adds what the reader reported to a file's note.
pub(crate) fn with_details(note: Option<String>, mut warnings: Vec<String>) -> Option<String> {
    warnings.sort();
    warnings.dedup();
    if warnings.is_empty() {
        return note;
    }
    let mut note = note.unwrap_or_default();
    if !note.is_empty() {
        note.push('\n');
    }
    note.push_str(INCOMPLETE);
    note.push_str(DETAILS);
    let lines: Vec<&str> = warnings.iter().map(String::as_str).collect();
    note.push_str(&condensed(
        &lines,
        MAX_NOTE_BYTES.saturating_sub(note.len()),
    ));
    Some(note)
}

/// A shorter form of a note saved before notes were bounded, or `None` when it is
/// short enough already.
pub(crate) fn shortened(note: &str) -> Option<String> {
    if note.len() <= MAX_NOTE_BYTES {
        return None;
    }
    if let Some((general, details)) = note.split_once(DETAILS)
        && general.len() + DETAILS.len() < MAX_NOTE_BYTES / 2
    {
        let lines: Vec<&str> = details.lines().collect();
        let room = MAX_NOTE_BYTES - general.len() - DETAILS.len();
        return Some(format!("{general}{DETAILS}{}", condensed(&lines, room)));
    }
    Some(cut(note, MAX_NOTE_BYTES))
}

/// Every detail when they fit into `room` bytes. Otherwise one line for each kind of
/// problem, most frequent first, with the number of parts and the first few names.
fn condensed(details: &[&str], room: usize) -> String {
    let size: usize = details.iter().map(|line| line.len() + 1).sum();
    if size <= room {
        return details.join("\n");
    }
    // A detail reads "part: what is wrong with it".
    let mut kinds = BTreeMap::<&str, Vec<&str>>::new();
    for detail in details {
        let (name, problem) = detail.split_once(": ").unwrap_or(("", detail));
        kinds.entry(problem).or_default().push(name);
    }
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by_key(|(_, names)| std::cmp::Reverse(names.len()));
    let mut text = String::new();
    let total = kinds.len();
    for (index, (problem, names)) in kinds.into_iter().enumerate() {
        let mut line = cut(problem, MESSAGE_BYTES);
        if let [name] = names.as_slice() {
            if !name.is_empty() {
                line = format!("{}: {line}", cut(name, NAME_BYTES));
            }
        } else {
            let first: Vec<_> = names
                .iter()
                .take(NAMED)
                .map(|name| cut(name, NAME_BYTES))
                .collect();
            let _ = write!(
                line,
                " This applies to {} parts, including {}.",
                names.len(),
                first.join(", ")
            );
        }
        // Always leaves room to say how many kinds are not listed.
        let more = format!("And {} more kinds of problems.", total - index);
        if text.len() + line.len() + 2 + more.len() > room {
            text.push_str(&more);
            return text;
        }
        text.push_str(&line);
        text.push('\n');
    }
    text.pop();
    text
}

/// The beginning of a text, at most `bytes` long.
pub(crate) fn cut(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        text.to_owned()
    } else {
        format!(
            "{}…",
            &text[..text.floor_char_boundary(bytes - '…'.len_utf8())]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: &str = "Picture, audio or video content was not read.";

    #[test]
    fn a_few_details_are_kept_word_for_word() {
        let note = with_details(
            Some("Kept as source.".into()),
            vec![
                "b.png: Not read.".into(),
                "a.png: Not read.".into(),
                "a.png: Not read.".into(),
            ],
        );
        assert_eq!(
            note.as_deref(),
            Some(
                "Kept as source.\nReading may be incomplete. Check the original before relying on this file. Reader details:\na.png: Not read.\nb.png: Not read."
            )
        );
        assert_eq!(with_details(None, vec![]), None);
        assert_eq!(shortened(note.as_deref().unwrap()), None);
    }

    #[test]
    fn thousands_of_details_become_counts_with_a_few_names() {
        let mut warnings: Vec<String> = (0..5_000)
            .map(|n| format!("assets/picture-{n:04}.png: {PICTURE}"))
            .collect();
        warnings
            .push("notes.doc: The document reader could not finish: damaged. Repair it.".into());
        let note = with_details(None, warnings.clone()).unwrap();
        assert!(note.len() <= MAX_NOTE_BYTES, "{}", note.len());
        assert!(note.contains(
            "This applies to 5000 parts, including assets/picture-0000.png, assets/picture-0001.png, assets/picture-0002.png."
        ));
        assert!(
            note.ends_with("notes.doc: The document reader could not finish: damaged. Repair it.")
        );
        // What an earlier version saved for the same file becomes the same note.
        warnings.sort();
        let before = format!("{INCOMPLETE}{DETAILS}{}", warnings.join("\n"));
        assert_eq!(shortened(&before).as_deref(), Some(note.as_str()));
    }

    #[test]
    fn many_different_problems_and_long_words_stay_within_the_limit() {
        let warnings: Vec<String> = (0..300)
            .map(|n| format!("{}{n}: {}{n}", "é".repeat(400), "ü".repeat(900)))
            .collect();
        let note = with_details(Some("General.".into()), warnings).unwrap();
        assert!(note.len() <= MAX_NOTE_BYTES, "{}", note.len());
        assert!(note.contains("more kinds of problems."), "{note}");
        let plain = shortened(&"ß".repeat(4_000)).unwrap();
        assert!(plain.len() <= MAX_NOTE_BYTES && plain.ends_with('…'));
    }
}
