//! Ordered, durable Code sessions. Project IO never runs on the UI or command loop.

mod instructions;
mod store;

use std::path::PathBuf;

use async_channel::Sender;
use sovra_core::{
    Event,
    code::{
        CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode, default_session_title,
        normalize_session_title,
    },
};

use store::{Book, Store};

/// The composition root chooses where Code sessions are kept.
#[derive(Debug, Clone)]
pub struct CodeConfig {
    pub directory: PathBuf,
}

pub(crate) struct CodeRuntime {
    commands: Sender<CodeCommand>,
    task: tokio::task::JoinHandle<()>,
}

impl CodeRuntime {
    pub(crate) fn start(
        config: Option<CodeConfig>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, incoming) = async_channel::unbounded();
        let task = handle.spawn(async move {
            let mut actor = Actor {
                config,
                store: None,
                book: Book::default(),
                events,
            };
            while let Ok(command) = incoming.recv().await {
                let draft_session = match &command {
                    CodeCommand::SaveDraft { session_id, .. } => Some(session_id.clone()),
                    _ => None,
                };
                if let Err(message) = actor.handle(command).await {
                    actor
                        .emit(match draft_session {
                            Some(session_id) => CodeEvent::DraftFailed {
                                session_id,
                                message,
                            },
                            None => CodeEvent::Error(message),
                        })
                        .await;
                }
            }
        });
        Self { commands, task }
    }

    pub(crate) fn send(&self, command: CodeCommand) {
        let _ = self.commands.try_send(command);
    }

    pub(crate) async fn stop(&mut self) {
        self.commands.close();
        // Drain accepted edits before releasing the single-writer lock.
        let _ = (&mut self.task).await;
    }
}

impl Drop for CodeRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Actor {
    config: Option<CodeConfig>,
    store: Option<Store>,
    book: Book,
    events: Sender<Event>,
}

impl Actor {
    async fn emit(&self, event: CodeEvent) {
        let _ = self.events.send(Event::Code(event)).await;
    }

    async fn initialize(&mut self) -> Result<(), String> {
        if self.store.is_some() {
            return Ok(());
        }
        let directory = self
            .config
            .as_ref()
            .ok_or("Code session storage is unavailable. Restart Sovra to open a project.")?
            .directory
            .clone();
        let (store, mut book) = tokio::task::spawn_blocking(move || Store::open(directory))
            .await
            .map_err(|_| "Could not start Code session storage.")??;
        // Never restore an elevation before the session's real sandbox is active.
        for session in &mut book.sessions {
            session.mode = session.mode.effective(false);
        }
        self.book = book;
        self.store = Some(store);
        Ok(())
    }

    async fn save(&mut self, next: Book) -> Result<(), String> {
        let store = self
            .store
            .as_ref()
            .ok_or("Code session storage is unavailable.")?;
        store.save(&next).await?;
        self.book = next;
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.book
            .sessions
            .iter()
            .position(|session| session.id == id)
            .ok_or_else(|| {
                "This Code session no longer exists. Reload the session list.".to_owned()
            })
    }

    async fn handle(&mut self, command: CodeCommand) -> Result<(), String> {
        self.initialize().await?;
        match command {
            CodeCommand::Load => {
                self.emit(CodeEvent::Loaded {
                    sessions: self.book.sessions.clone(),
                    sandboxed: false,
                })
                .await;
            }
            CodeCommand::Open { folder } => self.open(folder).await?,
            CodeCommand::Resume { session_id } => self.resume(&session_id).await?,
            CodeCommand::Rename { session_id, title } => {
                let title = normalize_session_title(&title)
                    .ok_or("Use a session name of 1–200 characters on one line.")?;
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].title.clone_from(&title);
                self.save(next).await?;
                self.emit(CodeEvent::Renamed { session_id, title }).await;
            }
            CodeCommand::SetMode { session_id, mode } => {
                if !mode.available(false) {
                    return Err(
                        "Bypass permissions requires an active OS sandbox. Choose another mode."
                            .into(),
                    );
                }
                let index = self.index(&session_id)?;
                if self.book.sessions[index].archived {
                    return Err("Resume this session before changing its permissions.".into());
                }
                let mut next = self.book.clone();
                next.sessions[index].mode = mode;
                self.save(next).await?;
                self.emit(CodeEvent::ModeChanged { session_id, mode }).await;
            }
            CodeCommand::Archive { session_id } => {
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].archived = true;
                self.save(next).await?;
                self.emit(CodeEvent::Archived { session_id }).await;
            }
            CodeCommand::SetModel { session_id, model } => {
                if model
                    .as_ref()
                    .is_some_and(|key| !sovra_core::code::valid_model_key(key))
                {
                    return Err("Choose a model from a configured connection.".into());
                }
                let index = self.index(&session_id)?;
                if self.book.sessions[index].archived {
                    return Err("Resume this session before changing its model.".into());
                }
                let mut next = self.book.clone();
                next.sessions[index].model.clone_from(&model);
                self.save(next).await?;
                self.emit(CodeEvent::ModelChanged { session_id, model })
                    .await;
            }
            CodeCommand::SaveDraft { session_id, draft } => {
                if draft.len() > sovra_core::code::MAX_DRAFT_BYTES {
                    return Err("This draft is over 64 KiB. Shorten it to save; your text is still in the editor.".into());
                }
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].draft.clone_from(&draft);
                self.save(next).await?;
                self.emit(CodeEvent::DraftSaved { session_id, draft }).await;
            }
        }
        Ok(())
    }

    async fn open(&mut self, folder: String) -> Result<(), String> {
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err("The saved session limit has been reached. Your existing sessions are still available.".into());
        }
        let project = instructions::load(folder).await?;
        let folder_path = PathBuf::from(&project.folder);
        let title = default_session_title(
            folder_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Project"),
        );
        let session = CodeSessionSummary {
            id: crate::private_storage::random_secret()?,
            title,
            folder: project.folder,
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
        };
        let mut next = self.book.clone();
        next.sessions.insert(0, session.clone());
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session.clone())).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: session.id,
            files: project.files,
        })
        .await;
        Ok(())
    }

    async fn resume(&mut self, id: &str) -> Result<(), String> {
        let index = self.index(id)?;
        let mut session = self.book.sessions[index].clone();
        let project = instructions::load(session.folder.clone()).await?;
        if project.folder != session.folder {
            return Err(
                "The project folder now points somewhere else. Open that folder as a new session."
                    .into(),
            );
        }
        session.archived = false;
        session.mode = session.mode.effective(false);
        let mut next = self.book.clone();
        next.sessions.remove(index);
        next.sessions.insert(0, session.clone());
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session)).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: id.to_owned(),
            files: project.files,
        })
        .await;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
