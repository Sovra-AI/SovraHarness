//! A relation has two ordered ends and an explicit predicate. Keep source claims
//! distinct from a reviewed edge in the folder graph.
use super::{Finding, FindingKind};
use serde::Serialize;
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Statement {
    pub subject: String,
    pub subject_type: Option<String>,
    pub object_type: Option<String>,
    pub predicate: String,
    pub object: String,
    pub line: u32,
    pub explicit: bool,
}
impl Statement {
    pub(super) fn finding(&self) -> Finding {
        let origin = if self.explicit {
            "named in a table"
        } else {
            "possible connection from wording"
        };
        let typed = |term: &str, kind: Option<&str>| {
            kind.map_or_else(|| term.to_owned(), |class| format!("{term} ({class})"))
        };
        Finding {
            kind: FindingKind::Relation,
            from: self.line,
            to: self.line,
            detail: format!(
                "{} {} {} · {origin}",
                typed(&self.subject, self.subject_type.as_deref()),
                self.predicate,
                typed(&self.object, self.object_type.as_deref())
            ),
        }
    }
}
pub(super) fn inspect(
    text: &str,
    table: Option<&super::table::Table>,
    properties: &[crate::file_index::graph::DomainProperty],
    findings: &mut Vec<Finding>,
    scope: super::AnalysisScope,
) -> Vec<Statement> {
    let mut statements = Vec::new();
    if let Some(table) = table {
        let header = &table.header;
        let column = |name: &str| header.iter().position(|h| h.eq_ignore_ascii_case(name));
        if let (Some(s), Some(p), Some(o)) =
            (column("subject"), column("predicate"), column("object"))
        {
            for row in &table.rows {
                if [s, p, o]
                    .iter()
                    .any(|&i| row[i].is_empty() || row[i].len() > 256)
                {
                    continue;
                }
                let read_class =
                    |col: Option<usize>| col.map(|i| row[i].trim()).filter(|v| !v.is_empty());
                let subject_type = read_class(column("subject_type"));
                let object_type = read_class(column("object_type"));
                let line = row
                    .position()
                    .and_then(|p| u32::try_from(p.line()).ok())
                    .unwrap_or(1);
                if let Some(rule) = properties.iter().find(|rule| rule.id.as_ref() == &row[p])
                    && (!subject_type.is_some_and(|t| rule.subject.matches_source_class(t))
                        || !object_type.is_some_and(|t| rule.object.matches_source_class(t)))
                {
                    if findings.len() < scope.limit(32) {
                        findings.push(Finding{kind:FindingKind::Coverage,from:line,to:line,detail:format!("Excluded {} from named connections. This property requires {} → {}.",&row[p],rule.subject.label(),rule.object.label())});
                    }
                    continue;
                }
                statements.push(Statement {
                    subject: row[s].into(),
                    subject_type: subject_type.map(str::to_owned),
                    object_type: object_type.map(str::to_owned),
                    predicate: row[p].into(),
                    object: row[o].into(),
                    line: row
                        .position()
                        .and_then(|p| u32::try_from(p.line()).ok())
                        .unwrap_or(1),
                    explicit: true,
                });
                if statements.len() == scope.limit(32) {
                    break;
                }
            }
            return statements;
        }
    }
    for (i, line) in text.lines().enumerate() {
        if line.len() > 1024 {
            continue;
        }
        for sentence in sentences(line) {
            let sentence = sentence.trim();
            if sentence.len() > 300 {
                continue;
            }
            let lower = sentence.to_ascii_lowercase();
            // The marker that comes first in the sentence, and the longest of those
            // that start there: "Basil is a herb that contains oil" is about what
            // basil is, and "is a kind of" is not cut short to "is a".
            let found = MARKERS
                .iter()
                .filter_map(|(marker, predicate)| {
                    lower.find(marker).map(|at| (at, *marker, *predicate))
                })
                .min_by_key(|(at, marker, _)| (*at, std::cmp::Reverse(marker.len())));
            if let Some((at, marker, predicate)) = found {
                let subject = sentence[..at].trim();
                let object = sentence[at + marker.len()..].trim();
                if names_a_thing(subject) && names_a_thing(object) {
                    statements.push(Statement {
                        subject: subject.into(),
                        subject_type: matches!(marker, " is a kind of " | " is a type of ")
                            .then(|| "category".into()),
                        object_type: None,
                        predicate: predicate.into(),
                        object: object.into(),
                        line: u32::try_from(i + 1).expect("bounded lines"),
                        explicit: false,
                    });
                }
            }
            if statements.len() == scope.limit(8) {
                return statements;
            }
        }
    }
    statements
}

