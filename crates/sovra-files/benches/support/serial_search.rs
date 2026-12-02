//! Pre-optimization search loop retained only for same-executable comparisons.
//! This fixture-only reference supports the root-relative, all-visible benchmark
//! inputs; it is not an alternative production file adapter.

use sovra_core::code::{
    Found, GrepMatch, MAX_LINE_CHARS, MAX_RESULTS, MAX_TEXT_BYTES, PathPattern,
};
use std::{io::Read as _, path::Path};

pub(super) fn grep(root: &str, pattern: &str, include: &[PathPattern]) -> Found<GrepMatch> {
    let regex = regex::RegexBuilder::new(pattern)
        .size_limit(1024 * 1024)
        .build()
        .expect("fixture regex");
    let dir = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .expect("fixture capability");
    let root = std::fs::canonicalize(root).expect("fixture root");
    let start = std::fs::canonicalize(&root).expect("fixture start");
    assert!(start.is_dir());
    let mut paths = Vec::new();
    for entry in ignore::WalkBuilder::new(&start)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
    {
        let entry = entry.expect("fixture traversal");
        if entry.file_type().is_some_and(|kind| kind.is_file()) {
            let path = entry.path().strip_prefix(&root).expect("fixture path");
            paths.push(
                path.components()
                    .map(|p| p.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    assert!(paths.len() < 20_000);
    let mut items = Vec::new();
    for path in paths
        .into_iter()
        .filter(|path| include.is_empty() || include.iter().any(|p| p.matches(path)))
    {
        let Ok(file) = dir.open(Path::new(&path)) else {
            continue;
        };
        let meta = file.metadata().expect("fixture metadata");
        if !meta.is_file() || meta.len() > MAX_TEXT_BYTES {
            continue;
        }
        let mut bytes = Vec::new();
        file.take(MAX_TEXT_BYTES + 1)
            .read_to_end(&mut bytes)
            .expect("fixture read");
        if bytes.len() as u64 > MAX_TEXT_BYTES || bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if !regex.is_match(line) {
                continue;
            }
            if items.len() == MAX_RESULTS {
                return Found {
                    items,
                    truncated: true,
                };
            }
            items.push(GrepMatch {
                path: path.clone(),
                line: index + 1,
                text: line.chars().take(MAX_LINE_CHARS).collect(),
            });
        }
    }
    Found {
        items,
        truncated: false,
    }
}
