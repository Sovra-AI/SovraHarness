//! Teaching a real AI model: downloading it, teaching it in owned steps, saving
//! the result, and talking to it.
//!
//! The training actor owns all of it, beside its own runs. The download is one
//! owned task; teaching is one blocking job at a time (open the model, learn
//! from one lesson, save, finish), and between two jobs the actor answers
//! commands, gives way to chat and saves a checkpoint now and then. Talking is
//! one blocking job whose words stream back through a channel.
//!
//! What may teach a model: only what the person picked for this run (the
//! sample, pasted text, one file) or what they marked "OK to train on".

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use sovra_core::training::{
    ChartPoint, HardwareInfo,
    tune::{
        AddonPlan, ChatTurn, DownloadStatus, Fit, Lessons, ModelDownload, ModelKey, OpenModel,
        Speaker, StepReport, Talk, TaughtModel, TuneCommand, TuneEngine, TuneError, TunePhase,
        TunePlan, TuneRunState, TuneSession, TuneSettings, TunedCard, TunedId, decode_addon,
        disk_shortfall, encode_addon, lessons,
    },
};
use tokio::task::JoinHandle;

use super::{Actor, joined};

mod download;
mod files;

/// Time between two checkpoints while teaching.
const SAVE_EVERY_MS: u64 = 60_000;

/// What to do with the run once the job that is out comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Continue,
    Pause,
    Stop,
}

/// The download going on now.
struct Download {
    key: ModelKey,
    task: JoinHandle<download::Fetched>,
    signal: Arc<AtomicU8>,
    /// When it started and how much was already there, for its speed.
    started: Instant,
    started_bytes: u64,
}

/// A teaching job's result. Each one hands the run back.
pub(super) enum Done {
    Prepared(Result<Prepared, String>),
    Stepped {
        session: Box<dyn TuneSession>,
        result: Result<Stepped, String>,
    },
    Saved {
        session: Box<dyn TuneSession>,
        result: Result<(), String>,
    },
    Finished {
        session: Box<dyn TuneSession>,
        result: Result<(TaughtModel, Option<u32>), String>,
    },
}

/// A loss measured on the kept-back lessons, in thousandths. `None` inside
/// when the text was too short to keep any back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Measured(Option<u32>);

/// The download progress channel: which model, and its bytes on disk.
type Progress = (Sender<(ModelKey, u64)>, Receiver<(ModelKey, u64)>);

pub(super) struct Prepared {
    model: Arc<dyn OpenModel>,
    session: Box<dyn TuneSession>,
    /// Measured now, for a run that starts fresh.
    check_before: Option<Measured>,
    /// A checkpoint was refused and set aside; the run starts over.
    restarted: bool,
}

pub(super) struct Stepped {
    report: StepReport,
    check: Option<Measured>,
    millis: u64,
    /// Whether a checkpoint was due, and how writing it went.
    saved: Option<Result<(), String>>,
}

/// A piece of a reply as it is written.
pub(super) struct Piece {
    conversation: u64,
    original: bool,
    text: String,
}

pub(super) struct Replied {
    conversation: u64,
    result: Result<(), String>,
}

/// Teaching real models: the parts the training actor holds.
pub(super) struct Tuner {
    engine: Option<Arc<dyn TuneEngine>>,
    client: Option<reqwest::Client>,
    download: Option<Download>,
    /// The run waits for the download in progress.
    teach_after: bool,
    progress: Progress,

    model: Option<Arc<dyn OpenModel>>,
    session: Option<Box<dyn TuneSession>>,
    lessons: Option<Arc<Lessons>>,
    job: Option<JoinHandle<Done>>,
    next: Next,
    /// The run's notes as last written, kept in step with the page.
    file: Option<files::RunFile>,
    tokens: u64,
    saved_ms: u64,

    talk_task: Option<JoinHandle<Replied>>,
    talk_stop: Arc<AtomicBool>,
    conversation: u64,
    pieces: (Sender<Piece>, Receiver<Piece>),
}

impl Tuner {
    pub(super) fn new(engine: Option<Arc<dyn TuneEngine>>) -> Self {
        Self {
            engine,
            client: None,
            download: None,
            teach_after: false,
            progress: async_channel::unbounded(),
            model: None,
            session: None,
            lessons: None,
            job: None,
            next: Next::Continue,
            file: None,
            tokens: 0,
            saved_ms: 0,
            talk_task: None,
            talk_stop: Arc::new(AtomicBool::new(false)),
            conversation: 0,
            pieces: async_channel::unbounded(),
        }
    }

    /// Anything for the actor's loop to wait on.
    pub(super) async fn next_event(&mut self) -> TuneEvent {
        let progress = self.progress.1.clone();
        let pieces = self.pieces.1.clone();
        let download = &mut self.download;
        let download = async move {
            match download {
                Some(download) => (&mut download.task).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            Ok(piece) = pieces.recv() => TuneEvent::Piece(piece),
            Ok((key, bytes)) = progress.recv() => TuneEvent::Progress(key, bytes),
            result = download => TuneEvent::Downloaded(result.unwrap_or_else(|_| {
                download::Fetched::Failed("The download stopped unexpectedly. Press Continue to try again.".into())
            })),
            result = joined(&mut self.job) => TuneEvent::Job(result.ok()),
            result = joined(&mut self.talk_task) => TuneEvent::Replied(result.ok()),
        }
    }
}

pub(super) enum TuneEvent {
    Piece(Piece),
    Progress(ModelKey, u64),
    Downloaded(download::Fetched),
    Job(Option<Done>),
    Replied(Option<Replied>),
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
        })
}

fn words(error: &TuneError) -> String {
    error.to_string()
}

impl Actor {
    fn tune_root(&self) -> Option<PathBuf> {
        self.root().map(|root| files::tune_root(&root))
    }

    fn hardware_now(&self) -> HardwareInfo {
        self.state.hardware.clone().unwrap_or_default()
    }

