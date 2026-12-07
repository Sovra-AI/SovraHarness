//! Bounded archive traversal in memory. Members never become filesystem paths.

use crate::{ReadMode, detected_mime, extract_single_document};
use sovra_core::files::FileError;
use std::io::{Cursor, Read};

pub(super) fn is_archive(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip"
            | "application/hwp+zip"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-gzip"
            | "application/x-xz"
            | "application/x-lzma"
            | "application/zstd"
            | "application/x-bzip2"
    )
}

pub(super) fn extract(
    name: &str,
    mime: &str,
    bytes: &[u8],
    mode: ReadMode,
    observer: Option<&dyn sovra_core::file_index::ScanObserver>,
    warnings: &mut Vec<String>,
) -> Result<Option<String>, FileError> {
    let mut budget = Budget {
        remaining: mode.expanded_bytes(),
        entries: 0,
        output: String::new(),
        mode,
        observer,
        warnings,
    };
    match visit(name, mime, bytes, 0, &mut budget) {
        Ok(()) => {
            if budget.output.is_empty() {
                budget
                    .output
                    .push_str("This archive is empty or contains no regular files.");
            }
            Ok(Some(budget.output))
        }
        Err(Failure::Unreadable) => Ok(None),
        Err(Failure::Limit(error)) => Err(error),
    }
}

#[derive(Debug)]
enum Failure {
    Unreadable,
    Limit(FileError),
}

struct Budget<'a> {
    warnings: &'a mut Vec<String>,
    observer: Option<&'a dyn sovra_core::file_index::ScanObserver>,
    mode: ReadMode,
    remaining: u64,
    entries: usize,
    output: String,
}

impl Budget<'_> {
    fn read(&mut self, reader: impl Read) -> Result<Vec<u8>, Failure> {
        self.entries += 1;
        if !self.mode.indexed() && self.entries > 100 {
            return Err(too_large(self.mode));
        }
        let mut bytes = Vec::new();
        let mut reader = reader.take(self.remaining + 1);
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            if self
                .observer
                .is_some_and(sovra_core::file_index::ScanObserver::cancelled)
            {
                return Err(Failure::Limit(FileError("Reading was cancelled.".into())));
            }
            let count = reader.read(&mut buffer).map_err(|_| unreadable())?;
            if count == 0 {
                break;
            }
            bytes.try_reserve(count).map_err(|_| Failure::Limit(FileError("Not enough memory to unpack this document. Choose a lower document budget or retry after closing other apps.".into())))?;
            bytes.extend_from_slice(&buffer[..count]);
        }
        if bytes.len() as u64 > self.remaining {
            return Err(too_large(self.mode));
        }
        self.remaining -= bytes.len() as u64;
        Ok(bytes)
    }

    fn append(&mut self, name: &str, text: &str) -> Result<(), Failure> {
        if self
            .output
            .len()
            .saturating_add(text.len())
            .saturating_add(name.len())
            .saturating_add(20)
            > self.mode.text_bytes()
        {
            return Err(too_large(self.mode));
        }
        self.output.push_str("\n\nFile inside archive: ");
        self.output.push_str(name);
        self.output.push('\n');
        self.output.push_str(text);
        Ok(())
    }
}

fn visit(
    name: &str,
    mime: &str,
    bytes: &[u8],
    depth: usize,
    budget: &mut Budget<'_>,
) -> Result<(), Failure> {
    if budget
        .observer
        .is_some_and(sovra_core::file_index::ScanObserver::cancelled)
    {
        return Err(Failure::Limit(FileError("Reading was cancelled.".into())));
    }
    if depth > 2 {
        return Err(Failure::Limit(FileError("This archive contains too many layers of archives. Unpack it and add the documents directly.".into())));
    }
    match mime {
        "application/zip" | "application/hwp+zip" => {
            if mime == "application/hwp+zip" {
                budget.append(name, "HWPX package: XML source and readable members follow. This is not rendered page layout; embedded media is not decoded.")?;
            }
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| unreadable())?;
            if !budget.mode.indexed() && archive.len().saturating_add(budget.entries) > 100 {
                return Err(too_large(budget.mode));
            }
            for index in 0..archive.len() {
                let Ok(entry) = archive.by_index(index) else {
                    budget.warnings.push(format!("{name}: Archive entry {} is encrypted, damaged, or uses an unsupported compression method; it was not read.", index + 1));
                    budget.append(&format!("Archive entry {}", index + 1), "[This entry is encrypted, damaged, or uses a compression method that could not be decoded. Other readable entries are included.]")?;
                    continue;
                };
                if entry.is_dir() {
                    continue;
                }
                if entry.size() > budget.remaining {
                    return Err(too_large(budget.mode));
                }
                let name = entry.name().map_err(|_| unreadable())?.into_owned();
                let content = budget.read(entry)?;
                member(&name, &content, depth, budget)?;
            }
            Ok(())
        }
        "application/x-tar" => {
            let mut archive = tar::Archive::new(Cursor::new(bytes));
            for entry in archive.entries().map_err(|_| unreadable())? {
                let entry = entry.map_err(|_| unreadable())?;
                if !entry.header().entry_type().is_file() {
                    continue;
                }
                if entry.size() > budget.remaining {
                    return Err(too_large(budget.mode));
                }
                let name = entry
                    .path()
                    .map_err(|_| unreadable())?
                    .to_string_lossy()
                    .into_owned();
                let content = budget.read(entry)?;
                member(&name, &content, depth, budget)?;
            }
            Ok(())
        }
        "application/gzip" | "application/x-gzip" => {
            let content = budget.read(flate2::read::MultiGzDecoder::new(bytes))?;
            member(&gzip_inner(name), &content, depth, budget)
        }
        "application/x-xz" => {
            let reader = lzma_rust2::XzReader::new_mem_limit(bytes, true, 64 * 1024);
            compressed_member(name, &[".xz", ".txz"], reader, depth, budget)
        }
        "application/x-lzma" => {
            let reader = lzma_rust2::LzmaReader::new_mem_limit(bytes, 64 * 1024, None)
                .map_err(|_| unreadable())?;
            compressed_member(name, &[".lzma"], reader, depth, budget)
        }
        "application/x-bzip2" => {
            budget.warnings.push(format!("{name}: Only the first BZip2 stream was read. Any later concatenated streams are not included."));
            budget.append(name, "[BZip2: only the first compressed stream is decoded. If this file contains concatenated streams, later streams are not included.]")?;
            compressed_member(
                name,
                &[".bz2", ".tbz2", ".tbz"],
                bzip2_rs::DecoderReader::new(bytes),
                depth,
                budget,
            )
        }
        "application/zstd" => {
            let content = zstandard(bytes, budget)?;
            let inner = [".zst", ".zstd", ".tzst"]
                .iter()
                .find_map(|suffix| name.strip_suffix(suffix))
                .unwrap_or("contents");
            member(inner, &content, depth, budget)
        }
        _ => Err(unreadable()),
    }
}

