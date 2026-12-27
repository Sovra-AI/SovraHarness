//! Project membership refers to the current saved item. It never copies the
//! text, moves the originating chat or grants access to other items in it.
use super::{Project, ProjectBook, ProjectError, Timestamp, refuse};
use crate::artifacts::Artifact;

const MAX_LINKS: usize = 200;

impl Project {
    /// Both ways an item can be here, even if a linked item's chat moves here later.
    pub fn includes_artifact(&self, artifact: &Artifact) -> bool {
        self.is_active()
            && (self.artifact_ids.contains(&artifact.id)
                || self.chats.contains(&artifact.source.session_id))
    }
}

impl ProjectBook {
    /// Linking a single item grants reading its current version. Website builds,
    /// memory recall, group sharing and reading its original chat stay separate.
    pub fn may_read_artifact(&self, reader: &str, artifact: &Artifact) -> bool {
        self.of_chat(reader).map_or_else(
            || self.of_chat(&artifact.source.session_id).is_none(),
            |project| project.includes_artifact(artifact),
        )
    }

    /// Idempotent changes preserve the revision. Unlink also works after deletion
    /// so a missing item cannot trap a project at its link limit.
    pub fn set_artifact_link(
        &mut self,
        id: &str,
        artifact_id: &str,
        linked: bool,
        now: Timestamp,
        exists: impl Fn(&str) -> bool,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            let links = &mut project.artifact_ids;
            if !linked {
                links.retain(|key| key != artifact_id);
            } else if !links.iter().any(|key| key == artifact_id) {
                if !super::valid_id(artifact_id) || !exists(artifact_id) {
                    return refuse("Choose an item from Artifacts.");
                }
                // Deleted items no longer appear in the picker. Reclaim their
                // slots only when needed, against the loaded library.
                if links.len() >= MAX_LINKS {
                    links.retain(|key| exists(key));
                }
                if links.len() >= MAX_LINKS {
                    return refuse(format!(
                        "This project has {MAX_LINKS} linked artifacts. Unlink one first."
                    ));
                }
                links.push(artifact_id.to_owned());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};

    fn document(id: &str) -> Artifact {
        Artifact::from_draft(
            id.to_owned(),
            ArtifactDraft {
                title: "Brief".into(),
                kind: ArtifactKind::Document,
                language: String::new(),
                content: "PRIVATE-WORDS".into(),
                source: ArtifactSource {
                    session_id: "original".into(),
                    ..ArtifactSource::default()
                },
            },
            Timestamp(1),
        )
    }

    #[test]
    fn a_link_survives_reopening_and_grants_one_item_only() {
        let mut book = ProjectBook::default();
        for (id, chat) in [("one", "original"), ("two", "review"), ("three", "other")] {
            book.create(id, id, Timestamp(1)).unwrap();
            book.add_chat(id, chat, Timestamp(1)).unwrap();
        }
        let original = document("art-1");
        assert!(book.may_read_artifact("original", &original));
        assert!(!book.may_read_artifact("review", &original));
        let linked = book
            .set_artifact_link("two", &original.id, true, Timestamp(2), |_| true)
            .unwrap();
        assert_eq!(
            book.set_artifact_link("two", &original.id, true, Timestamp(3), |_| true)
                .unwrap(),
            linked
        );
        let row = linked.row().unwrap();
        assert!(!row.record_json.contains("PRIVATE-WORDS"));
        book.put(Project::from_row(&row.record_json).unwrap());
        assert!(book.may_read_artifact("review", &original));
        assert!(!book.may_read_artifact("review", &document("art-2")));
        assert!(!book.may_read_artifact("other", &original));
        assert!(!book.may_read_artifact("ordinary", &original));
        assert!(!book.may_recall(Some("review"), "original"));
        assert!(!book.allows_artifact("review", "original"));
        book.set_artifact_link("three", &original.id, true, Timestamp(3), |_| true)
            .unwrap();
        book.delete("two", Timestamp(4)).unwrap();
        assert!(!book.may_read_artifact("review", &original));
        assert!(
            book.set_artifact_link("two", &original.id, false, Timestamp(5), |_| true)
                .is_err()
        );
        book.restore("two", Timestamp(6)).unwrap();
        assert!(book.may_read_artifact("review", &original));
        book.set_artifact_link("two", &original.id, false, Timestamp(7), |_| true)
            .unwrap();
        assert!(!book.may_read_artifact("review", &original));
        assert!(book.may_read_artifact("original", &original));
        assert!(book.may_read_artifact("other", &original));
    }

    #[test]
    fn old_projects_have_no_links_and_bad_links_do_not_change_revision() {
        let mut book = ProjectBook::default();
        let project = book.create("p", "Plans", Timestamp(1)).unwrap();
        let row = project.row().unwrap();
        assert!(!row.record_json.contains("artifact_ids"));
        assert_eq!(Project::from_row(&row.record_json).unwrap(), project);
        for key in ["", "bad\nkey", "/tmp/file"] {
            assert!(
                book.set_artifact_link("p", key, true, Timestamp(2), |_| true)
                    .is_err()
            );
        }
        assert_eq!(book.get("p"), Some(&project));
        let mut full = project;
        full.artifact_ids = (0..MAX_LINKS).map(|i| format!("art-{i}")).collect();
        book.put(full);
        assert!(
            book.set_artifact_link("p", "more", true, Timestamp(3), |_| true)
                .is_err()
        );
        let project = book
            .set_artifact_link("p", "more", true, Timestamp(5), |id| id != "art-1")
            .unwrap();
        assert_eq!(project.artifact_ids.len(), MAX_LINKS);
        assert!(!project.artifact_ids.iter().any(|id| id == "art-1"));
    }
}
