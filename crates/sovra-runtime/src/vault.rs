//! Local data encryption lifecycle: startup unlock, hot-swappable memory store,
//! runtime file migration, auto-lock timer, and brute-force throttling.

mod memory;
pub use memory::SwitchableMemoryStore;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use futures::future::BoxFuture;
use sovra_core::vault::{
    AuthThrottle, AutoLockDuration, MIN_VAULT_PASSPHRASE_CHARS, SharedVaultCipher, UnlockMode,
    VaultCommand, VaultError, VaultEvent, VaultStatus, default_outside_boundary_labels,
};
use sovra_core::{Event, MemoryError, MemoryStore};
use sovra_providers::vault::{VaultManager, VaultManifest, VaultMigrationState};

use crate::MemoryFactory;
use crate::private_storage::migrate_private_file;
use crate::workflow_door::WorkflowDoor;

pub(crate) const DOMAIN_CODE: &str = "code";
pub(crate) const DOMAIN_SCHEDULES: &str = "schedules";
pub(crate) const DOMAIN_NOTIFICATIONS: &str = "notifications";
pub(crate) const DOMAIN_MCP: &str = "mcp";
pub(crate) const DOMAIN_STORAGE: &str = "storage";
pub(crate) const DOMAIN_TERMINAL: &str = "terminal";
pub(crate) const DOMAIN_REMOTE_CONTROL: &str = "remote-control";

const AUTO_LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// How long locking, or turning encryption on or off, waits for workflow runs
/// to let go of what they have open. They need a moment to finish what they
/// are writing down; a step that takes longer is cut off and looked into later.
const WORKFLOWS_LET_GO: Duration = Duration::from_secs(10);
/// How long locking waits for the steps of a reply that are not saved yet.
const WRITE_BEFORE_LOCK: Duration = Duration::from_secs(5);
/// How often opening memory is tried while something may still have it open,
/// and how long it waits in between.
const OPEN_TRIES: usize = 15;
const OPEN_NAP: Duration = Duration::from_millis(100);
const MEMORY_BUSY: &str = "Sovra is still saving or reading something, so local encryption was \
                           not turned on. Try again in a moment.";

/// Async callback that opens or migrates a [`MemoryStore`].
pub type VaultMemoryOp =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Arc<dyn MemoryStore>, MemoryError>> + Send + Sync>;

/// Async callback that flushes an active encrypted [`MemoryStore`] before lock/shutdown.
pub type VaultFlushOp =
    Arc<dyn Fn(Arc<dyn MemoryStore>) -> BoxFuture<'static, Result<(), MemoryError>> + Send + Sync>;

/// Blocking callback that migrates local file/plugin/group adapters between plaintext and encrypted.
pub type VaultMigrateAdaptersOp = Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>;

/// Local encryption wiring supplied by the composition root (`sovra-app`).
#[derive(Clone)]
pub struct VaultConfig {
    pub data_dir: PathBuf,
    pub manager: VaultManager,
    pub cipher: SharedVaultCipher,
    pub open_encrypted_memory: VaultMemoryOp,
    pub migrate_memory_to_encrypted: VaultMemoryOp,
    /// Opens memory unencrypted again after `migrate_memory_to_encrypted`, or
    /// anything after it, went wrong. The key is still there.
    pub reopen_plaintext_memory: VaultMemoryOp,
    pub migrate_memory_to_plaintext: VaultMemoryOp,
    pub flush_encrypted_memory: VaultFlushOp,
    pub migrate_adapters: VaultMigrateAdaptersOp,
}

impl std::fmt::Debug for VaultConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultConfig")
            .field("data_dir", &self.data_dir)
            .field("manager", &self.manager)
            .field("cipher", &self.cipher)
            .finish_non_exhaustive()
    }
}

/// Shared gate blocking paired phones whenever the vault is locked or the user
/// is signed out of saved local accounts. Workflow runs are behind a door of
/// their own that shuts with a lock, because what they have open has to be let
/// go of.
#[derive(Clone)]
pub(crate) struct WorkspaceAccessGate {
    inner: Arc<GateInner>,
    workflows: WorkflowDoor,
}

struct GateInner {
    vault_locked: AtomicBool,
    auth_signed_out: AtomicBool,
    blocked: Arc<AtomicBool>,
}

impl Default for GateInner {
    fn default() -> Self {
        Self {
            vault_locked: AtomicBool::new(false),
            auth_signed_out: AtomicBool::new(false),
            blocked: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl WorkspaceAccessGate {
    pub(crate) fn new(workflows: WorkflowDoor) -> Self {
        Self {
            inner: Arc::default(),
            workflows,
        }
    }

    pub(crate) fn set_vault_locked(&self, locked: bool) {
        self.inner.vault_locked.store(locked, Ordering::SeqCst);
        self.refresh();
        self.workflows.set_locked(locked);
    }

    /// The saved data is about to be moved or put away: no run begins or goes
    /// on from here, and nobody is busy with one any more when this returns.
    pub(crate) async fn workflows_stand_back(&self) {
        if !self.workflows.clear(WORKFLOWS_LET_GO).await {
            tracing::warn!("a workflow was still running when saved data was put away");
        }
    }

    /// Lets go of the store of the runs, which would keep the database open.
    /// They wait for the next one.
    pub(crate) fn workflows_let_go(&self) {
        self.workflows.let_go();
    }

    /// The saved data stays where it is again. `there` says whether it can be
    /// opened at all.
    pub(crate) fn workflows_may_go_on(&self, there: bool) {
        self.workflows.moved(there);
    }

    pub(crate) fn set_auth_signed_out(&self, signed_out: bool) {
        self.inner
            .auth_signed_out
            .store(signed_out, Ordering::SeqCst);
        self.refresh();
        self.workflows.set_signed_out(signed_out);
    }

    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.inner.blocked)
    }

    fn refresh(&self) {
        let blocked = self.inner.vault_locked.load(Ordering::SeqCst)
            || self.inner.auth_signed_out.load(Ordering::SeqCst);
        self.inner.blocked.store(blocked, Ordering::Release);
    }
}

/// Runtime-owned private JSON files migrated whenever local encryption is
/// enabled or disabled.
#[derive(Clone, Default)]
pub(crate) struct RuntimeFileTargets {
    pub(crate) fixed: Vec<(PathBuf, &'static str)>,
    pub(crate) code_dirs: Vec<PathBuf>,
}

impl RuntimeFileTargets {
    pub(crate) fn collect(
        data_dir: &Path,
        code_dir: Option<&Path>,
        notifications_dir: Option<&Path>,
        mcp_catalogue: Option<&Path>,
        storage_dir: Option<&Path>,
        terminal_settings: Option<&Path>,
        remote_control_dir: Option<&Path>,
    ) -> Self {
        let mut fixed = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add_file = |path: PathBuf, domain: &'static str| {
            if seen.insert(path.clone()) {
                fixed.push((path, domain));
            }
        };

