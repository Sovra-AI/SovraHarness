//! The artifact library: saves, edits and deletes artifacts through the memory
//! store, writes copies the user asked to keep, and prepares browser views.
//! Without a store the library still works for the session, in memory.

mod for_chat;
mod hosting;
mod knowledge_map;
mod project;
mod search;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_channel::Sender;
use sovra_adk::{ArtifactSaver, SavedWork};
use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    artifact_id, browser_page,
};
use sovra_core::{Event, MemoryStore, chat_group::FromGroup};
use tokio::sync::Mutex;

use crate::chat_group::TurnMark;

/// Why [`ArtifactRuntime::save_once`] or [`ArtifactRuntime::remove_own`] did
/// not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotKept {
    /// The library could not be read. Nothing was changed.
    CouldNotOpen,
    /// Something of another kind is saved under that id. Nothing was changed.
    NotTheirs,
    /// The caller's own check refused, for this reason. Nothing was changed.
    Refused(String),
    /// The change was sent to the store and the store did not confirm it.
    NotConfirmed,
}

/// Saved work that the person marked OK to train on.
pub(crate) struct WorkToLearnFrom {
    pub(crate) title: String,
    pub(crate) content: String,
    /// The group whose words it can hold.
    pub(crate) from_group: Option<FromGroup>,
}

/// Where an agent's preview was saved, and whether it is a new entry in Artifacts.
pub(crate) struct SavedPreview {
    pub(crate) id: String,
    pub(crate) version: sovra_core::Timestamp,
    pub(crate) created: bool,
}

#[derive(Clone)]
pub(crate) struct ArtifactRuntime {
    inner: Arc<Inner>,
}

struct Inner {
    store: Option<Arc<dyn MemoryStore>>,
    /// `None` until first loaded from the store.
    library: Arc<Mutex<Option<search::Library>>>,
    sequence: AtomicU64,
    websites: Mutex<BTreeMap<String, hosting::Website>>,
    events: Sender<Event>,
    /// Parent location for disposable project build directories.
    view_dir: PathBuf,
    terminal: Option<Arc<dyn sovra_core::terminal::TerminalAccess>>,
    /// Plain locks, never held across an await: a cancelled build releases its
    /// entries from `Drop`, where nothing can be awaited.
    building: std::sync::Mutex<std::collections::BTreeSet<String>>,
    tasks: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    build_dirs: std::sync::Mutex<Vec<PathBuf>>,
    /// Set once the app is up, so a save can be cited in the pattern history.
    mining: std::sync::Mutex<Option<Arc<crate::plugins::code::CodeTools>>>,
    /// What a step of a saved workflow may use now, to read it out by.
    actions: std::sync::OnceLock<crate::workflows::LiveActions>,
}

impl ArtifactRuntime {
    pub(crate) fn new(
        store: Option<Arc<dyn MemoryStore>>,
        events: Sender<Event>,
        view_dir: PathBuf,
        terminal: Option<Arc<dyn sovra_core::terminal::TerminalAccess>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                library: Arc::new(Mutex::new(None)),
                sequence: AtomicU64::new(0),
                websites: Mutex::new(BTreeMap::new()),
                events,
                view_dir,
                terminal,
                building: std::sync::Mutex::new(std::collections::BTreeSet::new()),
                tasks: std::sync::Mutex::new(Vec::new()),
                build_dirs: std::sync::Mutex::new(Vec::new()),
                mining: std::sync::Mutex::new(None),
                actions: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Lets a save show up when someone asks what is ready to teach.
    pub(crate) fn attach_mining(&self, tools: Arc<crate::plugins::code::CodeTools>) {
        *self
            .inner
            .mining
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tools);
    }

    /// Lets a saved workflow be read out with the connected apps it uses.
    pub(crate) fn attach_actions(&self, actions: crate::workflows::LiveActions) {
        let _ = self.inner.actions.set(actions);
    }

    fn note_saved(&self, run_id: &str, title: &str, outcome: sovra_core::mining::Outcome) {
        let Some(tools) = self
            .inner
            .mining
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        tools.note_saved_material(run_id, title, outcome);
    }

