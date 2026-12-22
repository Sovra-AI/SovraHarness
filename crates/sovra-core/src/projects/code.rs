//! A coding link identifies a workspace in Code. It never authorizes indexing,
//! gives a coding helper access to chat, or runs a request.
use super::{Project, ProjectBook, ProjectError, Timestamp, refuse};
use crate::code::board::folder_name;

const MAX_LINKS: usize = 100;

impl Project {
    /// For chat context, only display names are needed. Keep paths local.
    pub fn coding_names(&self) -> Vec<String> {
        self.code_projects
            .iter()
            .map(|key| folder_name(key))
            .filter(|name| !name.contains(['/', '\\']) && !name.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

impl ProjectBook {
    pub fn set_code_link(
        &mut self,
        id: &str,
        folder: &str,
        linked: bool,
        now: Timestamp,
    ) -> Result<Project, ProjectError> {
        self.change(id, now, |project| {
            let links = &mut project.code_projects;
            if !linked {
                links.retain(|existing| existing != folder);
            } else if !links.iter().any(|existing| existing == folder) {
                if folder.trim().is_empty()
                    || folder.len() > 16_384
                    || folder.chars().any(char::is_control)
                {
                    return refuse("Choose a coding project with a readable folder name.");
                }
                if links.len() >= MAX_LINKS {
                    return refuse(format!(
                        "You can link up to {MAX_LINKS} coding projects. Unlink one first."
                    ));
                }
                links.push(folder.to_owned());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_survive_reopening_without_granting_file_access() {
        let mut book = ProjectBook::default();
        let older = book
            .create("k", "Kitchen", Timestamp(1))
            .unwrap()
            .row()
            .unwrap();
        assert!(!older.record_json.contains("code_projects"));
        assert_eq!(
            Project::from_row(&older.record_json)
                .unwrap()
                .code_projects
                .len(),
            0
        );
        book.add_chat("k", "chat", Timestamp(2)).unwrap();
        let folder = "/private/work/recipes";
        let before = book.files_for(Some("chat"));
        let linked = book.set_code_link("k", folder, true, Timestamp(3)).unwrap();
        assert_eq!(linked.coding_names(), ["recipes"]);
        assert_eq!(
            book.set_code_link("k", folder, true, Timestamp(4)).unwrap(),
            linked
        );
        assert_eq!(book.files_for(Some("chat")), before);
        let saved = Project::from_row(&linked.row().unwrap().record_json).unwrap();
        assert_eq!(saved.code_projects, [folder]);
        let mut reopened = ProjectBook::new(vec![saved]);
        reopened.delete("k", Timestamp(5)).unwrap();
        assert!(
            reopened
                .set_code_link("k", folder, false, Timestamp(6))
                .is_err()
        );
        assert_eq!(
            reopened.restore("k", Timestamp(7)).unwrap().code_projects,
            [folder]
        );
        let unlinked = reopened
            .set_code_link("k", folder, false, Timestamp(8))
            .unwrap();
        assert_eq!(unlinked.code_projects.len(), 0);
        assert_eq!(reopened.files_for(Some("chat")), before);
    }

    #[test]
    fn checks_link_limits_and_never_uses_full_paths_as_names() {
        let mut book = ProjectBook::default();
        book.create("k", "Kitchen", Timestamp(1)).unwrap();
        for bad in ["", " ", "fake\nline"] {
            assert!(book.set_code_link("k", bad, true, Timestamp(2)).is_err());
        }
        for i in 0..MAX_LINKS {
            book.set_code_link("k", &format!(r"C:\work\site{i}"), true, Timestamp(3))
                .unwrap();
        }
        assert!(
            book.set_code_link("k", "extra", true, Timestamp(4))
                .is_err()
        );
        assert_eq!(book.get("k").unwrap().coding_names()[0], "site0");
    }
}
