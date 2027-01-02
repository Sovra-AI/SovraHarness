//! Projects: applies changes in order, keeps them saved, and answers "what may
//! this chat read?" for every reader ([`ProjectGate`]).
//!
//! Changes are applied in memory before the next command is taken, so a chat
//! added to a project is inside it before its first message runs. Copying files
//! and writing to the store happen after, in this runtime's own tasks.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use sovra_core::chat_group::{ShareTo, marks_in};
use sovra_core::file_index::{FileIndex, IndexCommand, IndexEvent, IndexStatus};
use sovra_core::group::{GroupId, MAX_SHARED_ARTIFACT_BYTES, Space};
use sovra_core::projects::{
    FileScope, JoinedProject, MAX_PROJECT_NAME, MAX_PROJECT_NOTE, PROJECT_RECORD, Project,
    ProjectBook, ProjectCommand, ProjectError, ProjectEvent, ProjectSource, SharedPiece,
    SourceKind, chat_piece, note_file_name, shared_text,
};
use sovra_core::{Command, Event, MemoryStore};
use tokio::sync::watch;

mod meetings;
mod recording;
pub(crate) use meetings::Meetings;
use meetings::Write;
mod chat;
pub(crate) use chat::Session as ProjectSession;
mod files;
pub(crate) mod live;
pub(crate) mod phone;
pub(crate) mod reader;
#[cfg(test)]
mod tests;

/// How long a reader waits for projects to be read at start before it refuses.
const OPEN_WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
const PAGE: usize = 100;
/// One file copied into a project.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Chats opened with a project that the recent list does not hold.
const MAX_LOADED_CHATS: usize = 200;
const NOT_OPEN: &str = "Sovra couldn't open your projects, so it is not reading saved details or folders yet. Wait a moment and try again.";
const NOT_SAVED: &str =
    "Your latest project changes could not be saved yet. Sovra keeps trying while it is open.";
const CHANGED_ELSEWHERE: &str =
    "This project was changed on another computer. It has been reloaded; make your change again.";

/// Who is reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Viewer {
    /// The person, on a page that shows everything they saved.
    Owner,
    /// A chat, by conversation ID.
    Chat(String),
    /// Work outside any chat: Code, or a question from someone in a group.
    Outside,
}

impl Viewer {
    fn session(&self) -> Option<&str> {
        match self {
            Self::Chat(session) => Some(session),
            Self::Owner | Self::Outside => None,
        }
    }
}

/// The projects as they are now. `None` until they are read; readers wait for
/// that, and refuse rather than guess when it does not happen.
#[derive(Debug, Clone)]
pub(crate) struct ProjectGate(watch::Sender<Option<Arc<ProjectBook>>>);

impl Default for ProjectGate {
    /// No projects: every chat reads what it always did.
    fn default() -> Self {
        Self(watch::Sender::new(Some(Arc::default())))
    }
}

impl ProjectGate {
    pub(crate) async fn book(&self) -> Result<Arc<ProjectBook>, String> {
        let mut changes = self.0.subscribe();
        let open = tokio::time::timeout(OPEN_WAIT, changes.wait_for(Option::is_some)).await;
        match open {
            Ok(Ok(book)) => book.clone().ok_or_else(|| NOT_OPEN.to_owned()),
            _ => Err(NOT_OPEN.to_owned()),
        }
    }

    pub(crate) fn current(&self) -> Option<Arc<ProjectBook>> {
        self.0.borrow().clone()
    }

    pub(crate) async fn files(&self, session: Option<&str>) -> Result<FileScope, String> {
        Ok(self.book().await?.files_for(session))
    }

    fn publish(&self, book: Option<ProjectBook>) {
        self.0.send_replace(book.map(Arc::new));
    }

    #[cfg(test)]
    pub(crate) fn set(&self, book: ProjectBook) {
        self.publish(Some(book));
    }

    /// The folder reader for one conversation.
    pub(crate) fn scoped(
        &self,
        reader: Option<&Arc<dyn sovra_core::file_index::IndexedFiles>>,
        session: Option<&str>,
    ) -> Option<Arc<dyn sovra_core::file_index::IndexedFiles>> {
        reader.map(|inner| {
            Arc::new(files::ScopedFiles {
                inner: inner.clone(),
                gate: self.clone(),
                session: session.map(str::to_owned),
            }) as Arc<dyn sovra_core::file_index::IndexedFiles>
        })
    }
}

/// Whether `viewer` may use something learned in `source`.
pub(crate) fn may_recall(book: &ProjectBook, viewer: &Viewer, source: &str) -> bool {
    matches!(viewer, Viewer::Owner) || book.may_recall(viewer.session(), source)
}

/// What the projects runtime needs from the rest of Sovra.
pub(crate) struct Services {
    pub(crate) store: Option<Arc<dyn MemoryStore>>,
    pub(crate) index: Option<Arc<dyn FileIndex>>,
    /// Folder changes that the person did not ask for by name in Knowledge.
    pub(crate) index_commands: Option<Sender<IndexCommand>>,
    pub(crate) commands: Sender<Command>,
    /// Where each project's own folder is made. `None` takes folders only.
    pub(crate) directory: Option<PathBuf>,
}

pub(crate) struct ProjectsRuntime {
    recorder: recording::Recorder,
    shared: Arc<Shared>,
    saves: Sender<Write>,
    saver: tokio::task::JoinHandle<()>,
    jobs: tokio::task::JoinSet<()>,
    /// Shares changes of live projects, once groups are there to share them with.
    live: Option<Arc<live::LiveSharing>>,
    handle: tokio::runtime::Handle,
}