    /// Reads what is on disk: downloads, taught models and the last run. At
    /// start and whenever the page opens.
    pub(super) async fn load_tune(&mut self) {
        let Some(root) = self.tune_root() else {
            return;
        };
        self.state.tune.available = self.tune.engine.is_some();
        if !self.state.tune.available {
            return;
        }
        let downloading = self.tune.download.as_ref().map(|download| download.key);
        let previous = self.state.tune.downloads.clone();
        let read_run = self.tune.file.is_none() && self.state.tune.run.is_none();
        let scanned = tokio::task::spawn_blocking(move || {
            let models = files::models(&root);
            let downloads: Vec<ModelDownload> = ModelKey::ALL
                .into_iter()
                .map(|key| {
                    let status = if Some(key) == downloading {
                        previous
                            .iter()
                            .find(|download| download.key == key)
                            .map_or(DownloadStatus::Checking, |download| download.status)
                    } else if download::is_ready(&models, key) {
                        DownloadStatus::Ready
                    } else {
                        let received = download::received(
                            &download::partial_folder(&models, key),
                            &download::Wanted::for_model(key),
                        );
                        if received > 0 {
                            DownloadStatus::Paused { received }
                        } else {
                            DownloadStatus::Missing
                        }
                    };
                    ModelDownload { key, status }
                })
                .collect();
            let run = if read_run {
                Some(files::read_run(&root))
            } else {
                None
            };
            (
                downloads,
                files::scan_taught(&root),
                files::free_space(&root),
                run,
            )
        })
        .await;
        let Ok((downloads, taught, free, run)) = scanned else {
            return;
        };
        self.state.tune.downloads = downloads;
        self.state.tune.taught = taught;
        self.state.tune.free_disk_bytes = free;
        match run {
            Some(Ok(Some(run))) => {
                let phase = if run.result().is_some() {
                    TunePhase::Complete
                } else if self.state.tune.download(run.model).ready() {
                    TunePhase::Paused
                } else {
                    TunePhase::Downloading
                };
                self.state.tune.run = Some(run.state(phase));
                self.tune.tokens = run.tokens;
                self.tune.file = Some(run);
            }
            Some(Err(error)) => self.state.tune.error = Some(error),
            Some(Ok(None)) | None => {}
        }
    }

    fn set_download(&mut self, key: ModelKey, status: DownloadStatus) {
        match self
            .state
            .tune
            .downloads
            .iter_mut()
            .find(|download| download.key == key)
        {
            Some(download) => download.status = status,
            None => self
                .state
                .tune
                .downloads
                .push(ModelDownload { key, status }),
        }
    }

    pub(super) async fn tune_command(&mut self, command: TuneCommand) -> Result<(), String> {
        self.state.tune.error = None;
        self.state.tune.notice = None;
        if self.tune.engine.is_none() {
            return Err("This copy of Sovra cannot teach real AI models.".into());
        }
        match command {
            TuneCommand::Teach(plan) => self.teach(*plan).await,
            TuneCommand::Download(key) => self.download_only(key).await,
            TuneCommand::PauseDownload => {
                if let Some(download) = &self.tune.download {
                    download.signal.store(download::PAUSE, Ordering::SeqCst);
                }
                Ok(())
            }
            TuneCommand::CancelDownload(key) => self.cancel_download(key).await,
            TuneCommand::Pause => {
                self.pause_tune();
                Ok(())
            }
            TuneCommand::Resume => self.resume_tune().await,
            TuneCommand::Stop => self.stop_tune().await,
            TuneCommand::Discard => self.discard_tune().await,
            TuneCommand::Talk {
                model,
                message,
                compare,
            } => self.talk(model, &message, compare),
            TuneCommand::StopReply => {
                self.tune.talk_stop.store(true, Ordering::SeqCst);
                Ok(())
            }
            TuneCommand::NewConversation(model) => {
                if self.state.tune.talk.as_ref().is_some_and(Talk::busy) {
                    return Err("Wait for the reply to finish, or press Stop.".into());
                }
                if self.state.tune.taught(model).is_none() {
                    return Err("That taught model is no longer here.".into());
                }
                self.state.tune.talk = Some(Talk::new(model));
                Ok(())
            }
            TuneCommand::RemoveDownload(key) => self.remove_download(key).await,
        }
    }

    // ---- downloading ------------------------------------------------------

    async fn download_only(&mut self, key: ModelKey) -> Result<(), String> {
        if self.state.tune.download(key).ready() {
            self.state.tune.notice = Some(format!("{} is already downloaded.", key.info().title));
            return Ok(());
        }
        if self.tune.download.is_some() {
            return Err("Another model is downloading. Wait for it, or pause it first.".into());
        }
        self.start_download(key, false).await
    }

