//! "Always allow this" answers, saved per project folder so they survive restarts.
//! One private JSON file under the Code data directory; approvals never override a
//! configured deny (see `sovra_core::code::decide`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sovra_core::code::{PermissionRule, RuleEffect, RuleTarget};

use crate::private_storage::{io_error, private_directory, write_private_now};

const FILE: &str = "approvals.json";
/// Per project; a runaway "always" loop must not grow the file without end.
const MAX_PER_PROJECT: usize = 500;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    projects: BTreeMap<String, Vec<PermissionRule>>,
}

/// The saved approvals of every project, loaded once and rewritten on each save.
#[derive(Debug)]
pub(super) struct Approvals {
    path: PathBuf,
    saved: Saved,
}

impl Approvals {
    /// Reads the file, or starts empty when there is none. An unreadable file is
    /// reported, not replaced: the next save would lose every approval in it.
    pub(super) fn load(directory: &Path) -> Result<Self, String> {
        private_directory(directory)?;
        let path = directory.join(FILE);
        let saved = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.len() > MAX_FILE_BYTES => {
                return Err("The saved approvals file is too large to read.".into());
            }
            Ok(_) => {
                let bytes = std::fs::read(&path).map_err(|error| io_error(&error))?;
                serde_json::from_slice(&bytes)
                    .map_err(|_| "The saved approvals file could not be read.".to_owned())?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(error) => return Err(io_error(&error)),
        };
        Ok(Self { path, saved })
    }

    /// The approvals saved for `project`, as allow rules.
    pub(super) fn for_project(&self, project: &str) -> Vec<PermissionRule> {
        self.saved
            .projects
            .get(project)
            .cloned()
            .unwrap_or_default()
    }

    /// Saves one approval for `project`. Returns the rule when it was new.
    pub(super) fn approve(
        &mut self,
        project: &str,
        target: RuleTarget,
    ) -> Result<Option<PermissionRule>, String> {
        let rule = PermissionRule {
            effect: RuleEffect::Allow,
            target,
        };
        let rules = self.saved.projects.entry(project.to_owned()).or_default();
        if rules.contains(&rule) {
            return Ok(None);
        }
        if rules.len() >= MAX_PER_PROJECT {
            return Err(
                "This project has too many saved approvals. Remove some in Settings.".into(),
            );
        }
        rules.push(rule.clone());
        self.write()?;
        Ok(Some(rule))
    }

    /// Forgets every approval for `project`.
    pub(super) fn clear(&mut self, project: &str) -> Result<(), String> {
        if self.saved.projects.remove(project).is_some() {
            self.write()?;
        }
        Ok(())
    }

    /// Whole-file replace through a uniquely named sibling that is synced to disk
    /// before it takes the file's place, so a crash or a power cut leaves either
    /// the old approvals or the new ones, never an empty file.
    fn write(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.saved)
            .map_err(|_| "Could not encode the saved approvals.".to_owned())?;
        let directory = self
            .path
            .parent()
            .ok_or("The saved approvals have no folder.")?;
        write_private_now(directory, FILE, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::terminal::AllowRule;

    fn command(words: &[&str]) -> RuleTarget {
        RuleTarget::Command(
            AllowRule::new(words.iter().map(|w| (*w).to_owned()).collect()).expect("rule"),
        )
    }

    #[test]
    fn approvals_round_trip_per_project_and_ignore_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("code");
        let mut approvals = Approvals::load(&directory).unwrap();
        let saved = approvals
            .approve("/work/a", command(&["npm", "test"]))
            .unwrap()
            .expect("new");
        assert_eq!(saved.effect, RuleEffect::Allow);
        assert!(
            approvals
                .approve("/work/a", command(&["npm", "test"]))
                .unwrap()
                .is_none()
        );
        approvals
            .approve("/work/b", command(&["cargo", "build"]))
            .unwrap();

        let reloaded = Approvals::load(&directory).unwrap();
        assert_eq!(reloaded.for_project("/work/a"), vec![saved]);
        assert_eq!(reloaded.for_project("/work/b").len(), 1);
        assert_eq!(reloaded.for_project("/work/c"), [] as [PermissionRule; 0]);
        let left: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, [FILE], "no temporary file is left behind");

        let mut reloaded = reloaded;
        reloaded.clear("/work/a").unwrap();
        assert_eq!(
            Approvals::load(&directory).unwrap().for_project("/work/a"),
            [] as [PermissionRule; 0]
        );
    }

    #[test]
    fn a_corrupt_file_is_reported_rather_than_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("code");
        private_directory(&directory).unwrap();
        std::fs::write(directory.join(FILE), b"{not json").unwrap();
        assert!(Approvals::load(&directory).is_err());
        assert_eq!(
            std::fs::read(directory.join(FILE)).unwrap(),
            b"{not json",
            "the unreadable file is left for the person to inspect"
        );
    }
}