struct Shared {
    gate: ProjectGate,
    services: Services,
    events: Sender<Event>,
    saves: Sender<Write>,
    /// Every change reads, edits and publishes the book under this lock.
    writing: std::sync::Mutex<()>,
    /// One change at a time is made and told to the window, so the window
    /// hears of changes in the order they happened.
    telling: Arc<tokio::sync::Mutex<()>>,
    /// The window has asked for its projects. Nothing is said about opening
    /// them before that.
    asked: std::sync::atomic::AtomicBool,
    /// Ends the wait before the next try: Sovra was unlocked, or is closing.
    wake: tokio::sync::Notify,
    /// Something in a live project waits to be shared.
    unshared: tokio::sync::Notify,
}

impl Shared {
    /// Waits before the next try. Says no when Sovra is closing.
    async fn try_again(&self) -> bool {
        if self.saves.is_closed() {
            return false;
        }
        let _ = tokio::time::timeout(RETRY, self.wake.notified()).await;
        true
    }

    fn asked(&self) -> bool {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn say(&self, event: ProjectEvent) {
        let _ = self.events.send(Event::Projects(event)).await;
    }

    async fn failed(&self, id: Option<&str>, message: String) {
        self.say(ProjectEvent::Failed {
            id: id.map(str::to_owned),
            message,
        })
        .await;
    }

    /// Applies one change at once, then queues what changed to be saved. In a live
    /// project it is also written down as something to share.
    fn apply(
        &self,
        change: impl FnOnce(&mut ProjectBook) -> Result<Vec<Project>, ProjectError>,
    ) -> Result<Vec<Project>, String> {
        self.apply_change(change, true)
    }

    /// As `apply`, for what came from a group. That is never shared by itself, neither
    /// back to that group nor on to another one.
    fn apply_from_group(
        &self,
        change: impl FnOnce(&mut ProjectBook) -> Result<Vec<Project>, ProjectError>,
    ) -> Result<Vec<Project>, String> {
        self.apply_change(change, false)
    }

    fn apply_change(
        &self,
        change: impl FnOnce(&mut ProjectBook) -> Result<Vec<Project>, ProjectError>,
        to_share: bool,
    ) -> Result<Vec<Project>, String> {
        let _writing = self
            .writing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(current) = self.gate.0.borrow().clone() else {
            return Err(NOT_OPEN.to_owned());
        };
        let mut next = (*current).clone();
        let mut changed = change(&mut next).map_err(|error| error.0)?;
        changed.retain(|project| {
            current
                .get(&project.id)
                .is_none_or(|old| old.revision != project.revision)
        });
        let mut waits = false;
        if to_share {
            for project in &mut changed {
                if let Some(before) = current.get(&project.id)
                    && let Some(marked) = next.mark_unshared(before)
                    // One step can touch a project twice; only its last state counts.
                    && marked.revision == project.revision
                {
                    *project = marked;
                    waits = true;
                }
            }
        }
        self.gate.publish(Some(next));
        if waits {
            // Only now. Woken any earlier, the one who shares it would find the book
            // as it was, go back to sleep, and the change would stay here unsaid.
            self.unshared.notify_one();
        }
        for project in &changed {
            let _ = self
                .saves
                .try_send(Write::Project(Box::new(project.clone())));
        }
        Ok(changed)
    }

    async fn run(
        &self,
        id: Option<&str>,
        change: impl FnOnce(&mut ProjectBook) -> Result<Vec<Project>, ProjectError>,
    ) -> bool {
        let _in_order = self.telling.lock().await;
        self.report_change(id, self.apply(change)).await
    }

    async fn report_change(&self, id: Option<&str>, result: Result<Vec<Project>, String>) -> bool {
        match result {
            Ok(changed) => {
                for (at, project) in changed.iter().enumerate() {
                    // One step can touch a project twice; only its final state
                    // is worth telling.
                    if changed[at + 1..].iter().any(|later| later.id == project.id) {
                        continue;
                    }
                    self.say(ProjectEvent::Changed(Box::new(project.clone())))
                        .await;
                }
                true
            }
            Err(message) => {
                self.failed(id, message).await;
                // The window may have shown the change already. It gets the
                // projects as they really are.
                let book = self.gate.0.borrow().clone();
                if let Some(book) = book {
                    self.say(ProjectEvent::Loaded(book.all().to_vec())).await;
                }
                false
            }
        }
    }

    /// The project's own folder, made private to this account.
    fn home(&self, id: &str) -> Result<PathBuf, String> {
        if !sovra_core::projects::valid_id(id) {
            return Err("This project is no longer here.".into());
        }
        let directory = self
            .services
            .directory
            .as_ref()
            .ok_or("Files can't be added in this session. Add a folder instead.")?;
        crate::private_storage::private_directory(directory)?;
        let home = directory.join(id);
        crate::private_storage::private_directory(&home)?;
        std::fs::canonicalize(&home).map_err(|error| reason(&error))
    }

    /// Adds, then says what came of a note by itself.
    async fn add(self: Arc<Self>, id: String, request: Request) {
        let note = matches!(request, Request::Note { .. });
        let kept = self.clone().add_now(id.clone(), request).await;
        if note {
            self.say(ProjectEvent::NoteAnswered { id, kept }).await;
        }
    }

    async fn refresh_source(&self, id: &str, path: &Path) -> Result<(), String> {
        let book = self.gate.book().await?;
        let root = book.refresh_root(id, path).map_err(|error| error.0)?;
        let Some(index) = &self.services.index_commands else {
            return Err(
                "File search is unavailable in this session. Reopen Sovra and try again.".into(),
            );
        };
        // One missing copy must not mark every other note in its folder as failed.
        if path != root
            && !tokio::fs::symlink_metadata(path)
                .await
                .is_ok_and(|info| info.is_file())
        {
            return Err("This copy is missing or could not be read. Add it again.".into());
        }
        let report = |status| {
            self.events.send(Event::FileIndex(IndexEvent::RootRequest {
                path: root.to_path_buf(),
                status,
            }))
        };
        let _ = report(IndexStatus::Pending).await;
        // An attachment may have moved or become a link since it was saved.
        // Never follow it to a different folder. Recheck the book after IO.
        if !tokio::fs::canonicalize(root)
            .await
            .is_ok_and(|resolved| resolved == root)
        {
            let _ = report(IndexStatus::Failed).await;
            return Err(
                "This item moved or could not be read. Check its location and try again.".into(),
            );
        }
        let current = self.gate.book().await;
        if !current
            .as_ref()
            .is_ok_and(|book| book.refresh_root(id, path).ok() == Some(root))
        {
            let _ = report(IndexStatus::Failed).await;
            return Err(
                "This project changed. Check which items are switched on and try again.".into(),
            );
        }
        // Sending a public FileIndex command would also connect this root
        // to ordinary chats. Only the project's private queue may see it.
        if index
            .try_send(IndexCommand::AddRoot {
                path: root.to_path_buf(),
            })
            .is_err()
        {
            let _ = report(IndexStatus::Failed).await;
            return Err("File search is busy or stopped. Please try again.".into());
        }
        Ok(())
    }

    /// Checks and copies on a blocking worker, then adds what worked.
    /// Whether anything was added.
    async fn add_now(self: Arc<Self>, id: String, request: Request) -> bool {
        let worker = self.clone();
        let for_id = id.clone();
        let prepared = tokio::task::spawn_blocking(move || worker.prepare(&for_id, request)).await;
        let prepared = match prepared {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(message)) => {
                self.failed(Some(&id), message).await;
                return false;
            }
            Err(error) => {
                tracing::error!(%error, "adding to a project stopped");
                let message = "Adding stopped unexpectedly. Try again.".to_owned();
                self.failed(Some(&id), message).await;
                return false;
            }
        };
        let Prepared {
            home,
            sources,
            problems,
        } = prepared;
        let added = sources.len();
        if added > 0 {
            let folders = roots_to_read(home.as_deref(), &sources);
            let copies: Vec<PathBuf> = sources
                .iter()
                .filter(|source| source.kind != SourceKind::Folder)
                .map(|source| source.path.clone())
                .collect();
            // The project claims the folders before they are connected, so no
            // other chat can read one in between.
            if !self
                .run(Some(&id), |book| {
                    book.add_sources(&id, home.as_deref(), sources, crate::now())
                        .map(|project| vec![project])
                })
                .await
            {
                let _ = tokio::task::spawn_blocking(move || {
                    for copy in copies {
                        let _ = std::fs::remove_file(copy);
                    }
                })
                .await;
                return false;
            }
            if let Some(index) = &self.services.index_commands {
                for path in folders {
                    let _ = index.send(IndexCommand::AddRoot { path }).await;
                }
            }
        }
        self.say(ProjectEvent::Added {
            id,
            added,
            problems,
        })
        .await;
        added > 0
    }

