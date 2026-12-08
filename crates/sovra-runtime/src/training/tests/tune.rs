//! Teaching real models, driven through the client with a stand-in engine and
//! a model folder that is already downloaded. Downloading itself is tested
//! against a local server in `tune::download`.

use std::sync::atomic::{AtomicU32, Ordering};

use sovra_core::training::tune::{
    AddonFile, ChatTurn, DecoderShape, DownloadStatus, Lessons, ModelFamily, ModelKey, OpenModel,
    Speaker, StepReport, TuneCommand, TuneEngine, TuneError, TunePhase, TunePlan, TuneSession,
    TuneSettings,
};

use super::*;

fn shape() -> DecoderShape {
    DecoderShape {
        family: ModelFamily::Llama,
        vocab_size: 64,
        hidden_size: 32,
        intermediate_size: 64,
        num_hidden_layers: 2,
        num_attention_heads: 4,
        num_key_value_heads: 2,
        head_dim: 8,
        max_position_embeddings: 512,
        rope_theta_milli: 10_000_000,
        rms_norm_eps_nano: 1_000,
        tie_word_embeddings: true,
        attention_bias: false,
        builtin_obstacle: None,
    }
}

/// Learns nothing, slowly enough to pause, and answers by naming itself.
struct Tuner {
    lesson: Duration,
    opened: Arc<AtomicU32>,
    /// Sessions picked up from a checkpoint.
    restored: Arc<AtomicU32>,
    /// How long writing out the finished add-on takes.
    finishing: Duration,
}

impl Tuner {
    fn new(lesson_ms: u64) -> Self {
        Self {
            lesson: Duration::from_millis(lesson_ms),
            opened: Arc::new(AtomicU32::new(0)),
            restored: Arc::new(AtomicU32::new(0)),
            finishing: Duration::ZERO,
        }
    }
}

struct Model {
    key: ModelKey,
    shape: DecoderShape,
    lesson: Duration,
    restored: Arc<AtomicU32>,
    finishing: Duration,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Mark {
    done: u32,
    read: u32,
}

struct Learning {
    total: u32,
    batch: u32,
    mark: Mark,
    lesson: Duration,
    values: usize,
    finishing: Duration,
}

impl TuneEngine for Tuner {
    fn open(
        &self,
        key: ModelKey,
        folder: &std::path::Path,
    ) -> Result<Arc<dyn OpenModel>, TuneError> {
        if !folder.join("config.json").exists() {
            return Err(TuneError::UnreadableModel);
        }
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(Model {
            key,
            shape: shape(),
            lesson: self.lesson,
            restored: self.restored.clone(),
            finishing: self.finishing,
        }))
    }
}

impl OpenModel for Model {
    fn key(&self) -> ModelKey {
        self.key
    }

    fn shape(&self) -> &DecoderShape {
        &self.shape
    }

    fn teach(
        &self,
        settings: &TuneSettings,
        lessons: &Lessons,
        checkpoint: Option<&[u8]>,
    ) -> Result<Box<dyn TuneSession>, TuneError> {
        let mark = match checkpoint {
            Some(bytes) => {
                self.restored.fetch_add(1, Ordering::SeqCst);
                serde_json::from_slice(bytes).map_err(|_| TuneError::InvalidCheckpoint)?
            }
            None => Mark { done: 0, read: 0 },
        };
        Ok(Box::new(Learning {
            total: settings.total_steps(lessons.learn.len()),
            batch: settings.batch,
            mark,
            lesson: self.lesson,
            values: usize::try_from(settings.addon.parameters(&self.shape)).unwrap(),
            finishing: self.finishing,
        }))
    }

    fn reply(
        &self,
        addon: Option<&AddonFile>,
        turns: &[ChatTurn],
        _: u64,
        on_text: &mut (dyn FnMut(&str) -> bool + Send),
    ) -> Result<String, TuneError> {
        let who = addon.map_or("original".to_owned(), |addon| addon.card.name.clone());
        let heard = turns.last().map_or("", |turn| turn.text.as_str());
        let text = format!("{who} heard: {heard}");
        on_text(&text[..who.len()]);
        on_text(&text);
        Ok(text)
    }
}

