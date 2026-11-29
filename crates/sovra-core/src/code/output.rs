//! What the Code helper reads back from `read`, `list`, `glob` and `grep`, in
//! `OpenCode`'s words and bounds: numbered pages that stop at 2,000 lines or 50 KiB and
//! say where to continue, lines cut at 2,000 characters, tail reads for offsets past the
//! end, folder listings paged the same way, searches capped at 100 results with
//! `OpenCode`'s truncation note, and "Did you mean" suggestions for a missing file.

use std::fmt::Write as _;

use super::tools::{
    DEFAULT_READ_LINES, FolderEntry, Found, GrepMatch, MAX_LINE_CHARS, MAX_PAGE_BYTES,
};

/// Results a glob or grep returns when the helper doesn't say (`OpenCode`'s default).
pub const DEFAULT_SEARCH_LIMIT: usize = 100;
/// Lines a read returns when its offset is past the end: the file's tail.
pub const TAIL_LINES: usize = 100;
/// Most suggestions a missing-file error lists.
const SUGGESTIONS: usize = 3;

/// `cat -n` style lines `offset..offset + limit` (1-based). A page stops at
/// [`DEFAULT_READ_LINES`] lines or [`MAX_PAGE_BYTES`] and says which line to continue
/// from; each line is cut at [`MAX_LINE_CHARS`] with `OpenCode`'s note. An offset past
/// the end reads the last [`TAIL_LINES`] lines (or `limit`, when smaller) instead of
/// failing, as `OpenCode` does.
pub fn number_lines(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "(empty file)".to_owned();
    }
    let limit = limit.clamp(1, DEFAULT_READ_LINES);
    let offset = offset.max(1);
    let tail = offset > total;
    let from = if tail {
        (total + 1).saturating_sub(limit.min(TAIL_LINES)).max(1)
    } else {
        offset
    };
    let width = total.to_string().len();
    let mut out = String::new();
    let mut last = from - 1;
    for (index, line) in lines.iter().enumerate().skip(from - 1).take(limit) {
        let shown = clamp_line(line);
        // The byte bound applies before a line is added, so a page never exceeds it
        // except for its first line.
        if last >= from && out.len() + shown.len() + width + 2 > MAX_PAGE_BYTES {
            break;
        }
        let _ = writeln!(out, "{:>width$}\t{shown}", index + 1);
        last = index + 1;
    }
    if tail {
        let _ = write!(
            out,
            "(the file has {total} lines; offset {offset} is past the end, so these are lines {from}–{last})"
        );
    } else if last < total {
        let _ = write!(
            out,
            "(lines {from}–{last} of {total}; read again with offset {} for more)",
            last + 1
        );
    }
    out
}

/// A line cut at [`MAX_LINE_CHARS`] characters, marked the way `OpenCode` marks it.
pub fn clamp_line(line: &str) -> String {
    if line.chars().count() <= MAX_LINE_CHARS {
        return line.to_owned();
    }
    let mut shown: String = line.chars().take(MAX_LINE_CHARS).collect();
    let _ = write!(shown, "... (line truncated to {MAX_LINE_CHARS} chars)");
    shown
}

/// A folder listing, folders first with a trailing `/`, paged like a file: `offset` is
/// the first entry (1-based) and at most `limit` entries are shown.
pub fn format_listing(found: &Found<FolderEntry>, offset: usize, limit: usize) -> String {
    let total = found.items.len();
    if total == 0 {
        return "(empty folder)".to_owned();
    }
    let limit = limit.clamp(1, DEFAULT_READ_LINES);
    let from = offset.max(1).min(total);
    let mut out = String::new();
    let mut last = from - 1;
    for entry in found.items.iter().skip(from - 1).take(limit) {
        let _ = writeln!(
            out,
            "{}{}",
            entry.path,
            if entry.is_folder { "/" } else { "" }
        );
        last += 1;
    }
    if last < total {
        let _ = write!(
            out,
            "(entries {from}–{last} of {total}; read again with offset {} for more)",
            last + 1
        );
    } else if found.truncated {
        out.push_str("(more entries not shown; open a subfolder instead)");
    }
    out
}

/// Glob results as `OpenCode` shows them: one path per line, `No files found`, and
/// its truncation note once `limit` is reached.
pub fn format_glob(found: &Found<String>, limit: usize) -> String {
    let limit = limit.max(1);
    let shown = &found.items[..found.items.len().min(limit)];
    if shown.is_empty() {
        return "No files found".to_owned();
    }
    let mut out = shown.join("\n");
    if found.truncated || found.items.len() > limit {
        let _ = write!(out, "\n\n{}", truncation_note(shown.len()));
    }
    out
}

/// Grep results as `OpenCode` shows them: `Found N matches`, each file's path on its
/// own line followed by `  Line N: text`, `No matches found`, and the truncation note.
pub fn format_grep(found: &Found<GrepMatch>, limit: usize) -> String {
    let limit = limit.max(1);
    let shown = &found.items[..found.items.len().min(limit)];
    if shown.is_empty() {
        return "No matches found".to_owned();
    }
    let mut out = format!("Found {} matches", shown.len());
    let mut current = "";
    for hit in shown {
        if hit.path != current {
            if !current.is_empty() {
                out.push('\n');
            }
            current = &hit.path;
            let _ = write!(out, "\n{}:", hit.path);
        }
        let _ = write!(out, "\n  Line {}: {}", hit.line, clamp_line(&hit.text));
    }
    if found.truncated || found.items.len() > limit {
        let _ = write!(out, "\n\n{}", truncation_note(shown.len()));
    }
    out
}