    fn prepare(&self, id: &str, request: Request) -> Result<Prepared, String> {
        let mut prepared = Prepared::default();
        match request {
            Request::Note { title, text } => {
                if text.trim().is_empty() {
                    return Err("Write something in the note first.".into());
                }
                if text.chars().count() > MAX_PROJECT_NOTE {
                    return Err("This note is too long. Save it as a file and add that.".into());
                }
                let home = self.home(id)?;
                let title = if title.trim().is_empty() {
                    sovra_core::projects::note_title(&text)
                } else {
                    title
                };
                let path = free_path(&home, &note_file_name(&title))?;
                if let Err(error) = std::fs::write(&path, text) {
                    let _ = std::fs::remove_file(&path);
                    return Err(reason(&error));
                }
                prepared.sources.push(own(path, SourceKind::Note));
                prepared.home = Some(home);
            }
            Request::Paths(paths) => {
                let connected: Vec<PathBuf> = match &self.services.index {
                    Some(index) => index
                        .list()
                        .map_err(|error| error.to_string())?
                        .into_iter()
                        .map(|root| root.path)
                        .collect(),
                    None => Vec::new(),
                };
                for path in paths {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    match self.take(id, &path, &connected, &mut prepared) {
                        Ok(source) => prepared.sources.push(source),
                        Err(why) => prepared.problems.push(format!("{name}: {why}")),
                    }
                }
            }
        }
        Ok(prepared)
    }

    fn take(
        &self,
        id: &str,
        path: &Path,
        connected: &[PathBuf],
        prepared: &mut Prepared,
    ) -> Result<ProjectSource, String> {
        let path = std::fs::canonicalize(path).map_err(|error| reason(&error))?;
        let details = std::fs::metadata(&path).map_err(|error| reason(&error))?;
        if details.is_dir() {
            if path.parent().is_none() {
                return Err("This is the whole computer. Choose one folder.".into());
            }
            let claimed = self
                .gate
                .0
                .borrow()
                .as_ref()
                .is_some_and(|book| !book.files_for(None).allows_root(&path));
            // Already read by every chat: on its own, or inside a connected folder.
            let shared = !claimed
                && connected.iter().any(|root| {
                    path.starts_with(root)
                        && self
                            .gate
                            .0
                            .borrow()
                            .as_ref()
                            .is_some_and(|book| book.files_for(None).allows_root(root))
                });
            return Ok(ProjectSource {
                path,
                kind: SourceKind::Folder,
                on: true,
                shared,
            });
        }
        if !details.is_file() {
            return Err("Only files and folders can be added.".into());
        }
        if details.len() > MAX_FILE_BYTES {
            return Err("It is larger than 512 MB. Add the folder it is in instead.".into());
        }
        let home = match &prepared.home {
            Some(home) => home.clone(),
            None => self.home(id)?,
        };
        let name = path
            .file_name()
            .ok_or("It has no name.")?
            .to_string_lossy()
            .into_owned();
        let copy = free_path(&home, &name)?;
        if let Err(error) = std::fs::copy(&path, &copy) {
            let _ = std::fs::remove_file(&copy);
            return Err(reason(&error));
        }
        prepared.home = Some(home);
        Ok(own(copy, SourceKind::File))
    }

