//! The official native voice plugin: verified downloads, owned local processes,
//! and audio jobs. It grants no new capabilities to third-party Wasm plugins.
mod engine;
mod package;
mod session;

use async_channel::{Receiver, Sender};
use sovra_core::{
    Event,
    voice::{
        AudioControl, AudioDevice, AudioError, AudioInputStatus, VoiceActivity, VoiceCommand,
        VoiceEvent, VoiceSetupStage, VoiceState,
    },
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
};
use tokio::{runtime::Handle, task::JoinHandle};

pub struct VoiceConfig {
    pub directory: PathBuf,
    pub audio: Arc<dyn AudioDevice>,
}

impl std::fmt::Debug for VoiceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceConfig")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

pub(crate) struct VoiceRuntime {
    commands: Sender<VoiceCommand>,
    stop_speaking: Sender<()>,
    task: JoinHandle<()>,
}

impl VoiceRuntime {
    pub(crate) fn start(
        config: Option<VoiceConfig>,
        events: Sender<Event>,
        handle: &Handle,
    ) -> Self {
        // A Stop must never be dropped behind progress or repeated button presses.
        let (commands, receiver) = async_channel::unbounded();
        let (stop_speaking, stop_rx) = async_channel::bounded(1);
        let task = handle.spawn(serve(config, receiver, stop_rx, events));
        Self {
            commands,
            stop_speaking,
            task,
        }
    }
    pub(crate) fn send(&self, command: VoiceCommand) {
        let _ = self.commands.try_send(command);
    }
    /// Stops only active TTS playback (never cancels microphone capture or downloads).
    pub(crate) fn stop_speaking(&self) {
        let _ = self.stop_speaking.try_send(());
    }
    pub(crate) async fn stop(self) {
        self.commands.close();
        self.stop_speaking.close();
        let _ = self.task.await;
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Settings {
    disabled: bool,
    speed: Option<u16>,
    #[serde(default)]
    reading_voice: sovra_core::voice::ReadingVoice,
}

enum Update {
    Progress(u64),
    SetupStage(VoiceSetupStage),
    Input(AudioInputStatus),
    Activity(VoiceActivity),
}
enum Outcome {
    RecordingFailed(AudioError),
    Installed,
    Transcript {
        session_id: String,
        request_id: u64,
        text: String,
        languages: Vec<String>,
    },
    Spoken,
    TranscriptionFailed {
        recording: RecordedAudio,
        notice: String,
    },
}

struct RecordedAudio {
    scratch: tempfile::TempDir,
    pieces: Vec<PathBuf>,
    next: usize,
    languages: Vec<String>,
    text: String,
    session_id: String,
    request_id: u64,
}
struct Job {
    task: JoinHandle<Result<Outcome, String>>,
    signal: Arc<AtomicU8>,
    audio: mpsc::Sender<AudioControl>,
    paused: Option<Arc<AtomicBool>>,
}

impl Job {
    async fn stop(self) {
        self.signal.store(crate::download::PAUSE, Ordering::SeqCst);
        let _ = self.audio.send(AudioControl::Cancel);
        // All phases observe cancellation, and process cancellation kills and reaps.
        let _ = self.task.await;
    }
}

struct JobContext {
    signal: Arc<AtomicU8>,
    sender: mpsc::Sender<AudioControl>,
    receiver: mpsc::Receiver<AudioControl>,
    updates: Sender<(u64, Update)>,
    generation: u64,
}

struct Worker {
    config: Option<VoiceConfig>,
    state: VoiceState,
    events: Sender<Event>,
    updates: Sender<(u64, Update)>,
    generation: u64,
    job: Option<Job>,
    lease: Option<std::fs::File>,
    retry: Option<RecordedAudio>,
    paused_activity: VoiceActivity,
    engine: Arc<session::SpeechEngine>,
    prewarm: Option<JoinHandle<()>>,
}

async fn serve(
    config: Option<VoiceConfig>,
    commands: Receiver<VoiceCommand>,
    stop_speaking: Receiver<()>,
    events: Sender<Event>,
) {
    let (updates, received) = async_channel::unbounded();
    let mut worker = Worker {
        config,
        state: VoiceState::default(),
        events,
        updates,
        generation: 0,
        job: None,
        lease: None,
        retry: None,
        paused_activity: VoiceActivity::Idle,
        engine: Arc::new(session::SpeechEngine::new()),
        prewarm: None,
    };
    worker.load().await;
    // Model load stays off the first publish. The first reading reuses it.
    // An absent optional service stays quiet until explicitly queried, like the
    // other adapters. Configured Voice announces its state after runtime Ready.
    worker.begin_prewarm();
    if worker.config.is_some() {
        worker.publish().await;
    }
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Ok(command) = command else { break; };
                worker.command(command).await;
                worker.publish().await;
            }
            stop = stop_speaking.recv() => {
                if stop.is_ok() && matches!(
                    worker.state.activity,
                    VoiceActivity::Speaking | VoiceActivity::PreparingSpeech | VoiceActivity::Paused
                ) {
                    worker.stop().await;
                    worker.publish().await;
                }
            }
            update = received.recv() => {
                if let Ok((generation, update)) = update && generation == worker.generation && worker.job.is_some() {
                    match update {
                        Update::Progress(bytes) => if let Some((received, _)) = worker.state.download.as_mut() { *received = bytes; },
                        Update::SetupStage(stage) => worker.state.setup_stage = stage,
                        Update::Input(AudioInputStatus::PermissionRequested) => worker.state.activity = VoiceActivity::AwaitingMicrophonePermission,
                        Update::Input(AudioInputStatus::Ready { device }) => {
                            worker.state.microphone = Some(device);
                            worker.state.activity = VoiceActivity::Recording;
                        },
                        Update::Input(AudioInputStatus::Level(level)) => worker.state.input_level = level.min(100),
                        Update::Activity(activity) => {
                            if worker.state.activity == VoiceActivity::Paused { worker.paused_activity = activity; }
                            else { worker.state.activity = activity; }
                        },
                    }
                    worker.publish().await;
                }
            }
            result = async { match worker.job.as_mut() { Some(job) => (&mut job.task).await, None => std::future::pending().await } } => {
                worker.job = None;
                worker.state.download = None;
                worker.state.activity = VoiceActivity::Idle;
                worker.state.message_id = None;
                match result {
                    Ok(Ok(Outcome::Installed)) => { worker.state.installed = true; worker.state.enabled = true; worker.state.notice = Some("Voice is ready. Choose the microphone to start talking, or Read aloud beside a message.".into()); worker.begin_prewarm(); worker.save().await; }
                    Ok(Ok(Outcome::Transcript { session_id, request_id, text, languages })) => { worker.state.detected_languages = languages; let _ = worker.events.send(Event::Voice(VoiceEvent::Transcript { session_id, request_id, text })).await; }
                    Ok(Ok(Outcome::Spoken)) => {}
                    Ok(Ok(Outcome::RecordingFailed(error))) => {
                        worker.state.notice = Some(error.to_string());
                        worker.state.microphone_issue = match error {
                            AudioError::Permission(issue) => Some(issue),
                            AudioError::Device(_) => None,
                        };
                    }
                    Ok(Ok(Outcome::TranscriptionFailed { recording, notice })) => {
                        worker.retry = Some(recording);
                        worker.state.can_retry = true;
                        worker.state.notice = Some(format!("{notice} Your recording is kept. Choose Retry or Discard recording."));
                    }
                    Ok(Err(error)) => worker.state.notice = Some(error),
                    Err(_) => worker.state.notice = Some("Voice stopped unexpectedly. Please try again.".into()),
                }
                worker.publish().await;
            }
        }
    }
    worker.stop().await;
    worker.release_speech().await;
}

