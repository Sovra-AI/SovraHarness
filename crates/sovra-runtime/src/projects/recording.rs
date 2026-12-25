//! Own one foreground capture. The capture thread writes into private staging
//! space. Only a finished recording is published, never as a project source.
mod external;
pub(super) mod library;

use super::{ProjectsRuntime, Shared};
use sovra_core::projects::{
    ProjectEvent, RecordingCommand, RecordingPhase as Phase, RecordingSource as Source,
    RecordingStatus, valid_id,
};
use sovra_core::voice::{AudioControl, AudioDevice, AudioInputStatus};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

type Device = Arc<dyn AudioDevice>;

pub(super) struct Recorder {
    refresh: tokio::sync::mpsc::Sender<()>,
    audio: Option<Device>,
    selector: Option<String>,
    active: Option<Active>,
}

struct Active {
    control: Option<tokio::sync::oneshot::Sender<AudioControl>>,
    job: tokio::task::JoinHandle<()>,
}

impl ProjectsRuntime {
    /// The app can keep working after its window and recording controls disappear.
    pub(crate) fn window_closed(&mut self) {
        self.recorder.finish(AudioControl::Finish);
    }

    pub(crate) fn configure_recording(&mut self, audio: Option<Device>, selector: Option<String>) {
        self.recorder.audio = audio;
        self.recorder.selector = selector;
    }
}

const STORAGE: &str =
    "Can’t save recordings here. Check free space and folder permissions, then try again.";

fn folder(root: &Path, id: &str) -> Result<PathBuf, String> {
    recording_dir(root, id, true)?.ok_or_else(|| STORAGE.to_owned())
}

fn recording_dir(root: &Path, id: &str, create: bool) -> Result<Option<PathBuf>, String> {
    let mut dir = root
        .parent()
        .filter(|_| valid_id(id))
        .ok_or(STORAGE)?
        .to_owned();
    for name in ["recordings", &format!("project-{id}")] {
        dir.push(name);
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            if let Err(e) = builder.create(&dir)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(STORAGE.into());
            }
        }
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    if meta.permissions().mode() & 0o022 != 0 {
                        return Err(STORAGE.into());
                    }
                }
            }
            Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            _ => return Err(STORAGE.into()),
        }
    }
    Ok(Some(dir))
}

struct Capture {
    root: PathBuf,
    id: String,
    source: Source,
    audio: Option<Device>,
    selector: Option<String>,
}
impl Capture {
    fn save(
        self,
        controls: &mpsc::Receiver<AudioControl>,
        ready: Arc<AtomicBool>,
    ) -> Result<String, String> {
        let dir = folder(&self.root, &self.id)?;
        let stage = tempfile::tempdir_in(&dir).map_err(|_| STORAGE)?;
        let name = self.source.file_name(crate::now());
        let path = stage.path().join(&name);
        let status = Box::new(move |s| {
            if matches!(s, AudioInputStatus::Ready { .. }) {
                ready.store(true, Ordering::Release);
            }
        });
        if self.source == Source::Microphone || (cfg!(windows) && self.source == Source::System) {
            self.audio
                .ok_or("Audio recording is unavailable on this computer.")?
                .record_project(&path, self.source, controls, status)
                .map_err(|e| e.to_string())?;
        } else {
            external::capture(
                &path,
                self.source,
                controls,
                status,
                self.selector.as_deref(),
            )?;
        }
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err("No recording was saved. Check the source and try again.".into());
        }
        fs::hard_link(&path, dir.join(&name)).map_err(|_| STORAGE)?;
        Ok(name)
    }

    async fn run(
        self,
        shared: Arc<Shared>,
        mut control: tokio::sync::oneshot::Receiver<AudioControl>,
        refresh: tokio::sync::mpsc::Sender<()>,
    ) {
        let id = self.id.clone();
        let source = self.source;
        let event = |phase| {
            ProjectEvent::Recording(RecordingStatus {
                id: id.clone(),
                source,
                phase,
            })
        };
        shared.say(event(Phase::Starting)).await;
        let (tx, rx) = mpsc::channel();
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        let mut worker = tokio::task::spawn_blocking(move || self.save(&rx, flag));
        let mut started = None;
        let mut ticker = tokio::time::interval(Duration::from_millis(250));
        let mut last = None;
        let mut stopping = false;
        let mut cancelled = false;
        let phase = loop {
            tokio::select! {
                result=&mut worker => break match result {
                    Ok(Ok(name)) => Phase::Saved(name),
                    _ if cancelled => Phase::Cancelled,
                    Ok(Err(error)) => Phase::Failed(error),
                    Err(_) => Phase::Failed("Recording stopped unexpectedly. Try again.".into()),
                },
                action=&mut control, if !stopping => {
                    stopping=true;
                    let action=action.unwrap_or(AudioControl::Cancel);
                    cancelled=action==AudioControl::Cancel;
                    let _=tx.send(action);
                    shared.say(event(Phase::Saving)).await;
                },
                _=ticker.tick(), if !stopping => {
                    if ready.load(Ordering::Acquire) {
                        let elapsed=started.get_or_insert_with(Instant::now).elapsed().as_secs();
                        if last!=Some(elapsed){
                            last=Some(elapsed);
                            shared.say(event(Phase::Running(elapsed))).await;
                        }
                    }
                }
            }
        };
        let saved = matches!(phase, Phase::Saved(_));
        shared.say(event(phase)).await;
        if saved {
            let _ = refresh.try_send(());
        }
    }
}

