//! Long secrets across several keychain entries.
//!
//! Windows Credential Manager refuses a value over 2560 bytes of UTF-16 (1280
//! characters). A saved Microsoft work or school sign-in is often longer than that
//! on its own. A value that fits is stored exactly as before, in one entry, so
//! sign-ins saved by earlier versions stay readable. A longer one becomes a short
//! header in the entry itself plus numbered part entries beside it.

use sovra_core::models::ModelError;

/// The most UTF-16 units one entry holds on this system. Windows allows 1280; the
/// margin leaves room for any wrapping the store adds. macOS and Linux have no such
/// limit, and one entry there means one keychain permission prompt, not several.
pub(super) const ENTRY_UNITS: usize = if cfg!(windows) { 1000 } else { usize::MAX };

/// Marks an entry whose value lives in part entries: `sovra-parts:1:<parts>:<units>`.
const HEADER: &str = "sovra-parts:1:";
/// More parts than any real secret needs; bounds what a damaged header can ask for.
const MAX_PARTS: usize = 64;

/// One named value in the operating system's store. `None` means no such entry.
pub(super) trait Entries {
    fn read(&self, id: &str) -> Result<Option<String>, ModelError>;
    fn write(&self, id: &str, value: &str) -> Result<(), ModelError>;
    fn remove(&self, id: &str) -> Result<(), ModelError>;
}

