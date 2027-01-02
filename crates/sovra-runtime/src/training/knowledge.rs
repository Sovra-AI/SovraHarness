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
    chat_group::FromGroup,
    file_index::{FileIndex, IndexedRoot},
    group::GroupId,
    training::{
        KnowledgeOrigin, KnowledgeOverview, KnowledgePiece, KnowledgeSet, MAX_POOL_SET_BYTES,
        MAX_TEXT_BYTES, POOL_PART_BYTES, POOL_README, POOL_SET_FOLDER, PoolSet, TrainingError,
        WordsOf, assemble, fair_shares, may_go_to, pool_manifest, pool_part_name, pool_parts,
    },
};

use tokio::task::JoinError;

use super::{Actor, library::unix_ms};
use crate::{
    artifacts::ArtifactRuntime,
    private_storage::{io_error, private_directory, random_secret},
    projects::ProjectGate,
};

const UNREADABLE_FOLDERS: &str = "Sovra could not read the marked folders.";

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
            let (set, _) = reader.read(budget, None).await?;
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

    /// The text a run marked "use what I marked" learns from, read now, and whose words
    /// it can hold. Anything that can hold words which `group` has not seen is left out
    /// when the run is with that group.
    pub(super) async fn knowledge_text(
        &mut self,
        group: Option<GroupId>,
    ) -> Result<(String, WordsOf), String> {
        let (set, marks) = (self.marked_knowledge()?)
            .read(MAX_TEXT_BYTES, group)
            .await?;
        let usable = set.overview.usable();
        if !usable && marks.left_out > 0 {
            return Err("What you marked OK to train on can hold the words of another group, so it is not used with this one. Mark something else in Knowledge, or train on this computer only.".into());
        }
        self.state.knowledge = Some(set.overview);
        if !usable {
            return Err(TrainingError::NothingMarked.to_string());
        }
        if marks.left_out > 0 {
            self.state.notice = Some(if marks.left_out == 1 {
                "1 thing you marked can hold the words of another group, so it was left out of this training.".into()
            } else {
                format!(
                    "{} things you marked can hold the words of another group, so they were left out of this training.",
                    marks.left_out
                )
            });
        }
        Ok((set.text, marks.words_of))
    }
}

/// Where the marked knowledge lives. Attached once the memory store is open.
#[derive(Clone)]
pub(crate) struct MarkedKnowledge {
    pub(crate) index: Option<Arc<dyn FileIndex>>,
    pub(crate) artifacts: ArtifactRuntime,
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    /// Which folders are a project's own: its group's words can be in there.
    pub(crate) projects: ProjectGate,
    /// The About you mark, kept current by the models runtime. `None` is off.
    pub(crate) personal: Option<Arc<AtomicBool>>,
}

/// What is known about the words in the text that was read.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    /// Which groups' words the text can hold.
    pub(crate) words_of: WordsOf,
    /// Saved work and folders that were not used, because the group has not seen all they
    /// can hold.
    pub(crate) left_out: usize,
}

impl MarkedKnowledge {
    /// The marked text, at most `budget` bytes, and what it is made of. For `group`, only
    /// what everyone in it may read.
    pub(crate) async fn read(
        &self,
        budget: usize,
        group: Option<GroupId>,
    ) -> Result<(KnowledgeSet, Marks), String> {
        let mut pieces = self.about_you(budget).await?;
        let mut marks = Marks::default();
        for work in self.artifacts.marked_for_training().await {
            if group.is_some_and(|group| !may_go_to(group, work.from_group)) {
                marks.left_out += 1;
                continue;
            }
            if let Some(mark) = work.from_group {
                marks.words_of.add(mark);
            }
            pieces.push(KnowledgePiece {
                origin: KnowledgeOrigin::SavedWork,
                source: work.title,
                text: work.content,
            });
        }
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
            let folders = self
                .marked_folders(index.clone(), group, &mut marks)
                .await?;
            let folders =
                tokio::task::spawn_blocking(move || folder_text(&*index, &folders, &small, budget))
                    .await
                    .map_err(|_| UNREADABLE_FOLDERS.to_owned())??;
            pieces.extend(folders);
        }
        tokio::task::spawn_blocking(move || assemble(pieces, budget))
            .await
            .map(|set| (set, marks))
            .map_err(|_| "Sovra could not put the marked knowledge together.".to_owned())
    }

    /// The marked folders that may be used, for `group` only those without another
    /// group's words.
    async fn marked_folders(
        &self,
        index: Arc<dyn FileIndex>,
        group: Option<GroupId>,
        marks: &mut Marks,
    ) -> Result<Vec<IndexedRoot>, String> {
        let mut folders = tokio::task::spawn_blocking(move || index.list())
            .await
            .map_err(|_| UNREADABLE_FOLDERS.to_owned())?
            .map_err(|_| UNREADABLE_FOLDERS.to_owned())?;
        folders.retain(|root| root.train_ok);
        if folders.is_empty() {
            return Ok(folders);
        }
        let projects = match self.projects.book().await {
            Ok(projects) => projects,
            Err(why) if group.is_some() => return Err(why),
            // This computer alone may learn from all of it. Nobody can say whose words
            // that is, so what it makes goes to no group.
            Err(_) => {
                marks.words_of.add(FromGroup::unknown("folders"));
                return Ok(folders);
            }
        };
        folders.retain(|root| {
            let words = WordsOf::in_folder(&root.path, &projects);
            let may = group.is_none_or(|group| words.may_go_to(group));
            if may {
                marks.words_of.add_all(&words);
            } else {
                marks.left_out += 1;
            }
            may
        });
        Ok(folders)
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

/// The text of `folders`, each read up to the share of `budget` it could get beside the
/// `small` sources already read.
fn folder_text(
    index: &dyn FileIndex,
    folders: &[IndexedRoot],
    small: &[usize],
    budget: usize,
) -> Result<Vec<KnowledgePiece>, String> {
    let unreadable = |_| UNREADABLE_FOLDERS.to_owned();
    let mut needs = small.to_vec();
    for folder in folders {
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