    async fn start_download(&mut self, key: ModelKey, teach_after: bool) -> Result<(), String> {
        let Some(root) = self.tune_root() else {
            return Ok(());
        };
        let models = files::models(&root);
        let wanted = download::Wanted::for_model(key);
        let (partial, ready) = (
            download::partial_folder(&models, key),
            download::ready_folder(&models, key),
        );
        let (have, free) = {
            let (partial, wanted, root) = (partial.clone(), wanted.clone(), root.clone());
            tokio::task::spawn_blocking(move || {
                (
                    download::received(&partial, &wanted),
                    files::free_space(&root),
                )
            })
            .await
            .map_err(|_| "Sovra could not look at the disk.".to_owned())?
        };
        self.state.tune.free_disk_bytes = free;
        let remaining = key.info().download_bytes().saturating_sub(have);
        if let Some(free) = free
            && let Some(short) = disk_shortfall(remaining, free)
        {
            return Err(format!(
                "There is not enough free disk space for this model. Free up {} more, then try again.",
                sovra_core::training::tune::size_words(short)
            ));
        }
        let client = if let Some(client) = &self.tune.client {
            client.clone()
        } else {
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(20))
                .build()
                .map_err(|_| "Sovra could not start the download.".to_owned())?;
            self.tune.client = Some(client.clone());
            client
        };
        let signal = Arc::new(AtomicU8::new(download::GO));
        let progress = self.tune.progress.0.clone();
        let task_signal = signal.clone();
        let revision = key.info().revision;
        // Owned by `self.tune.download`: paused on quit and awaited.
        let task = tokio::runtime::Handle::current().spawn(async move {
            download::fetch(
                &client,
                &wanted,
                revision,
                &partial,
                &ready,
                &task_signal,
                &move |bytes| {
                    let _ = progress.try_send((key, bytes));
                },
            )
            .await
        });
        self.tune.download = Some(Download {
            key,
            task,
            signal,
            started: Instant::now(),
            started_bytes: have,
        });
        self.tune.teach_after = teach_after;
        self.set_download(
            key,
            DownloadStatus::Downloading {
                received: have,
                bytes_per_second: 0,
            },
        );
        Ok(())
    }

    fn download_progress(&mut self, key: ModelKey, bytes: u64) {
        let Some(download) = &self.tune.download else {
            return;
        };
        if download.key != key {
            return;
        }
        let seconds = download.started.elapsed().as_secs_f64();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a download speed is a small positive number"
        )]
        let bytes_per_second = if seconds > 1.0 {
            (bytes.saturating_sub(download.started_bytes) as f64 / seconds) as u64
        } else {
            0
        };
        let status = if bytes >= key.info().download_bytes() {
            DownloadStatus::Checking
        } else {
            DownloadStatus::Downloading {
                received: bytes,
                bytes_per_second,
            }
        };
        self.set_download(key, status);
        self.unpublished = true;
    }

    async fn finish_download(&mut self, fetched: download::Fetched) {
        let Some(download) = self.tune.download.take() else {
            return;
        };
        let key = download.key;
        let teach_after = std::mem::take(&mut self.tune.teach_after);
        let root = self.tune_root();
        match fetched {
            download::Fetched::Done => {
                self.set_download(key, DownloadStatus::Ready);
                if let Some(root) = &root {
                    let root = root.clone();
                    self.state.tune.free_disk_bytes =
                        tokio::task::spawn_blocking(move || files::free_space(&root))
                            .await
                            .ok()
                            .flatten();
                }
                let waiting = self.state.tune.run.as_ref().is_some_and(|run| {
                    run.phase == TunePhase::Downloading && run.model == Some(key)
                });
                if teach_after && waiting && (self.state.phase.busy() || self.held_by_help()) {
                    // Other training was started while this download waited:
                    // two all-cores jobs side by side would only slow both.
                    self.set_phase(TunePhase::Paused);
                    self.state.tune.notice = Some(format!(
                        "{} is downloaded and checked. Press Continue once this computer's other training is paused.",
                        key.info().title
                    ));
                } else if teach_after && waiting {
                    self.yield_auto_help();
                    self.prepare_tune(Next::Continue);
                } else {
                    self.state.tune.notice =
                        Some(format!("{} is downloaded and checked.", key.info().title));
                }
            }
            download::Fetched::Paused(received) => {
                self.set_download(key, DownloadStatus::Paused { received });
            }
            download::Fetched::Cancelled => {
                if let Some(root) = &root {
                    let partial = download::partial_folder(&files::models(root), key);
                    let _ = tokio::fs::remove_dir_all(partial).await;
                }
                self.set_download(key, DownloadStatus::Missing);
            }
            download::Fetched::Failed(error) => {
                let received = match &root {
                    Some(root) => {
                        let partial = download::partial_folder(&files::models(root), key);
                        let wanted = download::Wanted::for_model(key);
                        tokio::task::spawn_blocking(move || download::received(&partial, &wanted))
                            .await
                            .unwrap_or(0)
                    }
                    None => 0,
                };
                self.set_download(
                    key,
                    if received > 0 {
                        DownloadStatus::Paused { received }
                    } else {
                        DownloadStatus::Missing
                    },
                );
                self.state.tune.error = Some(error);
            }
        }
    }

    /// Cancels one model's download: the running one is stopped and deleted, a
    /// paused one has what arrived deleted. Nothing of any other model is touched.
    async fn cancel_download(&mut self, key: ModelKey) -> Result<(), String> {
        // A run waiting for this model goes with its download, never with the
        // download of some other model.
        let waiting_run = self
            .state
            .tune
            .run
            .as_ref()
            .is_some_and(|run| run.phase == TunePhase::Downloading && run.model == Some(key));
        if waiting_run {
            // The run never started learning: nothing of it is lost.
            self.forget_run().await;
        }
        if let Some(download) = &self.tune.download
            && download.key == key
        {
            download.signal.store(download::CANCEL, Ordering::SeqCst);
            return Ok(());
        }
        if !matches!(self.state.tune.download(key), DownloadStatus::Paused { .. }) {
            return Ok(());
        }
        // A paused download: delete what arrived.
        let Some(root) = self.tune_root() else {
            return Ok(());
        };
        let partial = download::partial_folder(&files::models(&root), key);
        let _ = tokio::fs::remove_dir_all(&partial).await;
        // Said to be gone only when it is: a folder that could not be deleted
        // still holds its gigabytes.
        let wanted = download::Wanted::for_model(key);
        let left = tokio::task::spawn_blocking(move || download::received(&partial, &wanted))
            .await
            .unwrap_or(0);
        self.state.tune.free_disk_bytes = files::free_space(&root);
        if left > 0 {
            self.set_download(key, DownloadStatus::Paused { received: left });
            return Err(
                "Sovra could not delete what had arrived of that model. Close anything using its files, then try again."
                    .into(),
            );
        }
        self.set_download(key, DownloadStatus::Missing);
        Ok(())
    }

    async fn remove_download(&mut self, key: ModelKey) -> Result<(), String> {
        let in_use = self.tune.download.as_ref().is_some_and(|d| d.key == key)
            || self
                .state
                .tune
                .run
                .as_ref()
                .is_some_and(|run| run.model == Some(key) && run.phase.busy())
            || self.state.tune.talk.as_ref().is_some_and(|talk| {
                talk.busy()
                    && self
                        .state
                        .tune
                        .taught(talk.model)
                        .is_some_and(|model| model.card.base == key)
            });
        if in_use {
            return Err("That model is in use. Wait until it has finished, then try again.".into());
        }
        let Some(root) = self.tune_root() else {
            return Ok(());
        };
        let models = files::models(&root);
        let _ = tokio::fs::remove_dir_all(download::partial_folder(&models, key)).await;
        match tokio::fs::remove_dir_all(download::ready_folder(&models, key)).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("Sovra could not delete that model's files.".into()),
        }
        self.set_download(key, DownloadStatus::Missing);
        self.state.tune.free_disk_bytes = files::free_space(&root);
        self.state.tune.notice = Some(format!(
            "{} was removed from this computer. Your taught models are kept; it downloads again when one is used.",
            key.info().title
        ));
        Ok(())
    }

    // ---- teaching -----------------------------------------------------------

    async fn teach(&mut self, plan: TunePlan) -> Result<(), String> {
        if self.state.tune.busy() {
            return Err(
                "A model is already downloading or being taught. Wait for it, or pause it first."
                    .into(),
            );
        }
        // Not busy, but still a run: starting another would throw it away unasked.
        if self
            .state
            .tune
            .run
            .as_ref()
            .is_some_and(|run| run.phase == TunePhase::Downloading)
        {
            return Err(
                "A teaching run is waiting for its model to download. Continue the download, or cancel it, before starting another."
                    .into(),
            );
        }
        if self
            .state
            .tune
            .run
            .as_ref()
            .is_some_and(|run| run.phase == TunePhase::Paused)
        {
            return Err(
                "A paused teaching run is waiting. Press Continue, or Finish now to keep what it learned, before starting another."
                    .into(),
            );
        }
        // Only help the person chose holds teaching up; help Sovra started by
        // itself gives way (below), whether or not a packet is out right now.
        if self.state.phase.busy() || self.held_by_help() {
            return Err(
                "This computer is already training another model. Pause it or stop helping first."
                    .into(),
            );
        }
        let hardware = self.hardware_now();
        if Fit::of(plan.model.info(), &hardware) == Fit::TooLarge {
            return Err(words(&TuneError::NotEnoughMemory));
        }
        let Some(root) = self.tune_root() else {
            return Ok(());
        };
        let text = self.source_text(&plan.source).await?;
        let lessons = lessons(&text);
        if lessons.learn.is_empty() {
            return Err("There is not enough text to learn from. Use a longer text.".into());
        }
        let settings = TuneSettings::recommended(plan.preset, &hardware);
        let total_steps = settings.total_steps(lessons.learn.len());
        let file = files::RunFile {
            name: plan.name.clone(),
            model: plan.model,
            preset: plan.preset,
            source: plan.source.summary(text.len()),
            settings,
            step: 0,
            total_steps,
            loss_milli: None,
            check_before_milli: None,
            check_now_milli: None,
            elapsed_ms: 0,
            tokens: 0,
            chart: Vec::new(),
            stopping: false,
            result: None,
        };
        {
            let (root, file) = (root.clone(), file.clone());
            tokio::task::spawn_blocking(move || {
                crate::private_storage::private_directory(&root)?;
                files::clear_run_work(&root);
                crate::private_storage::write_private_now(&root, files::TEXT, text.as_bytes())
                    .map_err(|_| {
                        "The text could not be saved for teaching. Check free disk space."
                            .to_owned()
                    })?;
                files::write_run(&root, &file)
            })
            .await
            .map_err(|_| "The teaching run could not be saved.".to_owned())??;
        }
        self.tune.lessons = Some(Arc::new(lessons));
        self.tune.tokens = 0;
        self.tune.next = Next::Continue;
        let ready = self.state.tune.download(plan.model).ready();
        self.state.tune.run = Some(file.state(if ready {
            TunePhase::Preparing
        } else {
            TunePhase::Downloading
        }));
        self.tune.file = Some(file);
        // Teaching comes before help Sovra started by itself.
        self.yield_auto_help();
        if ready {
            self.prepare_tune(Next::Continue);
        } else if let Err(error) = self.start_download(plan.model, true).await {
            self.forget_run().await;
            return Err(error);
        }
        Ok(())
    }

    /// "Start over": throws a paused run away, with what it learned so far. The
    /// way out when its saved files can no longer be opened, which would
    /// otherwise leave it neither continuable nor finishable and block every
    /// later run.
    async fn discard_tune(&mut self) -> Result<(), String> {
        let Some(phase) = self.state.tune.run.as_ref().map(|run| run.phase) else {
            return Ok(());
        };
        if phase != TunePhase::Paused {
            return Err(
                "Only a paused teaching run can be started over. Pause it first, or wait for it to finish."
                    .into(),
            );
        }
        if self.tune.job.is_some() {
            return Err(
                "Sovra is still saving this run. Wait a moment, then press Start over again."
                    .into(),
            );
        }
        self.tune.session = None;
        self.tune.next = Next::Continue;
        self.tune.tokens = 0;
        self.forget_run().await;
        self.state.tune.notice =
            Some("That teaching run was removed. You can start a new one.".into());
        Ok(())
    }

    /// Drops a run: one that has not learned anything yet, or one the person
    /// chose to start over.
    async fn forget_run(&mut self) {
        self.state.tune.run = None;
        self.tune.file = None;
        self.tune.lessons = None;
        if let Some(root) = self.tune_root() {
            let _ = tokio::task::spawn_blocking(move || {
                files::clear_run_work(&root);
                let _ = std::fs::remove_file(root.join(files::RUN));
            })
            .await;
        }
    }

    /// Opens the model and the run on a blocking job: fresh, or from its
    /// checkpoint. `next` says what happens once it is open.
    fn prepare_tune(&mut self, next: Next) {
        let (Some(engine), Some(root), Some(file)) = (
            self.tune.engine.clone(),
            self.tune_root(),
            self.tune.file.clone(),
        ) else {
            return;
        };
        if let Some(run) = &mut self.state.tune.run {
            run.phase = TunePhase::Preparing;
        }
        self.tune.next = next;
        let lessons = self.tune.lessons.clone();
        let open = self
            .tune
            .model
            .clone()
            .filter(|model| model.key() == file.model);
        self.tune.job = Some(tokio::task::spawn_blocking(move || {
            Done::Prepared(prepare(&engine, open, &root, &file, lessons))
        }));
    }

    fn pause_tune(&mut self) {
        let Some(phase) = self.state.tune.run.as_ref().map(|run| run.phase) else {
            return;
        };
        match phase {
            TunePhase::Running | TunePhase::Preparing => {
                self.tune.next = Next::Pause;
                if self.tune.job.is_some() {
                    self.set_phase(TunePhase::Pausing);
                } else {
                    self.spawn_save();
                }
            }
            TunePhase::Downloading => {
                if let Some(download) = &self.tune.download {
                    download.signal.store(download::PAUSE, Ordering::SeqCst);
                }
            }
            TunePhase::Pausing | TunePhase::Paused | TunePhase::Finishing | TunePhase::Complete => {
            }
        }
    }

    async fn resume_tune(&mut self) -> Result<(), String> {
        let Some((phase, key)) = self
            .state
            .tune
            .run
            .as_ref()
            .map(|run| (run.phase, run.model.unwrap_or(ModelKey::SmolSmall)))
        else {
            return Ok(());
        };
        match phase {
            TunePhase::Downloading => {
                if self.tune.download.is_none() {
                    if self.state.tune.download(key).ready() {
                        self.prepare_tune(Next::Continue);
                    } else {
                        self.start_download(key, true).await?;
                    }
                }
            }
            TunePhase::Paused | TunePhase::Pausing => {
                if self.state.phase.busy() || self.held_by_help() {
                    return Err(
                        "This computer is already training another model. Pause it or stop helping first."
                            .into(),
                    );
                }
                // Teaching comes before help Sovra started by itself.
                self.yield_auto_help();
                if !self.state.tune.download(key).ready() {
                    // The phase only says "downloading" once a download is
                    // really under way.
                    if self.tune.download.is_none() {
                        self.start_download(key, true).await?;
                    }
                    self.set_phase(TunePhase::Downloading);
                } else if self.tune.session.is_some() || self.tune.job.is_some() {
                    self.tune.next = Next::Continue;
                    self.set_phase(TunePhase::Running);
                } else {
                    self.prepare_tune(Next::Continue);
                }
            }
            TunePhase::Preparing | TunePhase::Running | TunePhase::Finishing => {
                self.tune.next = Next::Continue;
            }
            TunePhase::Complete => {}
        }
        Ok(())
    }

    async fn stop_tune(&mut self) -> Result<(), String> {
        let Some((phase, key)) = self
            .state
            .tune
            .run
            .as_ref()
            .map(|run| (run.phase, run.model.unwrap_or(ModelKey::SmolSmall)))
        else {
            return Ok(());
        };
        match phase {
            TunePhase::Downloading => {
                // Nothing learned yet: the run goes, the download is kept.
                if let Some(download) = &self.tune.download {
                    download.signal.store(download::PAUSE, Ordering::SeqCst);
                }
                self.forget_run().await;
            }
            TunePhase::Running | TunePhase::Pausing | TunePhase::Preparing => {
                self.tune.next = Next::Stop;
                self.set_phase(TunePhase::Finishing);
                if self.tune.job.is_none() {
                    self.spawn_finish();
                }
            }
            TunePhase::Paused => {
                if let Some(file) = &mut self.tune.file {
                    file.stopping = true;
                }
                if self.tune.session.is_some() {
                    self.tune.next = Next::Stop;
                    self.spawn_finish();
                } else if self.state.tune.download(key).ready() {
                    self.prepare_tune(Next::Stop);
                } else {
                    return Err(
                        "The AI model it learns on is not on this computer. Press Continue to download it again first."
                            .into(),
                    );
                }
            }
            TunePhase::Finishing | TunePhase::Complete => {}
        }
        Ok(())
    }

    fn set_phase(&mut self, phase: TunePhase) {
        if let Some(run) = &mut self.state.tune.run {
            run.phase = phase;
        }
    }

    /// Between two jobs: the next step, a save, or the finish.
    pub(super) fn tick_tune(&mut self) {
        if self.tune.job.is_some() || self.tune.session.is_none() {
            return;
        }
        let Some((phase, done)) = self
            .state
            .tune
            .run
            .as_ref()
            .map(|run| (run.phase, run.step >= run.total_steps))
        else {
            return;
        };
        match (phase, self.tune.next) {
            (TunePhase::Running, Next::Continue) => {
                // A chat turn or a reply on this page comes first.
                if crate::model_priority::busy() {
                    return;
                }
                if done {
                    self.spawn_finish();
                } else {
                    self.spawn_step();
                }
            }
            (TunePhase::Running | TunePhase::Pausing, Next::Pause) => self.spawn_save(),
            (_, Next::Stop) | (TunePhase::Finishing, _) => self.spawn_finish(),
            _ => {}
        }
    }

    fn spawn_step(&mut self) {
        let (Some(root), Some(run)) = (self.tune_root(), self.state.tune.run.as_ref()) else {
            return;
        };
        let Some(mut session) = self.tune.session.take() else {
            return;
        };
        let check_every = self
            .tune
            .file
            .as_ref()
            .map_or(25, |file| file.settings.check_every.max(1));
        let save = self.now_ms().saturating_sub(self.tune.saved_ms) >= SAVE_EVERY_MS;
        let mut notes = self.tune.file.clone();
        if let Some(notes) = &mut notes {
            notes.update(run, self.tune.tokens);
        }
        self.tune.job = Some(tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let result = (|| {
                let report = session.advance().map_err(|error| words(&error))?;
                let check = if report.loss_milli.is_some()
                    && session.steps_done().is_multiple_of(check_every)
                {
                    Some(Measured(session.check().map_err(|error| words(&error))?))
                } else {
                    None
                };
                let saved = save.then(|| save_now(&*session, &root, notes.as_mut()));
                Ok(Stepped {
                    report,
                    check,
                    millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    saved,
                })
            })();
            Done::Stepped { session, result }
        }));
    }

    fn spawn_save(&mut self) {
        let (Some(root), Some(run)) = (self.tune_root(), self.state.tune.run.as_ref()) else {
            return;
        };
        let Some(session) = self.tune.session.take() else {
            return;
        };
        let mut notes = self.tune.file.clone();
        if let Some(notes) = &mut notes {
            notes.update(run, self.tune.tokens);
        }
        self.tune.job = Some(tokio::task::spawn_blocking(move || {
            let result = save_now(&*session, &root, notes.as_mut());
            Done::Saved { session, result }
        }));
    }

    fn spawn_finish(&mut self) {
        let (Some(root), Some(run), Some(file)) = (
            self.tune_root(),
            self.state.tune.run.clone(),
            self.tune.file.clone(),
        ) else {
            return;
        };
        let Some(mut session) = self.tune.session.take() else {
            return;
        };
        if let Some(run) = &mut self.state.tune.run {
            run.phase = TunePhase::Finishing;
        }
        let has_check = self
            .tune
            .lessons
            .as_ref()
            .is_some_and(|lessons| !lessons.check.is_empty());
        let tokens = self.tune.tokens;
        self.tune.job = Some(tokio::task::spawn_blocking(move || {
            let result = finish(&mut *session, &root, &run, file, has_check, tokens);
            Done::Finished { session, result }
        }));
    }

    fn finish_tune_job(&mut self, done: Option<Done>) {
        let Some(done) = done else {
            // The job panicked: what is on disk is the last saved step.
            self.tune.session = None;
            self.tune_failed(
                "Teaching stopped unexpectedly. The last saved step is kept; press Continue."
                    .into(),
            );
            return;
        };
        match done {
            Done::Prepared(Ok(prepared)) => {
                self.tune.model = Some(prepared.model);
                let session = prepared.session;
                if let Some(run) = &mut self.state.tune.run {
                    run.step = session.steps_done();
                    run.total_steps = session.total_steps();
                    if let Some(Measured(before)) = prepared.check_before {
                        run.check_before_milli = before;
                        run.check_now_milli = before;
                    }
                    if prepared.restarted {
                        run.chart.clear();
                        run.elapsed_ms = 0;
                        // Nothing of the attempt that was set aside counts
                        // towards this one's speed or its last result.
                        self.tune.tokens = 0;
                        run.loss_milli = None;
                        run.tokens_per_second = 0;
                        run.eta_ms = None;
                        self.state.tune.notice = Some(
                            "The saved progress could not be used, so teaching started over. The old file was set aside.".into(),
                        );
                    }
                    run.phase = match self.tune.next {
                        Next::Continue => TunePhase::Running,
                        Next::Pause => TunePhase::Paused,
                        Next::Stop => TunePhase::Finishing,
                    };
                }
                self.tune.session = Some(session);
                self.tune.saved_ms = self.now_ms();
                if self.tune.next == Next::Pause {
                    self.spawn_save();
                }
            }
            Done::Prepared(Err(error)) => {
                self.tune_failed(error);
            }
            Done::Stepped { session, result } => {
                self.tune.session = Some(session);
                match result {
                    Ok(stepped) => self.record_step(&stepped),
                    Err(error) => {
                        // The add-on in memory may be half changed: drop it and
                        // carry on from the last checkpoint.
                        self.tune.session = None;
                        self.tune_failed(error);
                    }
                }
            }
            Done::Saved { session, result } => {
                self.tune.session = Some(session);
                self.tune.saved_ms = self.now_ms();
                if let Err(error) = result {
                    self.state.tune.error = Some(error);
                }
                if self.tune.next == Next::Pause
                    && let Some(run) = &mut self.state.tune.run
                {
                    run.phase = TunePhase::Paused;
                    run.eta_ms = None;
                    run.tokens_per_second = 0;
                }
            }
            Done::Finished { session, result } => match result {
                Ok((model, after)) => {
                    drop(session);
                    let id = model.id;
                    self.state.tune.taught.retain(|taught| taught.id != id);
                    self.state.tune.taught.insert(0, model);
                    if let Some(run) = &mut self.state.tune.run {
                        run.phase = TunePhase::Complete;
                        run.result = Some(id);
                        run.check_now_milli = after.or(run.check_now_milli);
                        run.eta_ms = None;
                    }
                    if let Some(file) = &mut self.tune.file
                        && let Some(run) = &self.state.tune.run
                    {
                        file.update(run, self.tune.tokens);
                    }
                    self.tune.model = None;
                    self.tune.lessons = None;
                    self.tune.next = Next::Continue;
                    // A reply still being written keeps its conversation: the
                    // new model is in the list and can be chosen once it ends.
                    let replying = self.tune.talk_task.is_some()
                        || self.state.tune.talk.as_ref().is_some_and(Talk::busy);
                    if replying {
                        self.state.tune.notice = Some(
                            "Your taught model is ready. Pick it from the list when this reply is done."
                                .into(),
                        );
                    } else {
                        self.state.tune.talk = Some(Talk::new(id));
                        self.state.tune.notice =
                            Some("Your taught model is ready. Talk to it below.".into());
                    }
                }
                Err(error) => {
                    self.tune.session = Some(session);
                    if let Some(run) = &mut self.state.tune.run {
                        run.phase = TunePhase::Paused;
                    }
                    self.tune.next = Next::Pause;
                    self.state.tune.error = Some(error);
                }
            },
        }
    }

    fn record_step(&mut self, stepped: &Stepped) {
        let now = self.now_ms();
        let Some(run) = &mut self.state.tune.run else {
            return;
        };
        self.tune.tokens += stepped.report.tokens;
        run.elapsed_ms += stepped.millis;
        if let Some(session) = &self.tune.session {
            run.step = session.steps_done();
            run.total_steps = session.total_steps();
        }
        if let Some(Measured(check)) = stepped.check {
            run.check_now_milli = check;
        }
        if let Some(loss) = stepped.report.loss_milli {
            run.loss_milli = Some(loss);
            run.record(ChartPoint {
                round: run.step,
                loss_milli: loss,
                check_loss_milli: run.check_now_milli,
            });
        }
        if let Some(rate) = self
            .tune
            .tokens
            .saturating_mul(1000)
            .checked_div(run.elapsed_ms)
        {
            run.tokens_per_second = u32::try_from(rate).unwrap_or(u32::MAX);
        }
        if run.step > 0 {
            let left = u64::from(run.total_steps.saturating_sub(run.step));
            run.eta_ms = Some(run.elapsed_ms / u64::from(run.step) * left);
        }
        match &stepped.saved {
            Some(Ok(())) => self.tune.saved_ms = now,
            Some(Err(error)) => {
                // Said on the page, and tried again at the next save time: not
                // silently on every step, each paying for a whole checkpoint.
                self.tune.saved_ms = now;
                self.state.tune.error = Some(format!(
                    "Teaching goes on, but its progress could not be saved: {error} If Sovra closes now, the steps since the last save are lost."
                ));
            }
            None => {}
        }
        if let Some(file) = &mut self.tune.file {
            file.update(run, self.tune.tokens);
        }
        self.unpublished = true;
    }

    fn tune_failed(&mut self, error: String) {
        self.tune.next = Next::Continue;
        if let Some(run) = &mut self.state.tune.run {
            run.phase = TunePhase::Paused;
            run.eta_ms = None;
            run.tokens_per_second = 0;
        }
        self.state.tune.error = Some(error);
    }

    /// Whether teaching or a model download is really at work right now. A run
    /// that only waits for a download nobody is running (paused, failed, or
    /// not started since the app opened) holds nothing up.
    pub(super) fn tune_working(&self) -> bool {
        let waiting = self
            .state
            .tune
            .run
            .as_ref()
            .is_some_and(|run| run.phase == TunePhase::Downloading);
        self.tune.download.is_some()
            || self.tune.job.is_some()
            || (self.state.tune.busy() && !waiting)
    }

    // ---- talking ------------------------------------------------------------

    fn talk(&mut self, id: TunedId, message: &str, compare: bool) -> Result<(), String> {
        if self.state.tune.talk.as_ref().is_some_and(Talk::busy) || self.tune.talk_task.is_some() {
            return Err("Wait for the reply to finish, or press Stop.".into());
        }
        let Some(taught) = self.state.tune.taught(id).cloned() else {
            return Err("That taught model is no longer here.".into());
        };
        let key = taught.card.base;
        if !self.state.tune.download(key).ready() {
            return Err(format!(
                "The AI model this was taught on ({}) is not on this computer. Press Download to fetch it again.",
                key.info().title
            ));
        }
        let (Some(engine), Some(root)) = (self.tune.engine.clone(), self.tune_root()) else {
            return Ok(());
        };
        if self
            .state
            .tune
            .talk
            .as_ref()
            .is_none_or(|talk| talk.model != id)
        {
            self.state.tune.talk = Some(Talk::new(id));
        }
        let Some(talk) = &mut self.state.tune.talk else {
            return Ok(());
        };
        talk.push(ChatTurn {
            speaker: Speaker::Person,
            text: message.trim().to_owned(),
        });
        let turns = talk.turns.clone();
        talk.push(ChatTurn {
            speaker: Speaker::Model,
            text: String::new(),
        });
        talk.replying = true;
        talk.compare = compare;
        talk.original = None;
        talk.original_replying = compare;
        self.tune.conversation += 1;
        let conversation = self.tune.conversation;
        // The same seed for both answers, so the comparison is fair.
        let seed = u64::try_from(turns.len()).unwrap_or(0);
        self.tune.talk_stop = Arc::new(AtomicBool::new(false));
        let stop = self.tune.talk_stop.clone();
        let pieces = self.tune.pieces.0.clone();
        // Teaching waits while a reply is written.
        let interactive = crate::model_priority::interactive();
        self.tune.talk_task = Some(tokio::task::spawn_blocking(move || {
            let _interactive = interactive;
            let result = reply_both(
                &engine,
                &root,
                &taught,
                &turns,
                seed,
                compare,
                &stop,
                &|original, text| {
                    let _ = pieces.try_send(Piece {
                        conversation,
                        original,
                        text,
                    });
                },
            );
            Replied {
                conversation,
                result,
            }
        }));
        Ok(())
    }

    fn reply_piece(&mut self, piece: Piece) {
        if piece.conversation != self.tune.conversation {
            return;
        }
        let Some(talk) = &mut self.state.tune.talk else {
            return;
        };
        if piece.original {
            // The taught model has finished once the original starts.
            talk.original = Some(piece.text);
            talk.replying = false;
        } else if let Some(last) = talk.turns.last_mut()
            && last.speaker == Speaker::Model
        {
            last.text = piece.text;
        }
        self.unpublished = true;
    }

    fn finish_reply(&mut self, replied: Option<Replied>) {
        let conversation = replied.as_ref().map(|replied| replied.conversation);
        if conversation.is_some_and(|c| c != self.tune.conversation) {
            return;
        }
        let Some(talk) = &mut self.state.tune.talk else {
            return;
        };
        talk.replying = false;
        talk.original_replying = false;
        // A reply that never started leaves no empty bubble.
        if talk
            .turns
            .last()
            .is_some_and(|turn| turn.speaker == Speaker::Model && turn.text.is_empty())
        {
            talk.turns.pop();
        }
        match replied.map(|replied| replied.result) {
            Some(Ok(())) => {}
            Some(Err(error)) => self.state.tune.error = Some(error),
            None => {
                self.state.tune.error = Some("The reply stopped unexpectedly. Try again.".into());
            }
        }
    }

    pub(super) async fn tune_event(&mut self, event: TuneEvent) {
        match event {
            TuneEvent::Piece(piece) => {
                self.reply_piece(piece);
                self.publish_progress().await;
            }
            TuneEvent::Progress(key, bytes) => {
                self.download_progress(key, bytes);
                self.publish_progress().await;
            }
            TuneEvent::Downloaded(fetched) => {
                self.finish_download(fetched).await;
                self.publish().await;
            }
            TuneEvent::Job(done) => {
                let was_step = matches!(done, Some(Done::Stepped { .. }));
                self.finish_tune_job(done);
                // Straight on to the next step, without waiting for a tick.
                self.tick_tune();
                if was_step {
                    self.publish_progress().await;
                } else {
                    self.publish().await;
                }
            }
            TuneEvent::Replied(replied) => {
                self.finish_reply(replied);
                self.publish().await;
            }
        }
    }

    /// Before the app goes away: the download keeps what arrived, a reply
    /// stops, and the run's progress is saved.
    pub(super) async fn close_tune(&mut self) {
        if let Some(download) = self.tune.download.take() {
            download.signal.store(download::PAUSE, Ordering::SeqCst);
            let _ = tokio::time::timeout(Duration::from_secs(5), download.task).await;
        }
        self.tune.talk_stop.store(true, Ordering::SeqCst);
        if let Some(task) = self.tune.talk_task.take() {
            let _ = task.await;
        }
        let mut finished = false;
        if let Some(job) = self.tune.job.take()
            && let Ok(done) = job.await
        {
            match done {
                // The finishing job wrote the taught model and the run's final
                // notes, and removed the run's working files. The page has not
                // heard yet (its phase still says "Finishing"), so saving from
                // it now would write an unfinished run over the finished one
                // and leave it stuck for good.
                Done::Finished { result: Ok(_), .. } => finished = true,
                Done::Stepped {
                    session,
                    result: Ok(_),
                }
                | Done::Saved { session, .. }
                | Done::Finished {
                    session,
                    result: Err(_),
                } => self.tune.session = Some(session),
                // A step that failed may have left the add-on in memory half
                // changed: the last good checkpoint on disk stays as it is.
                Done::Stepped { result: Err(_), .. } | Done::Prepared(Err(_)) => {}
                Done::Prepared(Ok(prepared)) => self.tune.session = Some(prepared.session),
            }
        }
        let completed = finished
            || self
                .state
                .tune
                .run
                .as_ref()
                .is_some_and(|run| run.phase == TunePhase::Complete);
        if !completed
            && let (Some(session), Some(root), Some(run)) = (
                self.tune.session.take(),
                self.tune_root(),
                self.state.tune.run.clone(),
            )
        {
            let mut notes = self.tune.file.clone();
            if let Some(notes) = &mut notes {
                notes.update(&run, self.tune.tokens);
            }
            let saved =
                tokio::task::spawn_blocking(move || save_now(&*session, &root, notes.as_mut()))
                    .await;
            if !matches!(saved, Ok(Ok(()))) {
                tracing::warn!("the teaching run's last steps could not be saved on quit");
            }
        }
    }
}

