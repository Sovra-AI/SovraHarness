//! The mark by which a file action knows a file again.
//!
//! A copy and a move give this back, and their undo is handed it. It is the
//! file's size in bytes and a BLAKE3 hash of everything in it, so it is the
//! same for the same content wherever the file is and whatever it is called,
//! and different as soon as one byte is.
//!
//! It holds nothing about where the file is or when it changed. A file that
//! was moved to another disk and back, or touched without being changed, is
//! still the file. A file with other content is not, and no size or date can
//! stand in for reading it: two invoices of the same length saved in the same
//! second differ only in their bytes.

use std::io::{self, Read as _, Seek as _};

use cap_std::fs::File;
use sovra_core::workflow_files::CallWatch;

/// How much of a file is read at a time. Small enough that a call which has
/// run out of time is noticed quickly.
pub(super) const CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fingerprint {
    size: u64,
    hash: blake3::Hash,
}

impl Fingerprint {
    /// The text a step gives back: `b3-<bytes>-<hash>`.
    pub(super) fn text(&self) -> String {
        format!("b3-{}-{}", self.size, self.hash.to_hex())
    }

    /// Reads a mark back. Anything that is not exactly what [`Self::text`]
    /// writes is no mark at all.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix("b3-")?;
        let (size, hash) = rest.split_once('-')?;
        let all_digits = !size.is_empty() && size.bytes().all(|byte| byte.is_ascii_digit());
        // One way to write each mark: no sign, no leading zero.
        if !all_digits || (size.len() > 1 && size.starts_with('0')) {
            return None;
        }
        let found = Self {
            size: size.parse().ok()?,
            hash: blake3::Hash::from_hex(hash).ok()?,
        };
        (found.text() == text).then_some(found)
    }

    pub(super) const fn size(&self) -> u64 {
        self.size
    }
}

/// A mark that is being worked out while content passes by.
pub(super) struct Marking {
    hasher: blake3::Hasher,
    size: u64,
}

impl Marking {
    pub(super) fn new() -> Self {
        Self {
            hasher: blake3::Hasher::new(),
            size: 0,
        }
    }

    pub(super) fn take(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
        self.size = self
            .size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
    }

    pub(super) fn finish(&self) -> Fingerprint {
        Fingerprint {
            size: self.size,
            hash: self.hasher.finalize(),
        }
    }
}

/// Why a file could not be read to its end.
#[derive(Debug)]
pub(super) enum ReadStop {
    /// Whoever asked has stopped waiting.
    OutOfTime,
    Failed(io::ErrorKind),
}

/// The mark of everything in `file`, read from its start.
pub(super) fn of_file(file: &mut File, watch: &CallWatch) -> Result<Fingerprint, ReadStop> {
    file.rewind()
        .map_err(|error| ReadStop::Failed(error.kind()))?;
    let mut marking = Marking::new();
    let mut chunk = vec![0; CHUNK];
    loop {
        if watch.stopped() {
            return Err(ReadStop::OutOfTime);
        }
        match file.read(&mut chunk) {
            Ok(0) => return Ok(marking.finish()),
            Ok(read) => marking.take(&chunk[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(ReadStop::Failed(error.kind())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(content: &[u8]) -> Fingerprint {
        let mut marking = Marking::new();
        marking.take(content);
        marking.finish()
    }

    #[test]
    fn a_mark_is_the_size_and_a_hash_and_reads_back() {
        let hello = mark(b"hello");
        assert_eq!(
            hello.text(),
            format!("b3-5-{}", blake3::hash(b"hello").to_hex())
        );
        assert_eq!(hello.size(), 5);
        assert_eq!(Fingerprint::parse(&hello.text()), Some(hello.clone()));
        // The same content in pieces is the same mark.
        let mut pieces = Marking::new();
        pieces.take(b"he");
        pieces.take(b"llo");
        assert_eq!(pieces.finish(), hello);
        // One byte different is another mark, and so is the same hash claimed
        // for another size.
        assert_ne!(mark(b"hellp"), hello);
        assert_ne!(mark(b""), hello);
        let empty = mark(b"");
        assert_eq!(Fingerprint::parse(&empty.text()), Some(empty));
    }

    #[test]
    fn text_that_is_not_a_mark_is_not_read_as_one() {
        let hash = blake3::hash(b"hello").to_hex();
        for bad in [
            String::new(),
            "c0ffee".to_owned(),
            format!("b3-{hash}"),
            format!("b3--{hash}"),
            format!("b3-05-{hash}"),
            format!("b3-+5-{hash}"),
            format!("b3-5-{}", &hash[..10]),
            format!("b3-5-{}", hash.to_uppercase()),
            format!("b3-5-{hash} "),
            format!("b2-5-{hash}"),
            format!("b3-99999999999999999999999-{hash}"),
        ] {
            assert_eq!(Fingerprint::parse(&bad), None, "{bad:?}");
        }
    }
}