        add_file(data_dir.join("schedules.json"), DOMAIN_SCHEDULES);
        add_file(
            data_dir.join("notifications").join("inbox.json"),
            DOMAIN_NOTIFICATIONS,
        );
        if let Some(dir) = notifications_dir {
            add_file(dir.join("inbox.json"), DOMAIN_NOTIFICATIONS);
        }
        add_file(
            data_dir.join("connected-services").join("services.json"),
            DOMAIN_MCP,
        );
        if let Some(path) = mcp_catalogue {
            add_file(path.to_path_buf(), DOMAIN_MCP);
        }
        // What each connected app offers is kept beside the list of them.
        for folder in [
            Some(data_dir.join("connected-services").as_path()),
            mcp_catalogue.and_then(Path::parent),
        ]
        .into_iter()
        .flatten()
        {
            add_file(folder.join(crate::mcp::OFFERED_FILE), DOMAIN_MCP);
        }
        add_file(data_dir.join("storage").join("places.json"), DOMAIN_STORAGE);
        if let Some(dir) = storage_dir {
            add_file(dir.join("places.json"), DOMAIN_STORAGE);
        }
        add_file(
            data_dir.join("terminal").join("settings.json"),
            DOMAIN_TERMINAL,
        );
        if let Some(path) = terminal_settings {
            add_file(path.to_path_buf(), DOMAIN_TERMINAL);
        }
        add_file(
            data_dir.join("remote-control").join("phones.json"),
            DOMAIN_REMOTE_CONTROL,
        );
        if let Some(dir) = remote_control_dir {
            add_file(dir.join("phones.json"), DOMAIN_REMOTE_CONTROL);
        }

        let mut code_dirs = Vec::new();
        let mut seen_dirs = BTreeSet::new();
        for dir in [Some(data_dir.join("code")), code_dir.map(Path::to_path_buf)]
            .into_iter()
            .flatten()
        {
            if seen_dirs.insert(dir.clone()) {
                code_dirs.push(dir);
            }
        }

        Self { fixed, code_dirs }
    }

    /// Every file there may be now, with what it is encrypted for.
    fn files(&self) -> Vec<(PathBuf, &'static str)> {
        let code = self.code_dirs.iter().flat_map(|dir| code_files(dir));
        self.fixed
            .iter()
            .cloned()
            .chain(code.map(|path| (path, DOMAIN_CODE)))
            .collect()
    }

    fn migrate_all(&self, cipher: &SharedVaultCipher, encrypt: bool) -> Result<(), String> {
        for (path, domain) in self.files() {
            migrate_private_file(&path, domain, cipher, encrypt)?;
        }
        Ok(())
    }

    /// Decrypts all of them that are encrypted, after encryption could not be turned on.
    /// One that does not work does not keep the others from it. An error means that one
    /// may still be encrypted, so its key is needed.
    fn bring_back(&self, cipher: &SharedVaultCipher) -> Result<(), String> {
        let mut left = Ok(());
        for (path, domain) in self.files() {
            let brought = migrate_private_file(&path, domain, cipher, false);
            // A folder or a link that stands where the file should be may be why encryption
            // could not be turned on. Sovra writes through neither, so nothing is encrypted.
            let is_in_the_way =
                std::fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file());
            if !is_in_the_way {
                left = left.and(brought);
            }
        }
        left
    }
}

/// Encrypts what a Sovra that stopped while it was turning encryption on or
/// off left unencrypted. Gives back the manifest as it is then.
///
/// Encryption is on for as long as there is a manifest, whichever way it was
/// going. So a stop while it was being turned off is made good in the same
/// direction, as opening the memory does: the person turns it off again. What
/// cannot be finished now is tried again at the next unlocking.
async fn finish_migration(
    config: &VaultConfig,
    targets: &RuntimeFileTargets,
    manifest: VaultManifest,
) -> VaultManifest {
    match manifest.state {
        VaultMigrationState::Active => return manifest,
        VaultMigrationState::MigratingToEncrypted | VaultMigrationState::MigratingToPlaintext => {}
    }
    let targets = targets.clone();
    let cipher = config.cipher.clone();
    let adapters = Arc::clone(&config.migrate_adapters);
    let manager = config.manager.clone();
    let finished = tokio::task::spawn_blocking(move || -> Result<VaultManifest, String> {
        targets.migrate_all(&cipher, true)?;
        adapters(true)?;
        manager
            .set_migration_state(VaultMigrationState::Active)
            .map_err(|error| error.to_string())
    })
    .await
    .unwrap_or_else(|_| Err("File encryption worker stopped unexpectedly.".to_owned()));
    match finished {
        Ok(updated) => updated,
        Err(error) => {
            tracing::warn!(%error, "could not finish encrypting local files; trying again at the next unlocking");
            manifest
        }
    }
}

