//! What the picture calls things. The records come with the words the services
//! use among themselves; a person reads these instead. Only the texts that
//! Sovra writes itself are changed, found by the kind of record they stand on.
//! What a person or a file wrote is never touched.

use crate::knowledge_view::parts::joining;
use sovra_core::{
    file_index::graph::RelationKind,
    knowledge_map::{Layer, MapPage, Node},
};
use std::borrow::Cow;

/// What one of the collections is called.
pub(super) const fn collection(layer: Layer) -> &'static str {
    match layer {
        Layer::Files => "Folders and files",
        Layer::Findings => "What Sovra noticed",
        Layer::Relationships => "Links between things",
        Layer::Personal => "About you",
        Layer::Artifacts => "Saved work",
        Layer::People => "People",
        Layer::Groups => "From your groups",
        Layer::Projects => "Projects",
    }
}

/// Puts plain words on everything in `page` that Sovra wrote.
pub(super) fn say_plainly(page: &mut MapPage) {
    for node in page.nodes.values_mut() {
        plain(node);
    }
    for notice in &mut page.notices {
        if notice == "Folder analysis is still adding findings." {
            *notice = "Sovra is still reading your folders, so there is more to come.".into();
        }
    }
}

fn plain(node: &mut Node) {
    let kind = node.id.split(':').next().unwrap_or_default();
    match kind {
        "layer" => {
            node.label = match node.label.split_once(" · ") {
                Some((_, count)) => format!("{} · {count}", collection(node.layer)),
                None => collection(node.layer).into(),
            };
            node.detail = match node.detail.split_once(" indexed findings") {
                Some((count, _)) => format!("{count} found in all your folders."),
                None => {
                    "One of the collections on this map. What lies around it belongs to it.".into()
                }
            };
        }
        "finding" => {
            if let Some(count) = node.detail.strip_suffix(" indexed findings") {
                node.detail = format!("{count} found in your files.");
            }
        }
        "predicate" => {
            node.label = RelationKind::BUILT_INS
                .iter()
                .find(|kind| kind.label() == node.label)
                .map_or_else(
                    || {
                        let own = node.label.rsplit(':').next().unwrap_or_default();
                        own.replace(['_', '-'], " ")
                    },
                    joining,
                );
            if let Some(count) = node
                .detail
                .strip_prefix("Named in ")
                .and_then(|rest| rest.strip_suffix(" file records"))
            {
                node.detail =
                    format!("A way things are linked. Found {count} times in your files.");
            }
        }
        "entity-kind" => {
            if let Some(count) = node.detail.strip_suffix(" indexed entity occurrences") {
                node.detail = format!("A kind of thing. Found {count} times in your files.");
            }
        }
        "File kind" => node.detail = sorted(&node.detail, "A kind of file"),
        "Life area" => node.detail = sorted(&node.detail, "A part of life"),
        "root" => {
            if let Some(rest) = node.detail.strip_suffix(" found during the last scan") {
                node.detail = format!("{rest} when Sovra last read it");
            }
        }
        "quotes" => "Wording that was saved".clone_into(&mut node.label),
        "sources" => {
            "In your own words".clone_into(&mut node.label);
            "What was said or written, as it was, that the details about you come from."
                .clone_into(&mut node.detail);
        }
        "facts" => {
            "What Sovra knows about you".clone_into(&mut node.label);
            let mut counts = node
                .detail
                .split(" · ")
                .filter_map(|part| part.split_once(' '));
            if let (Some((now, "current")), Some((old, "historical")), Some((out, "stopped"))) =
                (counts.next(), counts.next(), counts.next())
            {
                node.detail = format!("In use: {now}. Replaced: {old}. Left out: {out}.");
            }
        }
        "fact" => {
            let known = node.detail.split_once('\n').and_then(|(first, words)| {
                let (state, at) = first.split_once(" · ")?;
                let state = match state {
                    "Current" => "In use",
                    "Stopped" => "Left out",
                    "Earlier version" => "Replaced",
                    _ => return None,
                };
                // The day is enough; the time of day is not a person's concern.
                let day = at.split('T').next().unwrap_or(at);
                Some(format!("{state}. Saved on {day}.\n{words}"))
            });
            if let Some(known) = known {
                node.detail = known;
            }
        }
        "source" if node.label == "Original record" => {
            "In your own words".clone_into(&mut node.label);
            "What was said or written, as it was.".clone_into(&mut node.detail);
        }
        "proposal" => {
            if let Some(title) = node.label.strip_prefix("Awaiting review · ") {
                node.label = format!("Waiting for you · {title}");
                "A suggestion. You answer it under Waiting for you.".clone_into(&mut node.detail);
            }
        }
        "claim" => {
            // It stands as a name here, and a name has no full stop.
            if node.label.ends_with('.') && !node.label.ends_with("..") {
                node.label.pop();
            }
            if let Some((says, known)) = node.detail.rsplit_once("\nEvidence · ") {
                node.detail = format!("{says}\n{}", how_known(known));
            }
        }
        _ => {}
    }
    if matches!(kind, "quotes" | "summaries") {
        "Open it to see what was saved, and from where.".clone_into(&mut node.detail);
    }
}

