//! Reads the knowledge marked "OK to train on", and writes it out for a
//! computer pool.
//!
//! Only marked things are opened: folders with their mark on, saved work with
//! its mark on, and the About you details while their one mark is on. Core's
//! [`assemble`] decides the text; this module only fetches it, reading no more
//! of a big folder than its fair share could use.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use sovra_core::{
    MAX_MEMORY_PAGE, MemoryListQuery, MemoryStore,
    file_index::FileIndex,
    training::{
        KnowledgeOrigin, KnowledgeOverview, KnowledgePiece, KnowledgeSet, MAX_POOL_SET_BYTES,
        MAX_TEXT_BYTES, POOL_PART_BYTES, POOL_README, POOL_SET_FOLDER, PoolSet, TrainingError,
        assemble, fair_shares, pool_manifest, pool_part_name, pool_parts,
    },
};

use tokio::task::JoinError;

use super::{Actor, library::unix_ms};
use crate::{
    artifacts::ArtifactRuntime,
    private_storage::{io_error, private_directory, random_secret},
};

/// What the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Job {
    /// Read it again for the page's summary.
    Check,
    /// Write it out as a folder a computer pool can use.
    Prepare,
}

/// What a knowledge task brings back.
pub(super) enum Done {
    Checked(KnowledgeOverview),
    Prepared(PoolSet),
}

impl Actor {
    fn marked_knowledge(&self) -> Result<MarkedKnowledge, String> {
        self.knowledge
            .get()
            .cloned()
            .ok_or_else(|| "Sovra is still opening your knowledge. Try again in a moment.".into())
    }

    /// Reads the marked knowledge on an owned task, and for [`Job::Prepare`]
    /// writes it out for a pool. One at a time; a second press waits for it.
    pub(super) fn read_knowledge(&mut self, job: Job) -> Result<(), String> {
        if self.knowledge_task.is_some() {
            return Ok(());
        }
        let reader = self.marked_knowledge()?;
        let Some(root) = self.root() else {
            return Ok(());
        };
        self.state.knowledge_busy = true;
        self.knowledge_task = Some(tokio::runtime::Handle::current().spawn(async move {
            let budget = match job {
                Job::Check => MAX_TEXT_BYTES,
                Job::Prepare => MAX_POOL_SET_BYTES,
            };
            let set = reader.read(budget).await?;
            if job == Job::Check {
                return Ok(Done::Checked(set.overview));
            }
            if !set.overview.usable() {
                return Err(TrainingError::NothingMarked.to_string());
            }
            let KnowledgeSet { text, overview } = set;
            let written = unix_ms();
            let pool = tokio::task::spawn_blocking(move || {
                write_pool_set(&root, &text, &overview, written)
            })
            .await
            .map_err(|_| "Sovra could not finish writing the folder for the pool.".to_owned())??;
            Ok(Done::Prepared(pool))
        }));
        Ok(())
    }

    pub(super) fn finish_knowledge(&mut self, result: Result<Result<Done, String>, JoinError>) {
        self.state.knowledge_busy = false;
        match result {
            // The page's summary is what one run here would use, so a pool
            // folder (which can hold more) leaves it as it is.
            Ok(Ok(Done::Prepared(pool))) => self.state.pool_set = Some(pool),
            Ok(Ok(Done::Checked(overview))) => self.state.knowledge = Some(overview),
            Ok(Err(error)) => self.state.error = Some(error),
            Err(_) => {
                self.state.error =
                    Some("Sovra could not finish reading what is marked. Try again.".into());
            }
        }
    }

    /// The text a run marked "use what I marked" learns from, read now.
    pub(super) async fn knowledge_text(&mut self) -> Result<String, String> {
        let set = self.marked_knowledge()?.read(MAX_TEXT_BYTES).await?;
        let usable = set.overview.usable();
        self.state.knowledge = Some(set.overview);
        if usable {
            Ok(set.text)
        } else {
            Err(TrainingError::NothingMarked.to_string())
        }
    }
}

/// Where the marked knowledge lives. Attached once the memory store is open.
#[derive(Clone)]
pub(crate) struct MarkedKnowledge {
    pub(crate) index: Option<Arc<dyn FileIndex>>,
    pub(crate) artifacts: ArtifactRuntime,
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    /// The About you mark, kept current by the models runtime. `None` is off.
    pub(crate) personal: Option<Arc<AtomicBool>>,
}

impl MarkedKnowledge {
    /// The marked text, at most `budget` bytes, and what it is made of.
    pub(crate) async fn read(&self, budget: usize) -> Result<KnowledgeSet, String> {
        let mut pieces = self.about_you(budget).await?;
        pieces.extend(self.artifacts.marked_for_training().await.into_iter().map(
            |(title, text)| KnowledgePiece {
                origin: KnowledgeOrigin::SavedWork,
                source: title,
                text,
            },
        ));
        if let Some(index) = self.index.clone() {
            // What each place already read needs, per place (About you is one
            // place however many details it has), so folders get fair shares.
            let mut needs = std::collections::BTreeMap::<(KnowledgeOrigin, &str), usize>::new();
            for piece in &pieces {
                *needs
                    .entry((piece.origin, piece.source.as_str()))
                    .or_default() += piece.text.len();
            }
            let small: Vec<usize> = needs.into_values().collect();
            let folders = tokio::task::spawn_blocking(move || folder_text(&*index, &small, budget))
                .await
                .map_err(|_| "Sovra could not read the marked folders.".to_owned())??;
            pieces.extend(folders);
        }
        tokio::task::spawn_blocking(move || assemble(pieces, budget))
            .await
            .map_err(|_| "Sovra could not put the marked knowledge together.".to_owned())
    }

