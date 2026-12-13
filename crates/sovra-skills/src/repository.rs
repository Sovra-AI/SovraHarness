//! Publisher check for a plugin repository. Runs the app's own **Add from GitHub**
//! decisions on a local checkout, so a repository that passes here is added the
//! same way once it is pushed.

use std::fs;
use std::path::Path;

use sovra_core::plugins::{
    FOLDER_COMMIT, FetchedFile, FolderPackage, GitHubRepository, MAX_GITHUB_FILE_BYTES,
    MAX_GITHUB_RESOURCE_BYTES, MAX_MODULE_BYTES, MAX_WORKSPACE_ASSET_BYTES, PluginPackage,
    PluginStore, RepositorySnapshot, WORKSPACE_MANIFEST_PATH, WorkspaceManifest, folder_repository,
    plan_repository,
};
use sovra_core::skills::SkillError;

use crate::{LocalPluginStore, io_error, read_bytes};

/// GitHub truncates larger trees, which the app then refuses.
const MAX_FILES: usize = 20_000;

/// What Sovra would add from the repository, and anything it would leave out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryCheck {
    pub package: PluginPackage,
    pub left_out: Vec<String>,
}

/// Checks `folder` as the repository `owner/name` would be added from GitHub.
/// `.git` is ignored; every other file counts, as it would once pushed.
pub fn check_repository(folder: &Path, repository: &str) -> Result<RepositoryCheck, SkillError> {
    let repository = GitHubRepository::parse(repository)?;
    // The parser never touches this folder; it only decodes `SKILL.md` text.
    let parser = LocalPluginStore::new(folder.join(".sovra-check-unused"));
    let snapshot = snapshot(folder, repository, &parser)?;
    let left_out = snapshot.left_out.clone();
    let (entry, bytes, _) = snapshot.package()?;
    Ok(RepositoryCheck {
        package: entry.verify_package(&bytes)?,
        left_out,
    })
}

/// A plugin added from a folder on this computer: the same reading as
/// [`check_repository`], packaged under the folder's own `local/<name>` identity.
pub(crate) fn package_folder(
    folder: &Path,
    parser: &dyn PluginStore,
) -> Result<FolderPackage, SkillError> {
    if !folder.is_dir() {
        return Err(SkillError(
            "Sovra can't open that folder. Check it still exists, then choose it again.".into(),
        ));
    }
    let snapshot = snapshot(folder, folder_repository(folder)?, parser)?;
    let left_out = snapshot.left_out.clone();
    let (entry, bytes, _) = snapshot.package()?;
    entry.verify_package(&bytes)?;
    Ok(FolderPackage {
        entry,
        bytes,
        left_out,
    })
}

/// Reads `folder` with the app's own **Add from GitHub** plan, as `repository`.
fn snapshot(
    folder: &Path,
    repository: GitHubRepository,
    parser: &dyn PluginStore,
) -> Result<RepositorySnapshot, SkillError> {
    let mut files = Vec::new();
    list(folder, "", &mut files)?;
    let tree: Vec<_> = files
        .iter()
        .map(|(path, size)| serde_json::json!({"path": path, "type": "blob", "size": size}))
        .collect();
    let tree = serde_json::to_vec(&serde_json::json!({"tree": tree, "truncated": false}))
        .map_err(|_| SkillError("The file list could not be prepared.".into()))?;
    let plan = plan_repository(&tree)?;
    let mut fetched = Vec::new();
    for (index, skill) in plan.skills.iter().enumerate() {
        let bytes = read_bytes(&folder.join(&skill.path), MAX_GITHUB_FILE_BYTES)
            .map_err(|error| SkillError(format!("{}: {error}", skill.path)))?;
        fetched.push(FetchedFile::Instructions(index, bytes));
        for (path, relative) in &skill.resources {
            let text = read_bytes(&folder.join(path), MAX_GITHUB_RESOURCE_BYTES)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok());
            fetched.push(FetchedFile::Resource(index, relative.clone(), text));
        }
    }
    for path in &plan.manifests {
        let bytes = read_bytes(&folder.join(path), MAX_GITHUB_FILE_BYTES)
            .map_err(|error| SkillError(format!("{path}: {error}")))?;
        fetched.push(FetchedFile::Manifest(path.clone(), bytes));
    }
    if let Some(path) = &plan.module {
        let bytes = read_bytes(&folder.join(path), MAX_MODULE_BYTES)
            .map_err(|error| SkillError(format!("{path}: {error}")))?;
        fetched.push(FetchedFile::Module(bytes));
    }
    let workspace = fetched
        .iter()
        .find_map(|file| match file {
            FetchedFile::Manifest(path, bytes) if path == WORKSPACE_MANIFEST_PATH => {
                Some(bytes.as_slice())
            }
            _ => None,
        })
        .map(WorkspaceManifest::parse)
        .transpose()?;
    if let Some(manifest) = workspace {
        manifest.check_files(&plan.workspace_files)?;
        for path in manifest.assets.keys() {
            let bytes = read_bytes(&folder.join(path), MAX_WORKSPACE_ASSET_BYTES)?;
            let text = String::from_utf8(bytes)
                .map_err(|_| SkillError("A workspace file is not readable UTF-8 text.".into()))?;
            fetched.push(FetchedFile::WorkspaceAsset(path.clone(), text));
        }
    }
    Ok(RepositorySnapshot::assemble(
        repository,
        FOLDER_COMMIT.into(),
        None,
        plan,
        fetched,
        |skill_folder, text| parser.read_skill_file(skill_folder, text),
    ))
}

/// Regular files under `directory` as `(slash/separated/path, size)`. Links are not
/// followed: GitHub serves a link's target path, not the file it points to.
fn list(directory: &Path, prefix: &str, files: &mut Vec<(String, u64)>) -> Result<(), SkillError> {
    for item in fs::read_dir(directory).map_err(|error| io_error(&error))? {
        let item = item.map_err(|error| io_error(&error))?;
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let kind = item.file_type().map_err(|error| io_error(&error))?;
        let path = format!("{prefix}{name}");
        if kind.is_dir() {
            if prefix.is_empty() && name == ".git" {
                continue;
            }
            list(&item.path(), &format!("{path}/"), files)?;
        } else if kind.is_file() {
            if files.len() == MAX_FILES {
                return Err(SkillError(
                    "This repository has too many files for Sovra to read in one go.".into(),
                ));
            }
            let size = item.metadata().map_err(|error| io_error(&error))?.len();
            files.push((path, size));
        }
    }
    Ok(())
}
