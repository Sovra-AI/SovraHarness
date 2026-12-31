//! Laya takes about 1.3 GB, so it is in memory only while it sorts messages.

use std::path::Path;
use std::sync::Weak;

use super::*;
use sovra_core::ai_tiers::{
    DifficultyJudge, LAYA_FILES, LAYA_REVISION, LayaJudgement, LayaLoader, LayaStatus, Sorter,
    TierRouting,
};
use sovra_runtime::LayaSetup;

struct Judge;
impl DifficultyJudge for Judge {
    fn judge(&self, _: &str) -> Result<LayaJudgement, String> {
        Ok(LayaJudgement {
            difficulty: 1.0,
            confidence: 1.0,
        })
    }
}

/// Stands in for the program that reads Laya from the disk.
struct Loader {
    /// Every Laya that was read, for whether it is still held.
    read: Mutex<Vec<Weak<Judge>>>,
    /// Told when a load begins; it ends once there is something in `go_on`.
    began: async_channel::Sender<()>,
    go_on: async_channel::Receiver<()>,
}

impl LayaLoader for Loader {
    fn load(&self, _: &Path) -> Result<Arc<dyn DifficultyJudge>, String> {
        let _ = self.began.try_send(());
        self.go_on
            .recv_blocking()
            .map_err(|error| error.to_string())?;
        let judge = Arc::new(Judge);
        self.read.lock().unwrap().push(Arc::downgrade(&judge));
        Ok(judge)
    }
}

struct Stage {
    fixture: Fixture,
    client: Client,
    loader: Arc<Loader>,
    began: async_channel::Receiver<()>,
    go_on: async_channel::Sender<()>,
    _dir: tempfile::TempDir,
}

fn routing(enabled: bool, sorter: Sorter) -> TierRouting {
    TierRouting {
        enabled,
        sorter,
        ..TierRouting::default()
    }
}

impl Stage {
    /// Sovra with Laya downloaded, and `saved` chosen the last time.
    fn start(saved: TierRouting) -> Self {
        let connection = ModelConnection::new("local", ProviderKind::OpenAiCompatible);
        let fixture = Fixture::new(connection, None);
        let mut models = fixture.repo.load().unwrap();
        models.preferences.tier_routing = saved;
        fixture.repo.save(&models).unwrap();
        let dir = tempfile::tempdir().unwrap();
        for file in LAYA_FILES {
            let path = dir.path().join(file.local);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Only as long as the real one: it takes no room on the disk.
            let empty = std::fs::File::create(path).unwrap();
            empty.set_len(file.bytes).unwrap();
        }
        std::fs::write(dir.path().join("verified"), LAYA_REVISION).unwrap();
        let (began, hears) = async_channel::unbounded();
        let (lets, go_on) = async_channel::unbounded();
        let loader = Arc::new(Loader {
            read: Mutex::default(),
            began,
            go_on,
        });
        let client = fixture.start_with_laya(Some(LayaSetup {
            dir: dir.path().to_owned(),
            loader: loader.clone(),
        }));
        Self {
            fixture,
            client,
            loader,
            began: hears,
            go_on: lets,
            _dir: dir,
        }
    }

    async fn status(&self, wanted: &LayaStatus) {
        event(
            &self.client,
            |e| matches!(e, Event::Models(ModelEvent::LayaStatus(status)) if status == wanted),
        )
        .await;
    }

    async fn choose(&self, routing: TierRouting) {
        send(
            &self.client,
            ModelCommand::SetTierRouting {
                routing: routing.clone(),
            },
        );
        event(&self.client, |e| {
            matches!(e, Event::Models(ModelEvent::PreferencesChanged(p)) if p.tier_routing == routing)
        })
        .await;
    }

    /// Everything asked of the models so far has been done.
    async fn all_done(&self) {
        send(
            &self.client,
            ModelCommand::SetFavorite {
                key: ModelKey {
                    connection_id: "local".into(),
                    model_id: "any".into(),
                },
                favorite: true,
            },
        );
        event(&self.client, |e| {
            matches!(e, Event::Models(ModelEvent::PreferencesChanged(p)) if !p.favorites.is_empty())
        })
        .await;
    }

    fn in_memory(&self) -> usize {
        let read = self.loader.read.lock().unwrap();
        read.iter().filter(|judge| judge.strong_count() > 0).count()
    }

    fn times_begun(&self) -> usize {
        self.began.len()
    }

    async fn stop(self) {
        stop(self.client).await;
        drop(self.fixture);
    }
}

#[tokio::test]
async fn laya_is_not_read_at_the_start_while_sorting_is_off() {
    let stage = Stage::start(routing(false, Sorter::Laya));
    stage.go_on.try_send(()).unwrap();
    stage.status(&LayaStatus::Installed).await;
    stage.all_done().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(stage.times_begun(), 0, "nothing asks Laya anything");
    assert_eq!(stage.in_memory(), 0);

    // Sorting switched on: it is read then, before the first message.
    stage.choose(routing(true, Sorter::Laya)).await;
    stage.status(&LayaStatus::Ready).await;
    assert_eq!(stage.in_memory(), 1);
    stage.stop().await;
}

#[tokio::test]
async fn laya_is_let_go_when_sorting_is_off_or_another_sorter_is_chosen() {
    for after in [routing(false, Sorter::Laya), routing(true, Sorter::Quick)] {
        let stage = Stage::start(routing(true, Sorter::Laya));
        stage.go_on.try_send(()).unwrap();
        stage.status(&LayaStatus::Ready).await;
        assert_eq!(stage.in_memory(), 1);

        stage.choose(after.clone()).await;
        stage.all_done().await;
        assert_eq!(stage.in_memory(), 0, "{after:?}");
        stage.stop().await;
    }
}

#[tokio::test]
async fn laya_is_let_go_when_it_is_no_longer_wanted_while_it_loads() {
    for after in [routing(false, Sorter::Laya), routing(true, Sorter::Quick)] {
        let stage = Stage::start(routing(true, Sorter::Laya));
        stage.began.recv().await.unwrap();
        stage.choose(after.clone()).await;
        stage.go_on.try_send(()).unwrap();
        stage.status(&LayaStatus::Installed).await;
        assert_eq!(stage.in_memory(), 0, "{after:?}");

        // Wanted again after that, it is read again.
        stage.go_on.try_send(()).unwrap();
        stage.choose(routing(true, Sorter::Laya)).await;
        stage.status(&LayaStatus::Ready).await;
        assert_eq!(stage.in_memory(), 1);
        stage.stop().await;
    }
}

/// Off and on again while it loads: the one that is on its way is kept.
#[tokio::test]
async fn laya_is_read_once_when_sorting_is_switched_off_and_on_while_it_loads() {
    let stage = Stage::start(routing(true, Sorter::Laya));
    stage.began.recv().await.unwrap();
    stage.choose(routing(false, Sorter::Laya)).await;
    stage.choose(routing(true, Sorter::Laya)).await;
    stage.go_on.try_send(()).unwrap();
    stage.status(&LayaStatus::Ready).await;
    assert_eq!((stage.in_memory(), stage.times_begun()), (1, 0));
    stage.stop().await;
}