    /// The current About you details, newest first, while their mark is on.
    async fn about_you(&self, budget: usize) -> Result<Vec<KnowledgePiece>, String> {
        let marked = self
            .personal
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let (true, Some(memory)) = (marked, self.memory.as_ref()) else {
            return Ok(Vec::new());
        };
        let mut pieces = Vec::new();
        let mut bytes = 0usize;
        let mut query = MemoryListQuery {
            limit: MAX_MEMORY_PAGE,
            // Only the text is used; the totals would be counted per page.
            with_overview: false,
            ..MemoryListQuery::default()
        };
        loop {
            let page = memory
                .list_memories(query.clone())
                .await
                .map_err(|_| "Sovra could not read the About you details.".to_owned())?;
            for fact in page.facts.into_iter().filter(sovra_core::Fact::is_current) {
                bytes += fact.content.len();
                pieces.push(KnowledgePiece {
                    origin: KnowledgeOrigin::AboutYou,
                    source: KnowledgeOrigin::AboutYou.label().to_owned(),
                    text: fact.content,
                });
            }
            match page.next {
                Some(next) if bytes < budget => query.before = Some(next),
                Some(_) | None => break,
            }
        }
        Ok(pieces)
    }
}

/// The marked folders' text, each folder read up to the share of `budget` it
/// could get beside the `small` sources already read.
fn folder_text(
    index: &dyn FileIndex,
    small: &[usize],
    budget: usize,
) -> Result<Vec<KnowledgePiece>, String> {
    let unreadable = |_| "Sovra could not read the marked folders.".to_owned();
    let folders: Vec<_> = index
        .list()
        .map_err(unreadable)?
        .into_iter()
        .filter(|root| root.train_ok)
        .collect();
    if folders.is_empty() {
        return Ok(Vec::new());
    }
    let mut needs = small.to_vec();
    for folder in &folders {
        let size = index.training_size(&folder.id).map_err(unreadable)?;
        needs.push(usize::try_from(size).unwrap_or(usize::MAX));
    }
    let shares = fair_shares(&needs, budget);
    let mut pieces = Vec::new();
    for (folder, &share) in folders.iter().zip(&shares[small.len()..]) {
        if share == 0 {
            continue;
        }
        let name = folder
            .path
            .file_name()
            .unwrap_or(folder.path.as_os_str())
            .to_string_lossy()
            .into_owned();
        for text in index.training_text(&folder.id, share).map_err(unreadable)? {
            pieces.push(KnowledgePiece {
                origin: KnowledgeOrigin::Folder,
                source: name.clone(),
                text,
            });
        }
    }
    Ok(pieces)
}

/// Writes the pool folder inside `root`: numbered parts, a manifest and a
/// note. It is built beside the old one and swapped in, so a pool never finds
/// half a folder, and the old copy is removed.
pub(super) fn write_pool_set(
    root: &Path,
    text: &str,
    overview: &KnowledgeOverview,
    written_at_ms: u64,
) -> Result<PoolSet, String> {
    use std::io::Write as _;
    private_directory(root)?;
    let staging = root.join(format!(".{POOL_SET_FOLDER}-{}", random_secret()?));
    let built = (|| {
        private_directory(&staging)?;
        let parts = pool_parts(text, POOL_PART_BYTES);
        let write = |name: &str, bytes: &[u8]| -> Result<(), String> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            let mut file = options
                .open(staging.join(name))
                .map_err(|error| io_error(&error))?;
            file.write_all(bytes).map_err(|error| io_error(&error))?;
            file.sync_all().map_err(|error| io_error(&error))
        };
        for (index, part) in parts.iter().enumerate() {
            write(&pool_part_name(index), part.as_bytes())?;
        }
        write(
            "manifest.json",
            pool_manifest(&parts, overview, written_at_ms).as_bytes(),
        )?;
        write("README.txt", POOL_README.as_bytes())?;
        Ok::<_, String>(PoolSet {
            folder: root.join(POOL_SET_FOLDER).display().to_string(),
            parts: u32::try_from(parts.len()).unwrap_or(u32::MAX),
            bytes: parts.iter().map(|part| part.len() as u64).sum(),
            written_at_ms,
        })
    })();
    let set = match built {
        Ok(set) => set,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let target = root.join(POOL_SET_FOLDER);
    let old = match std::fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            let old = root.join(format!(".{POOL_SET_FOLDER}-old-{}", random_secret()?));
            std::fs::rename(&target, &old).map_err(|error| io_error(&error))?;
            Some(old)
        }
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!(
                "Something that is not Sovra's folder is in the way at {}. Move it, then try again.",
                target.display()
            ));
        }
        Err(_) => None,
    };
    if let Err(error) = std::fs::rename(&staging, &target) {
        if let Some(old) = &old {
            let _ = std::fs::rename(old, &target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(io_error(&error));
    }
    if let Some(old) = old {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(set)
}

#[cfg(test)]
mod tests;