/// Writes the checkpoint and the notes. Blocking.
fn save_now(
    session: &dyn TuneSession,
    root: &std::path::Path,
    notes: Option<&mut files::RunFile>,
) -> Result<(), String> {
    let checkpoint = session.checkpoint().map_err(|error| words(&error))?;
    crate::private_storage::write_private_now(root, files::CHECKPOINT, &checkpoint)
        .map_err(|_| "Teaching progress could not be saved. Check free disk space.".to_owned())?;
    if let Some(notes) = notes {
        notes.step = session.steps_done();
        files::write_run(root, notes)?;
    }
    Ok(())
}

/// Opens the model and the run. Blocking.
fn prepare(
    engine: &Arc<dyn TuneEngine>,
    open: Option<Arc<dyn OpenModel>>,
    root: &std::path::Path,
    file: &files::RunFile,
    lessons: Option<Arc<Lessons>>,
) -> Result<Prepared, String> {
    let model = match open {
        Some(model) => model,
        None => engine
            .open(
                file.model,
                &download::ready_folder(&files::models(root), file.model),
            )
            .map_err(|error| words(&error))?,
    };
    let lessons = match lessons {
        Some(lessons) => lessons,
        None => Arc::new(sovra_core::training::tune::lessons(&files::read_text(
            root,
        )?)),
    };
    // A checkpoint that is there but cannot be read (a passing disk error, a
    // restored backup with other permissions) is not "no checkpoint": starting
    // over would write a new one on top of it. It is set aside first.
    let checkpoint = files::read_checkpoint(root).unwrap_or_else(|error| {
        tracing::warn!(%error, "the teaching checkpoint could not be read; setting it aside");
        files::set_checkpoint_aside(root);
        None
    });
    let (mut session, restarted) = match checkpoint {
        Some(bytes) => match model.teach(&file.settings, &lessons, Some(&bytes)) {
            Ok(session) => (session, false),
            Err(TuneError::InvalidCheckpoint) => {
                files::set_checkpoint_aside(root);
                (
                    model
                        .teach(&file.settings, &lessons, None)
                        .map_err(|error| words(&error))?,
                    true,
                )
            }
            Err(error) => return Err(words(&error)),
        },
        None => (
            model
                .teach(&file.settings, &lessons, None)
                .map_err(|error| words(&error))?,
            file.step > 0,
        ),
    };
    let check_before =
        if session.steps_done() == 0 && (restarted || file.check_before_milli.is_none()) {
            Some(Measured(session.check().map_err(|error| words(&error))?))
        } else {
            None
        };
    Ok(Prepared {
        model,
        session,
        check_before,
        restarted,
    })
}

