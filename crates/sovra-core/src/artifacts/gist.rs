//! The line under the name of a saved piece: a few of its own words, by which a
//! person knows it again.
//!
//! The library writes one for each piece in sight on every redraw, so only the
//! start of a piece is read. Nothing is run or drawn as a page: a web page or a
//! picture opens in the browser, and its line says so.

use super::{ArtifactKind, parse_markdown_table};

/// The most characters of the line. The page cuts off anything wider.
const WIDTH: usize = 160;
/// How much of a piece is read.
const SCAN: usize = 4_000;
/// How many rows of a table are named.
const ROWS: usize = 4;
const EMPTY: &str = "Nothing in it yet";

/// The line under the name. `title` stands over it, so writing that begins with
/// its own name does not say it twice.
pub fn gist(kind: ArtifactKind, title: &str, language: &str, content: &str) -> String {
    let start = start_of(content);
    let said = match kind {
        // A screen's own words come from its description, not from its file.
        ArtifactKind::Screen => writing(title, &crate::screens::summary_of(content)),
        ArtifactKind::Project => Some("A website project".into()),
        _ if kind.info().opens_in_browser => Some("Opens in your browser".into()),
        ArtifactKind::Table => rows(start).or_else(|| writing(title, start)),
        ArtifactKind::Checklist => points(start, start.len() == content.len()),
        ArtifactKind::Code | ArtifactKind::Data | ArtifactKind::Workflow => {
            source(language, content)
        }
        ArtifactKind::Document
        | ArtifactKind::Note
        | ArtifactKind::Diagram
        | ArtifactKind::Webpage
        | ArtifactKind::Picture => writing(title, start),
    };
    match said {
        Some(words) => super::truncate(&words, WIDTH),
        None if content.trim().is_empty() => EMPTY.into(),
        // All there is to it is its name, which stands over the line.
        None => kind.label().into(),
    }
}

fn start_of(content: &str) -> &str {
    content
        .char_indices()
        .nth(SCAN)
        .map_or(content, |(end, _)| &content[..end])
}

/// A line without the signs Markdown writes around words.
fn plain(line: &str) -> String {
    line.replace("**", "").replace("__", "").replace('`', "")
}

/// The first sentences, or the headings when there is nothing else.
fn writing(title: &str, content: &str) -> Option<String> {
    let (mut said, mut headings) = (Vec::new(), Vec::new());
    let mut length = 0;
    for line in content.lines().map(str::trim) {
        let text = plain(line.trim_start_matches(['#', '>', '|']).trim());
        let text = ["- ", "* ", "+ "]
            .iter()
            .find_map(|sign| text.strip_prefix(sign))
            .unwrap_or(&text)
            .trim();
        let rule = text
            .chars()
            .all(|c| matches!(c, '-' | '=' | '*' | '|' | ':' | ' '));
        if rule || line.starts_with("```") || text.to_lowercase() == title.trim().to_lowercase() {
            continue;
        }
        if line.starts_with('#') {
            headings.push(text.to_owned());
        } else {
            length += text.chars().count();
            said.push(text.to_owned());
        }
        if length > WIDTH {
            break;
        }
    }
    let words = if said.is_empty() { headings } else { said };
    (!words.is_empty()).then(|| words.join(" "))
}

/// How far a checklist has come, and what is next. `whole` when all of it is
/// here to count.
fn points(content: &str, whole: bool) -> Option<String> {
    // Where the reading stopped is in the middle of a line.
    let content = if whole {
        content
    } else {
        content
            .rsplit_once('\n')
            .map_or(content, |(before, _)| before)
    };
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
        .collect();
    let done = points.iter().filter(|(done, _)| *done).count();
    let next = points.iter().find(|(done, _)| !done).map(|(_, text)| text);
    match next {
        _ if points.is_empty() => None,
        Some(next) if whole => Some(format!("{done} of {} done · Next: {next}", points.len())),
        Some(next) => Some(format!("Next: {next}")),
        None if whole => Some(format!("All {} done", points.len())),
        None => Some("A long list".into()),
    }
}

/// What the first rows of a table are about.
fn rows(content: &str) -> Option<String> {
    let (headers, rows) = parse_markdown_table(content)?;
    let named = |cells: Vec<String>| -> Vec<String> {
        cells
            .iter()
            .map(|cell| plain(cell.trim()))
            .filter(|cell| !cell.is_empty())
            .collect()
    };
    let more = rows.len() > ROWS;
    let mut first = named(
        rows.into_iter()
            .take(ROWS)
            .filter_map(|row| row.into_iter().next())
            .collect(),
    );
    if first.is_empty() {
        first = named(headers);
    } else if more {
        first.push("…".into());
    }
    (!first.is_empty()).then(|| first.join(", ").replace(", …", "…"))
}

