//! Large text sources are indexed with fixed buffers, never attachment-sized excerpts.

use super::*;
use sha2::{Digest as _, Sha256};
use std::fmt::Write as _;
use std::io::{Seek as _, SeekFrom};

mod legacy;
mod unicode;
use unicode::{Decoder, Encoding};

pub(super) const REVISION: &str = "stream-text-v5";

/// The note kept with a text file, for the person who opens it. How its letters
/// are stored is only worth saying where they can come out wrong.
fn read_in_full(encoding: Encoding, inferred: bool) -> String {
    let letters = if inferred {
        format!(
            " Sovra worked out by itself how its letters are stored ({}), so look at the words if some letters seem wrong.",
            encoding.label()
        )
    } else if matches!(encoding, Encoding::Utf8) {
        String::new()
    } else {
        format!(" Its letters are stored as {}.", encoding.label())
    };
    format!(
        "Read in full.{letters} Web pages and files with code are shown as they are written, and nothing in them is run."
    )
}

pub(super) fn version_id(file_id: &str, content_hash: &str) -> String {
    digest(format!("{REVISION}\0{file_id}\0{content_hash}").as_bytes())
}

const BUFFER_BYTES: usize = 64 * 1024;
const PREFIX_BYTES: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
struct Source {
    digest: String,
    encoding: Encoding,
    inferred: bool,
}

/// A file as it was when its reading began. A log is written while it is read, every
/// time; what was added since is left for the next look.
struct AsItWas<'a> {
    file: &'a mut cap_std::fs::File,
    length: u64,
    left: u64,
}

impl<'a> AsItWas<'a> {
    fn from_start(file: &'a mut cap_std::fs::File, length: u64) -> Result<Self, IndexError> {
        file.seek(SeekFrom::Start(0)).map_err(|e| io_error(&e))?;
        Ok(Self {
            file,
            length,
            left: length,
        })
    }
}

/// Whether more was added to a file since.
fn grew(file: &cap_std::fs::File, before: &Metadata) -> Result<bool, IndexError> {
    let now = file.metadata().map_err(|e| io_error(&e))?;
    Ok(now.len() > before.len())
}

/// How many bytes at the end belong to a letter that is not whole. A program that writes
/// its log in blocks leaves one there until it writes the next.
fn half_letter(file: &mut cap_std::fs::File, length: u64) -> Result<u64, IndexError> {
    let mut prefix = vec![0; usize::try_from(length.min(PREFIX_BYTES as u64)).expect("bounded")];
    read_start(&mut AsItWas::from_start(file, length)?, &mut prefix)?;
    let mut end = [0; 4];
    let Some(from) = length.checked_sub(end.len() as u64) else {
        return Ok(0);
    };
    file.seek(SeekFrom::Start(from)).map_err(|e| io_error(&e))?;
    read_start(file, &mut end)?;
    let (decoder, bom) = Decoder::start(&prefix);
    Ok(decoder.encoding.half_letter(end, length - bom as u64))
}

/// The first bytes of a file; there are fewer than it had when it was emptied since.
fn read_start(file: &mut impl std::io::Read, bytes: &mut [u8]) -> Result<(), IndexError> {
    file.read_exact(bytes).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => changing(),
        _ => io_error(&e),
    })
}

impl std::io::Read for AsItWas<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            // More than a size that did not change means that the size was never true,
            // as with files the system makes up when they are opened. The caller sees
            // that by the rest it gets.
            if self.file.metadata()?.len() > self.length {
                return Ok(0);
            }
            return self.file.read(buffer);
        }
        let room = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let read = self.file.read(&mut buffer[..room])?;
        self.left -= read as u64;
        Ok(read)
    }
}