impl Worker {
    async fn load(&mut self) {
        self.state.supported = self.config.is_some() && package::engine().is_some();
        if let Some(config) = &self.config {
            let root = config.directory.clone();
            match tokio::task::spawn_blocking(move || {
                crate::private_storage::private_directory(&root)?;
                let mut options = std::fs::OpenOptions::new();
                options.create(true).read(true).write(true).truncate(false);
                #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt as _; options.mode(0o600); }
                let lock = options.open(root.join("voice.lock")).map_err(|_| "Couldn't open Voice. Check the app data folder's permissions.".to_owned())?;
                crate::private_storage::private_file(&root.join("voice.lock"))?;
                fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "Voice is in use by another copy of Sovra. Close that copy and restart this one.".to_owned())?;
                // Only this owner's stale scratch files are removed after a crash.
                for entry in std::fs::read_dir(&root).map_err(|_| "Couldn't open voice files.")? {
                    let entry = entry.map_err(|_| "Couldn't inspect voice files.")?;
                    if entry.file_name().to_string_lossy().starts_with("audio-") && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        std::fs::remove_dir_all(entry.path()).map_err(|_| "Couldn't remove an old voice recording.")?;
                    }
                }
                let settings = std::fs::read(root.join("settings.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
                    .unwrap_or_default();
                Ok::<_, String>((package::ready(&root), settings, lock))
            })
            .await
            {
                Ok(Ok((installed, settings, lock))) => {
                    self.lease = Some(lock);
                    self.state.installed = installed;
                    self.state.enabled = !settings.disabled;
                    self.state.reading_voice = settings.reading_voice;
                    self.state.speed_percent = settings.speed.unwrap_or(100).clamp(75, 150);
                }
                Ok(Err(error)) => { self.state.supported = false; self.state.notice = Some(error); },
                Err(_) => self.state.notice = Some("Couldn't open voice settings.".into()),
            }
        }
    }
    async fn publish(&self) {
        let _ = self
            .events
            .send(Event::Voice(VoiceEvent::Changed(self.state.clone())))
            .await;
    }
    async fn stop(&mut self) {
        self.generation += 1;
        if let Some(job) = self.job.take() {
            job.stop().await;
        }
        self.state.download = None;
        self.state.input_level = 0;
        self.state.microphone_issue = None;
        self.state.activity = VoiceActivity::Idle;
        self.state.message_id = None;
        self.state.can_retry = false;
        self.state.recording_request = None;
        self.state.detected_languages.clear();
        if let Some(recording) = self.retry.take() {
            let _ = tokio::task::spawn_blocking(move || drop(recording)).await;
        }
    }
    fn begin_prewarm(&mut self) {
        if self.prewarm.is_some() || !self.state.ready() {
            return;
        }
        let Some(config) = &self.config else {
            return;
        };
        let root = config.directory.clone();
        let engine = self.engine.clone();
        self.prewarm = Some(Handle::current().spawn(async move {
            let _ = engine.ensure(&root, None).await;
        }));
    }
    async fn release_speech(&mut self) {
        if let Some(task) = self.prewarm.take() {
            task.abort();
            let _ = task.await;
        }
        self.engine.shutdown().await;
    }
    async fn save(&mut self) {
        if let Some(config) = &self.config
            && let Err(error) = crate::private_storage::write_private(
                &config.directory,
                "settings.json",
                &Settings {
                    disabled: !self.state.enabled,
                    speed: Some(self.state.speed_percent),
                    reading_voice: self.state.reading_voice,
                },
            )
            .await
        {
            self.state.notice = Some(error);
        }
    }
    async fn command(&mut self, command: VoiceCommand) {
        if self.lease.is_none()
            && !matches!(
                command,
                VoiceCommand::Refresh | VoiceCommand::Stop | VoiceCommand::Cancel
            )
        {
            self.state.notice.get_or_insert_with(|| {
                "Voice is unavailable in this copy of Sovra. Restart Sovra to try again.".into()
            });
            return;
        }
        match command {
            VoiceCommand::Refresh => {}
            VoiceCommand::OpenMicrophoneSettings => {
                if let Some(config) = &self.config {
                    let audio = config.audio.clone();
                    match tokio::task::spawn_blocking(move || audio.open_microphone_settings()).await {
                        Ok(Ok(())) => {},
                        Ok(Err(error)) => self.state.notice = Some(error.to_string()),
                        Err(_) => self.state.notice = Some("Couldn't open microphone settings. Open System Settings and choose Privacy & Security, then Microphone.".into()),
                    }
                }
            }
            VoiceCommand::Stop | VoiceCommand::Cancel => {
                let downloading = self.state.download.is_some();
                self.stop().await;
                self.state.notice = downloading.then(|| "Download paused. Choose Download to continue, or remove its files in Plugins.".into());
            }
            VoiceCommand::SetEnabled(enabled) => {
                self.stop().await;
                if !enabled {
                    self.release_speech().await;
                }
                self.state.enabled = enabled;
                self.save().await;
                if enabled {
                    self.begin_prewarm();
                }
            }
            VoiceCommand::SetReadingVoice(voice) => {
                self.state.reading_voice = voice;
                self.save().await;
            }
            VoiceCommand::SetSpeed(speed) => {
                self.state.speed_percent = speed.clamp(75, 150);
                self.save().await;
            }
            VoiceCommand::Remove => {
                self.stop().await;
                self.release_speech().await;
                if let Some(config) = &self.config {
                    for name in ["installed", "downloads", "partial", "unpacking"] {
                        let path = config.directory.join(name);
                        if let Err(error) = tokio::fs::remove_dir_all(path).await
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            self.state.notice = Some("Couldn't remove voice files. Close other copies of Sovra and try again.".into());
                            return;
                        }
                    }
                    self.state.installed = false;
                    self.state.notice =
                        Some("Voice removed. Your messages and drafts are kept.".into());
                }
            }
            VoiceCommand::Install => {
                if self.job.is_some() || self.state.installed {
                    return;
                }
                if !self.state.supported {
                    self.state.notice =
                        Some("Voice is not available for this computer yet.".into());
                    return;
                }
                let Some(config) = &self.config else {
                    return;
                };
                let root = config.directory.clone();
                let total = package::files().map_or(0, |files| files.iter().map(|f| f.bytes).sum());
                self.state.download = Some((0, total));
                self.state.setup_stage = VoiceSetupStage::Downloading;
                self.state.notice = None;
                let JobContext {
                    signal,
                    sender,
                    receiver,
                    updates,
                    generation,
                } = self.job_context();
                let cancel = signal.clone();
                let task = Handle::current().spawn(async move {
                    let _controls = receiver;
                    let stage_updates = updates.clone();
                    package::install(
                        root,
                        cancel,
                        move |bytes| {
                            let _ = updates.try_send((generation, Update::Progress(bytes)));
                        },
                        move |stage| {
                            let _ = stage_updates.try_send((generation, Update::SetupStage(stage)));
                        },
                    )
                    .await?;
                    Ok(Outcome::Installed)
                });
                self.job = Some(Job {
                    task,
                    signal,
                    audio: sender,
                    paused: None,
                });
            }
            VoiceCommand::Record {
                session_id,
                request_id,
            } => {
                if !self.require_ready() || self.job.is_some() || self.state.can_retry {
                    let notice = self.state.notice.clone().unwrap_or_else(|| {
                        "Finish or stop the current voice request before recording.".into()
                    });
                    self.state.notice = Some(notice.clone());
                    let _ = self
                        .events
                        .send(Event::Voice(VoiceEvent::RecordingRejected {
                            session_id,
                            request_id,
                            notice,
                        }))
                        .await;
                    return;
                }
                self.state.detected_languages.clear();
                self.state.recording_request = Some((session_id.clone(), request_id));
                let Some(config) = &self.config else {
                    return;
                };
                let (root, audio) = (config.directory.clone(), config.audio.clone());
                self.state.activity = VoiceActivity::OpeningMicrophone;
                self.state.microphone_issue = None;
                self.state.input_level = 0;
                self.state.notice = None;
                let JobContext {
                    signal,
                    sender,
                    receiver,
                    updates,
                    generation,
                } = self.job_context();
                let cancel = signal.clone();
                let task = Handle::current().spawn(async move {
                    let scratch = scratch(root.clone()).await?;
                    let path = scratch.path().to_owned();
                    let capture_updates = updates.clone();
                    let recorded = tokio::task::spawn_blocking(move || {
                        audio.record(
                            &path,
                            &receiver,
                            Box::new(move |status| {
                                let _ =
                                    capture_updates.try_send((generation, Update::Input(status)));
                            }),
                        )
                    })
                    .await
                    .map_err(|_| "The microphone stopped.".to_owned())?;
                    let pieces = match recorded {
                        Ok(pieces) => pieces,
                        Err(error) => return Ok(Outcome::RecordingFailed(error)),
                    };
                    if cancel.load(Ordering::SeqCst) != crate::download::GO {
                        return Err("Recording cancelled.".into());
                    }
                    let _ = updates
                        .send((generation, Update::Activity(VoiceActivity::Transcribing)))
                        .await;
                    transcribe_recording(
                        &root,
                        RecordedAudio {
                            scratch,
                            pieces,
                            next: 0,
                            languages: Vec::new(),
                            text: String::new(),
                            session_id,
                            request_id,
                        },
                        &cancel,
                    )
                    .await
                });
                self.job = Some(Job {
                    task,
                    signal,
                    audio: sender,
                    paused: None,
                });
            }
            VoiceCommand::RetryTranscription => {
                if !self.require_ready() || self.job.is_some() {
                    return;
                }
                let Some(recording) = self.retry.take() else {
                    return;
                };
                let Some(config) = &self.config else {
                    return;
                };
                let root = config.directory.clone();
                self.state.can_retry = false;
                self.state.notice = None;
                self.state.activity = VoiceActivity::Transcribing;
                let JobContext {
                    signal,
                    sender,
                    receiver,
                    ..
                } = self.job_context();
                let cancel = signal.clone();
                let task = Handle::current().spawn(async move {
                    let _controls = receiver;
                    transcribe_recording(&root, recording, &cancel).await
                });
                self.job = Some(Job {
                    task,
                    signal,
                    audio: sender,
                    paused: None,
                });
            }
            VoiceCommand::FinishRecording => {
                if matches!(
                    self.state.activity,
                    VoiceActivity::Recording
                        | VoiceActivity::OpeningMicrophone
                        | VoiceActivity::AwaitingMicrophonePermission
                ) && let Some(job) = &self.job
                {
                    let _ = job.audio.send(AudioControl::Finish);
                }
            }
            VoiceCommand::Speak { message_id, text } => {
                if !self.require_ready() {
                    return;
                }
                if self.state.can_retry {
                    self.state.notice = Some(
                        "Retry or discard your kept recording before listening to a message."
                            .into(),
                    );
                    return;
                }
                if matches!(
                    self.state.activity,
                    VoiceActivity::OpeningMicrophone
                        | VoiceActivity::AwaitingMicrophonePermission
                        | VoiceActivity::Recording
                        | VoiceActivity::Transcribing
                ) {
                    self.state.notice = Some(
                        "Finish or cancel your recording before listening to a message.".into(),
                    );
                    return;
                }
                let text = sovra_core::hide_memory_citation_tokens(&text).into_owned();
                if text.trim().is_empty() {
                    self.state.notice = Some("There are no words to read in this message.".into());
                    return;
                }
                if text.len() > 100_000 {
                    self.state.notice = Some("This message is too long to read at once. Choose Listen to a message in Skills and paste a shorter passage.".into());
                    return;
                }
                self.stop().await;
                let Some(config) = &self.config else {
                    return;
                };
                let (root, audio) = (config.directory.clone(), config.audio.clone());
                let speed = self.state.speed_percent;
                let voice = self.state.reading_voice;
                self.state.activity = VoiceActivity::PreparingSpeech;
                self.state.message_id = Some(message_id);
                self.state.notice = None;
                let engine = self.engine.clone();
                let JobContext {
                    signal,
                    sender,
                    receiver,
                    updates,
                    generation,
                } = self.job_context();
                let cancel = signal.clone();
                let paused = Arc::new(AtomicBool::new(false));
                let job_paused = paused.clone();
                let task = Handle::current().spawn(async move {
                    let scratch = scratch(root.clone()).await?;
                    let paths = [
                        scratch.path().join("speech-0.wav"),
                        scratch.path().join("speech-1.wav"),
                    ];
                    let chunks = sovra_core::voice::speech_chunks(&text);
                    let mut receiver = receiver;
                    // Later spans wait until this play() returns, which is after its
                    // ready callback. Stop during the wait does not start another one.
                    let _ = engine.ensure(&root, Some(&cancel)).await;
                    if chunks.is_empty() {
                        return Ok(Outcome::Spoken);
                    }
                    if engine.ready(voice).await {
                        engine
                            .synthesize(chunks[0], speed, voice, &paths[0], &cancel)
                            .await?;
                    } else {
                        engine::synthesize(&root, chunks[0], speed, voice, &paths[0], &cancel)
                            .await?;
                    }
                    for index in 0..chunks.len() {
                        wait_for_playback(&cancel, &paused).await?;
                        let wav = &paths[index % 2];
                        let (device, path, ready_updates) =
                            (audio.clone(), wav.clone(), updates.clone());
                        let playback = tokio::task::spawn_blocking(move || {
                            device
                                .play(
                                    &path,
                                    &receiver,
                                    Box::new(move || {
                                        let _ = ready_updates.try_send((
                                            generation,
                                            Update::Activity(VoiceActivity::Speaking),
                                        ));
                                    }),
                                )
                                .map_err(|e| e.to_string())?;
                            Ok::<_, String>(receiver)
                        });
                        // Keep just one part ahead. Join both jobs before reusing a path or
                        // dropping the temporary directory, including on stop or device error.
                        let prepare_next = async {
                            if let Some(next) = chunks.get(index + 1) {
                                let path = &paths[(index + 1) % 2];
                                if engine.ready(voice).await {
                                    engine.synthesize(next, speed, voice, path, &cancel).await?;
                                } else {
                                    engine::synthesize(&root, next, speed, voice, path, &cancel)
                                        .await?;
                                }
                            }
                            Ok::<(), String>(())
                        };
                        let finish_playback = async {
                            let result = playback
                                .await
                                .map_err(|_| "The speakers stopped.".to_owned())
                                .and_then(|result| result);
                            if result.is_err() {
                                cancel.store(crate::download::CANCEL, Ordering::SeqCst);
                            } else if index + 1 < chunks.len() {
                                let _ = updates.try_send((
                                    generation,
                                    Update::Activity(VoiceActivity::PreparingSpeech),
                                ));
                            }
                            result
                        };
                        let (played, prepared) = tokio::join!(finish_playback, prepare_next);
                        receiver = played?;
                        prepared?;
                    }
                    Ok(Outcome::Spoken)
                });
                self.job = Some(Job {
                    task,
                    signal,
                    audio: sender,
                    paused: Some(job_paused),
                });
            }
            VoiceCommand::Pause | VoiceCommand::Resume => {
                let pausing = matches!(command, VoiceCommand::Pause);
                if pausing
                    && !matches!(
                        self.state.activity,
                        VoiceActivity::Speaking | VoiceActivity::PreparingSpeech
                    )
                    || !pausing && self.state.activity != VoiceActivity::Paused
                {
                    return;
                }
                if let Some(job) = &self.job
                    && let Some(paused) = &job.paused
                {
                    paused.store(pausing, Ordering::SeqCst);
                    let control = if pausing {
                        AudioControl::Pause
                    } else {
                        AudioControl::Resume
                    };
                    let _ = job.audio.send(control);
                    if pausing {
                        self.paused_activity = self.state.activity.clone();
                        self.state.activity = VoiceActivity::Paused;
                    } else {
                        self.state.activity = self.paused_activity.clone();
                    }
                }
            }
        }
    }
    fn require_ready(&mut self) -> bool {
        if self.state.ready() {
            true
        } else {
            self.state.notice = Some(
                if self.state.installed {
                    "Turn on Voice in Plugins to use it."
                } else {
                    "Add Voice to use your microphone or listen to messages."
                }
                .into(),
            );
            false
        }
    }
    fn job_context(&mut self) -> JobContext {
        self.generation += 1;
        let (sender, receiver) = mpsc::channel();
        JobContext {
            signal: Arc::new(AtomicU8::new(crate::download::GO)),
            sender,
            receiver,
            updates: self.updates.clone(),
            generation: self.generation,
        }
    }
}