impl TuneSession for Learning {
    fn total_steps(&self) -> u32 {
        self.total
    }

    fn steps_done(&self) -> u32 {
        self.mark.done
    }

    fn advance(&mut self) -> Result<StepReport, TuneError> {
        wait(self.lesson);
        self.mark.read += 1;
        let finished = self.mark.read.is_multiple_of(self.batch);
        if finished {
            self.mark.done += 1;
        }
        Ok(StepReport {
            loss_milli: finished.then(|| 3000 - self.mark.done),
            tokens: 50,
        })
    }

    fn check(&mut self) -> Result<Option<u32>, TuneError> {
        Ok(Some(2500 - self.mark.done))
    }

    fn checkpoint(&self) -> Result<Vec<u8>, TuneError> {
        serde_json::to_vec(&self.mark).map_err(|_| TuneError::Step)
    }

    fn values(&self) -> Result<Vec<f32>, TuneError> {
        wait(self.finishing);
        Ok(vec![0.01; self.values])
    }
}

fn tune_client(root: &std::path::Path, tuner: Tuner) -> crate::Client {
    crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            training: Some(TrainingConfig {
                engine: Arc::new(Engine::new(2)),
                directory: root.into(),
                outlets: None,
                tuner: Some(Arc::new(tuner)),
            }),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap()
}

/// Puts a downloaded model in place: the pinned sizes as sparse files and the
/// revision marker, as a finished download leaves them.
fn downloaded(root: &std::path::Path, key: ModelKey) {
    let folder = root.join("tune").join("models").join(key.slug());
    std::fs::create_dir_all(&folder).unwrap();
    for file in key.info().files {
        std::fs::File::create(folder.join(file.path))
            .unwrap()
            .set_len(file.bytes)
            .unwrap();
    }
    std::fs::write(folder.join("sovra-revision.txt"), key.info().revision).unwrap();
    owner_only(root);
}

/// Training refuses folders others can read, as Sovra makes them.
fn owner_only(root: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut folders = vec![root.to_owned()];
        while let Some(folder) = folders.pop() {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = root;
}

fn tune(client: &crate::Client, command: TuneCommand) {
    send(client, TrainingCommand::Tune(command));
}

fn teach(client: &crate::Client, preset: TrainingPreset) {
    tune(
        client,
        TuneCommand::Teach(Box::new(TunePlan {
            model: ModelKey::SmolSmall,
            source: TrainingSource::Sample,
            name: "Garden helper".into(),
            preset,
        })),
    );
}

fn phase(state: &TrainingState) -> Option<TunePhase> {
    state.tune.run.as_ref().map(|run| run.phase)
}

#[tokio::test]
async fn a_downloaded_model_is_taught_saved_and_talked_to_with_a_comparison() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    downloaded(&root, ModelKey::SmolSmall);
    let client = tune_client(&root, Tuner::new(1));
    let first = state(&client, |state| state.tune.available).await;
    assert_eq!(
        first.tune.download(ModelKey::SmolSmall),
        DownloadStatus::Ready
    );
    assert_eq!(
        first.tune.download(ModelKey::QwenHalf),
        DownloadStatus::Missing
    );

    teach(&client, TrainingPreset::Quick);
    let done = state(&client, |state| {
        phase(state) == Some(TunePhase::Complete) || state.tune.error.is_some()
    })
    .await;
    assert_eq!(done.tune.error, None);
    let run = done.tune.run.unwrap();
    assert_eq!(run.step, run.total_steps);
    assert!(
        run.total_steps >= 10,
        "a short text still gets the minimum steps"
    );
    assert_eq!(run.check_before_milli, Some(2500));
    assert!(run.check_now_milli < run.check_before_milli);
    assert!(!run.chart.is_empty(), "the chart records the run");
    let id = run.result.unwrap();
    assert_eq!(done.tune.taught.len(), 1);
    assert_eq!(done.tune.taught[0].id, id);
    assert_eq!(done.tune.taught[0].card.name, "Garden helper");
    let tune_root = root.join("tune");
    assert!(
        tune_root
            .join("taught")
            .join(format!("{}.sovratune", id.to_hex()))
            .exists()
    );
    assert!(
        !tune_root.join("run.txt").exists(),
        "the text goes once the model is saved"
    );
    assert!(!tune_root.join("run.checkpoint").exists());

    tune(
        &client,
        TuneCommand::Talk {
            model: id,
            message: "Hello there".into(),
            compare: true,
        },
    );
    let talked = state(&client, |state| {
        state
            .tune
            .talk
            .as_ref()
            .is_some_and(|talk| !talk.busy() && talk.turns.len() == 2)
            || state.tune.error.is_some()
    })
    .await;
    assert_eq!(talked.tune.error, None);
    let talk = talked.tune.talk.unwrap();
    assert_eq!(talk.turns[0].speaker, Speaker::Person);
    assert_eq!(talk.turns[1].text, "Garden helper heard: Hello there");
    assert_eq!(
        talk.original.as_deref(),
        Some("original heard: Hello there")
    );

    // Removing the download keeps the taught model; talking asks for it back.
    tune(&client, TuneCommand::RemoveDownload(ModelKey::SmolSmall));
    let removed = state(&client, |state| {
        state.tune.download(ModelKey::SmolSmall) == DownloadStatus::Missing
    })
    .await;
    assert_eq!(removed.tune.taught.len(), 1);
    tune(
        &client,
        TuneCommand::Talk {
            model: id,
            message: "Still there?".into(),
            compare: false,
        },
    );
    let refused = state(&client, |state| state.tune.error.is_some()).await;
    assert!(refused.tune.error.unwrap().contains("Download"));
    stop(client).await;
}

