//! Training text from knowledge the person marked "OK to train on".
//!
//! Nothing is used unless its own mark is on: a folder's, a piece of saved
//! work's, or the one mark for the details under About you. The runtime reads
//! the marked text; this module decides what goes in and in what order, so the
//! same knowledge always gives the same text:
//!
//! - every source gets an even share of the room, and a small source's unused
//!   share goes to the larger ones, so one big folder cannot crowd out the rest;
//! - a passage that appears twice (the same file in two folders, a note saved
//!   twice) is used once;
//! - pieces from different sources take turns, so the part a run keeps back to
//!   check itself is drawn from every source, not only the last one.
//!
//! The same text can be written out for a computer pool as numbered parts with
//! a manifest. Each part is small enough for one Kubernetes `ConfigMap`, and its
//! BLAKE3 hash is the name the Sovra Compute Pool gives the same file.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// Most text written out for a computer pool. Larger than one run's text,
/// because a pool's own trainer can use more.
pub const MAX_POOL_SET_BYTES: usize = 64 * 1024 * 1024;
/// Largest part file. Kubernetes keeps a `ConfigMap` under 1 MiB, so one part
/// always fits one `ConfigMap` with room for its name and labels.
pub const POOL_PART_BYTES: usize = 960 * 1024;
/// Most sources named on the page and in the manifest; the rest are counted.
pub const MAX_LISTED_SOURCES: usize = 64;
/// Most characters of a source's name kept for display.
pub const MAX_SOURCE_NAME_CHARS: usize = 120;
/// The manifest's format, so a pool job can check what it was given.
pub const POOL_SET_FORMAT: &str = "sovra-training-set/1";
/// The folder the pool set is written to, inside the training folder.
pub const POOL_SET_FOLDER: &str = "knowledge-set";

/// Between two pieces of text.
const SEPARATOR: &str = "\n\n";

/// Which kind of knowledge a piece came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeOrigin {
    /// A folder under Knowledge → Folders.
    Folder,
    /// A piece of saved work under Artifacts.
    SavedWork,
    /// The saved details under Knowledge → About you.
    AboutYou,
}

impl KnowledgeOrigin {
    /// The plain words the page uses for this kind.
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::SavedWork => "Saved work",
            Self::AboutYou => "About you",
        }
    }
}

/// One stretch of marked text, as the runtime read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgePiece {
    pub origin: KnowledgeOrigin,
    /// The source's name: a folder's name, a saved piece's title, "About you".
    /// Pieces with the same origin and name belong to one source.
    pub source: String,
    pub text: String,
}

/// One marked source, as the page and the manifest name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkedSource {
    pub origin: KnowledgeOrigin,
    pub name: String,
    /// Bytes of its text that were used.
    pub bytes: u64,
}

/// What is marked OK to train on, without the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnowledgeOverview {
    /// Sources that gave text, largest share first, at most [`MAX_LISTED_SOURCES`].
    pub sources: Vec<MarkedSource>,
    /// Further sources that gave text, beyond the listed ones.
    pub more_sources: u32,
    /// Bytes of text that will be used.
    pub bytes: u64,
    /// More was marked than fits, so each source gave an even share.
    pub trimmed: bool,
}

impl KnowledgeOverview {
    /// Whether there is enough marked text to train on.
    pub fn usable(&self) -> bool {
        self.bytes >= super::MIN_TEXT_BYTES as u64
    }

    /// How many sources gave text.
    pub fn source_count(&self) -> usize {
        self.sources.len() + self.more_sources as usize
    }
}

/// The marked text, ready to train on, and what it is made of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnowledgeSet {
    pub text: String,
    pub overview: KnowledgeOverview,
}

/// The folder last made ready for a computer pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolSet {
    /// Where it is on this computer.
    pub folder: String,
    pub parts: u32,
    pub bytes: u64,
    /// When it was written, in milliseconds since 1970.
    pub written_at_ms: u64,
}

/// Tidies a piece for training: one kind of line break, no control
/// characters except tabs, no spaces at line ends, at most one blank line in a
/// row, and nothing blank at either end. Byte-level models learn every byte,
/// so stray `\r` and runs of blank lines would only waste what they learn.
pub fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_lines = 0usize;
    for line in text.split('\n') {
        let line = line.trim_end();
        if line.is_empty() {
            blank_lines += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank_lines > 0 { "\n\n" } else { "\n" });
        }
        blank_lines = 0;
        out.extend(
            line.chars()
                .filter(|c| *c == '\t' || !c.is_control())
                .map(|c| if c == '\u{feff}' { ' ' } else { c }),
        );
    }
    let trimmed = out.trim_start();
    if trimmed.len() == out.len() {
        out
    } else {
        trimmed.to_owned()
    }
}

