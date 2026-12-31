//! What a small picture of a saved piece shows: a few real lines of it.
//!
//! The library draws one of these for each piece on every redraw, so only the
//! start of a piece is read. Nothing is run or drawn as a page: a web page or a
//! picture opens in the browser, and its small picture says so in words.

use super::{ArtifactKind, parse_markdown_table, source_card_lines};

/// How many lines, rows or points a small picture has room for.
const LINES: usize = 6;
/// Columns of a table that can still be read side by side.
const COLUMNS: usize = 3;
/// The most characters of one line. The picture cuts off anything wider.
const WIDTH: usize = 160;
/// How much of a piece is read.
const SCAN: usize = 4_000;

/// The start of a piece, in the form it is recognised by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Glance {
    /// Writing, line by line.
    Words(Vec<GlanceLine>),
    /// Points of a checklist: whether it is done, and its words.
    Points(Vec<(bool, String)>),
    /// The first columns and rows of a table.
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// Code or data as it is written.
    Source(Vec<String>),
    /// There is nothing to read here, so it says what opening it does.
    Sign(&'static str),
}

/// One line of writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlanceLine {
    pub heading: bool,
    pub text: String,
}

impl GlanceLine {
    /// A line of any length, as much of it as the picture has room for.
    pub fn of(text: &str) -> Self {
        Self {
            heading: false,
            text: cut(text),
        }
    }
}

/// What the small picture of a piece shows. `title` stands under the picture, so
/// writing that begins with it does not say it twice.
pub fn glance(kind: ArtifactKind, title: &str, content: &str) -> Glance {
    // A screen's own words come from its description, not from its file.
    if kind == ArtifactKind::Screen {
        return words(title, &crate::screens::summary_of(content));
    }
    if kind.info().opens_in_browser {
        return Glance::Sign(if kind == ArtifactKind::Project {
            "A website project"
        } else {
            "Opens in your browser"
        });
    }
    let start = start_of(content);
    match kind {
        ArtifactKind::Table => match table(whole_lines(start, content)) {
            Some(table) => table,
            None => words(title, start),
        },
        ArtifactKind::Checklist => points(start),
        ArtifactKind::Code | ArtifactKind::Data | ArtifactKind::Workflow => {
            let lines = source_card_lines(content);
            if lines.is_empty() {
                Glance::Sign("Nothing in it yet")
            } else {
                Glance::Source(lines)
            }
        }
        ArtifactKind::Document
        | ArtifactKind::Note
        | ArtifactKind::Diagram
        | ArtifactKind::Webpage
        | ArtifactKind::Picture
        | ArtifactKind::Project
        | ArtifactKind::Screen => words(title, start),
    }
}

impl Glance {
    /// The same in plain words, for a screen reader.
    pub fn spoken(&self) -> String {
        match self {
            Self::Words(lines) => lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Points(points) => points
                .iter()
                .map(|(done, text)| format!("{}: {text}", if *done { "Done" } else { "To do" }))
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Table { headers, rows } => std::iter::once(headers)
                .chain(rows)
                .map(|row| row.join(", "))
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Source(lines) => lines.join("\n"),
            Self::Sign(words) => (*words).to_owned(),
        }
    }
}

fn start_of(content: &str) -> &str {
    content
        .char_indices()
        .nth(SCAN)
        .map_or(content, |(end, _)| &content[..end])
}

/// `start` without a last line that was cut off part way: half a row is not a row,
/// and one of those makes the whole table unreadable.
fn whole_lines<'a>(start: &'a str, content: &str) -> &'a str {
    if start.len() == content.len() {
        return start;
    }
    start.rfind('\n').map_or(start, |end| &start[..end])
}

fn cut(text: &str) -> String {
    super::truncate(text, WIDTH)
}

/// A line without the signs Markdown writes around words.
fn plain(line: &str) -> String {
    cut(&line.replace("**", "").replace("__", "").replace('`', ""))
}

fn words(title: &str, content: &str) -> Glance {
    let mut lines = Vec::new();
    let mut titled = false;
    for line in content.lines().map(str::trim) {
        let heading = line.starts_with('#');
        let text = plain(line.trim_start_matches(['#', '>', '|']).trim());
        let rule = text
            .chars()
            .all(|c| matches!(c, '-' | '=' | '*' | '|' | ':' | ' '));
        if rule || line.starts_with("```") {
            continue;
        }
        if lines.is_empty() && !titled && same_words(&text, title) {
            titled = true;
            continue;
        }
        let text = match text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
            Some(point) => format!("• {point}"),
            None => text,
        };
        lines.push(GlanceLine { heading, text });
        if lines.len() == LINES {
            break;
        }
    }
    if !lines.is_empty() {
        Glance::Words(lines)
    } else if titled {
        // All there is to it is its name.
        Glance::Words(vec![GlanceLine {
            heading: true,
            text: cut(title),
        }])
    } else {
        Glance::Sign("Nothing in it yet")
    }
}