#[tokio::test]
async fn pausing_quitting_and_continuing_picks_up_from_the_saved_step() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    downloaded(&root, ModelKey::SmolSmall);
    let tuner = Tuner::new(15);
    let restored = tuner.restored.clone();
    let client = tune_client(&root, tuner);
    let _ = state(&client, |state| state.tune.available).await;
    teach(&client, TrainingPreset::Thorough);
    let _ = state(&client, |state| {
        state.tune.run.as_ref().is_some_and(|run| run.step >= 2)
    })
    .await;
    tune(&client, TuneCommand::Pause);
    let paused = state(&client, |state| phase(state) == Some(TunePhase::Paused)).await;
    let step = paused.tune.run.as_ref().unwrap().step;
    let total = paused.tune.run.as_ref().unwrap().total_steps;
    assert!(step >= 2 && step < total, "{step} of {total}");
    stop(client).await;

    let tuner = Tuner::new(1);
    let restored_again = tuner.restored.clone();
    let client = tune_client(&root, tuner);
    let reopened = state(&client, |state| state.tune.run.is_some()).await;
    let run = reopened.tune.run.unwrap();
    assert_eq!(run.phase, TunePhase::Paused);
    assert_eq!(run.step, step, "the page shows where it stopped");
    assert!(!run.chart.is_empty(), "the chart survives a restart");
    tune(&client, TuneCommand::Resume);
    let done = state(&client, |state| {
        phase(state) == Some(TunePhase::Complete) || state.tune.error.is_some()
    })
    .await;
    assert_eq!(done.tune.error, None);
    assert_eq!(done.tune.run.unwrap().step, total);
    assert_eq!(restored.load(Ordering::SeqCst), 0);
    assert_eq!(
        restored_again.load(Ordering::SeqCst),
        1,
        "carried on from the checkpoint"
    );
    stop(client).await;
}