/// A source's pieces, cleaned and without repeats, in reading order.
struct Source {
    origin: KnowledgeOrigin,
    name: String,
    pieces: Vec<String>,
    /// Bytes its pieces need, separators included.
    need: usize,
}

/// Groups pieces into sources in first-seen order, cleans them and drops any
/// piece already seen in any source.
fn sources(pieces: Vec<KnowledgePiece>) -> Vec<Source> {
    let mut seen = HashSet::new();
    let mut sources: Vec<Source> = Vec::new();
    // Thousands of saved pieces are each their own source, so look them up.
    let mut by_name: HashMap<(KnowledgeOrigin, String), usize> = HashMap::new();
    for piece in pieces {
        let text = clean_text(&piece.text);
        if text.is_empty() || !seen.insert(*blake3::hash(text.as_bytes()).as_bytes()) {
            continue;
        }
        let name = display_name(&piece.source);
        let index = *by_name
            .entry((piece.origin, name.clone()))
            .or_insert_with(|| {
                sources.push(Source {
                    origin: piece.origin,
                    name,
                    pieces: Vec::new(),
                    need: 0,
                });
                sources.len() - 1
            });
        let source = &mut sources[index];
        source.need += text.len() + SEPARATOR.len();
        source.pieces.push(text);
    }
    sources
}

fn display_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SOURCE_NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "Untitled".to_owned()
    } else {
        name.to_owned()
    }
}

/// Even shares of `budget`, where a source that needs less than its share
/// gives the rest to the others ("water filling"). Never more than a source
/// needs. The runtime uses it to read no more of a big folder than could be
/// used.
pub fn fair_shares(needs: &[usize], budget: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..needs.len()).collect();
    order.sort_by_key(|&index| needs[index]);
    let mut shares = vec![0; needs.len()];
    let mut left = budget;
    for (position, &index) in order.iter().enumerate() {
        let remaining = needs.len() - position;
        let even = left / remaining;
        let share = needs[index].min(even);
        shares[index] = share;
        left -= share;
    }
    shares
}

/// The start of `text` that fits in `room` bytes, ending at a line break when
/// one is reasonably near, so a cut piece ends on a whole line.
fn cut(text: &str, room: usize) -> &str {
    if text.len() <= room {
        return text;
    }
    let end = text.floor_char_boundary(room);
    let head = &text[..end];
    match head.rfind('\n') {
        Some(line_end) if line_end >= end / 2 => head[..line_end].trim_end(),
        _ => head,
    }
}

/// Builds the training text from the marked pieces, at most `budget` bytes.
pub fn assemble(pieces: Vec<KnowledgePiece>, budget: usize) -> KnowledgeSet {
    let sources = sources(pieces);
    let needs: Vec<usize> = sources.iter().map(|source| source.need).collect();
    let total_need: usize = needs.iter().sum();
    let shares = fair_shares(&needs, budget);

    // Each source's pieces up to its share, the last one cut to fit.
    let mut taken: Vec<Vec<&str>> = Vec::with_capacity(sources.len());
    for (source, &share) in sources.iter().zip(&shares) {
        let mut room = share;
        let mut kept = Vec::new();
        for piece in &source.pieces {
            if room <= SEPARATOR.len() {
                break;
            }
            let text = cut(piece, room - SEPARATOR.len());
            if text.is_empty() {
                break;
            }
            room -= text.len() + SEPARATOR.len();
            kept.push(text);
        }
        taken.push(kept);
    }

    // Sources take turns, one piece each, so the text mixes them evenly.
    let mut text = String::with_capacity(budget.min(total_need));
    let mut used = vec![0u64; sources.len()];
    let longest = taken.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..longest {
        for (index, kept) in taken.iter().enumerate() {
            if let Some(piece) = kept.get(round) {
                if !text.is_empty() {
                    text.push_str(SEPARATOR);
                }
                text.push_str(piece);
                used[index] += piece.len() as u64;
            }
        }
    }

    let mut listed: Vec<MarkedSource> = sources
        .into_iter()
        .zip(used)
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(source, bytes)| MarkedSource {
            origin: source.origin,
            name: source.name,
            bytes,
        })
        .collect();
    listed.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then(a.origin.cmp(&b.origin))
            .then_with(|| a.name.cmp(&b.name))
    });
    let more_sources = listed.len().saturating_sub(MAX_LISTED_SOURCES);
    listed.truncate(MAX_LISTED_SOURCES);
    let bytes = text.len() as u64;
    KnowledgeSet {
        text,
        overview: KnowledgeOverview {
            sources: listed,
            more_sources: u32::try_from(more_sources).unwrap_or(u32::MAX),
            bytes,
            trimmed: total_need > budget,
        },
    }
}