/// The files with coding sessions that are in this folder now.
fn code_files(code_dir: &Path) -> Vec<PathBuf> {
    let found = |dir: &Path, prefix: &str| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            })
            .collect()
    };
    let mut files = vec![code_dir.join("sessions.json")];
    files.extend(found(code_dir, "conversation-"));
    files.extend(found(&code_dir.join("unfinished"), ""));
    files
}

/// Startup state produced before dependent runtimes and `Event::Ready`.
pub(crate) struct VaultStartup {
    pub(crate) memory: Option<Arc<dyn MemoryStore>>,
    pub(crate) initial_status: Option<VaultStatus>,
    pub(crate) started_locked: bool,
    state: InitialState,
}

struct InitialState {
    config: Option<VaultConfig>,
    switchable: Option<Arc<SwitchableMemoryStore>>,
    manifest: Option<VaultManifest>,
    locked: bool,
    startup_error: Option<String>,
    targets: RuntimeFileTargets,
}

/// Hooks invoked when vault lock/unlock state changes.
pub(crate) struct VaultHooks {
    pub(crate) on_unlock: Arc<dyn Fn() + Send + Sync>,
    /// Writes what is still to be saved, while the store is there to take it.
    pub(crate) before_lock: Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>,
    pub(crate) on_lock: Arc<dyn Fn() + Send + Sync>,
    pub(crate) gate: WorkspaceAccessGate,
}

enum Input {
    Command(VaultCommand),
    ShutdownFlush(tokio::sync::oneshot::Sender<()>),
}

pub(crate) struct VaultRuntime {
    inbox: Sender<Input>,
    last_activity: Arc<Mutex<Instant>>,
    task: tokio::task::JoinHandle<()>,
}

impl VaultRuntime {
    /// Checks `vault.json`, performs optional OS-keychain auto-unlock, and opens
    /// the initial memory store (or leaves it unmounted when locked).
    pub(crate) async fn initialize(
        config: Option<VaultConfig>,
        memory_factory: Option<MemoryFactory>,
        targets: RuntimeFileTargets,
        gate: &WorkspaceAccessGate,
    ) -> VaultStartup {
        let Some(config) = config else {
            let memory = crate::open_memory(memory_factory).await;
            return VaultStartup {
                memory,
                initial_status: None,
                started_locked: false,
                state: InitialState {
                    config: None,
                    switchable: None,
                    manifest: None,
                    locked: false,
                    startup_error: None,
                    targets,
                },
            };
        };

        let manager = config.manager.clone();
        let manifest_result = tokio::task::spawn_blocking(move || {
            if !manager.exists() {
                return Ok(None);
            }
            manager.load_manifest()
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Storage(
                "Local encryption check stopped unexpectedly.".into(),
            ))
        });

        match manifest_result {
            Ok(None) => {
                config.cipher.set_plaintext();
                gate.set_vault_locked(false);
                let plain = crate::open_memory(memory_factory).await;
                let switchable = Arc::new(match plain {
                    Some(store) => SwitchableMemoryStore::new(store),
                    None => SwitchableMemoryStore::empty(),
                });
                let status = config.manager.status_from(None, false);
                VaultStartup {
                    memory: Some(switchable.clone() as Arc<dyn MemoryStore>),
                    initial_status: Some(status),
                    started_locked: false,
                    state: InitialState {
                        config: Some(config),
                        switchable: Some(switchable),
                        manifest: None,
                        locked: false,
                        startup_error: None,
                        targets,
                    },
                }
            }
            Ok(Some(manifest)) => {
                let try_keychain = manifest.unlock_mode == UnlockMode::OsKeychainAutoUnlock
                    && config.manager.keychain_available();
                let keychain_unlocked = if try_keychain {
                    let manager = config.manager.clone();
                    tokio::task::spawn_blocking(move || manager.try_unlock_with_keychain())
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten()
                } else {
                    None
                };

                if let Some((unlocked_manifest, cipher)) = keychain_unlocked {
                    config.cipher.unlock(cipher);
                    match open_checked(&config.open_encrypted_memory).await {
                        Ok(store) => {
                            let switchable = Arc::new(SwitchableMemoryStore::new(store));
                            let unlocked_manifest =
                                finish_migration(&config, &targets, unlocked_manifest).await;
                            gate.set_vault_locked(false);
                            let status =
                                config.manager.status_from(Some(&unlocked_manifest), false);
                            return VaultStartup {
                                memory: Some(switchable.clone() as Arc<dyn MemoryStore>),
                                initial_status: Some(status),
                                started_locked: false,
                                state: InitialState {
                                    config: Some(config),
                                    switchable: Some(switchable),
                                    manifest: Some(unlocked_manifest),
                                    locked: false,
                                    startup_error: None,
                                    targets,
                                },
                            };
                        }
                        Err(error) => {
                            tracing::error!(%error, "failed to open encrypted memory after keychain unlock; staying locked");
                            config.cipher.lock();
                            gate.workflows_let_go();
                        }
                    }
                }

                // Locked at startup: fail closed, do not open memory/.
                config.cipher.lock();
                gate.set_vault_locked(true);
                let switchable = Arc::new(SwitchableMemoryStore::empty());
                let status = config.manager.status_from(Some(&manifest), true);
                VaultStartup {
                    memory: Some(switchable.clone() as Arc<dyn MemoryStore>),
                    initial_status: Some(status),
                    started_locked: true,
                    state: InitialState {
                        config: Some(config),
                        switchable: Some(switchable),
                        manifest: Some(manifest),
                        locked: true,
                        startup_error: None,
                        targets,
                    },
                }
            }
            Err(error) => {
                // Corrupt or unreadable vault manifest: fail closed rather than exposing plaintext.
                tracing::error!(%error, "local encryption manifest unreadable; starting locked");
                config.cipher.lock();
                gate.set_vault_locked(true);
                let switchable = Arc::new(SwitchableMemoryStore::empty());
                let mut status = config.manager.status_from(None, true);
                status.enabled = true;
                status.locked = true;
                status.error = Some(error.to_string());
                VaultStartup {
                    memory: Some(switchable.clone() as Arc<dyn MemoryStore>),
                    initial_status: Some(status),
                    started_locked: true,
                    state: InitialState {
                        config: Some(config),
                        switchable: Some(switchable),
                        manifest: None,
                        locked: true,
                        startup_error: Some(error.to_string()),
                        targets,
                    },
                }
            }
        }
    }

    pub(crate) fn start(
        startup: VaultStartup,
        hooks: VaultHooks,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (inbox, rx) = async_channel::unbounded();
        let last_activity = Arc::new(Mutex::new(Instant::now()));
        let actor = Actor {
            config: startup.state.config,
            switchable: startup.state.switchable,
            manifest: startup.state.manifest,
            locked: startup.state.locked,
            startup_error: startup.state.startup_error,
            pending_recovery_key: None,
            throttle: AuthThrottle::default(),
            targets: startup.state.targets,
            hooks,
            events,
            last_activity: Arc::clone(&last_activity),
        };
        let task = handle.spawn(actor.run(rx));
        Self {
            inbox,
            last_activity,
            task,
        }
    }

    pub(crate) fn send(&self, command: VaultCommand) {
        let _ = self.inbox.try_send(Input::Command(command));
    }

    pub(crate) fn note_activity(&self) {
        if let Ok(mut guard) = self.last_activity.lock() {
            *guard = Instant::now();
        }
    }

    pub(crate) async fn stop(&mut self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.inbox.try_send(Input::ShutdownFlush(tx)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(5), rx).await;
        }
        self.inbox.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for VaultRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn open_checked(factory: &VaultMemoryOp) -> Result<Arc<dyn MemoryStore>, MemoryError> {
    let store = factory().await?;
    store.health().await?;
    Ok(store)
}