#[tokio::test]
async fn finish_now_keeps_what_was_learned_and_the_next_run_can_start() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    downloaded(&root, ModelKey::SmolSmall);
    let client = tune_client(&root, Tuner::new(15));
    let _ = state(&client, |state| state.tune.available).await;
    teach(&client, TrainingPreset::Thorough);
    let _ = state(&client, |state| {
        state.tune.run.as_ref().is_some_and(|run| run.step >= 1)
    })
    .await;

    // A second run while one is going is refused in words.
    teach(&client, TrainingPreset::Quick);
    let refused = state(&client, |state| state.tune.error.is_some()).await;
    assert!(refused.tune.error.unwrap().contains("already"));

    tune(&client, TuneCommand::Stop);
    let done = state(&client, |state| phase(state) == Some(TunePhase::Complete)).await;
    let run = done.tune.run.unwrap();
    assert!(run.step < run.total_steps, "it finished early");
    let card = &done.tune.taught[0].card;
    assert_eq!(card.steps, run.step);
    assert!(card.steps < card.total_steps);

    teach(&client, TrainingPreset::Quick);
    let second = state(&client, |state| {
        phase(state) == Some(TunePhase::Complete) && state.tune.taught.len() == 2
    })
    .await;
    assert_eq!(second.tune.error, None);
    stop(client).await;
}

#[tokio::test]
async fn quitting_while_a_run_is_finishing_keeps_the_finished_run() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    downloaded(&root, ModelKey::SmolSmall);
    let mut tuner = Tuner::new(15);
    // Writing out the taught model takes a moment: long enough to quit in.
    tuner.finishing = Duration::from_millis(600);
    let client = tune_client(&root, tuner);
    let _ = state(&client, |state| state.tune.available).await;
    teach(&client, TrainingPreset::Thorough);
    let _ = state(&client, |state| {
        state.tune.run.as_ref().is_some_and(|run| run.step >= 1)
    })
    .await;
    tune(&client, TuneCommand::Stop);
    let _ = state(&client, |state| phase(state) == Some(TunePhase::Finishing)).await;
    // Give the finishing job time to start, then close the app under it.
    tokio::time::sleep(Duration::from_millis(150)).await;
    stop(client).await;

    let client = tune_client(&root, Tuner::new(1));
    let reopened = state(&client, |state| state.tune.run.is_some()).await;
    let run = reopened.tune.run.unwrap();
    assert_eq!(
        run.phase,
        TunePhase::Complete,
        "the finished run is not shown as paused and stuck"
    );
    assert!(run.result.is_some());
    assert_eq!(reopened.tune.taught.len(), 1);
    assert!(
        !root.join("tune").join("run.checkpoint").exists(),
        "no checkpoint is written back over a finished run"
    );
    // And teaching is not blocked afterwards.
    teach(&client, TrainingPreset::Quick);
    let second = state(&client, |state| {
        state.tune.taught.len() == 2 || state.tune.error.is_some()
    })
    .await;
    assert_eq!(second.tune.error, None);
    stop(client).await;
}

#[tokio::test]
async fn a_paused_download_can_be_cancelled_and_bad_requests_are_refused_in_words() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    let partial = root
        .join("tune")
        .join("models")
        .join("qwen2.5-0.5b-instruct.partial");
    std::fs::create_dir_all(&partial).unwrap();
    std::fs::write(partial.join("model.safetensors.part"), vec![0; 4096]).unwrap();
    owner_only(&root);
    let client = tune_client(&root, Tuner::new(1));
    let first = state(&client, |state| state.tune.available).await;
    assert_eq!(
        first.tune.download(ModelKey::QwenHalf),
        DownloadStatus::Paused { received: 4096 }
    );
    tune(&client, TuneCommand::CancelDownload(ModelKey::QwenHalf));
    let cancelled = state(&client, |state| {
        state.tune.download(ModelKey::QwenHalf) == DownloadStatus::Missing
    })
    .await;
    assert_eq!(cancelled.tune.error, None);
    assert!(!partial.exists());

    tune(
        &client,
        TuneCommand::Talk {
            model: ContentHash::of(b"no such model"),
            message: "x".repeat(3000),
            compare: false,
        },
    );
    let refused = state(&client, |state| state.tune.error.is_some()).await;
    assert!(refused.tune.error.unwrap().contains("2,000"));
    assert_eq!(
        refused.error, None,
        "teaching real models has its own messages"
    );
    stop(client).await;
}

