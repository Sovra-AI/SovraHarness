//! The two file actions that only look: list a folder, and read a text file.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::time::UNIX_EPOCH;

use cap_std::fs::Metadata;
use sovra_core::workflow_files::CallWatch;
use sovra_core::workflows::{MAX_FILES_LISTED, MAX_TEXT_READ_BYTES, Value, in_quotes};

use super::folder::{Folder, open_file};
use super::{Given, Halt, LocalWorkflowFiles, is_working_name, out_of_time, refuse_working_name};

/// The most bytes of a file that are read to find [`MAX_TEXT_READ_BYTES`] of
/// text in it: text saved four bytes to a letter needs four times as many.
const MAX_BYTES_READ: usize = MAX_TEXT_READ_BYTES * 4 + 4;

/// When a file last changed, in milliseconds as a `Timestamp` counts them.
/// Zero for a time before 1970 or one the disk does not keep.
fn changed_time(found: &Metadata) -> i64 {
    found
        .modified()
        .ok()
        .and_then(|time| time.into_std().duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

impl LocalWorkflowFiles {
    /// `files.list`: the ordinary files directly inside a folder, in the
    /// order of their names.
    pub(super) fn list(&self, given: &Given<'_>, watch: &CallWatch) -> Result<Value, Halt> {
        let folder = self.open_folder(given.text("folder")?)?;
        // Compared as written, capitals and small letters counting as the
        // same. It is never a pattern.
        let ending = given.maybe_text("ending").map(str::to_lowercase);
        let cannot = |folder: &Folder| {
            Halt::Refused(format!(
                "Sovra could not look through {}.",
                in_quotes(folder.name())
            ))
        };
        let entries = folder.dir.entries().map_err(|error| {
            tracing::debug!(kind = ?error.kind(), "a workflow folder could not be listed");
            cannot(&folder)
        })?;
        // Only the first names in order are kept while the folder is walked,
        // so a folder of a million files costs no more memory than a small one.
        let mut first: BTreeMap<String, (u64, i64)> = BTreeMap::new();
        let mut count: usize = 0;
        for entry in entries {
            if watch.stopped() {
                return Err(out_of_time());
            }
            let entry = entry.map_err(|_| cannot(&folder))?;
            // A name that is not text cannot be given back as text.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if is_working_name(&name) {
                continue;
            }
            if let Some(ending) = &ending
                && !name.to_lowercase().ends_with(ending.as_str())
            {
                continue;
            }
            // A name that comes after all the ones that are kept is only
            // counted. What it is, the folder says beside the name, so the
            // disk is not asked about each file of a folder of thousands. A
            // disk whose folders do not say it is asked, as for the others.
            let beyond = first.len() >= MAX_FILES_LISTED
                && first.last_key_value().is_some_and(|(last, _)| name > *last);
            if beyond && let Ok(kind) = entry.file_type() {
                if kind.is_file() {
                    count += 1;
                    continue;
                }
                if kind.is_dir() || kind.is_symlink() {
                    continue;
                }
            }
            // Asked of the entry itself: a link is seen as a link and never
            // followed. An entry that went away meanwhile is not a file.
            let Ok(found) = entry.metadata() else {
                continue;
            };
            if !found.is_file() {
                continue;
            }
            count += 1;
            first.insert(name, (found.len(), changed_time(&found)));
            if first.len() > MAX_FILES_LISTED {
                first.pop_last();
            }
        }
        let files = first
            .into_iter()
            .map(|(name, (size, changed))| {
                Value::record([
                    ("name", Value::text(name)),
                    (
                        "size",
                        Value::number(i64::try_from(size).unwrap_or(i64::MAX)),
                    ),
                    ("changed_time", Value::number(changed)),
                ])
            })
            .collect();
        Ok(Value::record([
            ("files", Value::List(files)),
            (
                "count",
                Value::number(i64::try_from(count).unwrap_or(i64::MAX)),
            ),
            ("shortened", Value::YesNo(count > MAX_FILES_LISTED)),
        ]))
    }

    /// `files.read_text`: the words in a text file, up to
    /// [`MAX_TEXT_READ_BYTES`] of them.
    pub(super) fn read_text(&self, given: &Given<'_>, watch: &CallWatch) -> Result<Value, Halt> {
        let name = given.text("file")?;
        refuse_working_name(name)?;
        let folder = self.open_folder(given.text("folder")?)?;
        let mut opened = open_file(&folder, name, &self.faults)?;
        if watch.stopped() {
            return Err(out_of_time());
        }
        let mut bytes = Vec::new();
        let read = (&mut opened.file)
            .take(u64::try_from(MAX_BYTES_READ).unwrap_or(u64::MAX))
            .read_to_end(&mut bytes);
        if let Err(error) = read {
            tracing::debug!(kind = ?error.kind(), "a workflow file could not be read");
            return Err(Halt::Refused(format!(
                "Sovra could not read {} in {}.",
                in_quotes(name),
                in_quotes(folder.name())
            )));
        }
        // More of the file lies beyond what was read.
        let more = u64::try_from(bytes.len()).is_ok_and(|read| opened.found.len() > read)
            || bytes.len() >= MAX_BYTES_READ;
        let Some(mut text) = decode(&bytes, more) else {
            return Err(Halt::Refused(format!(
                "{} in {} is not a text file, so Sovra did not read it.",
                in_quotes(name),
                in_quotes(folder.name())
            )));
        };
        let mut shortened = more;
        if text.len() > MAX_TEXT_READ_BYTES {
            // Ends on a whole character.
            text.truncate(text.floor_char_boundary(MAX_TEXT_READ_BYTES));
            shortened = true;
        }
        Ok(Value::record([
            ("text", Value::text(text)),
            ("shortened", Value::YesNo(shortened)),
        ]))
    }
}

/// The text `bytes` hold, or `None` when they are not text. Nothing is
/// guessed from bytes that do not decode: no letter is ever made up.
///
/// When the file goes on beyond `bytes`, the cut may have landed inside a
/// letter. Up to three bytes are then left off the end, which is the most one
/// unfinished letter takes in any encoding read here.
fn decode(bytes: &[u8], more: bool) -> Option<String> {
    let most_left_off = if more { 3.min(bytes.len()) } else { 0 };
    (0..=most_left_off).find_map(|left_off| {
        crate::text::decode_with_limit(&bytes[..bytes.len() - left_off], usize::MAX)
            .ok()
            .flatten()
            .map(|text| text.content.into_owned())
    })
}