    /// The `save_artifact` tool's persistence, for agents. What the answer can hold of a
    /// group stays with what it saves, and `turn` decides what it may look up.
    pub(crate) fn saver(
        &self,
        session: &str,
        gate: &crate::projects::ProjectGate,
        turn: impl Into<TurnMark>,
    ) -> ArtifactSaver {
        let turn = turn.into();
        let saving = turn.clone();
        let session = session.to_owned();
        let chat_gate = gate.clone();
        let deploy_gate = gate.clone();
        let runtime = self.clone();
        let hosting = self.clone();
        let searching = self.clone();
        ArtifactSaver::from_fn(move |mut draft| {
            let runtime = runtime.clone();
            draft.source.mark_from(saving.holds());
            async move {
                if runtime.inner.store.is_none() {
                    return Err("Your saved-work library is unavailable. Keep the source from this chat and try saving again.".into());
                }
                let existing = runtime.library().await.as_ref().and_then(|library| {
                    library.values().find(|artifact| artifact.source.session_id == draft.source.session_id
                        && artifact.source.from_group == draft.source.from_group
                        && artifact.kind == draft.kind && artifact.content == draft.content).cloned()
                });
                if let Some(existing) = existing {
                    runtime.note_saved(
                        &existing.source.session_id,
                        &existing.title,
                        sovra_core::mining::Outcome::Success,
                    );
                    return Ok(existing);
                }
                runtime.save(draft).await
            }
        })
        .with_analysis(|text,options| async move{
            tokio::task::spawn_blocking(move ||sovra_core::knowledge_analysis::analyze(&text,&options,&crate::user_zone()))
            .await.map_err(|_|"Analysis was interrupted.".to_owned())?.map_err(str::to_owned)
        })
        .with_lookup(move |query,lang|{
            let runtime=searching.clone();
            let chat=session.clone();
            let gate=chat_gate.clone();
            let turn=turn.clone();
            async move{
                let mut excerpts=runtime.excerpts(query,lang).await?;
                let library=runtime.library().await;
                let library=library.as_ref().ok_or(COULD_NOT_OPEN)?;
                let book=gate.book().await?;
                let mut unread=Vec::new();
                excerpts.retain(|r|{
                    let sovra_core::knowledge_analysis::Citation::Artifact{id,updated}=&r.citation else {return false};
                    let Some(found)=library.get(id).filter(|a|a.updated_at==*updated && book.may_read_artifact(&chat,a)) else {return false};
                    let mark=found.source.from_group();
                    let may=turn.may_read(mark);
                    if !may {unread.push(mark);}
                    may
                });
                Ok(SavedWork{excerpts,left_out:turn.left_out(unread)})
            }
        })
        .with_deployer(move |id, session| {
            let runtime = hosting.clone();
            let gate=deploy_gate.clone();
            async move {
                let id = if id.is_empty() {
                    runtime
                        .library()
                        .await
                        .as_ref()
                        .and_then(|library| {
                            library
                                .values()
                                .filter(|artifact| {
                                    matches!(artifact.kind, ArtifactKind::Webpage | ArtifactKind::Project)
                                        && artifact.source.session_id == session
                                })
                                .max_by_key(|artifact| artifact.updated_at)
                                .map(|artifact| artifact.id.clone())
                        })
                        .ok_or_else(|| {
                            "Save a web page in this chat before running it.".to_owned()
                        })?
                } else {
                    id
                };
                let item=runtime.get(&id).await.ok_or("This saved website is unavailable.")?;
                if !gate.book().await?.allows_artifact(&session,&item.source.session_id) {
                    return Err("Choose a saved website available in this chat.".into());
                }
                let event = if runtime.get(&id).await.is_some_and(|a| a.kind == ArtifactKind::Project) { runtime.run_project(&id, &session).await } else { runtime.deploy(&id).await };
                let result = match &event {
                    ArtifactEvent::Deployed { url, .. } => Ok(url.clone()),
                    ArtifactEvent::Error(message) => Err(message.clone()),
                    _ => Err("The website could not be started.".into()),
                };
                let _ = runtime.inner.events.send(Event::Artifacts(event)).await;
                result
            }
        })
    }

    pub(crate) fn handle(&self, handle: &tokio::runtime::Handle, command: ArtifactCommand) {
        let runtime = self.clone();
        let mut tasks = self
            .inner
            .tasks
            .lock()
            .expect("artifact task registry is not poisoned");
        tasks.retain(|task| !task.is_finished());
        tasks.push(handle.spawn(async move { runtime.run(command).await }));
    }