/// The name of what a gzip file holds. Only the two short names for a compressed tar
/// say "tar"; any other name says nothing about the contents, which are then judged
/// by what they are. Assuming a tar turned a zipped text log into an unreadable file.
fn gzip_inner(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let stem = |suffix: &str| {
        lower
            .ends_with(suffix)
            .then(|| &name[..name.len() - suffix.len()])
            .filter(|stem| !stem.is_empty())
    };
    if let Some(stem) = stem(".gz") {
        stem.to_owned()
    } else if let Some(stem) = stem(".tgz").or_else(|| stem(".taz")) {
        format!("{stem}.tar")
    } else {
        "contents".to_owned()
    }
}

fn member(name: &str, bytes: &[u8], depth: usize, budget: &mut Budget<'_>) -> Result<(), Failure> {
    let mut mime = detected_mime(name, bytes);
    if is_archive(&mime) {
        let kept = budget.output.len();
        match visit(name, &mime, bytes, depth + 1, budget) {
            // Only the name said "archive": read it as the ordinary file its
            // contents show it to be, instead of failing everything around it.
            Err(Failure::Unreadable) if !is_archive(&detected_mime("", bytes)) => {
                budget.output.truncate(kept);
                mime = detected_mime("", bytes);
            }
            other => return other,
        }
    }
    if mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/") {
        if let Some(text) = crate::text::decode_with_limit(bytes, budget.mode.text_bytes())
            .map_err(Failure::Limit)?
        {
            return budget.append(name, &text.content);
        }
        budget.warnings.push(format!("{name}: Picture, audio or video content was not read. Attach it in chat to use a suitable model."));
        return budget.append(name, "[Media was not read. Attach this file separately to use its picture, audio, or video model.]");
    }
    match extract_single_document(
        name,
        &mime,
        bytes,
        budget.mode,
        budget.observer,
        budget.warnings,
    ) {
        Ok(Some(text)) if !text.trim().is_empty() => budget.append(name, &text),
        Ok(_) => {
            budget.warnings.push(format!(
                "{name}: No searchable text was decoded. Only a file inspection is included."
            ));
            budget.append(name, &crate::inspection::describe(bytes, &mime))
        }
        Err(error) => Err(Failure::Limit(error)),
    }
}

fn compressed_member(
    name: &str,
    suffixes: &[&str],
    reader: impl Read,
    depth: usize,
    budget: &mut Budget<'_>,
) -> Result<(), Failure> {
    let bytes = budget.read(reader)?;
    let inner = suffixes
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or("contents");
    member(inner, &bytes, depth, budget)
}

fn zstandard(mut bytes: &[u8], budget: &mut Budget<'_>) -> Result<Vec<u8>, Failure> {
    let mut output = Vec::new();
    while !bytes.is_empty() {
        // Skippable frames carry metadata, not decoded bytes. Validate their size
        // before slicing, and charge them against the member-count budget too.
        if bytes.len() >= 8
            && bytes[1..4] == [0x2a, 0x4d, 0x18]
            && (0x50..=0x5f).contains(&bytes[0])
        {
            budget.entries += 1;
            if !budget.mode.indexed() && budget.entries > 100 {
                return Err(too_large(budget.mode));
            }
            let length =
                u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| unreadable())?) as usize;
            bytes = bytes
                .get(8..)
                .and_then(|tail| tail.get(length..))
                .ok_or_else(unreadable)?;
            continue;
        }
        let mut reader = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(
            bytes,
            budget.mode.expanded_bytes(),
        )
        .map_err(|_| unreadable())?;
        output.extend(budget.read(&mut reader)?);
        let remaining = reader.into_inner();
        if remaining.len() >= bytes.len() {
            return Err(unreadable());
        }
        bytes = remaining;
    }
    Ok(output)
}

fn unreadable() -> Failure {
    Failure::Unreadable
}
fn too_large(mode: ReadMode) -> Failure {
    if mode.indexed() {
        return Failure::Limit(mode.budget_error());
    }
    Failure::Limit(FileError("This archive expands into too much content. Try adding fewer than 100 files, under 64 MB unpacked.".into()))
}