impl Scan<'_> {
    /// Validate and hash before publishing anything. A second hash fences changes
    /// between passes; the transaction rolls back every chunk on cancellation.
    pub(super) fn stream_text(
        &mut self,
        file: &mut cap_std::fs::File,
        path: &str,
        before: &Metadata,
    ) -> Result<bool, IndexError> {
        let mut length = before.len();
        let mut visible = false;
        let mut plain_letters = true;
        let mut escaped = false;
        let mut first = None;
        let mut half = 0;
        for again in [false, true] {
            if again {
                if first.is_some() || self.observer.cancelled() {
                    break;
                }
                // Read once more without the end when that is only half a letter so far.
                // Without other letters beyond ASCII it may as well be a whole one in an
                // old encoding, unless the rest is being written.
                half = half_letter(file, length)?;
                if half == 0 || (plain_letters && !grew(file, before)?) {
                    break;
                }
                length -= half;
            }
            visible = false;
            first = stream_with(
                &mut AsItWas::from_start(file, length)?,
                length,
                self.root,
                self.observer,
                None,
                Some(&mut escaped),
                |text| {
                    visible |= !text.trim().is_empty();
                    plain_letters &= text.is_ascii();
                    Ok(())
                },
            )?;
        }
        if first.is_none() {
            length = before.len();
        }
        // Whether the encoding was guessed from a file that ends where it is cut.
        let mut ended = false;
        if first.is_none() && !self.observer.cancelled() {
            ended = !grew(file, before)?;
            if let Some(encoding) = legacy::detect(
                &mut AsItWas::from_start(file, length)?,
                length,
                ended,
                self.root,
                self.observer,
            )? {
                visible = false;
                first = stream_encoded(
                    &mut AsItWas::from_start(file, length)?,
                    length,
                    self.root,
                    self.observer,
                    Some(encoding),
                    |text| {
                        visible |= !text.trim().is_empty();
                        Ok(())
                    },
                )?;
                // It may only be cut in the middle of a letter. The next try is at another
                // place.
                if first.is_none() && !self.observer.cancelled() && grew(file, before)? {
                    return Err(changing());
                }
            }
        }
        // The escape sequence that announces ISO-2022-JP also turns up in terminal
        // logs and notes about encodings. When the Japanese reading did not hold,
        // the file is read as the Unicode text it was being read as.
        let plain = first.is_none() && escaped && !self.observer.cancelled();
        if plain {
            visible = false;
            first = stream_with(
                &mut AsItWas::from_start(file, length)?,
                length,
                self.root,
                self.observer,
                None,
                None,
                |text| {
                    visible |= !text.trim().is_empty();
                    Ok(())
                },
            )?;
        }
        if self.observer.cancelled() {
            return Ok(true);
        }
        let Some(source) = first.filter(|_| visible) else {
            if half > 0 && grew(file, before)? {
                return Err(changing());
            }
            file.seek(SeekFrom::Start(0)).map_err(|e| io_error(&e))?;
            return Ok(false);
        };
        let content_hash = &source.digest;
        let physical = identity(before);
        let file_id = self.file_id(path, &physical)?;
        let version = version_id(&file_id, content_hash);
        let known: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_versions WHERE id=?1)",
                [&version],
                |row| row.get(0),
            )
            .map_err(|e| db_error(&e))?;
        let _saving = self.observer.working(0, ScanPhase::Saving, Some(path));
        let tx = writing(self.db)?;
        let note = read_in_full(source.encoding, source.inferred);
        CatalogFile {
            id: &file_id,
            path,
            identity: &physical,
            metadata: before,
        }
        .save(
            &tx,
            &self.root.id,
            self.generation,
            Some(&version),
            ExtractionState::Text,
            None,
        )?;
        if !known {
            let modified = before
                .modified()
                .ok()
                .and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|t| i64::try_from(t.as_secs()).ok());
            tx.execute_cached("INSERT INTO index_versions(id,file_id,digest,mime,note,observed,modified,extractor_revision,generated_by) VALUES(?1,?2,?3,'text/plain',?4,?5,?6,?7,?8)",
                params![version, file_id, content_hash, note, i64::try_from(now()).expect("Unix seconds fit i64"), modified, REVISION, self.activity]).map_err(|e| db_error(&e))?;
            let mut ordinal = 0_i64;
            let mut line = 1_u32;
            let mut carry = None;
            let legacy = match source.encoding {
                Encoding::Legacy(encoding) => Some(encoding),
                Encoding::Utf8 | Encoding::Utf16 { .. } | Encoding::Utf32 { .. } => None,
            };
            // A decoded block ends wherever the read buffer did, usually inside a
            // line. Its last passage is held back and joined to the next block, so no
            // passage is cut at a block edge and no word is split across two.
            let mut pending = String::new();
            let observer = self.observer;
            let mut save = |text: &str, hold_last: bool| -> Result<usize, IndexError> {
                let parts = chunks(text);
                let keep = parts.len() - usize::from(hold_last && !parts.is_empty());
                let mut context =
                    sovra_core::file_index::PassageContext::new(path, text, carry.as_deref());
                let mut consumed = 0;
                for chunk in &parts[..keep] {
                    observer.saving_passage(ordinal.cast_unsigned() + 1);
                    let stored = context.passage(chunk.start_line, chunk.body);
                    let redacted = sovra_core::secrets_scan::redact_secrets(&stored);
                    let stored = if redacted.count > 0 {
                        tracing::debug!(
                            path = %path,
                            redacted_count = redacted.count,
                            "redacted secrets before indexing streamed text chunk"
                        );
                        redacted.redacted
                    } else {
                        stored
                    };
                    let chunk_id = digest(stored.as_bytes());
                    tx.execute_cached("INSERT INTO index_chunks(id,body) VALUES(?1,?2) ON CONFLICT(id) DO NOTHING", params![chunk_id, stored]).map_err(|e| db_error(&e))?;
                    tx.execute_cached("INSERT INTO index_version_chunks(version_id,ordinal,chunk_id,start_line,end_line) VALUES(?1,?2,?3,?4,?5)",
                    params![version, ordinal, chunk_id, line.saturating_add(chunk.start_line - 1), line.saturating_add(chunk.end_line - 1)]).map_err(|e| db_error(&e))?;
                    ordinal += 1;
                    consumed = chunk.next_start;
                }
                let saved = &text[..consumed];
                // The section in force where the held-back text begins.
                if let Some(section) =
                    sovra_core::file_index::PassageContext::new(path, saved, None).last_section()
                {
                    carry = Some(section.to_owned());
                }
                line = line.saturating_add(
                    u32::try_from(saved.bytes().filter(|b| *b == b'\n').count())
                        .unwrap_or(u32::MAX),
                );
                Ok(consumed)
            };
            let mut again = false;
            let second = stream_with(
                &mut AsItWas::from_start(file, length)?,
                length,
                self.root,
                self.observer,
                legacy,
                (!plain).then_some(&mut again),
                |text| {
                    pending.push_str(text);
                    let consumed = save(&pending, true)?;
                    pending.drain(..consumed);
                    Ok(())
                },
            )?;
            if second.is_some() && !self.observer.cancelled() {
                save(&pending, false)?;
            }
            if self.observer.cancelled() {
                return Ok(true);
            }
            if second.as_ref() != Some(&source) {
                return Err(changing());
            }
        }
        // A log that is written all the time only grows. What was there when the reading
        // began gave the same bytes twice, or those of a saved version, so it is whole. It
        // is saved with the size it had then, and the next look finds the rest.
        let after = file.metadata().map_err(|e| io_error(&e))?;
        let same = before.len() == after.len() && before.modified().ok() == after.modified().ok();
        // An encoding that was guessed because the last letter seemed to be a whole one is
        // wrong when that was only the first half of it.
        let only_grew = after.len() > before.len() && !ended;
        if !(same || only_grew) {
            return Err(changing());
        }
        if self.observer.cancelled() {
            return Ok(true);
        }
        super::super::history::observe(&tx, &file_id, self.activity)?;
        tx.commit().map_err(|e| db_error(&e))?;
        if known {
            self.root.progress.reused += 1;
        } else {
            self.root.progress.indexed += 1;
        }
        Ok(true)
    }
}