fn sorted(detail: &str, what: &str) -> String {
    detail
        .split_once(" · ")
        .and_then(|(_, rest)| rest.strip_suffix(" classified files"))
        .map_or_else(
            || format!("{what}."),
            |count| format!("{what}. Files: {count}."),
        )
}

fn how_known(words: &str) -> String {
    let mut parts = words.split(" · ");
    let known = match parts.next().unwrap_or_default() {
        "FilesystemObservation" => "Seen in your folders.",
        "DeterministicExtraction" => "Read from a file.",
        "HeuristicExtraction" => "Worked out from the wording of a file, not checked.",
        "ModelInference" => "A helper’s reading, not checked.",
        "UserAssertion" => "You said so.",
        _ => "Brought over from before.",
    };
    let mut said = known.to_owned();
    for part in parts {
        said.push_str(match part {
            "older file version" => " The file has changed since.",
            "replaced" => " It was replaced since.",
            _ => "",
        });
    }
    said
}

/// How the thing at the other end of a line belongs to the one that is open.
/// `outward` is true where the line starts at the open one.
pub(super) fn how_linked(label: &str, outward: bool) -> Cow<'static, str> {
    let pair = match label {
        "contains" | "contains passage" | "includes observation" | "has member" => {
            ("Belongs to it", "It belongs to this")
        }
        "cites" | "supported by" | "found in" | "source wording" | "original wording"
        | "quoted from" | "passage from" | "excerpt from" | "indexed in" | "observed wording"
        | "summarizes" | "kept from group" => ("Where it comes from", "Comes from it"),
        "mentions topic" => ("Speaks of this", "Speaks of it"),
        "replaces" => ("The one it replaced", "Replaced it"),
        "earlier version" => ("An earlier version", "A later version"),
        "from conversation" => ("The chat it comes from", "Said in this chat"),
        "subject" => ("Is about this", "Says something about it"),
        "object" => ("Links it with this", "Says something about it"),
        "shared by" => ("Shared by", "Shared"),
        "agreed with" => ("Agreed with", "Agreed"),
        "shared detail" | "shared work" | "shared template" => ("Shared here", "Shared from here"),
        "linked work" => ("Work that goes with it", "Goes with it"),
        "created task" => ("A task that came of it", "Where the task comes from"),
        "classifies" => ("Of this kind", "The kind it is"),
        "suggests" => ("Suggests", "Suggested by"),
        "declared subject type" => ("Links things of this kind", "A link for this kind"),
        "declared object type" => ("With things of this kind", "A link to this kind"),
        _ => {
            if let Some(line) = label.strip_prefix("source line ") {
                return format!("On line {line}").into();
            }
            if let Some(count) = label.strip_suffix(" in last scan") {
                return format!("Files of this kind: {count}").into();
            }
            return RelationKind::BUILT_INS
                .iter()
                .find(|kind| kind.label() == label)
                .map_or_else(
                    || {
                        let own = label.rsplit(':').next().unwrap_or_default();
                        own.replace(['_', '-'], " ")
                    },
                    joining,
                )
                .into();
        }
    };
    if outward { pair.0 } else { pair.1 }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words that only the inside of Sovra uses.
    const INSIDE: [&str; 12] = [
        "relationship",
        "predicate",
        "entity",
        "evidence",
        "provenance",
        "indexed",
        "scan",
        "proposal",
        "taxonomy",
        "graph",
        "node",
        "classified",
    ];

    fn is_plain(words: &str) {
        for inside in INSIDE {
            assert!(
                !words.to_lowercase().contains(inside),
                "“{words}” says “{inside}”"
            );
        }
    }

    #[test]
    fn the_collections_and_sovras_own_texts_are_in_plain_words() {
        let mut page = MapPage::default();
        page.hubs();
        page.node(
            Layer::Findings,
            Layer::Findings.hub(),
            "Findings · 1,204",
            "1204 indexed findings across all connected folders",
        );
        for (id, label, detail) in [
            (
                "finding:Measurement",
                "Measurements · 3",
                "3 indexed findings",
            ),
            (
                "predicate:GroundedIn",
                "grounded in",
                "Named in 4 file records",
            ),
            (
                "entity-kind:Person",
                "Person",
                "9 indexed entity occurrences",
            ),
            (
                "File kind:Photo",
                "Photo",
                "File kind · 12 classified files",
            ),
            ("Life area:Home", "Home", "Life area"),
            (
                "root:one",
                "Garden",
                "/Garden\n12 files found during the last scan",
            ),
            (
                "quotes",
                "Saved quotations",
                "Open the saved records and their sources.",
            ),
            (
                "sources",
                "Original records",
                "Saved evidence, including records without an extracted detail.",
            ),
            (
                "facts",
                "Saved details",
                "3 current · 2 historical · 1 stopped",
            ),
            (
                "fact:1",
                "Mia runs it",
                "Current · 2026-03-01T10:00:00+04:00\nMia runs it",
            ),
            ("source:1", "Original record", "Read the original statement"),
            (
                "proposal:1",
                "Awaiting review · Brief",
                "Suggested relationships awaiting a decision",
            ),
            (
                "claim:1",
                "Mia runs it.",
                "Mia runs it\nEvidence · ModelInference · older file version · replaced",
            ),
        ] {
            page.node(Layer::Files, id.into(), label, detail);
        }
        say_plainly(&mut page);
        for node in page.nodes.values() {
            is_plain(&node.label);
            is_plain(&node.detail);
        }
        assert_eq!(
            page.nodes["layer:Findings"].label,
            "What Sovra noticed · 1,204"
        );
        assert_eq!(
            page.nodes["facts"].detail,
            "In use: 3. Replaced: 2. Left out: 1."
        );
        assert_eq!(
            page.nodes["fact:1"].detail,
            "In use. Saved on 2026-03-01.\nMia runs it"
        );
        assert_eq!(page.nodes["claim:1"].label, "Mia runs it");
        assert_eq!(
            page.nodes["claim:1"].detail,
            "Mia runs it\nA helper’s reading, not checked. The file has changed since. It was replaced since."
        );
    }

    #[test]
    fn what_a_person_wrote_is_never_changed() {
        let mut page = MapPage::default();
        let words = "Named in 4 file records: 3 indexed findings";
        page.node(Layer::Personal, "fact:1".into(), words, words);
        say_plainly(&mut page);
        assert_eq!(page.nodes["fact:1"].label, words);
        assert_eq!(page.nodes["fact:1"].detail, words);
    }

    #[test]
    fn every_line_says_how_its_two_ends_belong_together() {
        for label in [
            "contains",
            "contains passage",
            "cites",
            "mentions topic",
            "supported by",
            "replaces",
            "from conversation",
            "excerpt from",
            "source line 4",
            "found in",
            "source wording",
            "subject",
            "object",
            "original wording",
            "quoted from",
            "summarizes",
            "has member",
            "shared detail",
            "agreed with",
            "shared work",
            "shared template",
            "shared by",
            "earlier version",
            "kept from group",
            "linked work",
            "created task",
            "indexed in",
            "declared subject type",
            "declared object type",
            "classifies",
            "suggests",
            "passage from",
            "includes observation",
            "observed wording",
            "3 in last scan",
            "grounded in",
            "food:grown_by",
        ] {
            for outward in [true, false] {
                let words = how_linked(label, outward);
                is_plain(&words);
                assert!(
                    !words.contains('_') && !words.is_empty(),
                    "{label}: {words}"
                );
            }
        }
        assert_eq!(how_linked("food:grown_by", true), "grown by");
    }
}
