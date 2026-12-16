//! Choosing a folder of this computer from a phone, to open a project or to start one.
//! Pure: the runtime reads the disk and hands the names in.

use std::path::{Component, Path};

use serde_json::{Value, json};

/// Most folders one reply lists. A folder with more is better searched on the computer.
pub const MAX_FOLDERS: usize = 500;
const MAX_PATH_BYTES: usize = 4096;
const MAX_NAME_CHARS: usize = 80;

/// A whole path that says where it goes by itself, without climbing back up.
pub fn is_folder_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && !path.chars().any(char::is_control)
        && Path::new(path).is_absolute()
        && !Path::new(path)
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

/// A name for one new folder that every system can hold and that stays inside the
/// folder it is made in.
pub fn is_new_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name
            .chars()
            .any(|ch| ch.is_control() || r#"/\:*?"<>|"#.contains(ch))
        && !crate::coding::is_reserved_device_name(name.split('.').next().unwrap_or(name))
}

/// The folder itself, or the new one inside it.
pub fn target(folder: &str, new_folder: Option<&str>) -> String {
    match new_folder {
        Some(name) => Path::new(folder).join(name).to_string_lossy().into_owned(),
        None => folder.to_owned(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    pub name: String,
    /// Holds a Git project, so agents can each work in their own copy of it.
    pub repository: bool,
}

/// `{"path", "name", "parent", "repository", "folders": [{"path", "name",
/// "repository"}], "more": bool, "places": [{"path", "name"}]}`. `places` are the ways
/// in: the person's own folder, where their projects are, other disks.
pub fn listing(
    here: &Folder,
    parent: Option<&str>,
    mut folders: Vec<Folder>,
    places: &[(String, String)],
) -> Value {
    folders.retain(|folder| !folder.name.starts_with('.'));
    folders.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    let more = folders.len() > MAX_FOLDERS;
    folders.truncate(MAX_FOLDERS);
    json!({
        "path": here.path,
        "name": here.name,
        "parent": parent,
        "repository": here.repository,
        "folders": folders
            .iter()
            .map(|folder| json!({
                "path": folder.path,
                "name": folder.name,
                "repository": folder.repository,
            }))
            .collect::<Vec<_>>(),
        "more": more,
        "places": places
            .iter()
            .map(|(name, path)| json!({ "path": path, "name": name }))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_path_is_whole_and_never_climbs() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        assert!(is_folder_path(root));
        assert!(is_folder_path(&format!("{root}home/me/shop")));
        for bad in ["", "shop", "./shop", "~/shop"] {
            assert!(!is_folder_path(bad), "{bad}");
        }
        assert!(!is_folder_path(&format!("{root}home/../etc")));
        assert!(!is_folder_path(&format!("{root}a\nb")));
        assert!(!is_folder_path(&format!("{root}{}", "a".repeat(5000))));
    }

    #[test]
    fn a_new_folder_has_an_ordinary_name_of_its_own() {
        for good in ["shop", "My shop", "Büro 2", "site.v2"] {
            assert!(is_new_folder_name(good), "{good}");
        }
        for bad in [
            "", " shop", "shop ", "..", ".git", "a/b", r"a\b", "a:b", "what?", "nul", "CON.txt",
            "shop.",
        ] {
            assert!(!is_new_folder_name(bad), "{bad}");
        }
        assert!(!is_new_folder_name(&"a".repeat(81)));
    }

    #[test]
    fn a_listing_is_sorted_bounded_and_leaves_hidden_folders_out() {
        let folder = |name: &str| Folder {
            path: format!("/home/me/{name}"),
            name: name.into(),
            repository: name == "shop",
        };
        let here = Folder {
            path: "/home/me".into(),
            name: "me".into(),
            repository: false,
        };
        let value = listing(
            &here,
            Some("/home"),
            vec![folder("shop"), folder(".config"), folder("Garden")],
            &[("Home".into(), "/home/me".into())],
        );
        assert_eq!(
            value,
            serde_json::from_str::<Value>(include_str!("fixtures/folders-response.json")).unwrap()
        );
        let many = (0..=MAX_FOLDERS)
            .map(|n| folder(&format!("f{n}")))
            .collect();
        let value = listing(&here, None, many, &[]);
        assert_eq!(value["more"], true);
        assert_eq!(value["folders"].as_array().unwrap().len(), MAX_FOLDERS);
    }
}