fn same_words(one: &str, other: &str) -> bool {
    one.trim().to_lowercase() == other.trim().to_lowercase()
}

fn points(content: &str) -> Glance {
    let points: Vec<(bool, String)> = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let line = line.trim_start_matches(['-', '*', '+']).trim();
            let done = ["[x]", "[X]"]
                .iter()
                .find_map(|tick| line.strip_prefix(tick));
            let open = line.strip_prefix("[ ]");
            let text = done.or(open).unwrap_or(line).trim();
            (done.is_some(), plain(text))
        })
        .filter(|(_, text)| !text.is_empty())
        .take(LINES)
        .collect();
    if points.is_empty() {
        Glance::Sign("Nothing in it yet")
    } else {
        Glance::Points(points)
    }
}

fn table(content: &str) -> Option<Glance> {
    let (headers, rows) = parse_markdown_table(content)?;
    let row = |cells: Vec<String>| -> Vec<String> {
        cells.iter().take(COLUMNS).map(|cell| plain(cell)).collect()
    };
    Some(Glance::Table {
        headers: row(headers),
        rows: rows.into_iter().take(LINES - 1).map(row).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_shows_its_lines_without_its_signs_or_its_name_twice() {
        let shown = glance(
            ArtifactKind::Document,
            "Garden plan",
            "# Garden plan\n\n## Beds\n\n**Tomatoes** go in the sun.\n---\n- Water daily",
        );
        assert_eq!(
            shown.spoken(),
            "Beds\nTomatoes go in the sun.\n• Water daily"
        );
        let Glance::Words(lines) = shown else {
            panic!("writing is words");
        };
        assert!(lines[0].heading && !lines[1].heading);
        assert_eq!(
            glance(ArtifactKind::Note, "Milk", "Milk").spoken(),
            "Milk",
            "a piece that is only its name still shows something"
        );
    }

    #[test]
    fn a_checklist_shows_what_is_done() {
        let shown = glance(
            ArtifactKind::Checklist,
            "Trip",
            "# Trip\n- [x] Passport\n- [ ] Tickets\n* Socks",
        );
        assert_eq!(
            shown,
            Glance::Points(vec![
                (true, "Passport".into()),
                (false, "Tickets".into()),
                (false, "Socks".into()),
            ])
        );
    }

    #[test]
    fn a_table_shows_its_first_columns_and_rows() {
        use std::fmt::Write as _;
        let mut text = "| A | B | C | D |\n|---|---|---|---|\n".to_owned();
        for row in 0..40 {
            writeln!(text, "| {row} | b | c | d |").expect("writing to a string never fails");
        }
        let Glance::Table { headers, rows } = glance(ArtifactKind::Table, "T", &text) else {
            panic!("a table is a table");
        };
        assert_eq!(headers, ["A", "B", "C"]);
        assert_eq!(rows.len(), LINES - 1);
        assert_eq!(rows[0], ["0", "b", "c"]);
    }

    /// Wherever the part that is read ends, the last row does not spoil the table.
    #[test]
    fn a_long_table_is_a_table_wherever_it_is_cut() {
        for first in 1..40 {
            let text = format!(
                "Name,Cost\n{}",
                format!("{},12\n", "x".repeat(first)).repeat(SCAN)
            );
            assert!(
                matches!(
                    glance(ArtifactKind::Table, "T", &text),
                    Glance::Table { .. }
                ),
                "{first}"
            );
        }
    }

    #[test]
    fn a_line_of_any_length_is_cut() {
        assert_eq!(
            GlanceLine::of(&"é".repeat(SCAN)).text.chars().count(),
            WIDTH
        );
    }

    /// Nothing that opens in a browser is shown as if Sovra had drawn it, and
    /// nobody is shown its code as a picture of it.
    #[test]
    fn what_opens_in_a_browser_says_so() {
        for kind in [
            ArtifactKind::Webpage,
            ArtifactKind::Picture,
            ArtifactKind::Diagram,
        ] {
            assert_eq!(
                glance(kind, "Site", "<!DOCTYPE html><title>Site</title>"),
                Glance::Sign("Opens in your browser")
            );
        }
    }

    #[test]
    fn every_kind_shows_something_even_when_it_is_empty_or_very_long() {
        let long = "é".repeat(SCAN * 3);
        for info in super::super::KINDS {
            for content in ["", "   \n", long.as_str()] {
                let spoken = glance(info.kind, "", content).spoken();
                assert!(spoken.chars().count() < SCAN, "{}", info.label);
                if info.kind != ArtifactKind::Screen {
                    assert!(!spoken.trim().is_empty(), "{}", info.label);
                }
            }
        }
    }
}
