//! Paired readers see the same live library as desktop. Never serialize a project,
//! filesystem path, recording filename, old version or original conversation.
use super::{DataQuery, WireError};
use crate::{
    LocalZone,
    artifacts::{Artifact, ArtifactFilter, ArtifactLibrary, library::Destination},
    projects::{ProjectBook, ProjectSource, SavedRecording, SourceKind},
    text_search::Needle,
};
use serde_json::{Value, json};

pub(super) fn validate(query: &DataQuery) -> Result<(), WireError> {
    let readable = |kind: &str| matches!(kind, "saved" | "note" | "file" | "folder" | "meeting");
    let invalid = match query {
        DataQuery::Library { filter, query, .. } => {
            filter
                .as_deref()
                .is_some_and(|k| !readable(k) && k != "recording")
                || query
                    .as_ref()
                    .is_some_and(|s| s.chars().count() > 128 || s.chars().any(char::is_control))
        }
        DataQuery::LibraryItem {
            project, item_kind, ..
        } => !readable(item_kind) || (item_kind != "saved" && project.is_none()),
        DataQuery::LibraryLink { revision, .. } => *revision == 0,
        _ => false,
    };
    if invalid { Err(WireError) } else { Ok(()) }
}

/// Source positions are meaningful only in the indicated project revision.
/// The phone cannot send a path, even for files inside a linked folder.
pub fn source_id(revision: u64, index: usize) -> String {
    format!("source-{revision}-{index}")
}

pub fn source_kind(source: &ProjectSource) -> &'static str {
    match source.kind {
        SourceKind::Note => "note",
        SourceKind::File => "file",
        SourceKind::Folder => "folder",
    }
}

#[derive(Debug)]
pub struct Page<'a> {
    pub project: Option<&'a str>,
    pub filter: Option<&'a str>,
    pub query: &'a str,
    pub offset: usize,
}

impl Page<'_> {
    pub fn list<'a>(
        &self,
        book: &'a ProjectBook,
        artifacts: impl Iterator<Item = &'a Artifact>,
        recordings: &'a [SavedRecording],
        zone: &LocalZone,
    ) -> Value {
        let projects: Vec<_> = book
            .active()
            .into_iter()
            .map(|p| json!({"id":p.id,"name":p.name,"revision":p.revision}))
            .collect();
        let results = ArtifactLibrary::browse_items(
            artifacts,
            book,
            recordings,
            self.project,
            None,
            &ArtifactFilter::default(),
            zone,
        );
        let needle = Needle::new(self.query);
        let mut rows = results
            .items
            .into_iter()
            .filter_map(|row| {
                let owner = row.projects.first().copied();
                let (kind, id, origin, detail) = match row.destination {
                    Destination::Saved(a) => (
                        "saved",
                        a.id.clone(),
                        owner.filter(|p| p.chats.contains(&a.source.session_id)),
                        a.kind.label().to_owned(),
                    ),
                    Destination::Recording(r) => (
                        "recording",
                        format!("{}-{}", r.source.label(), r.recorded_at.0),
                        owner,
                        r.size_label(),
                    ),
                    Destination::Meeting(id) => {
                        ("meeting", id.to_owned(), owner, "Meeting".to_owned())
                    }
                    Destination::Source(_, path) => {
                        let p = owner?;
                        let (i, source) = p
                            .sources
                            .iter()
                            .enumerate()
                            .find(|(_, s)| s.on && s.path == path)?;
                        let detail = match source.kind {
                            SourceKind::Folder => "Folder",
                            SourceKind::File => "File",
                            SourceKind::Note => "Note",
                        };
                        (
                            source_kind(source),
                            source_id(p.revision, i),
                            owner,
                            detail.to_owned(),
                        )
                    }
                };
                if self.filter.is_some_and(|k| k != kind)
                    || (!needle.is_empty()
                        && !needle.found_in(&row.title)
                        && !needle.found_in(&detail)
                        && !row.projects.iter().any(|p| needle.found_in(&p.name)))
                {
                    return None;
                }
                let ids: Vec<_> = row.projects.iter().map(|p| &p.id).collect();
                Some(json!({
                    "kind":kind, "id":id, "title":row.title, "detail":detail,
                    "projects":ids, "origin":origin.map(|p| &p.id), "updated_at_ms":row.updated.0
                }))
            })
            .skip(self.offset);
        let items: Vec<_> = rows.by_ref().take(40).collect();
        let next = rows.next().map(|_| self.offset.saturating_add(items.len()));
        json!({"projects":projects,"items":items,"next_offset":next})
    }
}

pub fn saved_text(item: &Artifact, offset: usize) -> Result<Value, String> {
    use crate::artifacts::ArtifactKind;
    match item.kind {
        ArtifactKind::Table => text(&item.export_text(), offset),
        ArtifactKind::Screen => text(&crate::screens::summary_of(&item.content), offset),
        ArtifactKind::Picture if super::preview_png(item).is_some() => {
            text("Open this picture on your computer in Artifacts.", offset)
        }
        _ => text(&item.content, offset),
    }
}

pub fn text(value: &str, offset: usize) -> Result<Value, String> {
    let rest = value
        .get(offset..)
        .ok_or("Refresh the library and open this item again.")?;
    let len = rest.floor_char_boundary(rest.len().min(32 * 1024));
    Ok(json!({"text":&rest[..len],"next_offset":(len<rest.len()).then_some(offset+len)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phone_pages_require_a_scope_and_never_stream_recordings() {
        for value in [
            json!({"kind":"library_item","item_kind":"note","id":"x","updated_at_ms":1}),
            json!({"kind":"library_item","item_kind":"recording","project":"p","id":"x","updated_at_ms":1}),
            json!({"kind":"library","project":"../p"}),
            json!({"kind":"library","filter":"private"}),
            json!({"kind":"library_link","project":"p","id":"x","updated_at_ms":1,"revision":0,"linked":true}),
        ] {
            assert!(
                serde_json::from_value::<DataQuery>(value)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let body = format!("{}🍐", "a".repeat(32767));
        assert_eq!(text(&body, 0).unwrap()["next_offset"], 32767);
        assert_eq!(text(&body, 32767).unwrap()["text"], "🍐");
        assert!(text(&body, 32768).is_err());
    }
}
