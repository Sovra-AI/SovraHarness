//! The owner's project collection is a live projection. A disabled or removed
//! item must not leave a second searchable copy in personal memory or training.
use super::{Branch, DetailLevel, Layer, MapPage};
use crate::{
    Timestamp,
    knowledge_analysis::{Citation, Excerpt, contains_identifier, is_identifier},
    projects::{Project, ProjectBook, SourceKind},
};
use std::path::Path;

const PAGE: usize = 64;

struct Entry<'a> {
    id: EntryId<'a>,
    kind: &'static str,
    title: &'a str,
    text: &'a str,
    updated: Timestamp,
    is_meeting: bool,
}

enum EntryId<'a> {
    Meeting(&'a str),
    Card(u64),
}

// Both the drawing and local search use exactly the same record keys and
// visibility. A renamed card keeps its original meeting connection.
fn entries(project: &Project) -> impl Iterator<Item = Entry<'_>> {
    let meetings = project.meetings.iter().map(move |meeting| Entry {
        id: EntryId::Meeting(&meeting.id),
        kind: "Meeting",
        title: &meeting.title,
        text: &meeting.notes,
        updated: meeting.updated_at,
        is_meeting: true,
    });
    let cards = project
        .all_cards()
        .filter(|(_, c)| !c.archived)
        .map(move |(_, card)| Entry {
            id: EntryId::Card(card.id),
            kind: card.column.label(),
            title: &card.title,
            text: &card.details,
            updated: project.updated_at,
            is_meeting: false,
        });
    meetings.chain(cards)
}

impl Entry<'_> {
    fn key(&self, project_id: &str) -> String {
        match self.id {
            EntryId::Meeting(id) if self.is_meeting => format!("project:{project_id}:meeting:{id}"),
            EntryId::Card(id) => format!("project:{project_id}:card:{id}"),
            EntryId::Meeting(id) => format!("project:{project_id}:meeting:{id}"),
        }
    }
}

impl ProjectBook {
    /// Owner search reads the project book locally. No new training or recall
    /// records are written. Notes and file contents use the existing file index.
    pub fn project_excerpts(&self, query: &str) -> Vec<Excerpt> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return vec![];
        }
        let lower = trimmed.to_lowercase();
        let identifier = is_identifier(&lower);
        let needle = crate::text_search::Needle::new(trimmed);
        let matches = |text: &str| {
            if identifier {
                contains_identifier(text, &lower)
            } else {
                needle.found_in(text)
            }
        };
        self.active()
            .into_iter()
            .flat_map(|project| {
                let summary_hit = matches(&project.name) || matches(&project.about);
                let summary = summary_hit.then(|| Excerpt {
                    mask: None,
                    citation: Citation::Project {
                        id: project.id.clone(),
                        node: format!("project:{}", project.id),
                        updated: project.updated_at,
                    },
                    title: project.name.clone(),
                    provenance: format!("{} · Project", project.name),
                    wording: if project.about.is_empty() {
                        &project.name
                    } else {
                        &project.about
                    }
                    .to_owned(),
                    first_line: 1,
                });
                let items = entries(project)
                    .filter(|e| matches(e.title) || matches(e.text))
                    .map(move |e| Excerpt {
                        mask: None,
                        citation: Citation::Project {
                            id: project.id.clone(),
                            node: e.key(&project.id),
                            updated: e.updated,
                        },
                        title: e.title.to_owned(),
                        provenance: format!("{} · {}", project.name, e.kind),
                        wording: if e.text.is_empty() { e.title } else { e.text }.to_owned(),
                        first_line: 1,
                    });
                summary.into_iter().chain(items)
            })
            .take(6)
            .collect()
    }

    /// A private project folder can remain indexed when its project is deleted
    /// or its source is off. Preserve independent ordinary folder grants.
    pub fn file_projects(&self, root: &Path, relative: &str) -> Option<Vec<&str>> {
        let path = crate::projects::inside(root, relative);
        let names: Vec<_> = self
            .all()
            .iter()
            .filter(|project| project.is_active())
            .filter(|project| {
                project
                    .sources
                    .iter()
                    .filter(|source| path.starts_with(&source.path))
                    .max_by_key(|source| source.path.components().count())
                    .is_some_and(|source| source.on && source.index_path(project) == Some(root))
            })
            .map(|p| p.name.as_str())
            .collect();
        if !names.is_empty() {
            return Some(names);
        }
        let blocked = self.all().iter().any(|p| {
            p.home
                .as_deref()
                .is_some_and(|h| h == root || path.starts_with(h))
                || p.sources.iter().any(|s| {
                    s.kind == SourceKind::Folder
                        && !s.shared
                        && (s.path == root || path.starts_with(&s.path))
                })
        });
        (!blocked).then_some(names)
    }
}

