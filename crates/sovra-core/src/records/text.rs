//! A readable, dated copy of a record and every version it keeps.
//!
//! This is the pack a person hands over, and the copy of any other record.

use std::fmt::Write as _;

use super::{CompanyRecord, LinkLive, RecordVersion, links};
use crate::decisions::decision_time;
use crate::{LocalZone, Timestamp};

impl CompanyRecord {
    /// Earlier versions are marked historical. `live` is how each tied record
    /// stands at the moment of the copy.
    pub fn text(&self, now: Timestamp, zone: &LocalZone, live: &[LinkLive]) -> String {
        let spec = self.kind.spec();
        let mut text = String::new();
        if let Ok(summary) = self.summary() {
            let _ = writeln!(
                text,
                "{}: {}\nStatus: {}",
                capitalised(spec.one),
                summary.title,
                summary.status(now, zone).label(self.kind)
            );
        }
        let _ = writeln!(
            text,
            "Record {}\nCopy made {}\nVersions kept: {}. None has been deleted.",
            self.id,
            decision_time(now, zone),
            self.versions.len()
        );
        for (index, version) in self.versions.iter().enumerate().rev() {
            let current = index + 1 == self.versions.len();
            let _ = writeln!(
                text,
                "\n— Version {} ({}) —",
                index + 1,
                if current { "current" } else { "historical" }
            );
            self.write_version(&mut text, version, zone, current.then_some(live));
        }
        text
    }

    fn write_version(
        &self,
        text: &mut String,
        version: &RecordVersion,
        zone: &LocalZone,
        live: Option<&[LinkLive]>,
    ) {
        let spec = self.kind.spec();
        let draft = &version.draft;
        let _ = writeln!(
            text,
            "Saved by {} [{}] on {}",
            version.saved_by.name,
            version.saved_by.account_id,
            decision_time(version.saved_at, zone)
        );
        if !version.computer.is_empty() {
            let _ = writeln!(text, "Computer: {}", version.computer);
        }
        let languages = version.languages.sentence();
        if !languages.is_empty() {
            let _ = writeln!(text, "{languages}");
        }
        let _ = writeln!(
            text,
            "{}: {}\nKind: {}",
            spec.name_label, draft.title, draft.type_label
        );
        for section in &draft.sections {
            let _ = writeln!(
                text,
                "\n{}\n{}",
                section.heading,
                if section.text.trim().is_empty() {
                    "Nothing written yet."
                } else {
                    &section.text
                }
            );
            if !section.beside.trim().is_empty() {
                let _ = writeln!(
                    text,
                    "[{} — beside the record, not the record]\n{}",
                    if version.languages.second.is_empty() {
                        "Second language"
                    } else {
                        &version.languages.second
                    },
                    section.beside
                );
            }
        }
        for (label, list) in spec.lists.iter().zip(&draft.lists) {
            let _ = writeln!(
                text,
                "\n{label}: {}",
                if list.is_empty() {
                    "none written".to_owned()
                } else {
                    list.join("; ")
                }
            );
        }
        if let Some(date) = spec.date
            && !draft.date.is_empty()
        {
            let _ = writeln!(text, "\n{}: {}", date.label, draft.date);
        }
        if !draft.members.is_empty() {
            let names: Vec<&str> = draft
                .members
                .iter()
                .map(|member| member.name.as_str())
                .collect();
            let _ = writeln!(text, "\nPeople who can open this: {}", names.join("; "));
        }
        for link in &draft.links {
            let Some(seen) = &link.seen else { continue };
            let _ = writeln!(
                text,
                "\n{}: {}\nWhen this was saved: {} ({} version(s) kept)",
                link.to.label(),
                seen.title,
                seen.status,
                seen.versions
            );
            for fact in &seen.facts {
                let _ = writeln!(text, "  {fact}");
            }
            if let Some(live) = live {
                let _ = writeln!(text, "Now: {}", links::standing(link, live).words());
            }
        }
        for passage in &draft.passages {
            let _ = writeln!(
                text,
                "\nDocument: {}\nWording relied on: {}",
                passage.reference, passage.passage
            );
        }
        if let Some(check) = &version.check {
            let _ = writeln!(text, "\n{}", check.sentence());
            for finding in &check.findings {
                let _ = writeln!(text, "  {finding}");
            }
        }
        if let Some(accepted) = &version.accepted {
            let _ = writeln!(
                text,
                "\nAccepted by {} [{}] on {}",
                accepted.by.name,
                accepted.by.account_id,
                decision_time(accepted.at, zone)
            );
        }
        if let Some(closed) = &version.closed {
            let _ = writeln!(
                text,
                "\n{} by {} [{}] on {}: {}",
                spec.closed,
                closed.by.name,
                closed.by.account_id,
                decision_time(closed.at, zone),
                closed.reason
            );
        }
    }
}

fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}