/// Splits the text into parts of at most `part_bytes`, between pieces where
/// possible, so a pool can hand each computer whole passages (`--partition`).
pub fn pool_parts(text: &str, part_bytes: usize) -> Vec<&str> {
    let part_bytes = part_bytes.max(4);
    let mut parts = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if rest.len() <= part_bytes {
            parts.push(rest);
            break;
        }
        let limit = rest.floor_char_boundary(part_bytes);
        let end = match rest[..limit].rfind(SEPARATOR) {
            Some(boundary) if boundary > 0 => boundary,
            _ => limit,
        };
        parts.push(&rest[..end]);
        rest = rest[end..].trim_start_matches('\n');
    }
    parts
}

/// The file name of part `index` (from zero).
pub fn pool_part_name(index: usize) -> String {
    format!("part-{:04}.txt", index + 1)
}

#[derive(Serialize)]
struct ManifestPart {
    file: String,
    bytes: usize,
    blake3: String,
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: &'static str,
    written_at_ms: u64,
    bytes: u64,
    note: &'static str,
    parts: Vec<ManifestPart>,
    sources: &'a [MarkedSource],
    more_sources: u32,
    trimmed: bool,
}

/// The manifest written beside the parts: what each part is, its size and
/// BLAKE3 hash, and which marked sources the text came from.
pub fn pool_manifest(parts: &[&str], overview: &KnowledgeOverview, written_at_ms: u64) -> String {
    let manifest = Manifest {
        format: POOL_SET_FORMAT,
        written_at_ms,
        bytes: parts.iter().map(|part| part.len() as u64).sum(),
        note: "Only text marked OK to train on in Sovra. Parts are UTF-8 plain text; passages are separated by a blank line.",
        parts: parts
            .iter()
            .enumerate()
            .map(|(index, part)| ManifestPart {
                file: pool_part_name(index),
                bytes: part.len(),
                blake3: blake3::hash(part.as_bytes()).to_hex().to_string(),
            })
            .collect(),
        sources: &overview.sources,
        more_sources: overview.more_sources,
        trimmed: overview.trimmed,
    };
    serde_json::to_string_pretty(&manifest).expect("a manifest of strings and numbers serialises")
}

/// The note written beside the parts, for a person who opens the folder.
pub const POOL_README: &str = "\
Text Sovra may train on
=======================

These files hold only the text you marked \"OK to train on\" in Sovra
(folders, saved work and About you). Nothing else is here.

part-0001.txt, part-0002.txt, ...  the text, plain UTF-8, at most 960 KB each
manifest.json                      each part's size and BLAKE3 hash, and where the text came from

Use it on a computer pool
-------------------------
Sovra Compute Pool (dist-alloc):
  dist-alloc dataset create sovra-knowledge part-*.txt
  dist-alloc submit --dataset sovra-knowledge --partition ...
  Each copy of the job finds its parts in $DA_INPUTS_DIR/sovra-knowledge/.
  The pool names every file by its BLAKE3 hash, the same hash as in manifest.json.