/// Code and data are for a program to read, so a person is told what it is.
fn source(language: &str, content: &str) -> Option<String> {
    let lines = content.trim().lines().count();
    let long = match lines {
        0 => return None,
        1 => "1 line".to_owned(),
        _ => format!("{lines} lines"),
    };
    let language = language.trim();
    // Names that are letters, not words: JSON, HTML, CSS, SQL, XML, YAML, CSV, PHP.
    if ["json", "html", "css", "sql", "xml", "yaml", "csv", "php"]
        .iter()
        .any(|name| language.eq_ignore_ascii_case(name))
    {
        return Some(format!("{} · {long}", language.to_uppercase()));
    }
    let mut letters = language.chars();
    Some(match letters.next() {
        Some(first) => {
            let name: String = first.to_uppercase().chain(letters).collect();
            format!("{name} · {long}")
        }
        None => long,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: ArtifactKind, title: &str, content: &str) -> String {
        gist(kind, title, "", content)
    }

    #[test]
    fn writing_says_its_first_words_without_its_signs_or_its_name_twice() {
        let content = "# Garden plan\n\n## Beds\n\n**Tomatoes** go in the sun.\n---\n- Water daily";
        assert_eq!(
            of(ArtifactKind::Document, "Garden plan", content),
            "Tomatoes go in the sun. Water daily"
        );
        assert_eq!(
            of(ArtifactKind::Document, "Plan", "# Plan\n## Beds"),
            "Beds"
        );
        // Its name stands over the line already.
        assert_eq!(of(ArtifactKind::Note, "Milk", "Milk"), "Note");
    }

    #[test]
    fn a_checklist_says_how_far_it_is_and_what_is_next() {
        let list = |content: &str| of(ArtifactKind::Checklist, "Trip", content);
        assert_eq!(
            list("# Trip\n- [x] Passport\n- [ ] Tickets\n* Socks"),
            "1 of 3 done · Next: Tickets"
        );
        assert_eq!(list("- [x] Passport\n- [X] Tickets"), "All 2 done");
        // What is not read is not counted.
        let long = "- [x] Socks\n".repeat(400) + "- [ ] Hat";
        assert_eq!(list(&long), "A long list");
        assert_eq!(list(&format!("- [ ] Hat\n{long}")), "Next: Hat");
    }

    #[test]
    fn a_table_names_its_first_rows() {
        let table = |rows: &str| of(ArtifactKind::Table, "Costs", rows);
        assert_eq!(
            table("| Item | Cost |\n|---|---|\n| Tiles | 640 |\n| Fitting | 2,100 |"),
            "Tiles, Fitting"
        );
        assert_eq!(
            table("| N |\n|---|\n| a |\n| b |\n| c |\n| d |\n| e |"),
            "a, b, c, d…"
        );
        assert_eq!(table("| Item | Cost |\n|---|---|"), "Item, Cost");
        assert_eq!(table("Not a table"), "Not a table");
    }

    #[test]
    fn code_is_told_in_words_and_what_opens_in_a_browser_says_so() {
        assert_eq!(
            gist(ArtifactKind::Code, "Rename", "python", "a = 1\nb = 2\n"),
            "Python · 2 lines"
        );
        assert_eq!(of(ArtifactKind::Data, "Readings", "{}"), "1 line");
        assert_eq!(
            gist(ArtifactKind::Data, "Readings", "json", "{}"),
            "JSON · 1 line"
        );
        for kind in [ArtifactKind::Webpage, ArtifactKind::Picture] {
            assert_eq!(of(kind, "Page", "<h1>Hi</h1>"), "Opens in your browser");
        }
    }

    #[test]
    fn every_kind_says_something_even_when_it_is_empty_or_very_long() {
        for info in super::super::KINDS {
            for content in [
                String::new(),
                "  \n ".into(),
                "| - ".repeat(90_000),
                "é".repeat(90_000),
            ] {
                let said = gist(info.kind, "Name", info.kind.label(), &content);
                assert!(!said.trim().is_empty(), "{}", info.label);
                assert!(said.chars().count() <= WIDTH + 1, "{}: {said}", info.label);
                assert!(!said.contains('\n'), "{}: {said}", info.label);
            }
        }
    }
}
