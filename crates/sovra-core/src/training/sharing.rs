//! Which group a run is with, and whose words a run or a model can hold.
//!
//! A group is only ever the one the person chose by name. Nothing here falls back to
//! the group on screen: a saved run that does not say which group it was with goes on
//! with nobody.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    chat_group::{FromGroup, SeenBy, may_read},
    group::GroupId,
    projects::ProjectBook,
};

/// The group a run is with: its computers may help, and it gets the finished model.
/// Kept beside the saved run, so that a run stays with its group.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunGroup {
    /// This computer trains alone.
    #[default]
    Alone,
    /// The group the person chose, as it was called then.
    With { id: GroupId, name: String },
    /// This computer has left the group the run was with. That is final: joining it again
    /// does not send more of this text.
    Left { name: String },
    /// An earlier Sovra saved that the run was with a group, and not which one.
    Unknown,
}

impl RunGroup {
    /// The group of a saved run. `noted` is what stands beside it, and `with_group` what
    /// its plan says.
    pub fn of_saved(noted: Option<Self>, with_group: bool) -> Self {
        noted.unwrap_or(if with_group {
            Self::Unknown
        } else {
            Self::Alone
        })
    }

    pub fn id(&self) -> Option<GroupId> {
        match self {
            Self::With { id, .. } => Some(*id),
            Self::Alone | Self::Left { .. } | Self::Unknown => None,
        }
    }
}

/// Whose words a text, a run or a model can hold, besides the person's own: one mark for
/// each group, as saved work carries it. It never leaves this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WordsOf(Vec<FromGroup>);

impl WordsOf {
    /// What the files in `folder` can hold. A project keeps what its group shared, and
    /// the notes of its chats, in a folder of its own, also once it is deleted.
    pub fn in_folder(folder: &Path, projects: &ProjectBook) -> Self {
        let mut words = Self::default();
        for project in projects.all() {
            let copied = (project.joined.as_ref()).and_then(|joined| joined.note.parent());
            let keeps_notes_there = (project.home.as_deref().into_iter())
                .chain(copied)
                .any(|home| home.starts_with(folder) || folder.starts_with(home));
            if keeps_notes_there && let Some(mark) = FromGroup::of_project(project) {
                words.add(mark);
            }
        }
        words
    }

    /// What this holds can also hold words with the mark `mark`.
    pub fn add(&mut self, mark: FromGroup) {
        for held in &mut self.0 {
            if let Some(both) = held.and(mark) {
                *held = both;
                return;
            }
        }
        self.0.push(mark);
    }

    pub fn add_all(&mut self, other: &Self) {
        for mark in &other.0 {
            self.add(*mark);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether everyone in `group` has already seen all of it that is not the person's
    /// own. Only then may a text or a model go to that group.
    pub fn may_go_to(&self, group: GroupId) -> bool {
        self.0.iter().all(|mark| may_go_to(group, Some(*mark)))
    }
}

/// Whether everyone in `group` has already seen what has the mark `mark`. What has none
/// holds only the person's own words.
pub fn may_go_to(group: GroupId, mark: Option<FromGroup>) -> bool {
    let everyone = FromGroup {
        group,
        seen_by: SeenBy::Everyone,
    };
    may_read(Some(everyone), mark)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{PersonId, Space};

    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);

    fn mark(group: GroupId, seen_by: SeenBy) -> FromGroup {
        FromGroup { group, seen_by }
    }

    #[test]
    fn a_saved_run_is_never_given_a_guessed_group() {
        assert_eq!(RunGroup::of_saved(None, true), RunGroup::Unknown);
        assert_eq!(RunGroup::of_saved(None, false), RunGroup::Alone);
        let family = RunGroup::With {
            id: FAMILY,
            name: "Family".into(),
        };
        assert_eq!(
            RunGroup::of_saved(Some(family.clone()), true).id(),
            Some(FAMILY)
        );
        // The person stopped sharing it: the plan still says how it was started.
        assert_eq!(
            RunGroup::of_saved(Some(RunGroup::Alone), true),
            RunGroup::Alone
        );
        let left = RunGroup::Left {
            name: "Family".into(),
        };
        for alone in [RunGroup::Alone, RunGroup::Unknown, left] {
            assert_eq!(alone.id(), None);
            let saved = serde_json::to_string(&alone).unwrap();
            assert_eq!(serde_json::from_str::<RunGroup>(&saved).unwrap(), alone);
        }
        let saved = serde_json::to_string(&family).unwrap();
        assert_eq!(serde_json::from_str::<RunGroup>(&saved).unwrap(), family);
    }

    #[test]
    fn words_go_only_to_a_group_that_has_seen_them_all() {
        let mut words = WordsOf::default();
        assert!(words.is_empty() && words.may_go_to(FAMILY) && words.may_go_to(WORK));
        words.add(mark(FAMILY, SeenBy::Everyone));
        assert!(words.may_go_to(FAMILY) && !words.may_go_to(WORK));
        // Something of it was for only some of the family.
        let pair = Space::pair(PersonId([1; 32]), PersonId([2; 32]));
        let mut fewer = words.clone();
        fewer.add(mark(FAMILY, SeenBy::only(pair)));
        assert!(!fewer.may_go_to(FAMILY) && !fewer.may_go_to(WORK));
        // Words of both may go to neither.
        words.add(mark(WORK, SeenBy::Everyone));
        assert!(!words.may_go_to(FAMILY) && !words.may_go_to(WORK));
        let mut all = WordsOf::default();
        all.add_all(&words);
        all.add_all(&fewer);
        assert_eq!(all.0.len(), 2, "one mark for each group");
        let saved = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<WordsOf>(&saved).unwrap(), all);
    }

    #[test]
    fn a_projects_own_folder_holds_the_words_of_its_group() {
        let mut projects = ProjectBook::default();
        for id in ["garden", "diary"] {
            projects.create(id, id, crate::Timestamp(1)).expect(id);
        }
        let mut projects = projects.all().to_vec();
        for project in &mut projects {
            project.home = Some(Path::new("/sovra/projects").join(&project.id));
        }
        let shared = crate::projects::SharedPlace::new(FAMILY, Space::Group, "garden");
        projects[0].shared_places.push(shared);
        let book = ProjectBook::new(projects);
        let held = |folder: &str| WordsOf::in_folder(Path::new(folder), &book);
        for folder in [
            "/sovra/projects/garden",
            "/sovra/projects/garden/old",
            // A folder above it holds them too.
            "/sovra",
        ] {
            let words = held(folder);
            assert!(words.may_go_to(FAMILY), "{folder}");
            assert!(!words.may_go_to(WORK), "{folder}");
        }
        for folder in ["/sovra/projects/diary", "/home/me/recipes"] {
            assert!(held(folder).is_empty(), "{folder}");
        }
    }
}