impl MapPage {
    /// Draw every project with a bounded first page shared across the collection.
    pub fn projects(&mut self, book: &ProjectBook) {
        let mut remaining = PAGE;
        for project in book.active() {
            let id = self.node(
                Layer::Projects,
                format!("project:{}", project.id),
                &project.name,
                format!(
                    "{}\n{}",
                    project.whats_in(project.chats.len()),
                    project.about
                ),
            );
            self.member(Layer::Projects, &id);
            self.project_ids.insert(id, project.id.clone());
            remaining -= self.project_rows(project, 0, remaining);
        }
        self.project_artifacts(book);
    }

    /// Link only actual items on this page. Deleted items and unloaded pages
    /// must never create placeholder nodes, and a document can have many links.
    pub fn project_artifacts(&mut self, book: &ProjectBook) {
        for project in book
            .all()
            .iter()
            .filter(|p| p.is_active() && !p.artifact_ids.is_empty())
        {
            let hub = format!("project:{}", project.id);
            for id in &project.artifact_ids {
                let key = format!("artifact:{id}");
                if self
                    .nodes
                    .get(&key)
                    .is_some_and(|node| node.layer == Layer::Artifacts)
                {
                    self.link(&hub, &key, "linked work", true);
                }
            }
        }
    }

    pub fn project_records(
        &mut self,
        book: &ProjectBook,
        id: &str,
        revision: u64,
        after: usize,
    ) -> Result<(), &'static str> {
        let project = book
            .get(id)
            .filter(|p| p.is_active() && p.revision == revision)
            .ok_or("The project changed. Reopen the map to see the latest version.")?;
        self.project_rows(project, after, PAGE);
        Ok(())
    }

    fn project_rows(&mut self, project: &Project, after: usize, limit: usize) -> usize {
        let hub = format!("project:{}", project.id);
        let entries = entries(project).map(|entry| {
            let key = entry.key(&project.id);
            let label = entry.title.to_owned();
            (key, entry.kind, label, entry.text, DetailLevel::Full)
        });
        let sources = project
            .sources
            .iter()
            .enumerate()
            .filter(|(_, s)| s.on)
            .map(|(i, s)| {
                let kind = match s.kind {
                    SourceKind::File => "File",
                    SourceKind::Folder => "Folder",
                    SourceKind::Note => "Note",
                };
                (
                    format!("{hub}:source:{i}"),
                    kind,
                    s.label(),
                    "",
                    DetailLevel::Record,
                )
            });
        let chats = project.chats.iter().enumerate().map(|(i, session)| {
            (
                format!("chat:{session}"),
                "Chat",
                format!("Conversation {}", i + 1),
                "",
                DetailLevel::Reference,
            )
        });
        let mut rows = entries.chain(sources).chain(chats).skip(after).peekable();
        let mut count = 0;
        for (key, kind, title, text, level) in rows.by_ref().take(limit) {
            // A fact may already have supplied the conversation name.
            let title = self
                .nodes
                .get(&key)
                .filter(|node| node.detail_level >= DetailLevel::Record)
                .map_or(title, |node| node.label.clone());
            let key = self.describe(
                Layer::Projects,
                key,
                title,
                format!("{} · {kind}\n{text}", project.name),
                level,
            );
            self.link(&hub, &key, kind, true);
            self.project_ids.insert(key, project.id.clone());
            count += 1;
        }
        // Only link meetings to cards when both nodes exist on this page so
        // paginated boundaries never emit dangling edges.
        for meeting in &project.meetings {
            let from = format!("{hub}:meeting:{}", meeting.id);
            if !self.nodes.contains_key(&from) {
                continue;
            }
            for action in &meeting.actions {
                let to = format!("{hub}:card:{}", action.card_id);
                if project
                    .find_card(action.card_id)
                    .is_some_and(|(_, c)| !c.archived)
                    && self.nodes.contains_key(&to)
                {
                    self.link(&from, &to, "created task", false);
                }
            }
        }
        self.branch(
            &hub,
            rows.peek().map(|_| Branch::ProjectRecords {
                id: project.id.clone(),
                revision: project.revision,
                after: after + count,
            }),
        );
        count
    }

    /// Join by the exact indexed root, never by a folder's display name.
    /// Only links source nodes already present on this page.
    pub fn project_root(&mut self, book: &ProjectBook, root: &Path, index_id: &str) {
        let root_key = format!("root:{index_id}");
        for project in book.all().iter().filter(|p| p.is_active()) {
            // The name of this folder is an ID that Sovra made.
            if project.home.as_deref() == Some(root)
                && let Some(folder) = self.nodes.get_mut(&root_key)
            {
                folder.label = format!("Files in {}", project.name);
            }
            for (i, source) in project.sources.iter().enumerate() {
                if source.on && source.index_path(project) == Some(root) {
                    let source_key = format!("project:{}:source:{i}", project.id);
                    if self.nodes.contains_key(&source_key) {
                        self.link(&source_key, &root_key, "indexed in", false);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{MeetingDraft, ProjectSource};

    fn book() -> ProjectBook {
        let mut book = ProjectBook::default();
        book.create("kitchen", "Kitchen", Timestamp(1)).unwrap();
        let mut project = book
            .save_meeting(
                "kitchen",
                MeetingDraft {
                    id: "visit".into(),
                    revision: 0,
                    title: "Site visit".into(),
                    notes: "The quote is XK-123.\nAction: Order tiles".into(),
                    add_actions: true,
                    board_id: None,
                },
                Timestamp(2),
            )
            .unwrap();
        project.chats.push("quotes".into());
        project.home = Some("copies".into());
        for (name, on) in [("Budget", true), ("Secret", false)] {
            project.sources.push(ProjectSource {
                path: Path::new("copies").join(format!("{name}.txt")),
                kind: SourceKind::Note,
                on,
                shared: false,
            });
        }
        ProjectBook::new(vec![project])
    }

    #[test]
    fn links_use_the_same_saved_item_and_skip_deleted_or_unloaded_items() {
        let mut book = book();
        for key in ["art-1", "art-2"] {
            book.set_artifact_link("kitchen", key, true, Timestamp(3), |_| true)
                .unwrap();
        }
        let mut page = MapPage::default();
        page.node(
            Layer::Artifacts,
            "artifact:art-1".into(),
            "Plan",
            "Latest edit",
        );
        page.projects(&book);
        assert!(
            page.links
                .iter()
                .any(|link| link.from == "project:kitchen" && link.to == "artifact:art-1")
        );
        assert!(!page.links.iter().any(|link| link.to == "artifact:art-2"));
        book.delete("kitchen", Timestamp(4)).unwrap();
        let mut later = MapPage::default();
        later.node(Layer::Artifacts, "artifact:art-2".into(), "Note", "");
        later.project_artifacts(&book);
        assert_eq!(later.links.len(), 0);
    }

    #[test]
    fn active_projects_join_existing_conversations_files_and_meeting_actions() {
        let book = book();
        let mut page = MapPage::default();
        page.projects(&book);
        page.project_root(&book, Path::new("copies"), "index");
        assert!(page.nodes.values().all(|n| !n.label.contains("Secret")));
        let edge = |from: &str, to: &str| page.links.iter().any(|l| l.from == from && l.to == to);
        assert!(edge("project:kitchen", "chat:quotes"));
        assert!(edge(
            "project:kitchen:meeting:visit",
            "project:kitchen:card:1"
        ));
        assert!(edge("project:kitchen:source:0", "root:index"));
        assert_eq!(
            book.file_projects(Path::new("copies"), "Budget.txt"),
            Some(vec!["Kitchen"])
        );
        assert_eq!(book.file_projects(Path::new("copies"), "Secret.txt"), None);
        assert_eq!(book.file_projects(Path::new("copies"), "Removed.txt"), None);
        assert_eq!(
            book.file_projects(Path::new("ordinary"), "Shared.txt"),
            Some(vec![])
        );
    }

    #[test]
    fn owner_search_cites_the_project_without_widening_chat_access() {
        let mut book = book();
        let hits = book.project_excerpts("xk-123");
        assert_eq!(hits.len(), 1);
        assert!(
            matches!(&hits[0].citation, Citation::Project { id, node, .. } if id == "kitchen" && node == "project:kitchen:meeting:visit")
        );
        assert_eq!(book.project_excerpts("xk-12").len(), 0);
        assert_eq!(book.project_excerpts("tiles").len(), 2);
        assert!(!book.may_recall(None, "quotes"));
        assert!(book.may_recall(Some("quotes"), "quotes"));
        book.delete("kitchen", Timestamp(3)).unwrap();
        assert_eq!(book.project_excerpts("tiles").len(), 0);
        assert_eq!(book.file_projects(Path::new("copies"), "Budget.txt"), None);
        let mut page = MapPage::default();
        page.projects(&book);
        assert!(!page.nodes.contains_key("project:kitchen"));
    }

    #[test]
    fn source_switches_drop_links_without_touching_ordinary_grants() {
        let mut book = book();
        book.set_source_on(
            "kitchen",
            Path::new("copies/Budget.txt"),
            false,
            Timestamp(3),
        )
        .unwrap();
        let mut page = MapPage::default();
        page.projects(&book);
        page.project_root(&book, Path::new("copies"), "index");
        assert!(!page.links.iter().any(|l| l.to == "root:index"));
        assert_eq!(book.file_projects(Path::new("copies"), "Budget.txt"), None);
        assert_eq!(
            book.file_projects(Path::new("public"), "Budget.txt"),
            Some(vec![])
        );
    }

    #[test]
    fn pages_have_a_fixed_budget_and_reject_stale_continuations() {
        let mut project = book().all()[0].clone();
        project.chats = (0..100).map(|i| format!("session-{i}")).collect();
        let mut book = ProjectBook::new(vec![project]);
        let mut page = MapPage::default();
        page.projects(&book);
        let Some(Branch::ProjectRecords {
            id,
            revision,
            after,
        }) = &page.branches["project:kitchen"]
        else {
            panic!("expected a continuation");
        };
        assert!(!page.nodes.contains_key("chat:session-99"));
        let mut next = MapPage::default();
        next.project_records(&book, id, *revision, *after).unwrap();
        assert!(next.nodes.contains_key("chat:session-99"));
        assert_eq!(next.branches["project:kitchen"], None);
        book.delete(id, Timestamp(3)).unwrap();
        assert!(next.project_records(&book, id, *revision, *after).is_err());
    }

    #[test]
    fn project_rows_keep_real_chat_titles_and_avoid_dangling_edges() {
        let mut project = book().all()[0].clone();
        project.chats = (0..70).map(|i| format!("session-{i}")).collect();
        let mut book = ProjectBook::new(vec![project]);
        // First project meeting has a card whose ID isn't on page 2.
        let mut overview = MapPage::default();
        overview.node(Layer::Personal, "chat:session-69".into(), "Real Title", "");
        overview.projects(&book);
        let Some(Branch::ProjectRecords {
            id,
            revision,
            after,
        }) = &overview.branches["project:kitchen"]
        else {
            panic!("expected continuation");
        };
        let mut next = MapPage::default();
        next.project_records(&book, id, *revision, *after).unwrap();
        overview.merge(next);
        assert_eq!(overview.nodes["chat:session-69"].label, "Real Title");
        for link in &overview.links {
            if link.label == "created task" {
                assert!(overview.nodes.contains_key(&link.from));
                assert!(overview.nodes.contains_key(&link.to));
            }
        }
        // project_root must not link unloaded sources.
        let mut bare = MapPage::default();
        bare.node(Layer::Files, "root:idx".into(), "copies", "");
        bare.project_root(&book, Path::new("copies"), "idx");
        assert!(bare.links.is_empty());
        assert_eq!(bare.nodes["root:idx"].label, "Files in Kitchen");
        book.delete("kitchen", Timestamp(5)).unwrap();
        assert!(
            book.file_projects(Path::new("copies"), "Budget.txt")
                .is_none()
        );
    }
}