    /// Disconnects a folder nothing uses any more, and puts a copied file away.
    async fn let_go(&self, source: ProjectSource) {
        let still_used = self
            .gate
            .0
            .borrow()
            .as_ref()
            .is_none_or(|book| book.uses_folder(&source.path));
        if still_used {
            return;
        }
        if source.kind == SourceKind::Folder {
            if source.shared {
                return;
            }
            let Some(index) = self.services.index.clone() else {
                return;
            };
            let roots = tokio::task::spawn_blocking(move || index.list()).await;
            if let Ok(Ok(roots)) = roots
                && let Some(root) = roots.into_iter().find(|root| root.path == source.path)
            {
                let remove = IndexCommand::Remove { root_id: root.id };
                let _ = self
                    .services
                    .commands
                    .send(Command::FileIndex(remove))
                    .await;
            }
            return;
        }
        // Words a person wrote are moved aside, not erased. Hidden folders are not read.
        let _ = tokio::task::spawn_blocking(move || {
            let home = source.path.parent()?;
            let aside = home.join(sovra_core::file_index::REMOVED_FOLDER);
            crate::private_storage::private_directory(&aside).ok()?;
            let name = source.path.file_name()?.to_string_lossy().into_owned();
            let kept = free_path(&aside, &name).ok()?;
            if std::fs::rename(&source.path, &kept).is_err() {
                // The name was taken for nothing.
                let _ = std::fs::remove_file(&kept);
            }
            Some(())
        })
        .await;
    }

    /// Reads the project's switched-on notes, and the saved work and chats the person
    /// ticked, into the text a group would receive.
    async fn prepare_share(self: Arc<Self>, id: String, request: u64, ticked: Ticked) {
        match self.share_text(&id, &ticked).await {
            Ok(text) => {
                self.say(ProjectEvent::ShareReady { id, request, text })
                    .await;
            }
            Err(message) => self.failed(Some(&id), message).await,
        }
    }

    async fn share_text(&self, id: &str, ticked: &Ticked) -> Result<String, String> {
        const UNREADABLE: &str = "Part of this project could not be read. Nothing was shared.";
        const NOT_SEEN: &str = "A chat you ticked was written with what these people may not \
            have seen. Nothing was shared. Look at the chats again and tick it if you still \
            want to send it.";
        let book = self.gate.book().await?;
        let project = book
            .get(id)
            .filter(|project| project.is_active())
            .ok_or("This project is no longer here.")?;
        let mut notes = Vec::new();
        for source in &project.sources {
            // What came from the group is the group's already.
            let from_group = project
                .joined
                .as_ref()
                .is_some_and(|joined| joined.note == source.path);
            if source.kind != SourceKind::Note || from_group || !source.on {
                continue;
            }
            let metadata = tokio::fs::symlink_metadata(&source.path)
                .await
                .map_err(|_| UNREADABLE)?;
            if !metadata.is_file()
                || metadata.len() > MAX_SHARED_ARTIFACT_BYTES as u64
                || source.path.parent() != project.home.as_deref()
            {
                return Err(UNREADABLE.into());
            }
            let text = tokio::fs::read_to_string(&source.path)
                .await
                .map_err(|_| UNREADABLE)?;
            notes.push(SharedPiece {
                title: source.label(),
                text,
            });
        }
        let (mut saved, mut spoken) = (Vec::new(), Vec::new());
        if let Some(store) = &self.services.store {
            if ticked.saved || !ticked.anyway.is_empty() {
                // A personal link grants this project's chats read access only.
                // Group snapshots may include work created in the project's chats.
                saved = store
                    .list_artifacts()
                    .await
                    .map_err(|_| UNREADABLE)?
                    .into_iter()
                    .filter(|artifact| project.chats.contains(&artifact.source.session_id))
                    .filter(|artifact| {
                        ticked.anyway.contains(&artifact.id)
                            || (ticked.saved && ticked.to.have_seen(artifact.source.from_group()))
                    })
                    .map(|artifact| SharedPiece {
                        title: artifact.title,
                        text: artifact.content,
                    })
                    .collect();
            }
            let more = (ticked.anyway.iter()).filter(|chat| !ticked.chats.contains(chat));
            for chat in
                (ticked.chats.iter().chain(more)).filter(|chat| project.chats.contains(chat))
            {
                let thread = store.chat_thread(chat).await.map_err(|_| UNREADABLE)?;
                let thread = thread
                    .filter(sovra_core::ChatThread::is_active)
                    .ok_or(UNREADABLE)?;
                let seen = (marks_in(&thread.messages).into_iter())
                    .all(|from| ticked.to.have_seen(Some(from)));
                // It came to hold such words after the page showed it among the others.
                if !seen && !ticked.anyway.contains(chat) {
                    return Err(NOT_SEEN.into());
                }
                spoken.push(chat_piece(&thread, &ticked.person));
            }
        }
        shared_text(project, ticked.board, &notes, &saved, &spoken).map_err(|error| error.0)
    }

