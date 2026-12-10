//! Training-specific paths around the shared verified downloader.

pub(crate) use crate::download::{CANCEL, Fetched, GO, MARKER, PAUSE, Wanted, fetch, received};
use sovra_core::training::tune::ModelKey;
use std::path::{Path, PathBuf};

impl Wanted {
    pub(crate) fn for_model(key: ModelKey) -> Vec<Self> {
        let model = key.info();
        model
            .files
            .iter()
            .map(|file| Self {
                url: model.url(file),
                name: file.path.to_owned(),
                bytes: file.bytes,
                sha256: file.sha256.to_owned(),
            })
            .collect()
    }
}

/// Where a ready model lives, and where its download collects.
pub(crate) fn ready_folder(models: &Path, key: ModelKey) -> PathBuf {
    models.join(key.slug())
}

pub(crate) fn partial_folder(models: &Path, key: ModelKey) -> PathBuf {
    models.join(format!("{}.partial", key.slug()))
}

/// The model is downloaded: its marker names the pinned revision and every
/// file has its pinned size. (Contents were checked as they arrived.)
pub(crate) fn is_ready(models: &Path, key: ModelKey) -> bool {
    let folder = ready_folder(models, key);
    std::fs::read_to_string(folder.join(MARKER))
        .is_ok_and(|revision| revision.trim() == key.info().revision)
        && key.info().files.iter().all(|file| {
            std::fs::symlink_metadata(folder.join(file.path))
                .is_ok_and(|meta| meta.is_file() && meta.len() == file.bytes)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_ready_only_with_its_revision_and_every_file_at_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let key = ModelKey::SmolSmall;
        assert!(!is_ready(dir.path(), key));
        let folder = ready_folder(dir.path(), key);
        std::fs::create_dir_all(&folder).unwrap();
        for file in key.info().files {
            // Sparse: the sizes are real, the disk is not used.
            std::fs::File::create(folder.join(file.path))
                .unwrap()
                .set_len(file.bytes)
                .unwrap();
        }
        assert!(!is_ready(dir.path(), key), "no revision marker yet");
        std::fs::write(folder.join(MARKER), "an older revision").unwrap();
        assert!(!is_ready(dir.path(), key));
        std::fs::write(folder.join(MARKER), key.info().revision).unwrap();
        assert!(is_ready(dir.path(), key));
        std::fs::File::create(folder.join(key.info().files[0].path))
            .unwrap()
            .set_len(1)
            .unwrap();
        assert!(!is_ready(dir.path(), key), "a file of the wrong size");
    }
}
