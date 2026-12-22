//! Which project the Code page shows, and which projects the person took off the
//! list, so Code opens on the same project after a restart. One private JSON file
//! beside the saved sessions. The rules are `sovra_core::code::projects`; this only
//! reads and writes them.

use std::path::{Path, PathBuf};

use sovra_core::code::projects::ProjectChoice;

use crate::private_storage::{io_error, private_directory, write_private_now};

const FILE: &str = "projects.json";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The saved choice, loaded once and rewritten whenever it changes.
#[derive(Debug)]
pub(super) struct SavedProjects {
    directory: Option<PathBuf>,
    pub(super) choice: ProjectChoice,
}

impl SavedProjects {
    /// Keep navigation usable when the file cannot be read. Never overwrite a
    /// choice that could not be recovered.
    pub(super) fn temporary() -> Self {
        Self {
            directory: None,
            choice: ProjectChoice::default(),
        }
    }

    /// Reads the file, or starts with no choice when there is none. A broken file
    /// is reported and kept: the choice is a convenience, never worth losing the
    /// file over, and the next good save replaces it.
    pub(super) fn load(directory: &Path) -> Result<Self, String> {
        private_directory(directory)?;
        let path = directory.join(FILE);
        let choice = match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.len() > MAX_FILE_BYTES => {
                return Err("The saved projects file is too large to read.".into());
            }
            Ok(_) => {
                let bytes = std::fs::read(&path).map_err(|error| io_error(&error))?;
                let choice: ProjectChoice = serde_json::from_slice(&bytes)
                    .map_err(|_| "The saved projects file could not be read.".to_owned())?;
                if !choice.is_valid() {
                    return Err("The saved projects file holds a folder Sovra can't use.".into());
                }
                choice
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => ProjectChoice::default(),
            Err(error) => return Err(io_error(&error)),
        };
        Ok(Self {
            directory: Some(directory.to_owned()),
            choice,
        })
    }

    /// Changes the choice with `change` and saves it when anything changed.
    /// Returns whether it changed.
    pub(super) fn update(
        &mut self,
        change: impl FnOnce(&mut ProjectChoice) -> bool,
    ) -> Result<bool, String> {
        let mut next = self.choice.clone();
        if !change(&mut next) {
            return Ok(false);
        }
        if let Some(directory) = &self.directory {
            let bytes = serde_json::to_vec_pretty(&next)
                .map_err(|_| "Could not encode the saved projects.".to_owned())?;
            write_private_now(directory, FILE, &bytes)?;
        }
        self.choice = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_switching_still_works_without_persistent_storage() {
        let mut projects = SavedProjects::temporary();
        assert!(
            projects
                .update(|choice| choice.choose("/work/shop"))
                .unwrap()
        );
        assert_eq!(projects.choice.chosen.as_deref(), Some("/work/shop"));
        assert!(projects.update(ProjectChoice::show_everything).unwrap());
        assert!(projects.choice.everything);
    }

    #[test]
    fn the_choice_survives_a_restart_and_a_broken_file_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let temp = root.path().join("code");
        let temp = temp.as_path();
        let mut saved = SavedProjects::load(temp).unwrap();
        assert_eq!(saved.choice, ProjectChoice::default());
        assert!(
            saved
                .update(|choice| choice.choose("/home/sam/garden"))
                .unwrap()
        );
        assert!(
            !saved
                .update(|choice| choice.choose("/home/sam/garden"))
                .unwrap()
        );
        assert!(saved.update(|choice| choice.hide("/home/sam/old")).unwrap());
        let again = SavedProjects::load(temp).unwrap();
        assert_eq!(again.choice.chosen.as_deref(), Some("/home/sam/garden"));
        assert_eq!(again.choice.hidden, vec!["/home/sam/old".to_owned()]);

        std::fs::write(temp.join(FILE), b"{not json").unwrap();
        assert!(SavedProjects::load(temp).is_err());
        assert_eq!(
            std::fs::read(temp.join(FILE)).unwrap(),
            b"{not json",
            "a broken file is never replaced on reading"
        );
    }
}