    async fn run(&self, command: ArtifactCommand) {
        // Saved work that could not be read is not "no saved work": say so,
        // instead of showing an empty library or "no longer in your library".
        let needs_library = !matches!(command, ArtifactCommand::StopDeployment { .. });
        if needs_library && self.library().await.is_none() {
            let _ = self
                .inner
                .events
                .send(Event::Artifacts(ArtifactEvent::Error(
                    COULD_NOT_OPEN.into(),
                )))
                .await;
            return;
        }
        let event = match command {
            ArtifactCommand::RunProject { id, session_id } => {
                self.run_project(&id, &session_id).await
            }
            ArtifactCommand::Organize {
                id,
                collection,
                pinned,
            } => {
                let mut library = self.library().await;
                match library.as_ref().and_then(|library| library.get(&id)) {
                    Some(existing) => {
                        let mut edited = existing.clone();
                        edited.collection = collection.trim().chars().take(80).collect();
                        edited.pinned = pinned;
                        match self.persist(&edited).await {
                            Ok(()) => {
                                library
                                    .as_mut()
                                    .expect("loaded library")
                                    .put(edited.clone());
                                ArtifactEvent::Saved(Box::new(edited))
                            }
                            Err(message) => ArtifactEvent::Error(message),
                        }
                    }
                    None => missing(),
                }
            }
            ArtifactCommand::SetTrainOk { id, enabled } => {
                let mut library = self.library().await;
                match library.as_ref().and_then(|library| library.get(&id)) {
                    Some(existing) if enabled && !existing.kind.trainable() => {
                        ArtifactEvent::Error(format!(
                            "{} can't be marked OK to train on. Only written work can.",
                            existing.kind.label()
                        ))
                    }
                    Some(existing) => {
                        let mut edited = existing.clone();
                        edited.train_ok = enabled;
                        match self.persist(&edited).await {
                            Ok(()) => {
                                library
                                    .as_mut()
                                    .expect("loaded library")
                                    .put(edited.clone());
                                ArtifactEvent::Saved(Box::new(edited))
                            }
                            Err(message) => ArtifactEvent::Error(message),
                        }
                    }
                    None => missing(),
                }
            }
            ArtifactCommand::Deploy { id } => self.deploy(&id).await,
            ArtifactCommand::StopDeployment { id } => {
                if let Some(website) = self.inner.websites.lock().await.remove(&id) {
                    website.stop().await;
                }
                ArtifactEvent::DeploymentStopped { id }
            }
            ArtifactCommand::Load => {
                let library = self.library().await;
                ArtifactEvent::Loaded(
                    library
                        .as_ref()
                        .map_or_else(Vec::new, |l| l.values().cloned().collect()),
                )
            }
            ArtifactCommand::Save(draft) => match self.save(draft).await {
                // `save` already announced it.
                Ok(_) => return,
                Err(message) => ArtifactEvent::Error(message),
            },
            ArtifactCommand::Edit { id, title, content } => {
                let mut library = self.library().await;
                match library.as_ref().and_then(|library| library.get(&id)) {
                    // Typing over a workflow's saved form would skip the checks
                    // every change to it goes through.
                    Some(existing) if existing.kind == ArtifactKind::Workflow => {
                        ArtifactEvent::Error(WORKFLOW_CHANGED_ELSEWHERE.into())
                    }
                    Some(existing) => {
                        let mut edited = existing.clone();
                        edited.edit(&title, &content, crate::now());
                        match self.persist(&edited).await {
                            Ok(()) => {
                                library
                                    .as_mut()
                                    .expect("loaded library")
                                    .put(edited.clone());
                                ArtifactEvent::Saved(Box::new(edited))
                            }
                            Err(message) => ArtifactEvent::Error(message),
                        }
                    }
                    None => missing(),
                }
            }
            ArtifactCommand::Delete { id } => {
                let mut library = self.library().await;
                if library
                    .as_ref()
                    .is_some_and(|library| library.contains_key(&id))
                {
                    let result = match &self.inner.store {
                        Some(store) => store.delete_artifact(&id, crate::now()).await,
                        None => Ok(()),
                    };
                    match result {
                        Ok(()) => {
                            if let Some(library) = library.as_mut() {
                                library.remove(&id);
                            }
                            if let Some(website) = self.inner.websites.lock().await.remove(&id) {
                                website.stop().await;
                            }
                            ArtifactEvent::Deleted { id }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "failed to delete artifact");
                            ArtifactEvent::Error(
                                "Sovra couldn't delete this artifact. Your work is still saved."
                                    .into(),
                            )
                        }
                    }
                } else {
                    missing()
                }
            }
            ArtifactCommand::Export { id, path } => match self.get(&id).await {
                Some(artifact) => match tokio::fs::write(&path, artifact.export_text()).await {
                    Ok(()) => ArtifactEvent::Exported { id, path },
                    Err(error) => {
                        tracing::warn!(%error, "failed to export artifact");
                        ArtifactEvent::Error(
                            "Sovra couldn't save the copy there. Try another folder.".into(),
                        )
                    }
                },
                None => missing(),
            },
            ArtifactCommand::Open { id } => match self.get(&id).await {
                Some(artifact)
                    if artifact.kind == ArtifactKind::Project
                        && sovra_core::artifacts::WebsiteProject::parse(&artifact.content)
                            .is_ok_and(|project| project.is_static()) =>
                {
                    self.run_project(&id, &artifact.source.session_id).await
                }
                Some(artifact) if artifact.kind == ArtifactKind::Project => ArtifactEvent::Error(
                    "Use Build and open to prepare this website project.".into(),
                ),
                Some(artifact) => self.serve(&artifact.id, browser_page(&artifact)).await,
                None => missing(),
            },
        };
        let _ = self.inner.events.send(Event::Artifacts(event)).await;
    }

    async fn deploy(&self, id: &str) -> ArtifactEvent {
        let Some(artifact) = self.get(id).await else {
            return missing();
        };
        if artifact.kind != ArtifactKind::Webpage {
            return ArtifactEvent::Error("Choose a saved web page to run as a website.".into());
        }
        if artifact.content.len() > 8 * 1024 * 1024 {
            return ArtifactEvent::Error(
                "This web page is too large to run locally (8 MB maximum).".into(),
            );
        }
        self.serve(id, artifact.content).await
    }

    async fn serve(&self, id: &str, content: String) -> ArtifactEvent {
        let mut websites = self.inner.websites.lock().await;
        if websites.len() >= 8 && !websites.contains_key(id) {
            return ArtifactEvent::Error(
                "Stop one of your running websites before starting another.".into(),
            );
        }
        match hosting::host(&mut websites, id, hosting::page(content), false).await {
            Ok(url) => ArtifactEvent::Deployed {
                id: id.to_owned(),
                url,
            },
            Err(error) => {
                tracing::warn!(%error, "failed to start artifact website");
                ArtifactEvent::Error("Sovra couldn't start this website. Try again.".into())
            }
        }
    }

    pub(crate) async fn stop(&self) {
        let tasks = std::mem::take(
            &mut *self
                .inner
                .tasks
                .lock()
                .expect("artifact task registry is not poisoned"),
        );
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
        let build_dirs = std::mem::take(
            &mut *self
                .inner
                .build_dirs
                .lock()
                .expect("build folder list is not poisoned"),
        );
        for path in build_dirs {
            let _ = tokio::fs::remove_dir_all(path).await;
        }
        let websites = std::mem::take(&mut *self.inner.websites.lock().await);
        for website in websites.into_values() {
            website.stop().await;
        }
    }

    /// Re-read the previous site's known assets when a follow-up edits just one file.
    /// A phone never supplies project paths to the desktop.
    pub(crate) async fn site_paths(&self, session: &str) -> std::collections::BTreeSet<String> {
        let held = self.library().await;
        let Some(site) = held.as_ref().and_then(|library| {
            library
                .values()
                .filter(|item| {
                    item.source.session_id == session
                        && item.source.message_id != sovra_core::artifacts::CODE_PREVIEW_MESSAGE
                        && matches!(item.kind, ArtifactKind::Project | ArtifactKind::Webpage)
                })
                .max_by_key(|item| item.updated_at)
        }) else {
            return std::collections::BTreeSet::new();
        };
        if site.language == "static-website" {
            return sovra_core::artifacts::WebsiteProject::parse(&site.content)
                .map(|project| project.files.into_keys().collect())
                .unwrap_or_default();
        }
        if site.kind == ArtifactKind::Webpage {
            return std::collections::BTreeSet::from(["index.html".to_string()]);
        }
        std::collections::BTreeSet::new()
    }

    /// The same agent saving the same result again makes a new version of it,
    /// not another entry, so Artifacts holds one copy per agent and file and
    /// earlier contents stay in its versions.
    pub(crate) async fn save_code_result(&self, draft: ArtifactDraft) -> Result<(), String> {
        not_a_workflow(&draft)?;
        let mut held = self.library().await;
        let earlier = held.as_ref().and_then(|library| {
            library
                .values()
                .filter(|saved| {
                    same_maker(&saved.source, &draft.source)
                        && saved.kind == draft.kind
                        && saved.title
                            == sovra_core::artifacts::clean_title(&draft.title, draft.kind)
                })
                .max_by_key(|saved| saved.updated_at)
                .cloned()
        });
        let (Some(mut next), Some(library)) = (earlier, held.as_mut()) else {
            drop(held);
            return self.save(draft).await.map(|_| ());
        };
        if next.content == draft.content && next.language == draft.language {
            return Ok(());
        }
        next.language = draft.language;
        next.source.from_group = draft.source.from_group.or(next.source.from_group);
        let at = crate::now().max(sovra_core::Timestamp(next.updated_at.0.saturating_add(1)));
        let title = next.title.clone();
        next.edit(&title, &draft.content, at);
        self.persist(&next).await?;
        library.put(next.clone());
        drop(held);
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(next))))
            .await;
        Ok(())
    }

    /// Each agent owns one replaceable preview, kept across its requests so
    /// previews never pile up in Artifacts. A person editing the saved copy ends
    /// that ownership (its version no longer matches); the next frame then gets
    /// a fresh record and the edited one is left alone.
    pub(crate) async fn save_code_preview(
        &self,
        draft: ArtifactDraft,
        previous: Option<&(String, sovra_core::Timestamp)>,
    ) -> Result<SavedPreview, String> {
        not_a_workflow(&draft)?;
        let mut held = self.library().await;
        let reuse = held.as_ref().and_then(|library| match previous {
            Some((id, version)) => library
                .get(id)
                .filter(|saved| {
                    saved.updated_at == *version && same_maker(&saved.source, &draft.source)
                })
                .cloned(),
            // A new request from the same agent picks up its last untouched preview.
            None => library
                .values()
                .filter(|saved| {
                    same_maker(&saved.source, &draft.source) && saved.versions.is_empty()
                })
                .max_by_key(|saved| saved.updated_at)
                .cloned(),
        });
        if let Some(saved) = reuse
            && let Some(library) = held.as_mut()
        {
            let mut next = saved;
            next.title = draft.title;
            next.kind = draft.kind;
            next.language = draft.language;
            next.source.from_group = draft.source.from_group.or(next.source.from_group);
            next.content = draft.content;
            next.updated_at =
                crate::now().max(sovra_core::Timestamp(next.updated_at.0.saturating_add(1)));
            self.persist(&next).await?;
            let revision = SavedPreview {
                id: next.id.clone(),
                version: next.updated_at,
                created: false,
            };
            library.put(next.clone());
            drop(held);
            let _ = self
                .inner
                .events
                .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(next))))
                .await;
            return Ok(revision);
        }
        drop(held);
        let saved = self.save(draft).await?;
        Ok(SavedPreview {
            id: saved.id,
            version: saved.updated_at,
            created: true,
        })
    }

    /// A name and a time for something about to be saved, for work whose own
    /// text has to hold its name.
    pub(crate) fn new_id(&self) -> (String, sovra_core::Timestamp) {
        let at = crate::now();
        let sequence = self.inner.sequence.fetch_add(1, Ordering::Relaxed);
        (artifact_id(at, sequence), at)
    }

    /// Saves a new workflow under the name its own text already holds. Only
    /// the workflow desk calls this: it is the one way a workflow comes to be
    /// in Artifacts, after its text went through the checked edits.
    pub(crate) async fn save_workflow(
        &self,
        id: String,
        at: sovra_core::Timestamp,
        draft: ArtifactDraft,
    ) -> Result<Artifact, String> {
        let artifact = Artifact::from_draft(id, draft, at);
        self.persist(&artifact).await?;
        if let Some(library) = self.library().await.as_mut() {
            library.put(artifact.clone());
        }
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(
                artifact.clone(),
            ))))
            .await;
        Ok(artifact)
    }

    /// Every saved workflow.
    pub(crate) async fn workflows(&self) -> Result<Vec<Artifact>, String> {
        let held = self.library().await;
        let library = held.as_ref().ok_or(COULD_NOT_OPEN)?;
        Ok(library
            .values()
            .filter(|item| item.kind == ArtifactKind::Workflow)
            .cloned()
            .collect())
    }

    pub(crate) async fn save(&self, draft: ArtifactDraft) -> Result<Artifact, String> {
        not_a_workflow(&draft)?;
        if draft.kind == ArtifactKind::Project
            && let Err(error) = sovra_core::artifacts::WebsiteProject::parse(&draft.content)
        {
            self.note_saved(
                &draft.source.session_id,
                &draft.title,
                sovra_core::mining::Outcome::Failure,
            );
            return Err(error);
        }
        let at = crate::now();
        let sequence = self.inner.sequence.fetch_add(1, Ordering::Relaxed);
        let artifact = Artifact::from_draft(artifact_id(at, sequence), draft, at);
        if let Err(error) = self.persist(&artifact).await {
            self.note_saved(
                &artifact.source.session_id,
                &artifact.title,
                sovra_core::mining::Outcome::Failure,
            );
            return Err(error);
        }
        self.note_saved(
            &artifact.source.session_id,
            &artifact.title,
            sovra_core::mining::Outcome::Success,
        );
        // An unread library is left unread: the store has this artifact now,
        // and the next successful read brings it back with everything else.
        if let Some(library) = self.library().await.as_mut() {
            library.put(artifact.clone());
        }
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(
                artifact.clone(),
            ))))
            .await;
        Ok(artifact)
    }

    /// Saves `draft` under an id its maker chose, once. A second save under
    /// the same id changes nothing and gives back what the first saved, so a
    /// maker that derives the id from what it is doing can safely try again.
    ///
    /// The library is held from the look to the write, so two saves of one id
    /// at the same moment make one entry.
    pub(crate) async fn save_once(
        &self,
        id: &str,
        draft: ArtifactDraft,
    ) -> Result<Artifact, NotKept> {
        // A workflow comes to be in Artifacts through the workflow desk and
        // no other way, this one included.
        if not_a_workflow(&draft).is_err() {
            return Err(NotKept::NotTheirs);
        }
        let mut held = self.library().await;
        let library = held.as_mut().ok_or(NotKept::CouldNotOpen)?;
        if let Some(existing) = library.get(id) {
            // The id stands for the save itself, whoever asks again. Only
            // something of another kind under it is not this save.
            return if existing.kind == draft.kind {
                Ok(existing.clone())
            } else {
                Err(NotKept::NotTheirs)
            };
        }
        let artifact = Artifact::from_draft(id.to_owned(), draft, crate::now());
        self.persist(&artifact)
            .await
            .map_err(|_| NotKept::NotConfirmed)?;
        library.put(artifact.clone());
        drop(held);
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(
                artifact.clone(),
            ))))
            .await;
        Ok(artifact)
    }

    /// Soft-deletes `id` unless `theirs` gives a reason the saved item is not
    /// the caller's to remove, in words for a person. An item that is not in
    /// the library counts as already removed.
    pub(crate) async fn remove_own(
        &self,
        id: &str,
        theirs: impl FnOnce(&Artifact) -> Result<(), String>,
    ) -> Result<(), NotKept> {
        let mut held = self.library().await;
        let library = held.as_mut().ok_or(NotKept::CouldNotOpen)?;
        let Some(existing) = library.get(id) else {
            return Ok(());
        };
        // A saved workflow is nobody's to remove this way, whatever the
        // caller's own check would say.
        if existing.kind == ArtifactKind::Workflow {
            return Err(NotKept::NotTheirs);
        }
        theirs(existing).map_err(NotKept::Refused)?;
        if let Some(store) = &self.inner.store {
            store
                .delete_artifact(id, crate::now())
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "failed to delete artifact");
                    NotKept::NotConfirmed
                })?;
        }
        library.remove(id);
        drop(held);
        if let Some(website) = self.inner.websites.lock().await.remove(id) {
            website.stop().await;
        }
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Deleted {
                id: id.to_owned(),
            }))
            .await;
        Ok(())
    }

    /// Publish success only after the storage port acknowledges the write.
    async fn persist(&self, artifact: &Artifact) -> Result<(), String> {
        if artifact.kind == ArtifactKind::Project {
            sovra_core::artifacts::WebsiteProject::parse(&artifact.content)?;
        }
        if let Some(store) = &self.inner.store {
            store.save_artifact(artifact).await.map_err(|error| {
                tracing::warn!(%error, "failed to save artifact");
                "Sovra couldn't save this work. Keep the source in chat and try again.".to_owned()
            })?;
        }
        Ok(())
    }

    pub(crate) async fn excerpts(
        &self,
        query: String,
        language: sovra_core::knowledge_analysis::Language,
    ) -> Result<Vec<sovra_core::knowledge_analysis::Excerpt>, String> {
        if let Some(store) = &self.inner.store
            && let Some(hits) = store
                .search_artifact_contents(&query, language)
                .await
                .map_err(|e| e.to_string())?
        {
            return Ok(hits);
        }
        let mut library = self.library().await;
        if library.is_none() {
            return Err(COULD_NOT_OPEN.to_owned());
        }
        tokio::task::spawn_blocking(move || {
            library
                .as_mut()
                .expect("checked above")
                .excerpts(&query, language)
        })
        .await
        .map_err(|_| "The artifact search was interrupted.".to_owned())
    }

    /// Saved work marked OK to train on, oldest first so the same library always gives
    /// the same order, with whose words it can hold. Only kinds that are written text
    /// count, even if an older copy carries the mark.
    pub(crate) async fn marked_for_training(&self) -> Vec<WorkToLearnFrom> {
        let library = self.library().await;
        let mut marked: Vec<&Artifact> = library
            .as_ref()
            .map(|library| {
                library
                    .values()
                    .filter(|artifact| artifact.train_ok && artifact.kind.trainable())
                    .collect()
            })
            .unwrap_or_default();
        marked.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        marked
            .into_iter()
            .map(|artifact| WorkToLearnFrom {
                title: artifact.title.clone(),
                content: artifact.content.clone(),
                from_group: artifact.source.from_group(),
            })
            .collect()
    }

    pub(crate) async fn phone_library(
        &self,
        book: Arc<sovra_core::projects::ProjectBook>,
        recordings: Vec<sovra_core::projects::SavedRecording>,
        project: Option<String>,
        filter: Option<String>,
        query: String,
        offset: usize,
    ) -> Result<serde_json::Value, String> {
        let held = self.library().await;
        if held.is_none() {
            return Err(COULD_NOT_OPEN.into());
        }
        let zone = crate::user_zone();
        tokio::task::spawn_blocking(move || {
            let library = held.as_ref().expect("checked above");
            let page = sovra_core::remote_control::data::library::Page {
                project: project.as_deref(),
                filter: filter.as_deref(),
                query: &query,
                offset,
            };
            page.list(&book, library.values(), &recordings, &zone)
        })
        .await
        .map_err(|_| COULD_NOT_OPEN.to_owned())
    }

    pub(crate) async fn phone_saved_text(
        &self,
        project: Option<&sovra_core::projects::Project>,
        id: &str,
        updated: i64,
        offset: usize,
    ) -> Result<serde_json::Value, String> {
        let held = self.library().await;
        let item = held
            .as_ref()
            .ok_or(COULD_NOT_OPEN)?
            .get(id)
            .filter(|a| a.updated_at.0 == updated && project.is_none_or(|p| p.includes_artifact(a)))
            .cloned()
            .ok_or(crate::projects::phone::STALE)?;
        drop(held);
        let zone = crate::user_zone();
        let actions = self.inner.actions.get().map_or_else(
            sovra_core::workflows::shared_builtin_actions,
            crate::workflows::LiveActions::now,
        );
        if matches!(
            item.kind,
            ArtifactKind::Table
                | ArtifactKind::Screen
                | ArtifactKind::Picture
                | ArtifactKind::Workflow
        ) {
            tokio::task::spawn_blocking(move || {
                sovra_core::remote_control::data::library::saved_text(
                    &item, offset, &actions, &zone,
                )
            })
            .await
            .map_err(|_| COULD_NOT_OPEN.to_owned())?
        } else {
            sovra_core::remote_control::data::library::saved_text(&item, offset, &actions, &zone)
        }
    }

    pub(crate) async fn phone_outputs(&self, chat: &str) -> Result<serde_json::Value, String> {
        let held = self.library().await;
        let library = held.as_ref().ok_or(COULD_NOT_OPEN)?;
        Ok(sovra_core::remote_control::data::outputs(
            library.values(),
            chat,
        ))
    }

    pub(crate) async fn phone_output(
        &self,
        chat: &str,
        id: &str,
        version: i64,
        offset: usize,
    ) -> Result<Option<serde_json::Value>, String> {
        let held = self.library().await;
        let library = held.as_ref().ok_or(COULD_NOT_OPEN)?;
        Ok(library.get(id).and_then(|item| {
            sovra_core::remote_control::data::output(item, chat, id, version, offset)
        }))
    }

    /// Every saved screen.
    pub(crate) async fn screens(&self) -> Result<Vec<Artifact>, String> {
        let held = self.library().await;
        let library = held.as_ref().ok_or(COULD_NOT_OPEN)?;
        Ok(library
            .values()
            .filter(|item| item.kind == ArtifactKind::Screen)
            .cloned()
            .collect())
    }

    /// Changes one saved item while holding the library, so two changes never mix.
    pub(crate) async fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut Artifact) -> Result<(), String>,
    ) -> Result<Artifact, String> {
        let mut held = self.library().await;
        let library = held.as_mut().ok_or(COULD_NOT_OPEN)?;
        let mut next = library
            .get(id)
            .cloned()
            .ok_or("That is no longer in your saved work.")?;
        change(&mut next)?;
        self.persist(&next).await?;
        library.put(next.clone());
        drop(held);
        let _ = self
            .inner
            .events
            .send(Event::Artifacts(ArtifactEvent::Saved(Box::new(
                next.clone(),
            ))))
            .await;
        Ok(next)
    }

    pub(crate) async fn delete(&self, id: &str) {
        self.run(ArtifactCommand::Delete { id: id.to_owned() })
            .await;
    }

    pub(crate) async fn get(&self, id: &str) -> Option<Artifact> {
        self.library()
            .await
            .as_ref()
            .and_then(|l| l.get(id).cloned())
    }

    /// The library, read from the store once. Left `None` when the read
    /// failed, so the next call tries again rather than showing an empty one.
    pub(crate) async fn library(&self) -> tokio::sync::OwnedMutexGuard<Option<search::Library>> {
        let mut library = self.inner.library.clone().lock_owned().await;
        if library.is_none() {
            let loaded = match &self.inner.store {
                Some(store) => match store.list_artifacts().await {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        tracing::warn!(%error, "failed to load artifacts");
                        return library;
                    }
                },
                None => Vec::new(),
            };
            *library = Some(search::Library::loaded(loaded));
        }
        library
    }
}