async fn scratch(root: PathBuf) -> Result<tempfile::TempDir, String> {
    tokio::task::spawn_blocking(move || tempfile::Builder::new().prefix("audio-").tempdir_in(root))
        .await
        .map_err(|_| "Couldn't prepare voice files.".to_owned())?
        .map_err(|_| "Couldn't save temporary audio. Check free disk space.".to_owned())
}

async fn transcribe_recording(
    root: &std::path::Path,
    mut recording: RecordedAudio,
    signal: &Arc<AtomicU8>,
) -> Result<Outcome, String> {
    if recording.pieces.is_empty() || recording.pieces.len() > 12 {
        return Err("The recording didn't contain any words. Please try again.".into());
    }
    while recording.next < recording.pieces.len() {
        if signal.load(Ordering::SeqCst) != crate::download::GO {
            return Err("Recording cancelled.".into());
        }
        // Reuse the model across pieces while bounding a single inference batch.
        let end = (recording.next + 3).min(recording.pieces.len());
        match engine::transcribe(root, &recording.pieces[recording.next..end], signal).await {
            Ok(parts) => {
                for part in parts {
                    if !part.text.trim().is_empty() {
                        recording.text =
                            sovra_core::voice::append_transcript(&recording.text, part.text.trim());
                        if !part.lang.is_empty() && !recording.languages.contains(&part.lang) {
                            recording.languages.push(part.lang);
                        }
                    }
                }
                recording.next = end;
            }
            Err(notice) => {
                if signal.load(Ordering::SeqCst) != crate::download::GO {
                    return Err("Recording cancelled.".into());
                }
                return Ok(Outcome::TranscriptionFailed { recording, notice });
            }
        }
    }
    if recording.text.is_empty() {
        recording.next = 0;
        return Ok(Outcome::TranscriptionFailed {
            recording,
            notice: "I couldn't hear any words. Try speaking closer to the microphone.".into(),
        });
    }
    let RecordedAudio {
        scratch,
        session_id,
        request_id,
        text,
        languages,
        ..
    } = recording;
    let _ = tokio::task::spawn_blocking(move || drop(scratch)).await;
    Ok(Outcome::Transcript {
        session_id,
        request_id,
        text,
        languages,
    })
}

async fn wait_for_playback(signal: &AtomicU8, paused: &AtomicBool) -> Result<(), String> {
    loop {
        if signal.load(Ordering::SeqCst) != crate::download::GO {
            return Err("Reading stopped.".into());
        }
        if !paused.load(Ordering::SeqCst) {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_pause_between_speech_pieces_waits_for_resume_or_cancellation() {
        let signal = Arc::new(AtomicU8::new(crate::download::GO));
        let paused = Arc::new(AtomicBool::new(true));
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                wait_for_playback(&signal, &paused)
            )
            .await
            .is_err()
        );
        paused.store(false, Ordering::SeqCst);
        assert!(wait_for_playback(&signal, &paused).await.is_ok());
        paused.store(true, Ordering::SeqCst);
        signal.store(crate::download::CANCEL, Ordering::SeqCst);
        assert!(wait_for_playback(&signal, &paused).await.is_err());
    }
}
