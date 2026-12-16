//! `OpenCode`'s `patch` tool against the project: every file is worked out before
//! the card is shown, and the whole patch lands or none of it does.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use sovra_core::code::patch::{self, Hunk};
use sovra_core::code::{Before, CodeCall, FileChange, ProjectFileError, ProjectPath, resolve};

use super::turn::{Access, blocking, blocking_typed, lock};

/// One file's net change: several hunks on a file combine, and a move is the old
/// file going and the new one arriving.
#[derive(Debug, Clone)]
pub(super) struct PatchFile {
    pub(super) path: String,
    /// `None`: the file doesn't exist yet.
    pub(super) before: Option<String>,
    /// `None`: the patch deletes it.
    pub(super) after: Option<String>,
    pub(super) change: FileChange,
}

impl PatchFile {
    fn status(&self) -> char {
        match (&self.before, &self.after) {
            (None, _) => 'A',
            (_, None) => 'D',
            _ => 'M',
        }
    }
}

impl Access {
    /// The project-relative path a patch names, so two spellings of one file meet.
    fn patch_path(&self, path: &str) -> String {
        match resolve(&self.shared.root, path) {
            ProjectPath::Inside(relative) => relative,
            ProjectPath::Outside(_) => path.to_owned(),
        }
    }

    async fn read_optional(&self, path: &str) -> Result<Option<String>, String> {
        let (files, root, relative) = (
            Arc::clone(&self.files),
            self.shared.root.clone(),
            path.to_owned(),
        );
        blocking(move || match files.read_text(&root, &relative) {
            Ok(text) => Ok(Some(text)),
            Err(ProjectFileError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        })
        .await
    }

    /// Works out every file the patch changes without touching any.
    pub(super) async fn prepare_patch(&self, hunks: &[Hunk]) -> Result<Vec<PatchFile>, String> {
        // First-touch order, what each file held on disk, and what it holds now.
        let mut order: Vec<String> = Vec::new();
        let mut original: HashMap<String, Option<String>> = HashMap::new();
        let mut current: HashMap<String, Option<String>> = HashMap::new();
        for hunk in hunks {
            let path = self.patch_path(hunk.path());
            if !current.contains_key(&path) {
                let disk = self.read_optional(&path).await?;
                order.push(path.clone());
                original.insert(path.clone(), disk.clone());
                current.insert(path.clone(), disk);
            }
            let now = current[&path].clone();
            match hunk {
                Hunk::Add { contents, .. } => {
                    current.insert(path, Some(contents.clone()));
                }
                Hunk::Delete { .. } => {
                    if now.is_none() {
                        return Err(format!("Failed to delete {path}: file does not exist"));
                    }
                    current.insert(path, None);
                }
                Hunk::Update {
                    move_to, chunks, ..
                } => {
                    let Some(text) = now else {
                        return Err(format!(
                            "Failed to read file to update {path}: file does not exist"
                        ));
                    };
                    let next = patch::derive(&path, chunks, &text)?;
                    match move_to.as_deref().map(|to| self.patch_path(to)) {
                        Some(to) if to != path => {
                            if !current.contains_key(&to) {
                                let disk = self.read_optional(&to).await?;
                                order.push(to.clone());
                                original.insert(to.clone(), disk.clone());
                                current.insert(to.clone(), disk);
                            }
                            current.insert(path, None);
                            current.insert(to, Some(next));
                        }
                        _ => {
                            current.insert(path, Some(next));
                        }
                    }
                }
            }
        }
        Ok(order
            .into_iter()
            .filter_map(|path| {
                let before = original.remove(&path).flatten();
                let after = current.remove(&path).flatten();
                (before != after).then(|| PatchFile {
                    change: FileChange::between(
                        &path,
                        before.as_deref(),
                        after.as_deref().unwrap_or(""),
                    ),
                    path,
                    before,
                    after,
                })
            })
            .collect())
    }

    /// Writes and deletes the patch's files. When any step fails, every file
    /// already changed is put back and nothing is left half done.
    pub(super) async fn apply_patch(
        &self,
        patch_files: Vec<PatchFile>,
        call: &mut CodeCall,
    ) -> Result<String, String> {
        let root = self.shared.root.clone();
        let mut saved: Vec<Before> = Vec::with_capacity(patch_files.len());
        for file in &patch_files {
            let (files, root, path) = (Arc::clone(&self.files), root.clone(), file.path.clone());
            saved.push(blocking(move || files.snapshot(&root, &path)).await?);
        }
        let mut applied = 0;
        let mut failure = None;
        for file in &patch_files {
            let (files, root, path, before, after) = (
                Arc::clone(&self.files),
                root.clone(),
                file.path.clone(),
                file.before.clone(),
                file.after.clone(),
            );
            let step = blocking(move || {
                if let Some(text) = after {
                    return files
                        .write_text_checked(&root, &path, before.as_deref(), &text, false)
                        .map(|_| ());
                }
                // Delete only what the card showed; a newer edit is kept.
                if files.read_text(&root, &path).ok() != before {
                    return Err(ProjectFileError::Io {
                        path,
                        message: "Changed on disk since the patch was prepared.".into(),
                    });
                }
                files.restore(&root, &path, &Before::Missing)
            })
            .await;
            if let Err(error) = step {
                failure = Some(error);
                break;
            }
            applied += 1;
        }
        if let Some(error) = failure {
            for (file, before) in patch_files[..applied].iter().zip(&saved).rev() {
                let (files, root, path, before) = (
                    Arc::clone(&self.files),
                    root.clone(),
                    file.path.clone(),
                    before.clone(),
                );
                if let Err(undo) = blocking(move || files.restore(&root, &path, &before)).await {
                    tracing::warn!(%undo, "Could not put back a file after a failed patch");
                }
            }
            return Err(format!("{error} Nothing was changed."));
        }
        if self.shared.snapshots.load(Ordering::Relaxed) {
            let turn = *lock(&self.shared.turn);
            let mut checkpoints = lock(&self.shared.checkpoints);
            for (file, before) in patch_files.iter().zip(saved) {
                checkpoints.record(turn, &file.path, before);
            }
        }
        // As after an edit: the formatter runs, and the card shows its result.
        let mut changes = Vec::with_capacity(patch_files.len());
        for file in &patch_files {
            self.shared.wrote_result(&file.path);
            let mut change = file.change.clone();
            if file.after.is_some()
                && self.formatters.enabled()
                && self.formatters.format(Path::new(&root), &file.path).await
            {
                let (files, root, path) =
                    (Arc::clone(&self.files), root.clone(), file.path.clone());
                if let Ok(Ok(after)) = blocking_typed(move || files.read_text(&root, &path)).await {
                    change = FileChange::between(&file.path, file.before.as_deref(), &after);
                }
            }
            changes.push(change);
        }
        let mut changes = changes.into_iter();
        call.change = changes.next();
        call.more_changes = changes.collect();
        Ok(patch::report(
            &patch_files
                .iter()
                .map(|file| (file.status(), file.path.clone()))
                .collect::<Vec<_>>(),
        ))
    }
}
