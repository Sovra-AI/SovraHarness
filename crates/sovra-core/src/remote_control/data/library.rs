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
        let section = match self.filter {
            Some("saved") => Some(crate::artifacts::library::Section::Saved),
            Some("recording") => Some(crate::artifacts::library::Section::Recordings),
            Some("note") => Some(crate::artifacts::library::Section::Notes),
            Some("meeting") => Some(crate::artifacts::library::Section::Meetings),
            Some("file" | "folder") => Some(crate::artifacts::library::Section::Files),
            _ => None,
        };
        let results = ArtifactLibrary::browse_items(
            artifacts,
            book,
            recordings,
            self.project,
            section,
            &ArtifactFilter::default(),
            zone,
        );
        let needle = Needle::new(self.query);
        // Phone list search matches metadata only (never meeting notes or
        // saved body text) so private content stays out of list responses.
        let mut matched = results.items.into_iter().filter_map(|row| {
            let owner = row.projects.first().copied();
            let section_label = row.section().label();
            let (kind, id, origin, detail, recording) = match row.destination {
                Destination::Saved(a) => (
                    "saved",
                    a.id.clone(),
                    owner.filter(|p| p.chats.contains(&a.source.session_id)),
                    a.kind.label(),
                    None,
                ),
                Destination::Recording(r) => (
                    "recording",
                    format!("{}-{}", r.source.label(), r.recorded_at.0),
                    owner,
                    "",
                    Some(r),
                ),
                Destination::Meeting(id) => ("meeting", id.to_owned(), owner, "Meeting", None),
                Destination::Source(kind, index, _) => {
                    let p = owner?;
                    let (wire_kind, detail) = match kind {
                        SourceKind::Folder => ("folder", "Folder"),
                        SourceKind::File => ("file", "File"),
                        SourceKind::Note => ("note", "Note"),
                    };
                    (wire_kind, source_id(p.revision, index), owner, detail, None)
                }
            };
            if self.filter.is_some_and(|k| k != kind) {
                return None;
            }
            let detail_cow = match row.destination {
                Destination::Recording(r) => std::borrow::Cow::Owned(r.size_label()),
                _ => std::borrow::Cow::Borrowed(detail),
            };
            if !needle.is_empty()
                && !needle.found_in(&row.title)
                && !needle.found_in(section_label)
                && !needle.found_in(&detail_cow)
                && !row.projects.iter().any(|p| needle.found_in(&p.name))
            {
                return None;
            }
            Some((row, kind, id, origin, detail_cow, recording))
        });
        let mut skipped = matched.by_ref().skip(self.offset);
        let items: Vec<_> = skipped
            .by_ref()
            .take(40)
            .map(|(row, kind, id, origin, detail, recording)| {
                let ids: Vec<_> = row.projects.iter().map(|p| &p.id).collect();
                let mut item = json!({
                    "kind":kind, "id":id, "title":row.title, "detail":detail,
                    "projects":ids, "origin":origin.map(|p| &p.id), "updated_at_ms":row.updated.0
                });
                if let Some(r) = recording {
                    item["recording_name"] = json!(r.name);
                    item["recorded_at_ms"] = json!(r.recorded_at.0);
                    item["mime"] = json!(r.source.mime_type());
                    item["media_kind"] = json!(r.source.media_kind());
                    item["size_bytes"] = json!(r.bytes);
                }
                item
            })
            .collect();
        let next = skipped
            .next()
            .map(|_| self.offset.saturating_add(items.len()));
        json!({"projects":projects,"items":items,"next_offset":next})
    }
}

/// What a phone reads of saved work. A workflow is kept as data nobody reads, so a phone
/// gets its steps in words, as **Artifacts** shows them. `actions` is what a step may use
/// now, connected apps included.
pub fn saved_text(
    item: &Artifact,
    offset: usize,
    actions: &crate::workflows::ActionCatalogue,
    zone: &LocalZone,
) -> Result<Value, String> {
    use crate::artifacts::ArtifactKind;
    match item.kind {
        ArtifactKind::Workflow => text(&workflow_words(&item.content, actions, zone), offset),
        ArtifactKind::Table => text(&item.export_text(), offset),
        ArtifactKind::Screen => text(&crate::screens::summary_of(&item.content), offset),
        ArtifactKind::Picture if super::preview_png(item).is_some() => {
            text("Open this picture on your computer in Artifacts.", offset)
        }
        _ => text(&item.content, offset),
    }
}