/// Opens memory, and tries again while whoever had it open may still be
/// closing it.
async fn open_patiently(factory: &VaultMemoryOp) -> Result<Arc<dyn MemoryStore>, MemoryError> {
    let mut tries = 0;
    loop {
        tries += 1;
        match open_checked(factory).await {
            Err(error @ MemoryError::Unavailable(_)) if tries < OPEN_TRIES => {
                tracing::debug!(%error, tries, "waiting for the memory store to be let go of");
                tokio::time::sleep(OPEN_NAP).await;
            }
            done => return done,
        }
    }
}

/// Waits until nobody else holds `store`, and closes it: `SurrealKV` releases
/// `memory/LOCK` with the last one. Gives it back when somebody still does.
async fn close(store: Arc<dyn MemoryStore>) -> Result<(), Arc<dyn MemoryStore>> {
    for _ in 0..100 {
        if Arc::strong_count(&store) <= 1 {
            drop(store);
            tokio::task::yield_now().await;
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(store)
}

fn off_status() -> VaultStatus {
    VaultStatus {
        loaded: true,
        enabled: false,
        locked: false,
        unlock_mode: UnlockMode::default(),
        auto_lock: AutoLockDuration::default(),
        has_recovery_key: false,
        keychain_available: false,
        busy: false,
        error: None,
        notice: None,
        pending_recovery_key: None,
        encrypted_stores: Vec::new(),
        outside_boundary: default_outside_boundary_labels(),
    }
}

struct Actor {
    config: Option<VaultConfig>,
    switchable: Option<Arc<SwitchableMemoryStore>>,
    manifest: Option<VaultManifest>,
    locked: bool,
    startup_error: Option<String>,
    pending_recovery_key: Option<String>,
    throttle: AuthThrottle,
    targets: RuntimeFileTargets,
    hooks: VaultHooks,
    events: Sender<Event>,
    last_activity: Arc<Mutex<Instant>>,
}

impl Actor {
    async fn run(mut self, rx: Receiver<Input>) {
        let mut tick = tokio::time::interval(AUTO_LOCK_CHECK_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Consume the immediate first tick so auto-lock doesn't check on launch.
        tick.tick().await;
        loop {
            tokio::select! {
                biased;
                input = rx.recv() => {
                    let Ok(input) = input else { break };
                    match input {
                        Input::Command(command) => self.handle(command).await,
                        Input::ShutdownFlush(done) => {
                            self.flush_for_shutdown().await;
                            let _ = done.send(());
                        }
                    }
                }
                _ = tick.tick() => {
                    self.check_auto_lock().await;
                }
            }
        }
    }

    async fn flush_for_shutdown(&self) {
        let (Some(config), Some(switchable)) = (&self.config, &self.switchable) else {
            return;
        };
        if self.manifest.is_some()
            && !self.locked
            && config.cipher.is_unlocked()
            && let Some(store) = switchable.unmount().await
            && let Err(error) = (config.flush_encrypted_memory)(store).await
        {
            tracing::warn!(%error, "failed to flush encrypted memory on shutdown");
        }
    }

    async fn check_auto_lock(&mut self) {
        let Some(manifest) = &self.manifest else {
            return;
        };
        if self.locked {
            return;
        }
        let Some(minutes) = manifest.auto_lock.minutes() else {
            return;
        };
        let idle = self
            .last_activity
            .lock()
            .map_or(Duration::ZERO, |guard| guard.elapsed());
        if idle >= Duration::from_secs(u64::from(minutes) * 60) {
            tracing::info!(minutes, "auto-locking encrypted workspace after inactivity");
            self.lock().await;
            self.workflows_may_go_on().await;
        }
    }

    fn note_activity(&self) {
        if let Ok(mut guard) = self.last_activity.lock() {
            *guard = Instant::now();
        }
    }

    fn status(&self) -> VaultStatus {
        let mut status = match &self.config {
            Some(config) => config
                .manager
                .status_from(self.manifest.as_ref(), self.locked),
            None => off_status(),
        };
        if self.startup_error.is_some() && self.manifest.is_none() && self.locked {
            status.enabled = true;
            status.locked = true;
            status.error.clone_from(&self.startup_error);
        }
        status
            .pending_recovery_key
            .clone_from(&self.pending_recovery_key);
        status
    }

    async fn emit(&self, event: VaultEvent) {
        let _ = self.events.send(Event::Vault(event)).await;
    }

    async fn emit_status(&self) {
        self.emit(VaultEvent::Status(self.status())).await;
    }

    async fn emit_status_with_notice(&self, notice: &str) {
        let mut status = self.status();
        status.notice = Some(notice.to_owned());
        self.emit(VaultEvent::Status(status)).await;
    }

    async fn fail(&self, message: String) {
        self.emit(VaultEvent::Failed { message }).await;
    }

    async fn check_throttle(&self) -> bool {
        if let Some(wait_ms) = self.throttle.retry_after_ms(crate::now().0) {
            self.fail(AuthThrottle::wait_message(wait_ms)).await;
            return false;
        }
        true
    }

    /// Whatever was done with the saved data is done.
    async fn workflows_may_go_on(&self) {
        let there = match &self.switchable {
            Some(switchable) => self.locked || switchable.is_mounted().await,
            None => true,
        };
        self.hooks.gate.workflows_may_go_on(there);
    }

    async fn handle(&mut self, command: VaultCommand) {
        self.carry_out(command).await;
        self.workflows_may_go_on().await;
    }

    async fn carry_out(&mut self, command: VaultCommand) {
        match command {
            VaultCommand::Load => self.emit_status().await,
            VaultCommand::Enable {
                passphrase,
                unlock_mode,
                auto_lock,
            } => self.enable(passphrase, unlock_mode, auto_lock).await,
            VaultCommand::AcknowledgeRecoveryKey => {
                self.pending_recovery_key = None;
                self.emit_status().await;
            }
            VaultCommand::UnlockWithPassphrase { passphrase } => {
                self.unlock_with_passphrase(passphrase).await;
            }
            VaultCommand::UnlockWithRecoveryKey {
                recovery_key,
                new_passphrase,
            } => {
                self.unlock_with_recovery_key(recovery_key, new_passphrase)
                    .await;
            }
            VaultCommand::Lock => self.lock().await,
            VaultCommand::ChangePassphrase {
                current_passphrase,
                new_passphrase,
            } => {
                self.change_passphrase(current_passphrase, new_passphrase)
                    .await;
            }
            VaultCommand::SetUnlockMode {
                current_passphrase,
                unlock_mode,
            } => self.set_unlock_mode(current_passphrase, unlock_mode).await,
            VaultCommand::SetAutoLock { auto_lock } => self.set_auto_lock(auto_lock).await,
            VaultCommand::RegenerateRecoveryKey { current_passphrase } => {
                self.regenerate_recovery_key(current_passphrase).await;
            }
            VaultCommand::Disable { current_passphrase } => {
                self.disable(current_passphrase).await;
            }
        }
    }

    async fn enable(
        &mut self,
        passphrase: String,
        unlock_mode: UnlockMode,
        auto_lock: AutoLockDuration,
    ) {
        let (Some(config), Some(switchable)) = (self.config.clone(), self.switchable.clone())
        else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if self.manifest.is_some() {
            self.fail("Local encryption is already turned on.".into())
                .await;
            return;
        }
        if passphrase.chars().count() < MIN_VAULT_PASSPHRASE_CHARS {
            self.fail(format!(
                "Use a passphrase with at least {MIN_VAULT_PASSPHRASE_CHARS} characters."
            ))
            .await;
            return;
        }

        let mut busy = self.status();
        busy.busy = true;
        self.emit(VaultEvent::Status(busy)).await;

        let manager = config.manager.clone();
        let created = tokio::task::spawn_blocking(move || {
            manager.create_vault(
                &passphrase,
                unlock_mode,
                auto_lock,
                VaultMigrationState::MigratingToEncrypted,
            )
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Crypto(
                "Local encryption setup stopped unexpectedly.".into(),
            ))
        });

        let (manifest, cipher, recovery_key) = match created {
            Ok(result) => result,
            Err(error) => {
                self.emit_status().await;
                self.fail(error.to_string()).await;
                return;
            }
        };

        // A run that is going has the database open, and what it still writes
        // has to be in what is encrypted now.
        self.hooks.gate.workflows_stand_back().await;
        // Memory queries in flight have it open too. When one does not end,
        // nothing has been touched yet and Sovra goes on with what it had.
        if let Some(previous) = switchable.unmount().await
            && let Err(previous) = close(previous).await
        {
            switchable.mount(previous).await;
            self.forget_new_key(&config).await;
            self.emit_status().await;
            self.fail(MEMORY_BUSY.into()).await;
            return;
        }
        self.hooks.gate.workflows_let_go();
        config.cipher.unlock(cipher);

        let encrypted_store = match open_patiently(&config.migrate_memory_to_encrypted).await {
            Ok(store) => store,
            Err(error) => {
                self.undo_enable(&config, &switchable, manifest).await;
                self.fail(format!(
                    "Could not encrypt your local memory database: {error}"
                ))
                .await;
                return;
            }
        };
        switchable.mount(encrypted_store).await;

        let targets = self.targets.clone();
        let cipher_handle = config.cipher.clone();
        let migrate_adapters = Arc::clone(&config.migrate_adapters);
        let migrated_files = tokio::task::spawn_blocking(move || -> Result<(), String> {
            targets.migrate_all(&cipher_handle, true)?;
            migrate_adapters(true)?;
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err("File encryption worker stopped unexpectedly.".to_owned()));

        if let Err(error) = migrated_files {
            // Roll back migrated files/memory to plaintext so enabling stays atomic.
            let rollback_targets = self.targets.clone();
            let rollback_cipher = config.cipher.clone();
            let rollback_adapters = Arc::clone(&config.migrate_adapters);
            let rolled_back = tokio::task::spawn_blocking(move || {
                // Each is tried, whatever became of the other.
                let files = rollback_targets.bring_back(&rollback_cipher);
                let adapters = rollback_adapters(false);
                files.and(adapters)
            })
            .await
            .unwrap_or_else(|_| Err("File decryption worker stopped unexpectedly.".to_owned()));
            if let Err(left) = rolled_back {
                // Something may still be encrypted, and the new key is all that opens it.
                // So Sovra is encrypted after all. Each unlocking tries to finish it.
                tracing::error!(%left, "files could not be brought back; keeping the new key");
                self.manifest = Some(manifest);
                self.locked = false;
                self.emit_status().await;
                self.fail(format!(
                    "Could not finish encrypting local files: {}. Some of them may be \
                     encrypted already, so encryption stays on, with the passphrase you just chose. Sovra \
                     tries the others again the next time you unlock it.",
                    error.trim_end_matches('.')
                ))
                .await;
                return;
            }
            self.undo_enable(&config, &switchable, manifest).await;
            self.fail(format!("Could not finish encrypting local files: {error}"))
                .await;
            return;
        }

        let manager = config.manager.clone();
        let active_manifest = tokio::task::spawn_blocking(move || {
            manager.set_migration_state(VaultMigrationState::Active)
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Storage(
                "Could not update the local encryption manifest.".into(),
            ))
        });

        let final_manifest = match active_manifest {
            Ok(updated) => updated,
            Err(error) => {
                tracing::warn!(%error, "could not mark vault migration active");
                manifest
            }
        };

        self.manifest = Some(final_manifest);
        self.locked = false;
        self.startup_error = None;
        self.pending_recovery_key = Some(recovery_key.clone());
        self.hooks.gate.set_vault_locked(false);
        self.note_activity();

        self.emit(VaultEvent::RecoveryKeyReady { recovery_key })
            .await;
        self.emit_status_with_notice("Local data encryption is now turned on.")
            .await;
    }

    /// The key that was made a moment ago opens nothing yet.
    async fn forget_new_key(&self, config: &VaultConfig) {
        config.cipher.set_plaintext();
        let manager = config.manager.clone();
        let removed = tokio::task::spawn_blocking(move || manager.remove_vault()).await;
        if !matches!(removed, Ok(Ok(()))) {
            tracing::warn!("the key of an encryption that was not turned on could not be removed");
        }
    }

    /// Encryption could not be turned on, so Sovra goes on as it was: memory
    /// is opened unencrypted again, and the new key is thrown away.
    ///
    /// Where memory cannot be opened without that key, the key is kept,
    /// because it may be all that opens what was saved. Sovra is encrypted
    /// then after all, and locked when that cannot be opened either. Each
    /// unlocking tries to finish what was begun.
    async fn undo_enable(
        &mut self,
        config: &VaultConfig,
        switchable: &SwitchableMemoryStore,
        manifest: VaultManifest,
    ) {
        self.hooks.gate.workflows_let_go();
        if let Some(store) = switchable.unmount().await
            && let Err(error) = (config.flush_encrypted_memory)(store).await
        {
            tracing::warn!(%error, "could not flush encrypted memory before undoing encryption");
        }
        match open_patiently(&config.reopen_plaintext_memory).await {
            Ok(plain) => {
                switchable.mount(plain).await;
                self.forget_new_key(config).await;
                self.emit_status().await;
            }
            Err(error) => {
                tracing::error!(%error, "memory could not be opened unencrypted again; keeping the new key");
                self.manifest = Some(manifest);
                self.open_encrypted_or_lock(config, switchable).await;
            }
        }
    }

    /// Goes on with the encrypted memory that is there. When it cannot be
    /// opened, Sovra locks itself, so that unlocking it tries again.
    async fn open_encrypted_or_lock(
        &mut self,
        config: &VaultConfig,
        switchable: &SwitchableMemoryStore,
    ) {
        self.hooks.gate.workflows_let_go();
        match open_patiently(&config.open_encrypted_memory).await {
            Ok(store) => {
                switchable.mount(store).await;
                self.locked = false;
                self.emit_status().await;
            }
            Err(error) => {
                tracing::error!(%error, "encrypted memory could not be opened; locking Sovra");
                self.lock().await;
            }
        }
    }

    async fn unlock_with_passphrase(&mut self, passphrase: String) {
        let (Some(config), Some(switchable)) = (self.config.as_ref(), self.switchable.as_ref())
        else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if !self.check_throttle().await {
            return;
        }
        let manager = config.manager.clone();
        let result =
            tokio::task::spawn_blocking(move || manager.unlock_with_passphrase(&passphrase))
                .await
                .unwrap_or_else(|_| {
                    Err(VaultError::Crypto(
                        "Passphrase check stopped unexpectedly.".into(),
                    ))
                });
        match result {
            Ok((manifest, cipher)) => {
                self.throttle.record_success();
                self.finish_unlock(manifest, cipher, switchable.clone())
                    .await;
            }
            Err(error) => {
                if matches!(error, VaultError::WrongPassphrase) {
                    self.throttle.record_failure(crate::now().0);
                }
                self.fail(error.to_string()).await;
            }
        }
    }

    async fn unlock_with_recovery_key(&mut self, recovery_key: String, new_passphrase: String) {
        let (Some(config), Some(switchable)) = (self.config.as_ref(), self.switchable.as_ref())
        else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if !self.check_throttle().await {
            return;
        }
        let manager = config.manager.clone();
        let result = tokio::task::spawn_blocking(move || {
            manager.unlock_with_recovery_key(&recovery_key, &new_passphrase)
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Crypto(
                "Recovery key check stopped unexpectedly.".into(),
            ))
        });
        match result {
            Ok((manifest, cipher)) => {
                self.throttle.record_success();
                self.finish_unlock(manifest, cipher, switchable.clone())
                    .await;
            }
            Err(error) => {
                if matches!(error, VaultError::WrongRecoveryKey) {
                    self.throttle.record_failure(crate::now().0);
                }
                self.fail(error.to_string()).await;
            }
        }
    }

    async fn finish_unlock(
        &mut self,
        manifest: VaultManifest,
        cipher: Arc<dyn sovra_core::vault::VaultCipher>,
        switchable: Arc<SwitchableMemoryStore>,
    ) {
        let Some(config) = self.config.as_ref() else {
            return;
        };
        config.cipher.unlock(cipher);
        let store = match open_checked(&config.open_encrypted_memory).await {
            Ok(store) => store,
            Err(error) => {
                config.cipher.lock();
                self.hooks.gate.workflows_let_go();
                self.fail(format!("Could not open encrypted memory: {error}"))
                    .await;
                return;
            }
        };
        switchable.mount(store).await;

        let manifest = finish_migration(config, &self.targets, manifest).await;
        self.manifest = Some(manifest);
        self.locked = false;
        self.startup_error = None;
        self.hooks.gate.set_vault_locked(false);
        self.note_activity();
        (self.hooks.on_unlock)();

        self.emit(VaultEvent::Unlocked).await;
        self.emit_status().await;
    }

    async fn lock(&mut self) {
        let (Some(config), Some(switchable)) = (self.config.as_ref(), self.switchable.as_ref())
        else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if self.manifest.is_none() {
            self.fail("Turn on local encryption before locking Sovra.".into())
                .await;
            return;
        }
        if self.locked {
            self.emit_status().await;
            return;
        }

        // Nothing new is let in from here, and runs put away what they have
        // open while it can still be written down.
        self.hooks.gate.set_vault_locked(true);
        self.hooks.gate.workflows_stand_back().await;
        self.hooks.gate.workflows_let_go();
        // Locking is never put off for long: a disk that hangs is not waited for.
        if tokio::time::timeout(WRITE_BEFORE_LOCK, (self.hooks.before_lock)())
            .await
            .is_err()
        {
            tracing::warn!("a conversation was still being saved when Sovra locked");
        }

        // Flush encrypted memory BEFORE locking the cipher (zeroizing the DEK).
        if let Some(store) = switchable.unmount().await
            && let Err(error) = (config.flush_encrypted_memory)(store).await
        {
            tracing::warn!(%error, "could not flush encrypted memory before locking");
        }
        config.cipher.lock();
        self.locked = true;
        self.pending_recovery_key = None;
        (self.hooks.on_lock)();

        self.emit(VaultEvent::Locked).await;
        self.emit_status().await;
    }

    async fn change_passphrase(&mut self, current_passphrase: String, new_passphrase: String) {
        let Some(config) = self.config.as_ref() else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if !self.check_throttle().await {
            return;
        }
        let manager = config.manager.clone();
        let result = tokio::task::spawn_blocking(move || {
            manager.change_passphrase(&current_passphrase, &new_passphrase)
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Crypto(
                "Passphrase update stopped unexpectedly.".into(),
            ))
        });
        match result {
            Ok(manifest) => {
                self.throttle.record_success();
                self.manifest = Some(manifest);
                self.emit_status_with_notice("Local encryption passphrase updated.")
                    .await;
            }
            Err(error) => {
                if matches!(error, VaultError::WrongPassphrase) {
                    self.throttle.record_failure(crate::now().0);
                }
                self.fail(error.to_string()).await;
            }
        }
    }

    async fn set_unlock_mode(&mut self, current_passphrase: String, unlock_mode: UnlockMode) {
        let Some(config) = self.config.as_ref() else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if !self.check_throttle().await {
            return;
        }
        let manager = config.manager.clone();
        let result = tokio::task::spawn_blocking(move || {
            manager.set_unlock_mode(&current_passphrase, unlock_mode)
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Crypto(
                "Unlock mode update stopped unexpectedly.".into(),
            ))
        });
        match result {
            Ok(manifest) => {
                self.throttle.record_success();
                self.manifest = Some(manifest);
                self.emit_status_with_notice("Unlock method updated.").await;
            }
            Err(error) => {
                if matches!(error, VaultError::WrongPassphrase) {
                    self.throttle.record_failure(crate::now().0);
                }
                self.fail(error.to_string()).await;
            }
        }
    }

    async fn set_auto_lock(&mut self, auto_lock: AutoLockDuration) {
        let Some(config) = self.config.as_ref() else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        let manager = config.manager.clone();
        let result = tokio::task::spawn_blocking(move || manager.set_auto_lock(auto_lock))
            .await
            .unwrap_or_else(|_| {
                Err(VaultError::Storage(
                    "Auto-lock update stopped unexpectedly.".into(),
                ))
            });
        match result {
            Ok(manifest) => {
                self.manifest = Some(manifest);
                self.note_activity();
                self.emit_status_with_notice("Auto-lock setting updated.")
                    .await;
            }
            Err(error) => self.fail(error.to_string()).await,
        }
    }

    async fn regenerate_recovery_key(&mut self, current_passphrase: String) {
        let Some(config) = self.config.as_ref() else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if !self.check_throttle().await {
            return;
        }
        let manager = config.manager.clone();
        let result = tokio::task::spawn_blocking(move || {
            manager.regenerate_recovery_key(&current_passphrase)
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Crypto(
                "Recovery key regeneration stopped unexpectedly.".into(),
            ))
        });
        match result {
            Ok((manifest, recovery_key)) => {
                self.throttle.record_success();
                self.manifest = Some(manifest);
                self.pending_recovery_key = Some(recovery_key.clone());
                self.emit(VaultEvent::RecoveryKeyReady { recovery_key })
                    .await;
                self.emit_status_with_notice("Created a new recovery key.")
                    .await;
            }
            Err(error) => {
                if matches!(error, VaultError::WrongPassphrase) {
                    self.throttle.record_failure(crate::now().0);
                }
                self.fail(error.to_string()).await;
            }
        }
    }

    async fn disable(&mut self, current_passphrase: String) {
        let (Some(config), Some(switchable)) = (self.config.clone(), self.switchable.clone())
        else {
            self.fail("Local encryption is unavailable in this session.".into())
                .await;
            return;
        };
        if self.manifest.is_none() {
            self.emit_status().await;
            return;
        }
        if self.locked {
            self.fail("Unlock Sovra before turning off local encryption.".into())
                .await;
            return;
        }
        if !self.check_throttle().await {
            return;
        }

        let manager = config.manager.clone();
        let verified =
            tokio::task::spawn_blocking(move || manager.verify_passphrase(&current_passphrase))
                .await
                .unwrap_or_else(|_| {
                    Err(VaultError::Crypto(
                        "Passphrase check stopped unexpectedly.".into(),
                    ))
                });
        if let Err(error) = verified {
            if matches!(error, VaultError::WrongPassphrase) {
                self.throttle.record_failure(crate::now().0);
            }
            self.fail(error.to_string()).await;
            return;
        }
        self.throttle.record_success();

        let mut busy = self.status();
        busy.busy = true;
        self.emit(VaultEvent::Status(busy)).await;

        let manager = config.manager.clone();
        if let Ok(Ok(updated)) = tokio::task::spawn_blocking(move || {
            manager.set_migration_state(VaultMigrationState::MigratingToPlaintext)
        })
        .await
        {
            self.manifest = Some(updated);
        }

        // What a run still writes has to be in what is decrypted now.
        self.hooks.gate.workflows_stand_back().await;
        self.hooks.gate.workflows_let_go();

        // Flush latest encrypted snapshot before migrating memory back to plaintext.
        if let Some(store) = switchable.unmount().await
            && let Err(error) = (config.flush_encrypted_memory)(store).await
        {
            tracing::warn!(%error, "could not flush encrypted memory before disabling");
        }

        let plain_store = match open_checked(&config.migrate_memory_to_plaintext).await {
            Ok(store) => store,
            Err(error) => {
                let manager = config.manager.clone();
                if let Ok(Ok(updated)) = tokio::task::spawn_blocking(move || {
                    manager.set_migration_state(VaultMigrationState::Active)
                })
                .await
                {
                    self.manifest = Some(updated);
                }
                self.open_encrypted_or_lock(&config, &switchable).await;
                self.fail(format!(
                    "Could not decrypt your local memory database: {error}"
                ))
                .await;
                return;
            }
        };
        switchable.mount(plain_store).await;

        let targets = self.targets.clone();
        let cipher_handle = config.cipher.clone();
        let migrate_adapters = Arc::clone(&config.migrate_adapters);
        let decrypted_files = tokio::task::spawn_blocking(move || -> Result<(), String> {
            targets.migrate_all(&cipher_handle, false)?;
            migrate_adapters(false)?;
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err("File decryption worker stopped unexpectedly.".to_owned()));

        if let Err(error) = decrypted_files {
            self.emit_status().await;
            self.fail(format!(
                "Memory was decrypted, but some local files could not be decrypted: {error}"
            ))
            .await;
            return;
        }

        // From here on everything is saved unencrypted. What was saved since its file was
        // brought back is still encrypted, so the files are gone over once more while there
        // is a key.
        let last_use = config.cipher.cipher().ok().flatten();
        config.cipher.set_plaintext();
        let targets = self.targets.clone();
        let manager = config.manager.clone();
        let key = last_use.clone();
        let removed = tokio::task::spawn_blocking(move || {
            if let Some(key) = key {
                targets
                    .migrate_all(&SharedVaultCipher::unlocked(key), false)
                    .map_err(VaultError::Storage)?;
            }
            manager.remove_vault()
        })
        .await
        .unwrap_or_else(|_| {
            Err(VaultError::Storage(
                "Could not remove the local encryption manifest.".into(),
            ))
        });
        if let Err(error) = removed {
            if let Some(key) = last_use {
                config.cipher.unlock(key);
            }
            self.emit_status().await;
            self.fail(error.to_string()).await;
            return;
        }

        self.manifest = None;
        self.locked = false;
        self.startup_error = None;
        self.pending_recovery_key = None;
        self.hooks.gate.set_vault_locked(false);

        self.emit_status_with_notice("Local data encryption is now turned off.")
            .await;
    }
}