fn truncation_note(shown: usize) -> String {
    format!(
        "(Results are truncated: showing first {shown} results. Consider using a more specific path or pattern.)"
    )
}

/// The one sibling whose name differs from `requested` only in look-alike characters
/// (non-breaking spaces, curly apostrophes), which the read follows silently, as
/// `OpenCode` does. `None` when there isn't exactly one.
pub fn alternate_name<'a>(names: &[&'a str], requested: &str) -> Option<&'a str> {
    let wanted = canonical(requested);
    let mut matches = names
        .iter()
        .copied()
        .filter(|name| *name != requested && canonical(name) == wanted);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Up to three siblings a missing file was probably meant to be, ranked as `OpenCode`
/// ranks them: the same name ignoring case, then the same stem with another extension,
/// then one containing the other, then a typo in the stem (one for short stems, two
/// for longer ones). Names that differ only in look-alike characters are left to
/// [`alternate_name`].
pub fn did_you_mean(names: &[&str], requested: &str) -> Vec<String> {
    let name = requested.to_lowercase();
    let wanted = stem(&name);
    let typos = match wanted.chars().count() {
        0..=2 => 0,
        3..=4 => 1,
        _ => 2,
    };
    let tier = |candidate: &str| -> Option<u8> {
        if candidate == name {
            return Some(1);
        }
        if canonical(candidate) == canonical(&name) {
            return None;
        }
        let found = stem(candidate);
        if found == wanted {
            return Some(2);
        }
        if found.chars().count().min(wanted.chars().count()) >= 3
            && (candidate.contains(&name)
                || name.contains(candidate)
                || found.contains(wanted)
                || wanted.contains(found))
        {
            return Some(3);
        }
        let (found_len, wanted_len) = (found.chars().count(), wanted.chars().count());
        (typos > 0
            && found_len.abs_diff(wanted_len) <= typos
            && edit_distance(found, wanted) <= typos)
            .then_some(4)
    };
    let mut ranked: Vec<(u8, usize, &str)> = names
        .iter()
        .copied()
        .filter(|entry| *entry != requested)
        .filter_map(|entry| {
            let lower = entry.to_lowercase();
            tier(&lower).map(|rank| (rank, edit_distance(&lower, &name), entry))
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(b.2)));
    ranked
        .into_iter()
        .take(SUGGESTIONS)
        .map(|(_, _, entry)| entry.to_owned())
        .collect()
}

/// `OpenCode`'s "File not found" message with its suggestions, when there are any.
pub fn not_found_message(requested: &str, suggestions: &[String]) -> String {
    let mut message = format!("File not found: {requested}");
    if !suggestions.is_empty() {
        let _ = write!(
            message,
            "\n\nDid you mean one of these?\n{}",
            suggestions.join("\n")
        );
    }
    message
}

/// Look-alike characters folded, so `notes’.md` finds `notes'.md`.
fn canonical(name: &str) -> String {
    name.chars()
        .map(|ch| match ch {
            '\u{00a0}' | '\u{202f}' => ' ',
            '\u{2018}' | '\u{2019}' => '\'',
            other => other,
        })
        .collect()
}

/// The name without its extension, as Node's `extname` sees it: `.env` has none,
/// `a.b.c` ends in `.c`.
fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(0) | None => name,
        Some(index) if index + 1 == name.len() => name,
        Some(index) => &name[..index],
    }
}