const COULD_NOT_OPEN: &str = "Your saved work could not be opened. Try again.";

const WORKFLOW_CHANGED_ELSEWHERE: &str =
    "A workflow is changed on the Workflows page, where every change is checked first.";

/// A workflow is never saved as a finished file from a chat, a tool or a copy:
/// it is built step by step through the workflow desk, which checks each
/// change. Anything else that offers one is told where to go.
fn not_a_workflow(draft: &ArtifactDraft) -> Result<(), String> {
    if draft.kind == ArtifactKind::Workflow {
        return Err(
            "A workflow is not saved as a finished file. It is built on the Workflows page, \
             one checked step at a time."
                .into(),
        );
    }
    Ok(())
}

/// Whether both come from the same place. An agent can be given a group's notes
/// between two saves of one result, so that mark does not count here.
fn same_maker(one: &ArtifactSource, other: &ArtifactSource) -> bool {
    *one == ArtifactSource {
        from_group: one.from_group.clone(),
        ..other.clone()
    }
}

fn missing() -> ArtifactEvent {
    ArtifactEvent::Error("That artifact is no longer in your library.".into())
}

#[cfg(test)]
mod code_result_tests {
    use super::*;
    use sovra_core::artifacts::ArtifactSource;

    fn page(content: &str) -> ArtifactDraft {
        ArtifactDraft {
            title: "index.html".into(),
            kind: ArtifactKind::Webpage,
            language: "html".into(),
            content: content.into(),
            source: ArtifactSource {
                session_id: "agent".into(),
                author: "Sovra".into(),
                ..Default::default()
            },
        }
    }

    /// One agent changing the same page three times leaves one entry in
    /// Artifacts, with the earlier pages kept as its versions.
    #[tokio::test]
    async fn the_same_result_again_is_a_new_version_not_another_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (sender, _events) = async_channel::unbounded();
        let library = ArtifactRuntime::new(None, sender, dir.path().into(), None);
        for content in ["<h1>1</h1>", "<h1>2</h1>", "<h1>2</h1>", "<h1>3</h1>"] {
            library.save_code_result(page(content)).await.unwrap();
        }
        let mut other = page("<h1>other</h1>");
        other.source.session_id = "someone else".into();
        library.save_code_result(other).await.unwrap();
        let held = library.library().await;
        let mine: Vec<_> = held
            .as_ref()
            .unwrap()
            .values()
            .filter(|item| item.source.session_id == "agent")
            .collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].content, "<h1>3</h1>");
        let earlier: Vec<_> = mine[0]
            .versions
            .iter()
            .map(|v| v.content.as_str())
            .collect();
        assert_eq!(earlier, ["<h1>1</h1>", "<h1>2</h1>"]);
        assert_eq!(held.as_ref().unwrap().values().count(), 2);
    }
}