/// One line for each step. The text as it was saved when Sovra cannot read it.
pub fn workflow_words(
    content: &str,
    actions: &crate::workflows::ActionCatalogue,
    zone: &LocalZone,
) -> String {
    use crate::workflows::{Definition, sentences};
    let Ok(definition) = Definition::from_json(content) else {
        return content.to_owned();
    };
    let mut words = String::new();
    for line in sentences(&definition, actions, zone) {
        words.push_str(&line.to_string());
        words.push('\n');
    }
    words.push_str("\nThis is a workflow. Open Workflows to run it or change it.");
    words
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
    use crate::{
        Timestamp,
        artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource},
        projects::{ProjectSource, RecordingSource},
    };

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

    #[test]
    fn a_phone_reads_a_saved_workflow_as_its_steps() {
        use crate::workflows::{
            Definition, DoStep, Step, StepId, WaitFor, WaitStep, WorkflowId, builtin_actions,
            connected_name, with_connected,
        };
        let saved = |content: String| {
            Artifact::from_draft(
                "w1".into(),
                ArtifactDraft {
                    title: "Morning pause".into(),
                    kind: ArtifactKind::Workflow,
                    language: "json".into(),
                    content,
                    source: ArtifactSource::default(),
                },
                Timestamp(1),
            )
        };
        let mut definition = Definition::draft(WorkflowId::from("w1"), "Morning pause");
        definition.steps.push(Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 300_000 },
        }));
        // A step that uses a connected app reads as that app's, and not as a name in code.
        let app = crate::mcp::McpService {
            id: "svc-1".into(),
            name: "Pages".into(),
            address: "https://pages.example/mcp".into(),
            tools: crate::mcp::parse_tool_list(&json!({"tools":[
                {"name":"find","title":"Find pages","description":"Finds pages"}
            ]})),
            ..crate::mcp::McpService::default()
        };
        definition.steps.push(Step::Do(DoStep {
            id: StepId::from("look"),
            action: connected_name(&app.id, "find"),
            connection: None,
            inputs: std::collections::BTreeMap::new(),
        }));
        let actions = with_connected(builtin_actions(), &[app]);
        let zone = LocalZone::utc();
        let content = crate::workflow_desk::saved_text(&definition).unwrap();
        let read = saved_text(&saved(content), 0, &actions, &zone).unwrap();
        let words = read["text"].as_str().unwrap();
        assert!(words.contains("1. "), "{words}");
        assert!(words.contains("use \"Find pages\" in Pages"), "{words}");
        assert!(!words.contains("svc-1"), "{words}");
        assert!(!words.contains('{'), "{words}");
        assert!(words.ends_with("change it."), "{words}");
        // One that Sovra cannot read is shown as it was saved.
        let read = saved_text(&saved("not a workflow".into()), 0, &actions, &zone).unwrap();
        assert_eq!(read["text"], "not a workflow");
    }

    #[test]
    fn library_response_fixtures_are_valid_and_page_list_matches_section_and_pagination() {
        for text in [
            include_str!("../fixtures/library-response.json"),
            include_str!("../fixtures/library-item-response.json"),
            include_str!("../fixtures/library-link-response.json"),
            include_str!("../fixtures/project-chats-response.json"),
        ] {
            assert!(serde_json::from_str::<Value>(text).unwrap().is_object());
        }
        let mut book = ProjectBook::default();
        let mut p = book.create("p", "Studio", Timestamp(1)).unwrap();
        p.sources.push(ProjectSource {
            path: "notes/plan.txt".into(),
            kind: SourceKind::Note,
            on: true,
            shared: false,
        });
        book.put(p.clone());
        let artifacts: Vec<Artifact> = (0..41)
            .map(|i| {
                Artifact::from_draft(
                    format!("art-{i:02}"),
                    ArtifactDraft {
                        title: format!("Doc {i}"),
                        kind: ArtifactKind::Document,
                        language: String::new(),
                        content: "secret-body-word".into(),
                        source: ArtifactSource::default(),
                    },
                    Timestamp(10 + i),
                )
            })
            .collect();
        let recordings = vec![SavedRecording {
            project_id: "p".into(),
            name: "sample.mkv".into(),
            source: RecordingSource::Screen,
            recorded_at: Timestamp(100),
            bytes: 1200,
        }];
        let zone = LocalZone::utc();
        let first = Page {
            project: None,
            filter: None,
            query: "",
            offset: 0,
        }
        .list(&book, artifacts.iter(), &recordings, &zone);
        assert_eq!(first["items"].as_array().unwrap().len(), 40);
        assert_eq!(first["next_offset"], 40);
        let second = Page {
            project: None,
            filter: None,
            query: "",
            offset: 40,
        }
        .list(&book, artifacts.iter(), &recordings, &zone);
        assert_eq!(second["items"].as_array().unwrap().len(), 3);
        assert!(second["next_offset"].is_null());

        let by_section = Page {
            project: None,
            filter: None,
            query: "Recordings",
            offset: 0,
        }
        .list(&book, artifacts.iter(), &recordings, &zone);
        assert_eq!(by_section["items"].as_array().unwrap().len(), 1);
        assert_eq!(by_section["items"][0]["kind"], "recording");

        // Body text is intentionally excluded from phone list metadata search.
        let body_search = Page {
            project: None,
            filter: None,
            query: "secret-body-word",
            offset: 0,
        }
        .list(&book, artifacts.iter(), &recordings, &zone);
        assert_eq!(body_search["items"].as_array().unwrap().len(), 0);
    }
}