Kubernetes (the pool's K3s setup):
  Each part fits one ConfigMap, for example
  kubectl create configmap sovra-knowledge-0001 --from-file=part-0001.txt
  For many parts, copy the folder onto a volume the job mounts instead.

Sovra writes this folder again each time you make it ready, and removes the old copy.
Anyone you give these files to can read them.
";

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(origin: KnowledgeOrigin, source: &str, text: &str) -> KnowledgePiece {
        KnowledgePiece {
            origin,
            source: source.into(),
            text: text.into(),
        }
    }

    #[test]
    fn cleaning_keeps_words_and_drops_noise() {
        assert_eq!(
            clean_text("\r\n\n  Line one  \r\nLine\u{7}two\t\n\n\n\nLast\n\n"),
            "Line one\nLinetwo\n\nLast"
        );
        assert_eq!(clean_text(" \n\t\n"), "");
    }

    #[test]
    fn small_sources_keep_all_and_big_ones_share_the_rest() {
        let big = "b".repeat(1000);
        let set = assemble(
            vec![
                piece(KnowledgeOrigin::Folder, "Big", &big),
                piece(KnowledgeOrigin::AboutYou, "About you", "I like basil."),
                piece(KnowledgeOrigin::SavedWork, "Letter", "Dear Ann, hello."),
            ],
            300,
        );
        assert!(set.text.len() <= 300);
        assert!(set.text.contains("I like basil."));
        assert!(set.text.contains("Dear Ann, hello."));
        assert!(set.overview.trimmed);
        assert_eq!(set.overview.sources[0].name, "Big");
        assert_eq!(set.overview.bytes, set.text.len() as u64);
    }

    #[test]
    fn repeated_passages_are_used_once() {
        let set = assemble(
            vec![
                piece(KnowledgeOrigin::Folder, "Recipes", "Soup: boil water."),
                piece(KnowledgeOrigin::Folder, "Backup", "Soup: boil water.\r\n"),
                piece(KnowledgeOrigin::Folder, "Recipes", "Bread: knead."),
            ],
            10_000,
        );
        assert_eq!(set.text, "Soup: boil water.\n\nBread: knead.");
        assert_eq!(set.overview.source_count(), 1);
        assert!(!set.overview.trimmed);
    }

    #[test]
    fn sources_take_turns() {
        let set = assemble(
            vec![
                piece(KnowledgeOrigin::Folder, "A", "a1"),
                piece(KnowledgeOrigin::Folder, "A", "a2"),
                piece(KnowledgeOrigin::Folder, "B", "b1"),
                piece(KnowledgeOrigin::Folder, "B", "b2"),
            ],
            10_000,
        );
        assert_eq!(set.text, "a1\n\nb1\n\na2\n\nb2");
    }

    #[test]
    fn the_same_knowledge_gives_the_same_text() {
        let pieces = || {
            (0..50)
                .map(|i| {
                    piece(
                        KnowledgeOrigin::Folder,
                        &format!("F{}", i % 7),
                        &format!("line {i} ").repeat(i + 1),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(assemble(pieces(), 4096), assemble(pieces(), 4096));
    }

    #[test]
    fn nothing_marked_is_not_usable() {
        let set = assemble(Vec::new(), 4096);
        assert_eq!(set.text, "");
        assert!(!set.overview.usable());
        let tiny = assemble(
            vec![piece(KnowledgeOrigin::AboutYou, "About you", "Hi")],
            4096,
        );
        assert!(!tiny.overview.usable());
    }

    #[test]
    fn a_cut_piece_ends_on_a_whole_line_and_a_char_boundary() {
        let text = "ééééé\nsecond line here";
        let set = assemble(vec![piece(KnowledgeOrigin::Folder, "F", text)], 16);
        assert_eq!(set.text, "ééééé");
        let set = assemble(vec![piece(KnowledgeOrigin::Folder, "F", "éééééééééé")], 9);
        assert!(set.text.len() <= 7);
        assert!(set.text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn shares_are_even_and_never_more_than_needed() {
        assert_eq!(fair_shares(&[10, 1000, 1000], 310), vec![10, 150, 150]);
        assert_eq!(fair_shares(&[5, 5], 100), vec![5, 5]);
        assert_eq!(fair_shares(&[], 100), Vec::<usize>::new());
    }

    #[test]
    fn many_sources_are_counted_beyond_the_listed_ones() {
        let pieces = (0..MAX_LISTED_SOURCES + 3)
            .map(|i| {
                piece(
                    KnowledgeOrigin::SavedWork,
                    &format!("Note {i}"),
                    &format!("Text number {i}."),
                )
            })
            .collect();
        let set = assemble(pieces, MAX_POOL_SET_BYTES);
        assert_eq!(set.overview.sources.len(), MAX_LISTED_SOURCES);
        assert_eq!(set.overview.more_sources, 3);
    }

    #[test]
    fn pool_parts_split_between_passages_and_keep_everything() {
        let text = "aaaa\n\nbbbb\n\ncccc";
        assert_eq!(pool_parts(text, 12), vec!["aaaa\n\nbbbb", "cccc"]);
        let long = "x".repeat(25);
        let parts = pool_parts(&long, 10);
        assert_eq!(parts.concat(), long);
        assert!(parts.iter().all(|part| part.len() <= 10));
        assert_eq!(pool_parts("", 10), Vec::<&str>::new());
        let wide = "é".repeat(20);
        assert!(pool_parts(&wide, 7).iter().all(|part| part.len() <= 7));
    }

    #[test]
    fn manifest_names_parts_with_their_blake3_hash() {
        let overview = KnowledgeOverview {
            sources: vec![MarkedSource {
                origin: KnowledgeOrigin::Folder,
                name: "Recipes".into(),
                bytes: 4,
            }],
            ..KnowledgeOverview::default()
        };
        let manifest = pool_manifest(&["soup"], &overview, 7);
        let value: serde_json::Value = serde_json::from_str(&manifest).expect("valid JSON");
        assert_eq!(value["format"], POOL_SET_FORMAT);
        assert_eq!(value["parts"][0]["file"], "part-0001.txt");
        assert_eq!(
            value["parts"][0]["blake3"],
            blake3::hash(b"soup").to_hex().to_string()
        );
        assert_eq!(value["sources"][0]["origin"], "folder");
        assert_eq!(value["bytes"], 4);
    }

    #[test]
    fn every_part_fits_a_kubernetes_config_map() {
        const CONFIG_MAP_LIMIT: usize = 1024 * 1024;
        const { assert!(POOL_PART_BYTES + 64 * 1024 <= CONFIG_MAP_LIMIT) };
    }
}