    /// Keeps what a group shared as a note in a project of this computer's own.
    async fn join(
        self: Arc<Self>,
        id: String,
        name: String,
        by: String,
        (group, space): (GroupId, Space),
        version: String,
        text: String,
    ) {
        if text.trim().is_empty() || text.len() > MAX_SHARED_ARTIFACT_BYTES {
            return self
                .failed(Some(&id), "This shared project could not be added.".into())
                .await;
        }
        // The name is another person's: it is made to fit, not refused.
        let name: String = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_PROJECT_NAME)
            .collect();
        let name = if name.is_empty() {
            "Shared project".to_owned()
        } else {
            name
        };
        // An add running in the background must not take the last slot
        // between checking for room and keeping the person's changed copy.
        let in_order = self.telling.lock().await;
        let known = match self.gate.book().await {
            Ok(book) => {
                let known = book.get(&id).cloned();
                // Nothing is written for a project that cannot be made.
                if known.is_none()
                    && let Err(error) = ProjectBook::clone(&book).create(&id, &name, crate::now())
                {
                    return self.failed(Some(&id), error.0).await;
                }
                known
            }
            Err(message) => return self.failed(Some(&id), message).await,
        };
        if known.as_ref().is_some_and(|project| !project.is_active()) {
            // Nothing is written into a project that was put away.
            return self
                .failed(
                    Some(&id),
                    "This project was deleted. Restore it under Recently deleted first.".into(),
                )
                .await;
        }
        if let Some(why) = known.as_ref().and_then(|known| known.cannot_take(group)) {
            return self.failed(Some(&id), why.words().into()).await;
        }
        let fresh = known.is_none();
        let worker = self.clone();
        let for_id = id.clone();
        let written = tokio::task::spawn_blocking(move || {
            let home = worker.home(&for_id)?;
            let previous = known.as_ref().and_then(|project| {
                let joined = project.joined.as_ref()?;
                let source = project.sources.iter().find(|s| s.path == joined.note)?;
                Some((project, joined, source.on))
            });
            let mut kept = None;
            let note = if let Some((project, joined, on)) = previous {
                // Never overwrite an unreadable copy or follow a link.
                if joined.note.parent() != Some(home.as_path()) {
                    return Err(
                        "This shared note moved. Check its location and try again.".to_owned()
                    );
                }
                let edited = match std::fs::symlink_metadata(&joined.note) {
                    Ok(info) if info.is_file() => {
                        let bytes = std::fs::read(&joined.note).map_err(|error| reason(&error))?;
                        fingerprint(&bytes) != joined.written
                    }
                    Ok(_) => return Err("This shared note is no longer a file.".to_owned()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                    Err(error) => return Err(reason(&error)),
                };
                if edited {
                    project.ensure_source_space().map_err(|error| error.0)?;
                    let own = free_path(&home, &note_file_name("My changed copy"))?;
                    if let Err(error) = std::fs::rename(&joined.note, &own) {
                        let _ = std::fs::remove_file(&own);
                        return Err(reason(&error));
                    }
                    kept = Some(ProjectSource {
                        path: own,
                        kind: SourceKind::Note,
                        on,
                        shared: false,
                    });
                }
                joined.note.clone()
            } else {
                if let Some(project) = &known {
                    project.ensure_source_space().map_err(|error| error.0)?;
                }
                free_path(&home, &note_file_name(&format!("From {by}")))?
            };
            if let Err(error) = std::fs::write(&note, &text) {
                if let Some(own) = kept {
                    let _ = std::fs::rename(own.path, &note);
                } else if previous.is_none() {
                    let _ = std::fs::remove_file(&note);
                    if fresh {
                        let _ = std::fs::remove_dir(&home);
                    }
                }
                return Err(reason(&error));
            }
            let joined = JoinedProject {
                shared: version,
                by,
                note,
                written: fingerprint(text.as_bytes()),
            };
            Ok((home, joined, kept))
        })
        .await;
        let (home, joined, kept) = match written {
            Ok(Ok(written)) => written,
            Ok(Err(message)) => return self.failed(Some(&id), message).await,
            Err(error) => {
                tracing::error!(%error, "adding a shared project stopped");
                return self
                    .failed(Some(&id), "Adding stopped unexpectedly. Try again.".into())
                    .await;
            }
        };
        let root = home.clone();
        let new_note = joined.note.clone();
        let result = self.apply(|book| {
            let mut changed = Vec::new();
            if fresh {
                changed.push(book.create(&id, &name, crate::now())?);
            }
            changed.push(book.set_joined(&id, &home, joined, crate::now())?);
            changed.push(book.set_copied_from(&id, group, space, crate::now())?);
            if let Some(own) = kept {
                changed.push(book.add_sources(&id, None, vec![own], crate::now())?);
            }
            Ok(changed)
        });
        let added = self.report_change(Some(&id), result).await;
        drop(in_order);
        if !added && fresh {
            // Nothing is left behind for a project that was not made.
            let _ = tokio::fs::remove_file(&new_note).await;
            let _ = tokio::fs::remove_dir(&root).await;
        }
        if added && let Some(index) = &self.services.index_commands {
            let _ = index.send(IndexCommand::AddRoot { path: root }).await;
        }
    }