#[tokio::test]
async fn without_an_engine_the_section_is_unavailable() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    let client = client(&root);
    let first = state(&client, |state| state.phase != TrainingPhase::Unavailable).await;
    assert!(!first.tune.available);
    stop(client).await;
}

#[tokio::test]
async fn a_paused_run_whose_text_is_gone_can_be_started_over() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    downloaded(&root, ModelKey::SmolSmall);
    let client = tune_client(&root, Tuner::new(15));
    let _ = state(&client, |state| state.tune.available).await;
    teach(&client, TrainingPreset::Thorough);
    let _ = state(&client, |state| {
        state.tune.run.as_ref().is_some_and(|run| run.step >= 2)
    })
    .await;
    // A run that is still going is never thrown away by this.
    tune(&client, TuneCommand::Discard);
    let refused = state(&client, |state| state.tune.error.is_some()).await;
    assert!(refused.tune.error.unwrap().contains("paused"));
    assert!(refused.tune.run.is_some());
    tune(&client, TuneCommand::Pause);
    let _ = state(&client, |state| phase(state) == Some(TunePhase::Paused)).await;
    stop(client).await;

    // The saved text went missing while Sovra was closed (a restore, a tidy-up).
    std::fs::remove_file(root.join("tune").join("run.txt")).unwrap();
    let client = tune_client(&root, Tuner::new(1));
    let _ = state(&client, |state| phase(state) == Some(TunePhase::Paused)).await;
    tune(&client, TuneCommand::Resume);
    let stuck = state(&client, |state| {
        state.tune.error.is_some() && phase(state) == Some(TunePhase::Paused)
    })
    .await;
    assert!(stuck.tune.run.is_some(), "Continue cannot reopen it");
    teach(&client, TrainingPreset::Quick);
    let blocked = state(&client, |state| {
        state
            .tune
            .error
            .as_deref()
            .is_some_and(|error| error.contains("paused teaching run"))
    })
    .await;
    assert_eq!(phase(&blocked), Some(TunePhase::Paused));

    tune(&client, TuneCommand::Discard);
    let cleared = state(&client, |state| state.tune.run.is_none()).await;
    assert_eq!(cleared.tune.error, None);
    assert!(cleared.tune.notice.is_some());
    assert!(!root.join("tune").join("run.json").exists());
    assert!(!root.join("tune").join("run.checkpoint").exists());
    teach(&client, TrainingPreset::Quick);
    let done = state(&client, |state| {
        phase(state) == Some(TunePhase::Complete) || state.tune.error.is_some()
    })
    .await;
    assert_eq!(done.tune.error, None, "a new run is accepted and finishes");
    stop(client).await;
}

#[tokio::test]
async fn cancelling_one_paused_download_leaves_the_other_alone() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("training");
    let models = root.join("tune").join("models");
    let qwen = models.join("qwen2.5-0.5b-instruct.partial");
    let smol = models.join(format!("{}.partial", ModelKey::SmolSmall.slug()));
    for partial in [&qwen, &smol] {
        std::fs::create_dir_all(partial).unwrap();
        std::fs::write(partial.join("model.safetensors.part"), vec![0; 4096]).unwrap();
    }
    owner_only(&root);
    let client = tune_client(&root, Tuner::new(1));
    let first = state(&client, |state| state.tune.available).await;
    for key in [ModelKey::QwenHalf, ModelKey::SmolSmall] {
        assert_eq!(
            first.tune.download(key),
            DownloadStatus::Paused { received: 4096 }
        );
    }
    tune(&client, TuneCommand::CancelDownload(ModelKey::QwenHalf));
    let cancelled = state(&client, |state| {
        state.tune.download(ModelKey::QwenHalf) == DownloadStatus::Missing
    })
    .await;
    assert_eq!(
        cancelled.tune.download(ModelKey::SmolSmall),
        DownloadStatus::Paused { received: 4096 },
        "the other model's paused download is untouched"
    );
    assert!(!qwen.exists());
    assert!(smol.exists());
    stop(client).await;
}
