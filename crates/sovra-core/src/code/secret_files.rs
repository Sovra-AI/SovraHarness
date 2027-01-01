//! Whether a file that is about to be saved in a project's history holds something
//! that looks like a password or a private key. What is saved there once is hard to
//! take back, and a project is often published later.
//!
//! The words for the person and the rules live here; the runtime reads the files.
//! The detector ([`crate::secrets_scan`]) can be wrong both ways, so the person can
//! always choose to save a file all the same, and the guide says what is not checked.

use std::borrow::Cow;

use crate::secrets_scan::{contains_secret, secrets_in};

/// How much of the start of each file is read. Passwords sit in settings and source
/// files, which are far smaller; a bigger file is a log, a data file or a bundle.
pub const READ_LIMIT: usize = 1024 * 1024;
/// A file with a zero byte this near its start is a picture, a program or an
/// archive, not text.
pub const TELLS_BINARY: usize = 8_000;

/// The start of a file as text, or `None` when it is not a text file.
fn text_of(start: &[u8]) -> Option<Cow<'_, str>> {
    let start = &start[..start.len().min(READ_LIMIT)];
    // Windows programs write plain text like this too, and it is full of zero bytes.
    let wide = match start {
        [0xFF, 0xFE, rest @ ..] => Some((rest, u16::from_le_bytes as fn([u8; 2]) -> u16)),
        [0xFE, 0xFF, rest @ ..] => Some((rest, u16::from_be_bytes as fn([u8; 2]) -> u16)),
        _ => None,
    };
    if let Some((rest, unit)) = wide {
        let (pairs, _) = rest.as_chunks::<2>();
        let units = pairs.iter().map(|pair| unit(*pair));
        return Some(Cow::Owned(
            char::decode_utf16(units)
                .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        ));
    }
    if looks_binary(start) {
        return None;
    }
    Some(String::from_utf8_lossy(start))
}

/// Whether the first [`TELLS_BINARY`] bytes already show that a file is not text,
/// so the rest of it need not be read.
#[must_use]
pub fn looks_binary(start: &[u8]) -> bool {
    !start.starts_with(&[0xFF, 0xFE])
        && !start.starts_with(&[0xFE, 0xFF])
        && start[..start.len().min(TELLS_BINARY)].contains(&0)
}

/// Whether the start of a file holds something that looks like a password or key.
#[must_use]
pub fn holds_secret(start: &[u8]) -> bool {
    text_of(start).is_some_and(|text| contains_secret(&text))
}

/// Whether `now` holds something that looks like a password or key and that `before`,
/// the version already saved, does not. A file the person chose to save all the same
/// is not asked about again for each later change to it.
#[must_use]
pub fn adds_secret(before: Option<&[u8]>, now: &[u8]) -> bool {
    let Some(now) = text_of(now) else {
        return false;
    };
    if !contains_secret(&now) {
        return false;
    }
    let before = before.and_then(text_of).unwrap_or_default();
    secrets_in(&now)
        .into_iter()
        .any(|secret| !before.contains(secret))
}

/// The line that leaves exactly the file at `path` (from the top of the project) out
/// of everything saved later, in the project's own list of such files.
#[must_use]
pub fn leave_out_line(path: &str) -> String {
    let mut line = String::with_capacity(path.len() + 1);
    // Only this file, not every file of its name.
    line.push('/');
    for letter in path.chars() {
        match letter {
            '\\' | '*' | '?' | '[' | ']' => {
                line.push('\\');
                line.push(letter);
            }
            // A name that is not plain text was read with this mark in place of the
            // part that could not be: any letters may stand there.
            char::REPLACEMENT_CHARACTER => line.push('*'),
            // A line cannot hold a line break. One letter of any kind may stand there.
            letter if letter.is_control() => line.push('?'),
            letter => line.push(letter),
        }
    }
    // Spaces at the end of a line are dropped unless they are marked.
    if line.ends_with(' ') {
        line.pop();
        line.push_str("\\ ");
    }
    line
}

/// Said above the files a starting point leaves out because of what is in them.
#[must_use]
pub fn left_out_note(files: usize) -> Option<String> {
    match files {
        0 => None,
        1 => Some(
            "Sovra also looked inside the files. This one holds something that looks like a password or key, so it is left out of sessions' copies and of everything saved in this project later. If it is not a real one, tick the file to include it."
                .to_owned(),
        ),
        files => Some(format!(
            "Sovra also looked inside the files. These {files} hold something that looks like a password or key, so they are left out of sessions' copies and of everything saved in this project later. If one is not a real password, tick the file to include it."
        )),
    }
}

/// Said when the folder changed between the question and the yes, so the person is
/// asked once more.
pub const ASKED_AGAIN: &str = "The folder changed while you were deciding, so nothing is saved yet. Look at the files below once more.";

#[cfg(test)]
#[path = "secret_files_tests.rs"]
mod tests;