/// None means non-text, invalid/incomplete Unicode or cancellation. Source bytes
/// are hashed before decoding, so changes in encoding are distinct saved versions.
#[cfg(test)]
fn stream(
    file: &mut impl std::io::Read,
    length: u64,
    root: &mut IndexedRoot,
    observer: &dyn ScanObserver,
    visit: impl FnMut(&str) -> Result<(), IndexError>,
) -> Result<Option<Source>, IndexError> {
    stream_encoded(file, length, root, observer, None, visit)
}

fn stream_encoded(
    file: &mut impl std::io::Read,
    length: u64,
    root: &mut IndexedRoot,
    observer: &dyn ScanObserver,
    encoding: Option<&'static encoding_rs::Encoding>,
    visit: impl FnMut(&str) -> Result<(), IndexError>,
) -> Result<Option<Source>, IndexError> {
    let mut escaped = false;
    stream_with(
        file,
        length,
        root,
        observer,
        encoding,
        Some(&mut escaped),
        visit,
    )
}

/// `escaped` set: unmarked Unicode text stops at an ISO-2022-JP escape sequence and
/// says so through the flag, so the caller can try the Japanese decoder. Unset: the
/// sequence is read as the ordinary characters it is made of.
fn stream_with(
    file: &mut impl std::io::Read,
    length: u64,
    root: &mut IndexedRoot,
    observer: &dyn ScanObserver,
    encoding: Option<&'static encoding_rs::Encoding>,
    mut escaped: Option<&mut bool>,
    mut visit: impl FnMut(&str) -> Result<(), IndexError>,
) -> Result<Option<Source>, IndexError> {
    if observer.cancelled() {
        return Ok(None);
    }
    let mut buffer = vec![0_u8; BUFFER_BYTES + 3];
    let prefix = usize::try_from(length.min(PREFIX_BYTES as u64)).expect("bounded prefix");
    read_start(file, &mut buffer[..prefix])?;
    root.progress.bytes_read = root.progress.bytes_read.saturating_add(prefix as u64);
    if buffer[..prefix].starts_with(b"%PDF-") {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    hash.update(&buffer[..prefix]);
    let (mut decoder, bom) = encoding.map_or_else(
        || Decoder::start(&buffer[..prefix]),
        |encoding| (Decoder::legacy(encoding), 0),
    );
    let mut escape = legacy::EscapeHint::default();
    buffer.copy_within(bom..prefix, 0);
    let mut used = prefix - bom;
    let mut remaining = length - prefix as u64;
    let mut output = String::with_capacity(BUFFER_BYTES * 2);
    let mut blocks = 0_u64;
    loop {
        if observer.cancelled() {
            return Ok(None);
        }
        if let Some(escaped) = escaped.as_deref_mut()
            && bom == 0
            && decoder.encoding == Encoding::Utf8
            && escape.feed(&buffer[..used])
        {
            *escaped = true;
            return Ok(None);
        }
        let Some(valid) = decoder.decode(&buffer[..used], &mut output, remaining == 0) else {
            return Ok(None);
        };
        if !crate::text::printable(&output) {
            return Ok(None);
        }
        if !output.is_empty() {
            visit(&output)?;
        }
        let carry = used - valid;
        if remaining == 0 {
            if carry != 0 || !decoder.finished() {
                return Ok(None);
            }
            break;
        }
        buffer.copy_within(valid..used, 0);
        let count = usize::try_from(remaining.min(BUFFER_BYTES as u64)).expect("bounded read");
        let read = file
            .read(&mut buffer[carry..carry + count])
            .map_err(|e| io_error(&e))?;
        if read == 0 {
            return Err(changing());
        }
        hash.update(&buffer[carry..carry + read]);
        root.progress.bytes_read = root.progress.bytes_read.saturating_add(read as u64);
        remaining -= read as u64;
        used = carry + read;
        blocks += 1;
        if blocks.is_multiple_of(16) {
            observer.progress(root);
        }
    }
    if file.read(&mut buffer[..1]).map_err(|e| io_error(&e))? != 0 {
        return Err(changing());
    }
    let mut encoded = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(encoded, "{byte:02x}").expect("writing to a string");
    }
    Ok(Some(Source {
        digest: encoded,
        encoding: decoder.encoding,
        inferred: decoder.inferred,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::file_index::{IndexProgress, IndexStatus, ScanCancellation};

    struct Observer;
    impl ScanObserver for Observer {
        fn cancellation(&self) -> Option<ScanCancellation> {
            None
        }
        fn progress(&self, _: &IndexedRoot) {}
    }

    fn root() -> IndexedRoot {
        IndexedRoot {
            id: "test".into(),
            path: "/test".into(),
            status: IndexStatus::Scanning,
            progress: IndexProgress::default(),
            issues: vec![],
            completed_at: None,
            auto_refresh: false,
            scan_options: sovra_core::file_index::ScanOptions::default(),
            train_ok: false,
        }
    }

    #[test]
    fn legacy_decoders_preserve_split_characters_and_reject_incomplete_final_sequences() {
        struct Fragments<'a>(&'a [u8], usize);
        impl std::io::Read for Fragments<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let count = out.len().min(self.0.len()).min(self.1);
                out[..count].copy_from_slice(&self.0[..count]);
                self.0 = &self.0[count..];
                Ok(count)
            }
        }
        for (encoding, line) in [
            (encoding_rs::WINDOWS_1252, "Café français — coût €93.\r\n"),
            (
                encoding_rs::SHIFT_JIS,
                "日本語の請求書、価格を確認します。\r\n",
            ),
            (
                encoding_rs::ISO_2022_JP,
                "日本語の請求書、価格を確認します。\r\n",
            ),
            (encoding_rs::GBK, "这是一份中文发票。检查鲜花的价格。\r\n"),
        ] {
            let text = format!("{}{}", "header ".repeat(600), line.repeat(300));
            let (bytes, _, errors) = encoding.encode(&text);
            assert!(!errors);
            for fragment in [1, 3, BUFFER_BYTES] {
                let mut seen = String::new();
                let source = stream_encoded(
                    &mut Fragments(&bytes, fragment),
                    bytes.len() as u64,
                    &mut root(),
                    &Observer,
                    Some(encoding),
                    |part| {
                        assert!(part.len() <= BUFFER_BYTES * 4 + 32);
                        seen.push_str(part);
                        Ok(())
                    },
                )
                .unwrap()
                .unwrap();
                assert_eq!(seen, text, "{}, fragment={fragment}", encoding.name());
                assert_eq!(source.digest, digest(&bytes));
                assert_eq!(source.encoding, Encoding::Legacy(encoding));
                assert!(source.inferred);
            }
        }
        for (encoding, ending) in [
            (encoding_rs::SHIFT_JIS, b"\x82".as_slice()),
            (encoding_rs::ISO_2022_JP, b"\x1b$".as_slice()),
            (encoding_rs::GBK, b"\x81".as_slice()),
        ] {
            let mut bytes = b"valid header ".repeat(400);
            bytes.extend_from_slice(ending);
            assert!(
                stream_encoded(
                    &mut Fragments(&bytes, 1),
                    bytes.len() as u64,
                    &mut root(),
                    &Observer,
                    Some(encoding),
                    |_| Ok(())
                )
                .unwrap()
                .is_none()
            );
        }
    }

    #[test]
    fn japanese_escape_detection_survives_prefix_and_block_boundaries() {
        for prefix in [
            PREFIX_BYTES - 1,
            PREFIX_BYTES - 2,
            PREFIX_BYTES + BUFFER_BYTES - 1,
        ] {
            let text = format!("{}{}", "a".repeat(prefix), "日本語の請求書。".repeat(200));
            let (bytes, _, errors) = encoding_rs::ISO_2022_JP.encode(&text);
            assert!(!errors);
            assert!(
                stream(
                    &mut bytes.as_ref(),
                    bytes.len() as u64,
                    &mut root(),
                    &Observer,
                    |_| Ok(())
                )
                .unwrap()
                .is_none(),
                "escape bytes must not be published as plain ASCII"
            );
            let inferred = legacy::detect(
                &mut std::io::Cursor::new(&bytes),
                bytes.len() as u64,
                true,
                &mut root(),
                &Observer,
            )
            .unwrap();
            assert_eq!(inferred, Some(encoding_rs::ISO_2022_JP));
        }
    }

    #[test]
    fn legacy_detection_does_not_reinterpret_binary_or_broken_explicit_unicode() {
        for bytes in [
            b"%PDF-1.7\n".as_slice(),
            b"valid\0binary",
            b"\xff\xfea",
            b"\xef\xbb\xbf\xff",
        ] {
            assert!(
                legacy::detect(
                    &mut std::io::Cursor::new(bytes),
                    bytes.len() as u64,
                    true,
                    &mut root(),
                    &Observer
                )
                .unwrap()
                .is_none()
            );
        }
    }

    #[test]
    fn unicode_units_and_surrogate_pairs_survive_fragmented_reads_without_replacement() {
        struct Fragments<'a>(&'a [u8], usize);
        impl std::io::Read for Fragments<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let count = out.len().min(self.0.len()).min(self.1);
                out[..count].copy_from_slice(&self.0[..count]);
                self.0 = &self.0[count..];
                Ok(count)
            }
        }
        let text = format!(
            "{}🦀京都\n{}",
            "a".repeat(PREFIX_BYTES / 2 - 2),
            "京都🦀\r\n".repeat(900)
        );
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf16 { little: true },
            Encoding::Utf16 { little: false },
            Encoding::Utf32 { little: true },
            Encoding::Utf32 { little: false },
        ] {
            let full = format!("\u{feff}{text}");
            let bytes: Vec<u8> = match encoding {
                Encoding::Utf8 => full.into_bytes(),
                Encoding::Utf16 { little } => full
                    .encode_utf16()
                    .flat_map(|unit| {
                        if little {
                            unit.to_le_bytes()
                        } else {
                            unit.to_be_bytes()
                        }
                    })
                    .collect(),
                Encoding::Utf32 { little } => full
                    .chars()
                    .flat_map(|ch| {
                        if little {
                            u32::from(ch).to_le_bytes()
                        } else {
                            u32::from(ch).to_be_bytes()
                        }
                    })
                    .collect(),
                Encoding::Legacy(_) => unreachable!("this fixture contains only Unicode encodings"),
            };
            for fragment in [1, 3, BUFFER_BYTES] {
                let mut seen = String::new();
                let mut progress = root();
                let source = stream(
                    &mut Fragments(&bytes, fragment),
                    bytes.len() as u64,
                    &mut progress,
                    &Observer,
                    |part| {
                        assert!(part.len() <= BUFFER_BYTES * 2);
                        seen.push_str(part);
                        Ok(())
                    },
                )
                .unwrap()
                .unwrap();
                assert_eq!(seen, text, "{encoding:?}, fragment={fragment}");
                assert_eq!(source.digest, digest(&bytes));
                assert_eq!(source.encoding, encoding);
                assert!(!source.inferred);
                assert_eq!(progress.progress.bytes_read, bytes.len() as u64);
            }
        }
    }

    #[test]
    fn malformed_wide_text_is_not_published_as_replacement_characters() {
        for bytes in [
            vec![0xff, 0xfe, 0x00, 0xd8],
            vec![0xff, 0xfe, 0x00, 0xdc],
            vec![0xff, 0xfe, 0x00, 0xd8, b'a', 0],
            vec![0xff, 0xfe, b'a'],
            vec![0xfe, 0xff, 0xdc, 0x00],
            vec![0xff, 0xfe, 0, 0, 0, 0, 0x11, 0],
            vec![0xff, 0xfe, 0, 0, 0, 0xd8, 0, 0],
            vec![0, 0, 0xfe, 0xff, 0, 0, 0],
        ] {
            assert_eq!(
                stream(
                    &mut bytes.as_slice(),
                    bytes.len() as u64,
                    &mut root(),
                    &Observer,
                    |_| Ok(())
                )
                .unwrap(),
                None,
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn stream_preserves_split_unicode_and_long_lines_and_rejects_binary_or_changed_lengths() {
        let text = format!(
            "{}京都☕\n{}",
            "a".repeat(BUFFER_BYTES - 1),
            "b".repeat(BUFFER_BYTES * 2)
        );
        let mut seen = String::new();
        let actual = stream(
            &mut std::io::Cursor::new(text.as_bytes()),
            text.len() as u64,
            &mut root(),
            &Observer,
            |part| {
                assert!(part.len() <= BUFFER_BYTES + 3);
                seen.push_str(part);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            actual.map(|source| source.digest),
            Some(digest(text.as_bytes()))
        );
        assert_eq!(seen, text);
        for bytes in [
            b"%PDF-1.7\n".as_slice(),
            b"valid\0binary",
            b"valid\xffinvalid",
            b"truncated\xe4\xba",
        ] {
            assert_eq!(
                stream(
                    &mut std::io::Cursor::new(bytes),
                    bytes.len() as u64,
                    &mut root(),
                    &Observer,
                    |_| Ok(())
                )
                .unwrap(),
                None
            );
        }
        for length in [2, 4] {
            assert!(
                stream(
                    &mut std::io::Cursor::new(b"abc"),
                    length,
                    &mut root(),
                    &Observer,
                    |_| Ok(())
                )
                .is_err()
            );
        }
    }

    /// Regression: this stands on the page of the file and under what a search found.
    #[test]
    fn the_note_of_a_text_file_is_in_words_a_person_uses() {
        let plain = read_in_full(Encoding::Utf8, false);
        assert!(!plain.contains("letters"), "{plain}");
        let guessed = read_in_full(Encoding::Legacy(encoding_rs::WINDOWS_1252), true);
        assert!(guessed.contains("windows-1252"), "{guessed}");
        assert!(guessed.contains("if some letters seem wrong"), "{guessed}");
        for words in [plain, guessed] {
            for old in [
                "index", "blocks", "source", "render", "execut", "byte", "encoding",
            ] {
                assert!(!words.to_lowercase().contains(old), "{old}: {words}");
            }
        }
    }
}