    async fn load_chats(self: Arc<Self>, id: String) {
        let Some(store) = self.services.store.clone() else {
            return;
        };
        let chats: Vec<String> = match self.gate.book().await {
            Ok(book) => book.get(&id).map_or_else(Vec::new, |project| {
                project
                    .chats
                    .iter()
                    .rev()
                    .take(MAX_LOADED_CHATS)
                    .cloned()
                    .collect()
            }),
            Err(message) => return self.failed(Some(&id), message).await,
        };
        let mut threads = Vec::new();
        for chat in chats {
            match store.chat_thread(&chat).await {
                Ok(Some(thread)) => threads.push(thread),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not read a project's chat");
                    let message = "Some of this project's chats could not be opened. Try again.";
                    self.failed(Some(&id), message.into()).await;
                    break;
                }
            }
        }
        if !threads.is_empty() {
            let _ = self.events.send(Event::ChatHistoryLoaded { threads }).await;
        }
    }
}

enum Request {
    Paths(Vec<PathBuf>),
    Note { title: String, text: String },
}

/// What the person ticked for a one-time copy, and whom it is for.
struct Ticked {
    person: String,
    to: ShareTo,
    board: bool,
    saved: bool,
    chats: Vec<String>,
    /// Chats and saved work that go although `to` may not have seen their words.
    anyway: BTreeSet<String>,
}

#[derive(Default)]
struct Prepared {
    home: Option<PathBuf>,
    sources: Vec<ProjectSource>,
    problems: Vec<String>,
}

fn own(path: PathBuf, kind: SourceKind) -> ProjectSource {
    ProjectSource {
        path,
        kind,
        on: true,
        shared: false,
    }
}

fn roots_to_read(home: Option<&Path>, sources: &[ProjectSource]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = sources
        .iter()
        .filter(|source| source.kind == SourceKind::Folder)
        .map(|source| source.path.clone())
        .collect();
    if sources
        .iter()
        .any(|source| source.kind != SourceKind::Folder)
    {
        roots.extend(home.map(Path::to_path_buf));
    }
    roots
}

fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "It is no longer there.".into(),
        std::io::ErrorKind::PermissionDenied => "This computer won't let Sovra read it.".into(),
        std::io::ErrorKind::StorageFull => "There is no room left on this computer.".into(),
        _ => format!("It could not be read ({error})."),
    }
}

/// A path in `folder` nothing uses yet: `quote.pdf`, then `quote (2).pdf`.
fn fingerprint(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sovra_core::group::OpHash(sha2::Sha256::digest(bytes).into()).to_hex()
}

fn free_path(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let given = Path::new(name);
    let stem = given
        .file_stem()
        .map_or_else(|| "File".into(), |stem| stem.to_string_lossy().into_owned());
    let end = given
        .extension()
        .map_or_else(String::new, |end| format!(".{}", end.to_string_lossy()));
    for number in 1..1_000 {
        let path = folder.join(if number == 1 {
            name.to_owned()
        } else {
            format!("{stem} ({number}){end}")
        });
        // Made empty here and now, so two adds at once never choose the same.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(reason(&error)),
        }
    }
    Err("There are too many files with this name.".into())
}