/// Levenshtein distance over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != cb);
            current[j + 1] = substitute.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::{
        DEFAULT_SEARCH_LIMIT, TAIL_LINES, alternate_name, did_you_mean, format_glob, format_grep,
        format_listing, not_found_message, number_lines,
    };
    use crate::code::{DEFAULT_READ_LINES, FolderEntry, Found, GrepMatch, MAX_LINE_CHARS};

    #[test]
    fn pages_are_numbered_and_say_where_to_continue() {
        let text = (1..=5).fold(String::new(), |mut text, n| {
            let _ = writeln!(text, "line {n}");
            text
        });
        let page = number_lines(&text, 2, 2);
        assert_eq!(
            page,
            "2\tline 2\n3\tline 3\n(lines 2–3 of 5; read again with offset 4 for more)"
        );
        assert_eq!(number_lines(&text, 4, 10), "4\tline 4\n5\tline 5\n");
        assert_eq!(number_lines("", 1, 10), "(empty file)");
    }

    #[test]
    fn an_offset_past_the_end_reads_the_tail_instead_of_failing() {
        let text = (1..=300).fold(String::new(), |mut text, n| {
            let _ = writeln!(text, "l{n}");
            text
        });
        let page = number_lines(&text, 1_000, DEFAULT_READ_LINES);
        assert!(page.starts_with("201\tl201\n"), "{page}");
        assert!(page.contains("300\tl300\n"));
        assert!(page.ends_with(&format!(
            "(the file has 300 lines; offset 1000 is past the end, so these are lines {}–300)",
            300 - TAIL_LINES + 1
        )));
        let short = number_lines(&text, 1_000, 5);
        assert!(short.starts_with("296\tl296\n"), "{short}");
    }

    #[test]
    fn long_lines_are_cut_with_opencodes_note() {
        let long = "x".repeat(MAX_LINE_CHARS + 5);
        let page = number_lines(&long, 1, 1);
        assert!(
            page.contains("... (line truncated to 2000 chars)"),
            "{page}"
        );
        assert!(!page.contains(&"x".repeat(MAX_LINE_CHARS + 1)));
    }

    #[test]
    fn listings_show_folders_first_and_page_like_files() {
        let found = Found {
            items: vec![
                FolderEntry {
                    path: "src".into(),
                    is_folder: true,
                },
                FolderEntry {
                    path: "Cargo.toml".into(),
                    is_folder: false,
                },
                FolderEntry {
                    path: "README.md".into(),
                    is_folder: false,
                },
            ],
            truncated: false,
        };
        assert_eq!(
            format_listing(&found, 1, 10),
            "src/\nCargo.toml\nREADME.md\n"
        );
        assert_eq!(
            format_listing(&found, 2, 1),
            "Cargo.toml\n(entries 2–2 of 3; read again with offset 3 for more)"
        );
        let none: Found<FolderEntry> = Found {
            items: Vec::new(),
            truncated: false,
        };
        assert_eq!(format_listing(&none, 1, 10), "(empty folder)");
    }

    #[test]
    fn glob_and_grep_read_like_opencode() {
        let files = Found {
            items: vec!["src/a.rs".to_owned(), "src/b.rs".to_owned()],
            truncated: false,
        };
        assert_eq!(
            format_glob(&files, DEFAULT_SEARCH_LIMIT),
            "src/a.rs\nsrc/b.rs"
        );
        assert_eq!(
            format_glob(&files, 1),
            "src/a.rs\n\n(Results are truncated: showing first 1 results. Consider using a more specific path or pattern.)"
        );
        assert_eq!(format_glob(&Found::default(), 5), "No files found");
        let hits = Found {
            items: vec![
                GrepMatch {
                    path: "src/a.rs".into(),
                    line: 3,
                    text: "fn main() {".into(),
                },
                GrepMatch {
                    path: "src/a.rs".into(),
                    line: 9,
                    text: "main();".into(),
                },
                GrepMatch {
                    path: "src/b.rs".into(),
                    line: 1,
                    text: "// main".into(),
                },
            ],
            truncated: true,
        };
        assert_eq!(
            format_grep(&hits, DEFAULT_SEARCH_LIMIT),
            "Found 3 matches\n\
             src/a.rs:\n  Line 3: fn main() {\n  Line 9: main();\n\n\
             src/b.rs:\n  Line 1: // main\n\n\
             (Results are truncated: showing first 3 results. Consider using a more specific path or pattern.)"
        );
        let none: Found<GrepMatch> = Found {
            items: Vec::new(),
            truncated: false,
        };
        assert_eq!(format_grep(&none, 5), "No matches found");
    }

    #[test]
    fn did_you_mean_ranks_case_then_stem_then_containment_then_typos() {
        let names = [
            "Readme.md",
            "readme.txt",
            "readme-old.md",
            "reamde.md",
            "notes.md",
            "readme.md",
        ];
        assert_eq!(
            did_you_mean(&names, "readme.md"),
            ["Readme.md", "readme.txt", "readme-old.md"]
        );
        // A typo in the stem is found when nothing closer exists.
        assert_eq!(
            did_you_mean(&["reamde.md", "x.rs"], "readme.md"),
            ["reamde.md"]
        );
        // Short stems don't get typo matches, and `.env` has no extension.
        assert_eq!(
            did_you_mean(&["ab.rs", "a.rs"], "ax.rs"),
            Vec::<String>::new()
        );
        // `.env` has no extension, so `.env.local` shares its stem (tier 2) and
        // `.envrc` merely contains it (tier 3).
        assert_eq!(
            did_you_mean(&[".envrc", ".env.local"], ".env"),
            [".env.local", ".envrc"]
        );
        assert_eq!(
            not_found_message("src/mian.rs", &["src/main.rs".to_owned()]),
            "File not found: src/mian.rs\n\nDid you mean one of these?\nsrc/main.rs"
        );
        assert_eq!(not_found_message("x", &[]), "File not found: x");
    }

    #[test]
    fn look_alike_names_are_followed_when_unique_and_never_suggested() {
        let names = ["notes’.md", "other.md"];
        assert_eq!(alternate_name(&names, "notes'.md"), Some("notes’.md"));
        assert_eq!(did_you_mean(&names, "notes'.md"), Vec::<String>::new());
        assert_eq!(
            alternate_name(&["a\u{00a0}b.md", "a\u{202f}b.md"], "a b.md"),
            None
        );
    }
}