impl Recorder {
    pub(super) fn new(
        shared: Arc<Shared>,
        jobs: &mut tokio::task::JoinSet<()>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (refresh, requests) = tokio::sync::mpsc::channel(1);
        jobs.spawn_on(library::watch(shared, requests), handle);
        Self {
            refresh,
            active: None,
            audio: None,
            selector: None,
        }
    }

    pub(super) fn refresh(&self) {
        let _ = self.refresh.try_send(());
    }

    fn finish(&mut self, action: AudioControl) {
        if let Some(tx) = self.active.as_mut().and_then(|a| a.control.take()) {
            let _ = tx.send(action);
        }
    }
    pub(super) async fn shutdown(&mut self) {
        self.finish(AudioControl::Finish);
        if let Some(mut active) = self.active.take()
            && tokio::time::timeout(Duration::from_secs(12), &mut active.job)
                .await
                .is_err()
        {
            active.job.abort();
        }
    }
    pub(super) async fn handle(
        &mut self,
        action: RecordingCommand,
        shared: Arc<Shared>,
        handle: &tokio::runtime::Handle,
    ) {
        let id = match &action {
            RecordingCommand::Stop => return self.finish(AudioControl::Finish),
            RecordingCommand::Cancel => return self.finish(AudioControl::Cancel),
            RecordingCommand::Refresh => return self.refresh(),
            RecordingCommand::Start { id, .. }
            | RecordingCommand::Open { id, .. }
            | RecordingCommand::OpenFolder { id } => id,
        };
        if !valid_id(id)
            || !shared
                .gate
                .book()
                .await
                .is_ok_and(|b| b.get(id).is_some_and(super::Project::is_active))
        {
            return shared
                .failed(Some(id), "Open an active project first.".into())
                .await;
        }
        let Some(root) = shared.services.directory.clone() else {
            return shared.failed(Some(id), STORAGE.into()).await;
        };
        if let RecordingCommand::Start { id, source } = action {
            if self.active.as_ref().is_some_and(|a| !a.job.is_finished()) {
                return shared
                    .failed(Some(&id), "Stop the current recording first.".into())
                    .await;
            }
            let capture = Capture {
                root,
                id,
                source,
                audio: self.audio.clone(),
                selector: self.selector.clone(),
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.active = Some(Active {
                control: Some(tx),
                job: handle.spawn(capture.run(shared, rx, self.refresh.clone())),
            });
        } else {
            let key = id.clone();
            let result = tokio::task::spawn_blocking(move || {
                if let RecordingCommand::Open { name, .. } = action {
                    let path = library::media_path(&root, &key, &name)?;
                    open::that_detached(path).map_err(|_| {
                        "Couldn’t open the recording. Choose a media player on this computer."
                            .to_owned()
                    })
                } else {
                    open::that_detached(folder(&root, &key)?)
                        .map_err(|_| "Couldn’t open the recordings folder.".to_owned())
                }
            })
            .await;
            if let Err(message) = result.unwrap_or_else(|_| Err(STORAGE.into())) {
                shared.say(ProjectEvent::RecordingProblem(message)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recordings_are_outside_indexed_sources_and_scoped_by_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let a = folder(&root, "A").unwrap();
        assert_ne!(a, folder(&root, "B").unwrap());
        assert!(!a.starts_with(&root));
        assert!(folder(&root, "../B").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), a.with_file_name("project-C")).unwrap();
            assert!(folder(&root, "C").is_err());
        }
    }
}
