//! Reading this computer's folders for a phone that is choosing where a project is or
//! goes, and making the new one it names. Folder names only; no file is opened.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use sovra_core::code::board::folder_name;
use sovra_core::remote_control::folders::{Folder, is_folder_path, listing};

/// Entries looked at in one folder before giving up on reading all of it.
const MAX_ENTRIES: usize = 20_000;

/// The folders inside `path`, or inside the person's own folder.
pub(super) async fn read(
    path: Option<String>,
    home: Option<PathBuf>,
    projects: Vec<String>,
) -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(move || {
        let here = path
            .map(PathBuf::from)
            .or_else(|| home.clone())
            .ok_or("Sovra couldn't find your home folder.")?;
        let entries = std::fs::read_dir(&here).map_err(|error| refused(&here, &error))?;
        // Asking a Mac what is inside Documents or Downloads makes it ask the person at
        // the computer for permission. Only do so for a folder they opened.
        let look_inside = !(cfg!(target_os = "macos") && home.as_deref() == Some(&*here));
        let folders = entries
            .take(MAX_ENTRIES)
            .filter_map(Result::ok)
            .filter(|entry| match entry.file_type() {
                Ok(kind) if kind.is_symlink() => entry.path().is_dir(),
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            })
            .filter_map(|entry| {
                // A name that is not text could not be sent back unchanged.
                let name = entry.file_name().into_string().ok()?;
                let path = entry.path();
                let folder = Folder {
                    repository: look_inside && path.join(".git").exists(),
                    path: path.to_str()?.to_owned(),
                    name,
                };
                is_folder_path(&folder.path).then_some(folder)
            })
            .collect();
        let shown = here.to_string_lossy().into_owned();
        Ok(listing(
            &Folder {
                name: folder_name(&shown).to_owned(),
                repository: here.join(".git").exists(),
                path: shown,
            },
            here.parent().and_then(Path::to_str),
            folders,
            &places(home.as_deref(), &projects),
        ))
    })
    .await
    .map_err(|_| "Reading that folder stopped.".to_owned())?
}

/// The person's own folder, the folders their projects are in, then other disks.
fn places(home: Option<&Path>, projects: &[String]) -> Vec<(String, String)> {
    let mut places: Vec<(String, String)> = Vec::new();
    let mut add = |name: String, path: &Path| {
        if let Some(path) = path.to_str()
            && !places.iter().any(|(_, known)| known == path)
        {
            places.push((name, path.to_owned()));
        }
    };
    if let Some(home) = home {
        add("Home".into(), home);
    }
    for project in projects {
        if let Some(parent) = Path::new(project)
            .parent()
            .filter(|parent| parent.parent().is_some() && parent.is_dir())
        {
            add(folder_name(&parent.to_string_lossy()).to_owned(), parent);
        }
    }
    for disk in disks(home) {
        let shown = disk.to_string_lossy().into_owned();
        add(folder_name(&shown).to_owned(), &disk);
    }
    places
}

fn disks(home: Option<&Path>) -> Vec<PathBuf> {
    if cfg!(windows) {
        return (b'A'..=b'Z')
            .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
            .filter(|drive| drive.is_dir())
            .collect();
    }
    let user = home.and_then(Path::file_name).unwrap_or_default();
    let mut disks: Vec<PathBuf> = [
        PathBuf::from("/Volumes"),
        Path::new("/media").join(user),
        Path::new("/run/media").join(user),
    ]
    .iter()
    .filter(|_| !user.is_empty())
    .filter_map(|root| std::fs::read_dir(root).ok())
    .flat_map(|entries| entries.take(32).filter_map(Result::ok))
    .map(|entry| entry.path())
    .filter(|path| path.is_dir())
    .collect();
    disks.sort();
    disks
}

/// Makes sure a project can be opened in `folder`, making `new_folder` inside it first
/// when there is one. A folder that is already there is never taken for a new project.
pub(super) async fn prepare(folder: String, new_folder: Option<String>) -> Result<(), String> {
    let path = PathBuf::from(folder);
    let found = tokio::fs::metadata(&path)
        .await
        .map_err(|error| refused(&path, &error))?;
    if !found.is_dir() {
        return Err("That is a file. Choose a folder.".into());
    }
    let Some(name) = new_folder else {
        return Ok(());
    };
    tokio::fs::create_dir(path.join(&name))
        .await
        .map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => {
                format!("There is already a “{name}” here. Open it, or choose another name.")
            }
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                "Sovra isn't allowed to make a folder there. Choose another place.".to_owned()
            }
            _ => format!("Couldn't make the folder: {error}"),
        })
}

fn refused(path: &Path, error: &std::io::Error) -> String {
    let shown = path.to_string_lossy();
    let name = folder_name(&shown);
    match error.kind() {
        ErrorKind::NotFound => format!("“{name}” is no longer there."),
        ErrorKind::PermissionDenied => format!("Sovra isn't allowed to open “{name}”."),
        ErrorKind::NotADirectory => "That is a file. Choose a folder.".into(),
        _ => format!("“{name}” couldn't be opened: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn folders_are_listed_and_files_are_not() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        std::fs::create_dir_all(home.join("code/shop/.git")).unwrap();
        std::fs::create_dir(home.join("code/notes")).unwrap();
        std::fs::create_dir(home.join("code/.hidden")).unwrap();
        std::fs::write(home.join("code/secret.txt"), "x").unwrap();
        let shop = home.join("code/shop").to_string_lossy().into_owned();

        let value = read(None, Some(home.clone()), vec![shop.clone()])
            .await
            .unwrap();
        assert_eq!(value["path"], home.to_string_lossy().as_ref());
        assert_eq!(value["places"][0]["name"], "Home");
        assert_eq!(value["places"][1]["name"], "code");
        let code = value["folders"][0]["path"].as_str().unwrap().to_owned();

        let value = read(Some(code.clone()), Some(home.clone()), Vec::new())
            .await
            .unwrap();
        let names: Vec<_> = value["folders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|folder| (folder["name"].clone(), folder["repository"].clone()))
            .collect();
        assert_eq!(
            names,
            [("notes".into(), false.into()), ("shop".into(), true.into())]
        );
        assert_eq!(value["parent"], home.to_string_lossy().as_ref());
        assert!(!value.to_string().contains("secret"));

        let gone = home.join("gone").to_string_lossy().into_owned();
        let error = read(Some(gone), Some(home), Vec::new()).await.unwrap_err();
        assert_eq!(error, "“gone” is no longer there.");
    }

    #[tokio::test]
    async fn a_new_project_never_takes_a_folder_that_is_there() {
        let temp = tempfile::tempdir().unwrap();
        let here = temp.path().to_string_lossy().into_owned();
        prepare(here.clone(), Some("My shop".into())).await.unwrap();
        assert!(temp.path().join("My shop").is_dir());
        let error = prepare(here.clone(), Some("My shop".into()))
            .await
            .unwrap_err();
        assert!(error.contains("already"), "{error}");
        prepare(here.clone(), None).await.unwrap();
        std::fs::write(temp.path().join("file"), "x").unwrap();
        let file = temp.path().join("file").to_string_lossy().into_owned();
        assert!(prepare(file, None).await.is_err());
        let gone = temp.path().join("gone").to_string_lossy().into_owned();
        assert!(prepare(gone.clone(), Some("a".into())).await.is_err());
        assert!(!Path::new(&gone).exists(), "nothing is made on the way");
    }
}