/// Measures, writes the taught model and closes the run. Blocking.
fn finish(
    session: &mut dyn TuneSession,
    root: &std::path::Path,
    run: &TuneRunState,
    mut file: files::RunFile,
    has_check: bool,
    tokens: u64,
) -> Result<(TaughtModel, Option<u32>), String> {
    let after = if has_check {
        session.check().map_err(|error| words(&error))?
    } else {
        None
    };
    let values = session.values().map_err(|error| words(&error))?;
    let card = TunedCard {
        name: file.name.clone(),
        base: file.model,
        base_revision: file.model.info().revision.to_owned(),
        plan: file.settings.addon,
        steps: session.steps_done(),
        total_steps: session.total_steps(),
        check_before_milli: run.check_before_milli,
        check_after_milli: after,
        source: file.source.clone(),
        made_unix_ms: unix_ms(),
    };
    let bytes = encode_addon(&card, &values).map_err(|error| words(&error))?;
    let size = bytes.len() as u64;
    let id = files::write_taught(root, &bytes)?;
    let mut finished = run.clone();
    finished.result = Some(id);
    finished.check_now_milli = after.or(run.check_now_milli);
    finished.step = session.steps_done();
    file.update(&finished, tokens);
    files::write_run(root, &file)?;
    // Only once the taught model and the notes are safe.
    files::clear_run_work(root);
    Ok((
        TaughtModel {
            id,
            card,
            bytes: size,
        },
        after,
    ))
}