impl ProjectsRuntime {
    /// `gate` is the one every reader already holds; it closes here and opens
    /// once the saved projects are read.
    pub(crate) fn start(
        gate: ProjectGate,
        services: Services,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (saves, queue) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            gate,
            services,
            events,
            saves: saves.clone(),
            writing: std::sync::Mutex::new(()),
            telling: Arc::default(),
            asked: std::sync::atomic::AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
            unshared: tokio::sync::Notify::new(),
        });
        if shared.services.store.is_some() {
            shared.gate.publish(None);
        }
        let saver = handle.spawn(keep_saved(shared.clone(), queue));
        let mut jobs = tokio::task::JoinSet::new();
        let recorder = recording::Recorder::new(shared.clone(), &mut jobs, handle);
        Self {
            shared,
            saves,
            recorder,
            saver,
            jobs,
            live: None,
            handle: handle.clone(),
        }
    }

    /// Tells the window what is saved, now or as soon as it has been read.
    async fn load(&self) {
        self.shared
            .asked
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let open = self.shared.gate.0.borrow().clone();
        if let Some(book) = open {
            self.shared
                .say(ProjectEvent::Loaded(book.all().to_vec()))
                .await;
        }
        self.recorder.refresh();
    }

    /// Returns once the change holds for everything that runs after it.
    pub(crate) async fn handle(
        &mut self,
        command: ProjectCommand,
        artifacts: &crate::artifacts::ArtifactRuntime,
    ) {
        while self.jobs.try_join_next().is_some() {}
        if command == ProjectCommand::Load {
            return self.load().await;
        }
        if !matches!(
            &command,
            ProjectCommand::SaveMeeting { .. }
                | ProjectCommand::Recording(_)
                | ProjectCommand::ReadSource { .. }
        ) && let Err(message) = self.shared.gate.book().await
        {
            return self.shared.failed(None, message).await;
        }
        let shared = self.shared.clone();
        let now = crate::now();
        match command {
            ProjectCommand::Recording(action) => {
                self.recorder.handle(action, shared, &self.handle).await;
            }
            ProjectCommand::Load => {}
            ProjectCommand::Create { id, name, chat } => {
                shared
                    .run(Some(&id), |book| {
                        let mut changed = vec![book.create(&id, &name, now)?];
                        if let Some(chat) = chat {
                            changed.extend(book.add_chat(&id, &chat, now)?);
                        }
                        Ok(changed)
                    })
                    .await;
            }
            ProjectCommand::Rename { id, name } => {
                shared
                    .run(Some(&id), |book| Ok(vec![book.rename(&id, &name, now)?]))
                    .await;
            }
            ProjectCommand::SetArtifactLink {
                id,
                artifact_id,
                linked,
            } => {
                // Load the artifact library before acquiring the project write
                // lock so an unloaded or busy library never causes a lock error.
                let held = artifacts.library().await;
                let Some(library) = held.as_ref() else {
                    shared
                        .failed(
                            Some(&id),
                            "Artifacts couldn’t be opened on this computer.".into(),
                        )
                        .await;
                    return;
                };
                // A retry may already have succeeded. Acknowledge it without
                // queuing another write or leaving the confirmation pending.
                let _in_order = shared.telling.lock().await;
                let mut result = shared.apply(|book| {
                    Ok(vec![
                        crate::artifacts::ArtifactRuntime::set_project_link_in(
                            library,
                            book,
                            &id,
                            &artifact_id,
                            linked,
                            None,
                            now,
                        )?,
                    ])
                });
                drop(held);
                if let Ok(changed) = &mut result
                    && changed.is_empty()
                    && let Some(current) = shared.gate.current()
                    && let Some(project) = current.get(&id)
                {
                    changed.push(project.clone());
                }
                shared.report_change(Some(&id), result).await;
            }
            ProjectCommand::SetCodeLink { id, folder, linked } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.set_code_link(&id, &folder, linked, now)?])
                    })
                    .await;
            }
            ProjectCommand::SetAbout { id, about } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.set_about(&id, &about, now)?])
                    })
                    .await;
            }
            ProjectCommand::SaveMeeting { id, meeting } => {
                let meetings = self.meetings();
                self.jobs.spawn_on(
                    async move {
                        let meeting_id = meeting.id.clone();
                        let event = match meetings.save(id.clone(), meeting).await {
                            Ok((_, added)) => ProjectEvent::MeetingSaved {
                                id,
                                meeting_id,
                                added,
                            },
                            Err(message) => ProjectEvent::MeetingSaveFailed {
                                id,
                                meeting_id,
                                message,
                            },
                        };
                        shared.say(event).await;
                    },
                    &self.handle,
                );
            }
            ProjectCommand::Board {
                id,
                board_id,
                revision,
                action,
            } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.change_board_in(
                            &id,
                            board_id.as_deref(),
                            revision,
                            action,
                            now,
                        )?])
                    })
                    .await;
            }
            ProjectCommand::CreateBoard {
                id,
                board_id,
                name,
                color_index,
            } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.create_board(
                            &id,
                            &board_id,
                            &name,
                            color_index,
                            now,
                        )?])
                    })
                    .await;
            }
            ProjectCommand::RenameBoard {
                id,
                board_id,
                name,
                color_index,
            } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.rename_board(
                            &id,
                            &board_id,
                            &name,
                            color_index,
                            now,
                        )?])
                    })
                    .await;
            }
            ProjectCommand::DeleteBoard { id, board_id } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.delete_board(&id, &board_id, now)?])
                    })
                    .await;
            }
            ProjectCommand::MoveCardToBoard {
                id,
                from_board,
                revision,
                card_id,
                to_board,
                column,
            } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.move_card_to_board(
                            &id,
                            &from_board,
                            revision,
                            card_id,
                            &to_board,
                            column,
                            now,
                        )?])
                    })
                    .await;
            }
            ProjectCommand::ReadSource {
                id,
                path,
                request,
                page,
            } => {
                self.jobs.spawn_on(
                    async move {
                        let result = shared.read_source(&id, &path, *page).await.map(Box::new);
                        shared
                            .say(ProjectEvent::SourceRead {
                                id,
                                path,
                                request,
                                result,
                            })
                            .await;
                    },
                    &self.handle,
                );
            }
            ProjectCommand::RefreshSource { id, path } => {
                self.jobs.spawn_on(
                    async move {
                        if let Err(message) = shared.refresh_source(&id, &path).await {
                            shared.failed(Some(&id), message).await;
                        }
                    },
                    &self.handle,
                );
            }
            ProjectCommand::SetSourceOn { id, path, on } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.set_source_on(&id, &path, on, now)?])
                    })
                    .await;
            }
            ProjectCommand::RemoveSource { id, path } => {
                let mut removed = None;
                shared
                    .run(Some(&id), |book| {
                        let (project, source) = book.remove_source(&id, &path, now)?;
                        removed = Some(source);
                        Ok(vec![project])
                    })
                    .await;
                if let Some(source) = removed {
                    self.jobs
                        .spawn_on(async move { shared.let_go(source).await }, &self.handle);
                }
            }
            ProjectCommand::AddChat { id, session_id } => {
                shared
                    .run(Some(&id), |book| book.add_chat(&id, &session_id, now))
                    .await;
            }
            ProjectCommand::RemoveChat { session_id } => {
                shared
                    .run(None, |book| Ok(book.remove_chat(&session_id, now)))
                    .await;
            }
            ProjectCommand::ShareWaiting => {
                shared
                    .run(None, |book| Ok(book.try_sharing_again(now)))
                    .await;
                shared.unshared.notify_one();
            }
            ProjectCommand::StopSharing { id, place } => {
                shared
                    .run(Some(&id), |book| {
                        Ok(vec![book.forget_shared_place(
                            &id,
                            place.as_deref(),
                            now,
                        )?])
                    })
                    .await;
            }
            ProjectCommand::Delete { id } => {
                self.recorder.cancel_for(&id);
                shared
                    .run(Some(&id), |book| Ok(vec![book.delete(&id, now)?]))
                    .await;
                self.recorder.refresh();
            }
            ProjectCommand::Restore { id } => {
                shared
                    .run(Some(&id), |book| Ok(vec![book.restore(&id, now)?]))
                    .await;
                self.recorder.refresh();
            }
            ProjectCommand::AddPaths { id, paths } => {
                self.jobs
                    .spawn_on(shared.add(id, Request::Paths(paths)), &self.handle);
            }
            ProjectCommand::AddNote { id, title, text } => {
                self.jobs
                    .spawn_on(shared.add(id, Request::Note { title, text }), &self.handle);
            }
            ProjectCommand::PrepareShare {
                id,
                request,
                board,
                person,
                to,
                saved,
                chats,
                anyway,
            } => {
                let ticked = Ticked {
                    person,
                    to,
                    board,
                    saved,
                    chats,
                    anyway,
                };
                self.jobs
                    .spawn_on(shared.prepare_share(id, request, ticked), &self.handle);
            }
            ProjectCommand::Join {
                id,
                name,
                by,
                from,
                shared: version,
                text,
            } => shared.join(id, name, by, from, version, text).await,
            ProjectCommand::LoadChats { id } => {
                self.jobs.spawn_on(shared.load_chats(id), &self.handle);
            }
        }
    }

    /// The person connected folders in Knowledge, for every chat. A project
    /// that already used one stops keeping it to itself.
    pub(crate) fn connected(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let shared = self.shared.clone();
        self.jobs.spawn_on(
            async move {
                let found = tokio::task::spawn_blocking(move || {
                    paths
                        .into_iter()
                        .filter_map(|path| std::fs::canonicalize(path).ok())
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                if shared.gate.book().await.is_ok() {
                    shared
                        .run(None, |book| Ok(book.share_folders(&found, crate::now())))
                        .await;
                }
            },
            &self.handle,
        );
    }

    pub(crate) async fn stop(&mut self) {
        self.recorder.shutdown().await;
        self.jobs.abort_all();
        while self.jobs.join_next().await.is_some() {}
        self.saves.close();
        self.shared.wake.notify_one();
        let _ = tokio::time::timeout(Duration::from_secs(10), &mut self.saver).await;
    }

    /// For when Sovra is unlocked: the projects can be read now.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = Arc::downgrade(&self.shared);
        move || {
            if let Some(shared) = shared.upgrade() {
                shared.wake.notify_one();
            }
        }
    }
}

