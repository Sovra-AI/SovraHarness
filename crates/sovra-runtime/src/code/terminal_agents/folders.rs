//! Which sessions belong to a project, by the folder they ran in.
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// The same list costs nothing to keep or to compare with itself.
pub(super) type Names = Arc<[String]>;

/// The folders of the open projects and of their worktrees. A scan asks for every
/// saved session, so a folder is looked up instead of compared with each of them.
pub(super) struct Folders {
    names: Names,
    known: HashSet<PathBuf>,
}

impl Folders {
    pub(super) fn new(names: Vec<String>) -> Self {
        let known = names
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .collect();
        Self {
            names: names.into(),
            known,
        }
    }

    pub(super) fn names(&self) -> &Names {
        &self.names
    }

    /// Whether `folder` is one of them or inside one.
    pub(super) fn hold(&self, folder: &str) -> bool {
        plain(folder)
            && Path::new(folder)
                .ancestors()
                .any(|at| self.known.contains(at))
    }
}

/// Whether `folder` is `root` or inside it.
pub(super) fn within(folder: &str, root: &str) -> bool {
    plain(folder) && Path::new(root).is_absolute() && Path::new(folder).starts_with(root)
}

fn plain(folder: &str) -> bool {
    let path = Path::new(folder);
    path.is_absolute()
        && !folder.chars().any(char::is_control)
        && !path.components().any(|c| c == Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_found_by_its_place_and_not_by_how_its_name_begins() {
        let folders = Folders::new(
            ["/home/me/store", "/trees/fix/", "relative"]
                .map(str::to_owned)
                .to_vec(),
        );
        for (folder, held) in [
            ("/home/me/store", true),
            ("/home/me/store/", true),
            ("/home/me/store/app/src", true),
            ("/home/me/store/./app", true),
            ("/trees/fix", true),
            ("/home/me/storefront", false),
            ("/home/me", false),
            ("/home/me/store/../other", false),
            ("/home/me/store/a\nb", false),
            ("relative", false),
            ("", false),
        ] {
            assert_eq!(folders.hold(folder), held, "{folder}");
            let compared = folders.names().iter().any(|root| within(folder, root));
            assert_eq!(compared, held, "{folder}");
        }
    }
}