/// Writes the taught model's reply and, when comparing, the original's to the
/// same conversation. Blocking.
#[expect(
    clippy::too_many_arguments,
    reason = "one blocking job's inputs, passed once"
)]
fn reply_both(
    engine: &Arc<dyn TuneEngine>,
    root: &std::path::Path,
    taught: &TaughtModel,
    turns: &[ChatTurn],
    seed: u64,
    compare: bool,
    stop: &AtomicBool,
    send: &(dyn Fn(bool, String) + Sync),
) -> Result<(), String> {
    let key = taught.card.base;
    let model = engine
        .open(key, &download::ready_folder(&files::models(root), key))
        .map_err(|error| words(&error))?;
    let bytes = files::read_taught(root, taught.id)?;
    let addon = decode_addon(&bytes, model.shape()).map_err(|error| words(&error))?;
    if addon.card.plan != taught.card.plan
        || AddonPlan::validate(&addon.card.plan, model.shape()).is_err()
    {
        return Err(words(&TuneError::UnreadableModel));
    }
    model
        .reply(Some(&addon), turns, seed, &mut |text| {
            send(false, text.to_owned());
            !stop.load(Ordering::SeqCst)
        })
        .map_err(|error| words(&error))?;
    if compare && !stop.load(Ordering::SeqCst) {
        send(true, String::new());
        model
            .reply(None, turns, seed, &mut |text| {
                send(true, text.to_owned());
                !stop.load(Ordering::SeqCst)
            })
            .map_err(|error| words(&error))?;
    }
    Ok(())
}