/// Wording that states a relationship, with the relationship it states.
const MARKERS: [(&str, &str); 15] = [
    (" is a kind of ", "is_a"),
    (" is a type of ", "is_a"),
    (" is part of ", "part_of"),
    (" is a task for ", "for_project"),
    (" is for project ", "for_project"),
    (" is related to ", "related_to"),
    (" is about ", "about"),
    (" revises ", "revises"),
    (" is grown by ", "grown_by"),
    (" is sold in ", "sold_in"),
    (" depends on ", "depends_on"),
    (" works for ", "works_for"),
    (" contains ", "contains"),
    (" is an ", "is_a"),
    (" is a ", "is_a"),
];

/// Words that stand in for a thing without naming it.
const STAND_INS: [&str; 16] = [
    "it", "this", "that", "these", "those", "he", "she", "they", "we", "you", "i", "there", "here",
    "what", "which", "who",
];

/// Short forms that end in a full stop without ending the sentence.
const ABBREVIATIONS: [&str; 14] = [
    "dr", "mr", "mrs", "ms", "prof", "st", "vs", "etc", "no", "inc", "ltd", "eg", "ie", "approx",
];

/// A subject or object worth saving: it has a letter, is not a bare pronoun, and is
/// short enough to be a name, not a clause.
fn names_a_thing(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 80
        && text.chars().any(char::is_alphabetic)
        && !STAND_INS.iter().any(|word| text.eq_ignore_ascii_case(word))
}

/// The sentences of one line. A full stop or semicolon ends a sentence only before a
/// space or the end of the line, so "2.5", "example.com" and "notes.txt" stay whole,
/// and not after an initial or a short form such as "Dr." or "e.g.".
fn sentences(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !matches!(c, '.' | ';') || chars.peek().is_some_and(|(_, next)| !next.is_whitespace()) {
            continue;
        }
        if c == '.' {
            let word = line[start..at]
                .rsplit(char::is_whitespace)
                .next()
                .unwrap_or_default();
            let initial = word.chars().count() == 1 && word.chars().all(char::is_uppercase);
            let short_form = ABBREVIATIONS
                .iter()
                .any(|known| word.replace('.', "").eq_ignore_ascii_case(known));
            if initial || short_form {
                continue;
            }
        }
        found.push(&line[start..at]);
        start = at + c.len_utf8();
    }
    if start < line.len() {
        found.push(&line[start..]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(String, String, String)> {
        inspect(
            text,
            None,
            &[],
            &mut Vec::new(),
            super::super::AnalysisScope::Preview,
        )
        .into_iter()
        .map(|s| (s.subject, s.predicate, s.object))
        .collect()
    }

    fn triple(subject: &str, predicate: &str, object: &str) -> (String, String, String) {
        (subject.into(), predicate.into(), object.into())
    }

    #[test]
    fn full_stops_inside_numbers_addresses_and_file_names_do_not_end_a_sentence() {
        assert_eq!(
            read("Version 2.5 is a release candidate."),
            [triple("Version 2.5", "is_a", "release candidate")]
        );
        assert_eq!(
            read("example.com is a shop."),
            [triple("example.com", "is_a", "shop")]
        );
        assert_eq!(
            read(
                "Dr. Okafor works for Mercy Hospital. notes.txt is about basil; Basil is a kind of herb."
            ),
            [
                triple("Dr. Okafor", "works_for", "Mercy Hospital"),
                triple("notes.txt", "about", "basil"),
                triple("Basil", "is_a", "herb"),
            ]
        );
        assert_eq!(sentences("One. Two; Three."), ["One", " Two", " Three"]);
        assert_eq!(
            sentences("J. Smith, e.g. a baker."),
            ["J. Smith, e.g. a baker"]
        );
    }

    #[test]
    fn the_first_marker_in_the_sentence_decides_and_stand_ins_are_not_saved() {
        assert_eq!(
            read("Basil is a herb that contains oil."),
            [triple("Basil", "is_a", "herb that contains oil")]
        );
        assert_eq!(
            read("Basil is a kind of herb."),
            [triple("Basil", "is_a", "herb")]
        );
        for junk in [
            "It is a good idea.",
            "This is a test.",
            "5 is a 7.",
            "That depends on it.",
        ] {
            assert!(read(junk).is_empty(), "{junk}");
        }
        let long = format!("{} is a herb.", "very ".repeat(20));
        assert_eq!(read(&long), []);
    }
}