fn part_id(id: &str, number: usize) -> String {
    format!("{id}.part{number}")
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `(parts, units)` when `value` is a header written by `set`.
fn header(value: &str) -> Option<(usize, usize)> {
    let (parts, total) = value.strip_prefix(HEADER)?.split_once(':')?;
    let parts = parts.parse().ok().filter(|parts| *parts <= MAX_PARTS)?;
    Some((parts, total.parse().ok()?))
}

/// Cuts `value` into pieces of at most `limit` UTF-16 units, never inside a character.
fn pieces(value: &str, limit: usize) -> Vec<&str> {
    let mut result = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (at, character) in value.char_indices() {
        let size = character.len_utf16();
        if used + size > limit && at > start {
            result.push(&value[start..at]);
            (start, used) = (at, 0);
        }
        used += size;
    }
    if start < value.len() {
        result.push(&value[start..]);
    }
    result
}

/// The saved value, or an empty string when nothing (or only a torn write) is there.
pub(super) fn get(entries: &dyn Entries, id: &str) -> Result<String, ModelError> {
    let Some(first) = entries.read(id)? else {
        return Ok(String::new());
    };
    let Some((parts, total)) = header(&first) else {
        return Ok(first);
    };
    let mut value = String::new();
    for number in 1..=parts {
        let Some(part) = entries.read(&part_id(id, number))? else {
            // A write that stopped half-way. Half a secret is no secret: the person
            // signs in again rather than Sovra sending a damaged one.
            return Ok(String::new());
        };
        value.push_str(&part);
    }
    Ok(if units(&value) == total {
        value
    } else {
        String::new()
    })
}

pub(super) fn set(
    entries: &dyn Entries,
    id: &str,
    value: &str,
    limit: usize,
) -> Result<(), ModelError> {
    let before = entries
        .read(id)?
        .and_then(|first| header(&first))
        .map_or(0, |(parts, _)| parts);
    // A value that fits is written exactly as earlier versions wrote it. One that
    // happens to look like a header is split so it can never be misread as one.
    let whole = units(value) <= limit && !value.starts_with(HEADER);
    let pieces = if whole {
        Vec::new()
    } else {
        pieces(value, limit.max(2))
    };
    if pieces.len() > MAX_PARTS {
        return Err(ModelError(
            "This is too long for this computer's keychain.".into(),
        ));
    }
    // Parts first, the header last: a reader never sees a header whose parts are
    // not all there yet.
    for (index, piece) in pieces.iter().enumerate() {
        entries.write(&part_id(id, index + 1), piece)?;
    }
    if whole {
        entries.write(id, value)?;
    } else {
        entries.write(id, &format!("{HEADER}{}:{}", pieces.len(), units(value)))?;
    }
    for number in pieces.len() + 1..=before {
        entries.remove(&part_id(id, number))?;
    }
    Ok(())
}

pub(super) fn delete(entries: &dyn Entries, id: &str) -> Result<(), ModelError> {
    let parts = entries
        .read(id)?
        .and_then(|first| header(&first))
        .map_or(0, |(parts, _)| parts);
    // The entry itself goes first, so a failure part-way leaves nothing readable.
    entries.remove(id)?;
    for number in 1..=parts {
        entries.remove(&part_id(id, number))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    /// Windows' limit: 2560 bytes of UTF-16.
    const WINDOWS_UNITS: usize = 1280;

    /// Refuses long values the way Windows Credential Manager does.
    #[derive(Default)]
    struct Limited(Mutex<BTreeMap<String, String>>);

    impl Limited {
        fn names(&self) -> Vec<String> {
            self.0.lock().unwrap().keys().cloned().collect()
        }
    }

    impl Entries for Limited {
        fn read(&self, id: &str) -> Result<Option<String>, ModelError> {
            Ok(self.0.lock().unwrap().get(id).cloned())
        }
        fn write(&self, id: &str, value: &str) -> Result<(), ModelError> {
            if value.encode_utf16().count() > WINDOWS_UNITS {
                return Err(ModelError("too long".into()));
            }
            self.0.lock().unwrap().insert(id.into(), value.into());
            Ok(())
        }
        fn remove(&self, id: &str) -> Result<(), ModelError> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    #[test]
    fn a_long_sign_in_is_saved_across_entries_and_read_back_whole() {
        let store = Limited::default();
        let long: String = ('a'..='z').cycle().take(4000).collect();
        assert!(store.write("connection.microsoft", &long).is_err());
        set(&store, "connection.microsoft", &long, 1000).unwrap();
        assert_eq!(get(&store, "connection.microsoft").unwrap(), long);
        assert_eq!(
            store.names(),
            [
                "connection.microsoft",
                "connection.microsoft.part1",
                "connection.microsoft.part2",
                "connection.microsoft.part3",
                "connection.microsoft.part4",
            ]
        );
        // A neighbour with a longer name is a different entry and stays untouched.
        set(&store, "connection.microsoft.client", "public ids", 1000).unwrap();
        delete(&store, "connection.microsoft").unwrap();
        assert_eq!(store.names(), ["connection.microsoft.client"]);
        assert_eq!(get(&store, "connection.microsoft").unwrap(), "");
    }

    #[test]
    fn a_short_value_is_stored_as_before_and_older_saved_values_still_read() {
        let store = Limited::default();
        // Saved by an earlier version: one plain entry.
        store.write("connection.google", "{\"saved\":1}").unwrap();
        assert_eq!(get(&store, "connection.google").unwrap(), "{\"saved\":1}");
        set(&store, "openrouter", "sk-short", 1000).unwrap();
        assert_eq!(store.names(), ["connection.google", "openrouter"]);
        assert_eq!(
            store.read("openrouter").unwrap().as_deref(),
            Some("sk-short")
        );
        assert_eq!(get(&store, "missing").unwrap(), "");
        delete(&store, "missing").unwrap();
    }

    #[test]
    fn a_value_that_shrinks_or_grows_leaves_no_stale_parts() {
        let store = Limited::default();
        set(&store, "id", &"x".repeat(3500), 1000).unwrap();
        assert_eq!(store.names().len(), 5);
        set(&store, "id", &"y".repeat(1500), 1000).unwrap();
        assert_eq!(store.names(), ["id", "id.part1", "id.part2"]);
        assert_eq!(get(&store, "id").unwrap(), "y".repeat(1500));
        set(&store, "id", "small", 1000).unwrap();
        assert_eq!(store.names(), ["id"]);
        assert_eq!(get(&store, "id").unwrap(), "small");
    }

    #[test]
    fn characters_are_never_cut_in_half_and_the_limit_counts_utf16_units() {
        let store = Limited::default();
        // Each of these is two UTF-16 units and four UTF-8 bytes.
        let wide = "\u{1F511}".repeat(1200);
        set(&store, "id", &wide, 1001).unwrap();
        assert_eq!(get(&store, "id").unwrap(), wide);
        assert_eq!(pieces(&wide, 1001).len(), 3);
        assert!(pieces(&wide, 1001).iter().all(|piece| units(piece) <= 1000));
        assert_eq!(pieces("", 10), Vec::<&str>::new());
        assert_eq!(pieces("abcde", 2), ["ab", "cd", "e"]);
    }

    #[test]
    fn a_torn_or_look_alike_value_is_never_returned_as_a_secret() {
        let store = Limited::default();
        set(&store, "id", &"x".repeat(2500), 1000).unwrap();
        store.remove("id.part2").unwrap();
        assert_eq!(get(&store, "id").unwrap(), "");
        // Parts from two different writes do not add up to the recorded length.
        set(&store, "id", &"x".repeat(2500), 1000).unwrap();
        store.write("id.part3", "short").unwrap();
        assert_eq!(get(&store, "id").unwrap(), "");
        // A secret that itself looks like a header round-trips instead of being
        // read as one.
        let odd = "sovra-parts:1:3:9";
        set(&store, "odd", odd, 1000).unwrap();
        assert_eq!(get(&store, "odd").unwrap(), odd);
        // A damaged header cannot make Sovra read an unbounded number of entries.
        store.write("bad", "sovra-parts:1:999999:5").unwrap();
        assert_eq!(get(&store, "bad").unwrap(), "sovra-parts:1:999999:5");
    }
}
