//! Only the current versions of linked items or work from this project’s chats. Never send a
//! library dump, the original conversation, previous versions or local paths.
use super::{ArtifactRuntime, COULD_NOT_OPEN};
use crate::chat_group::TurnMark;
use serde_json::{Value, json};
use sovra_core::{
    Timestamp,
    projects::{Project, ProjectBook, ProjectError},
};
use std::collections::HashSet;

impl ArtifactRuntime {
    /// Validate and apply a link change against an already-loaded library snapshot.
    pub(crate) fn set_project_link_in(
        library: &std::collections::BTreeMap<String, sovra_core::artifacts::Artifact>,
        book: &mut ProjectBook,
        project: &str,
        id: &str,
        linked: bool,
        expected: Option<i64>,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        if !linked {
            if let (Some(stamp), Some(item)) = (expected, library.get(id))
                && stamp != item.updated_at.0
            {
                return Err(ProjectError(crate::projects::phone::STALE.into()));
            }
            // Unlinking must work even after deletion so a missing item cannot
            // trap a project at its link limit.
            return book
                .set_artifact_link(project, id, false, now, |key| library.contains_key(key));
        }
        let item = library.get(id).ok_or_else(|| {
            ProjectError(if expected.is_some() {
                crate::projects::phone::STALE.into()
            } else {
                "This item is no longer in Artifacts. Choose another one.".into()
            })
        })?;
        if expected.is_some_and(|stamp| stamp != item.updated_at.0) {
            return Err(ProjectError(crate::projects::phone::STALE.into()));
        }
        if book.get(project).is_some_and(|p| {
            p.chats.contains(&item.source.session_id) && !p.artifact_ids.contains(&item.id)
        }) {
            return Err(ProjectError(
                "This item already belongs to the project through its chat.".into(),
            ));
        }
        book.set_artifact_link(project, id, true, now, |key| library.contains_key(key))
    }

    #[cfg(test)]
    pub(crate) fn set_project_link(
        &self,
        book: &mut ProjectBook,
        project: &str,
        id: &str,
        linked: bool,
        expected: Option<i64>,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        let library = self.inner.library.try_lock().map_err(|_| {
            ProjectError("Artifacts is updating. Try linking this item again in a moment.".into())
        })?;
        let library = library
            .as_ref()
            .ok_or_else(|| ProjectError(COULD_NOT_OPEN.into()))?;
        Self::set_project_link_in(library, book, project, id, linked, expected, now)
    }

    /// The saved work of `project` that `turn` may read, and what to tell the AI about
    /// the rest.
    pub(crate) async fn project_items(
        &self,
        project: &Project,
        turn: &TurnMark,
        offset: usize,
        limit: usize,
        excerpt: usize,
    ) -> Result<(Vec<Value>, Option<String>), String> {
        if !project.is_active() {
            return Ok((Vec::new(), None));
        }
        let chats: HashSet<_> = project.chats.iter().map(String::as_str).collect();
        let linked: HashSet<_> = project.artifact_ids.iter().map(String::as_str).collect();
        let library = self.library().await;
        let library = library.as_ref().ok_or(COULD_NOT_OPEN)?;
        let mut items: Vec<_> = library
            .values()
            .filter(|a| {
                chats.contains(a.source.session_id.as_str()) || linked.contains(a.id.as_str())
            })
            .collect();
        let left_out = turn.left_out(items.iter().map(|a| a.source.from_group()));
        items.retain(|a| turn.allows(a.source.from_group()));
        items.sort_unstable_by_key(|a| (std::cmp::Reverse(a.updated_at), &a.id));
        let items = items
            .into_iter()
            .skip(offset)
            .take(limit)
            .filter(|a| turn.may_read(a.source.from_group()))
            .map(|a| {
                let mut entry = json!({"id":a.id,"title":a.title,"kind":a.kind});
                if excerpt > 0 {
                    let end = a.content.floor_char_boundary(excerpt.min(a.content.len()));
                    entry["excerpt"] = json!(&a.content[..end]);
                    entry["more"] = json!(end < a.content.len());
                }
                entry
            })
            .collect();
        Ok((items, left_out))
    }
    pub(crate) async fn project_text(
        &self,
        project: &Project,
        turn: &TurnMark,
        id: &str,
        offset: usize,
    ) -> Result<Value, String> {
        let library = self.library().await;
        let item = library
            .as_ref()
            .ok_or(COULD_NOT_OPEN)?
            .get(id)
            .filter(|a| project.includes_artifact(a))
            .ok_or("Choose saved work in this project.")?;
        if !turn.may_read(item.source.from_group()) {
            return Err(turn
                .left_out([item.source.from_group()])
                .unwrap_or_default());
        }
        let text = &item.content;
        if !text.is_char_boundary(offset) {
            return Err("Use the next offset from the previous page.".into());
        }
        let end = text.floor_char_boundary(text.len().min(offset.saturating_add(8192)));
        Ok(
            json!({"title":item.title,"text":&text[offset..end],"next_offset":(end<text.len()).then_some(end)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtifactRuntime, TurnMark};
    use sovra_core::{
        Timestamp,
        artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource},
        projects::ProjectBook,
    };

    #[tokio::test]
    async fn item_reads_honor_unlink_deletion_and_overlapping_chat_membership() {
        let dir = tempfile::tempdir().unwrap();
        let (sender, _events) = async_channel::unbounded();
        let library = ArtifactRuntime::new(None, sender, dir.path().into(), None);
        let item = library
            .save(ArtifactDraft {
                title: "Plan".into(),
                kind: ArtifactKind::Document,
                language: String::new(),
                content: "Review on Tuesday".into(),
                source: ArtifactSource {
                    session_id: "original".into(),
                    ..ArtifactSource::default()
                },
            })
            .await
            .unwrap();
        let mut book = ProjectBook::default();
        let initial = book.create("p", "Review", Timestamp(1)).unwrap();
        assert!(
            library
                .project_text(&initial, &TurnMark::default(), &item.id, 0)
                .await
                .is_err()
        );
        let linked = library
            .set_project_link(&mut book, "p", &item.id, true, None, Timestamp(2))
            .unwrap();
        let page = library
            .project_text(&linked, &TurnMark::default(), &item.id, 0)
            .await
            .unwrap();
        assert_eq!(page["text"], item.content);
        let removed = library
            .set_project_link(&mut book, "p", &item.id, false, None, Timestamp(3))
            .unwrap();
        assert!(
            library
                .project_text(&removed, &TurnMark::default(), &item.id, 0)
                .await
                .is_err()
        );

        library
            .set_project_link(&mut book, "p", &item.id, true, None, Timestamp(4))
            .unwrap();
        book.add_chat("p", "original", Timestamp(5)).unwrap();
        let both = book.get("p").unwrap();
        let (rows, _) = library
            .project_items(both, &TurnMark::default(), 0, 10, 0)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], item.id);
        library
            .set_project_link(&mut book, "p", &item.id, false, None, Timestamp(6))
            .unwrap();
        assert!(
            library
                .set_project_link(&mut book, "p", &item.id, true, None, Timestamp(7))
                .is_err()
        );
        let both = book.get("p").unwrap();
        library.delete(&item.id).await;
        assert!(
            library
                .project_text(both, &TurnMark::default(), &item.id, 0)
                .await
                .is_err()
        );
        let (rows, _) = library
            .project_items(both, &TurnMark::default(), 0, 10, 0)
            .await
            .unwrap();
        assert_eq!(rows.len(), 0);
    }
}