impl Drop for ProjectsRuntime {
    fn drop(&mut self) {
        self.saver.abort();
    }
}

async fn read_all(store: &dyn MemoryStore) -> Result<Vec<Project>, String> {
    let mut projects = Vec::new();
    loop {
        let page = store
            .list_records(PROJECT_RECORD, projects.len(), PAGE)
            .await
            .map_err(|error| error.to_string())?;
        let last = page.len() < PAGE;
        for row in page {
            projects.push(Project::from_row(&row).map_err(|error| error.0)?);
        }
        if last {
            return Ok(projects);
        }
    }
}

/// Reads the saved projects, trying until it works or Sovra closes, and opens the gate.
async fn open(shared: &Shared, store: &dyn MemoryStore) {
    let mut told = false;
    loop {
        match read_all(store).await {
            Ok(projects) => {
                shared
                    .gate
                    .publish(Some(ProjectBook::new(projects.clone())));
                if shared.asked() {
                    shared.say(ProjectEvent::Loaded(projects)).await;
                }
                return;
            }
            Err(error) => {
                tracing::error!(%error, "saved projects could not be read");
                if !told && shared.asked() {
                    told = true;
                    shared.failed(None, NOT_OPEN.into()).await;
                }
                if !shared.try_again().await {
                    return;
                }
            }
        }
    }
}

enum Saved {
    Yes,
    /// Another computer saved a different change first.
    Conflict,
    Later,
}

async fn save(store: &dyn MemoryStore, project: &Project) -> Saved {
    let row = match project.row() {
        Ok(row) => row,
        Err(error) => {
            tracing::error!(%error, "a project could not be written");
            return Saved::Conflict;
        }
    };
    let Err(error) = store.save_record(&row, project.revision - 1).await else {
        return Saved::Yes;
    };
    match store.record(PROJECT_RECORD, &project.id).await {
        // The write landed but its answer was lost.
        Ok(Some(json)) if json == row.record_json => Saved::Yes,
        Ok(Some(json))
            if Project::from_row(&json)
                .is_ok_and(|known| known.revision + 1 != project.revision) =>
        {
            Saved::Conflict
        }
        _ => {
            tracing::warn!(%error, "a project could not be saved yet");
            Saved::Later
        }
    }
}

async fn keep_saved(shared: Arc<Shared>, queue: Receiver<Write>) {
    let store = shared.services.store.clone();
    if let Some(store) = &store {
        open(&shared, store.as_ref()).await;
    }
    while let Ok(write) = queue.recv().await {
        let project = match write {
            Write::Edit(pending) => {
                pending.complete(&shared).await;
                continue;
            }
            Write::Project(project) => project,
        };
        let Some(store) = &store else { continue };
        let mut told = false;
        loop {
            match save(store.as_ref(), &project).await {
                Saved::Yes => break,
                Saved::Conflict => {
                    while queue.try_recv().is_ok() {}
                    shared.gate.publish(None);
                    open(&shared, store.as_ref()).await;
                    shared
                        .failed(Some(&project.id), CHANGED_ELSEWHERE.into())
                        .await;
                    break;
                }
                Saved::Later => {
                    if !told {
                        told = true;
                        shared.failed(Some(&project.id), NOT_SAVED.into()).await;
                    }
                    if !shared.try_again().await {
                        break;
                    }
                }
            }
        }
    }
}
