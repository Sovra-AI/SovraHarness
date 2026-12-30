import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
V='crates/sovra-runtime/src/vault.rs'
sub(V,[
('''use crate::private_storage::migrate_private_file;
''','''use crate::private_storage::migrate_private_file;
use crate::workflow_door::WorkflowDoor;
'''),
('''const AUTO_LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
''','''const AUTO_LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// How long locking, or turning encryption on or off, waits for workflows to
/// let go of what they have open. They need a moment to finish what they are
/// writing down; a step that takes longer is cut off and looked into later.
const WORKFLOWS_LET_GO: Duration = Duration::from_secs(10);
'''),
('''/// Shared gate blocking paired phones whenever the vault is locked or the user
/// is signed out of saved local accounts.
#[derive(Clone, Default)]
pub(crate) struct WorkspaceAccessGate {
    inner: Arc<GateInner>,
}
''','''/// Shared gate blocking paired phones whenever the vault is locked or the user
/// is signed out of saved local accounts. Workflows are behind a door of their
/// own that shuts with it, because what they have open has to be let go of.
#[derive(Clone)]
pub(crate) struct WorkspaceAccessGate {
    inner: Arc<GateInner>,
    workflows: WorkflowDoor,
}
'''),
('''    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn set_vault_locked(&self, locked: bool) {
        self.inner.vault_locked.store(locked, Ordering::SeqCst);
        self.refresh();
    }
''','''    pub(crate) fn new(workflows: WorkflowDoor) -> Self {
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

    /// The saved data is about to be moved or put away: no workflow begins or
    /// goes on from here, and what they have open is let go of.
    pub(crate) async fn workflows_let_go(&self) {
        if !self.workflows.clear(WORKFLOWS_LET_GO).await {
            tracing::warn!("a workflow was still being read or run when saved data was put away");
        }
    }

    /// The saved data stays where it is again. `there` says whether it can be
    /// opened at all.
    pub(crate) fn workflows_may_go_on(&self, there: bool) {
        self.workflows.moved(there);
    }
'''),
('''            .auth_signed_out
            .store(signed_out, Ordering::SeqCst);
        self.refresh();
    }
''','''            .auth_signed_out
            .store(signed_out, Ordering::SeqCst);
        self.refresh();
        self.workflows.set_signed_out(signed_out);
    }
'''),
('''                            tracing::error!(%error, "failed to open encrypted memory after keychain unlock; staying locked");
                            config.cipher.lock();
''','''                            tracing::error!(%error, "failed to open encrypted memory after keychain unlock; staying locked");
                            config.cipher.lock();
                            gate.workflows_let_go().await;
                            gate.workflows_may_go_on(true);
'''),
('''            tracing::info!(minutes, "auto-locking encrypted workspace after inactivity");
            self.lock().await;
''','''            tracing::info!(minutes, "auto-locking encrypted workspace after inactivity");
            self.lock().await;
            self.workflows_may_go_on().await;
'''),
('''    async fn handle(&mut self, command: VaultCommand) {
        match command {
''','''    /// Whatever was done with the saved data is done.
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
'''),
('''        config.cipher.unlock(cipher);

        // Unmount and wait for any in-flight''','''        // A run that is going has the database open, and what it still writes
        // has to be in what is encrypted now.
        self.hooks.gate.workflows_let_go().await;
        config.cipher.unlock(cipher);

        // Unmount and wait for any in-flight'''),
('''            Err(error) => {
                config.cipher.lock();
                self.fail(format!("Could not open encrypted memory: {error}"))
''','''            Err(error) => {
                config.cipher.lock();
                self.hooks.gate.workflows_let_go().await;
                self.fail(format!("Could not open encrypted memory: {error}"))
'''),
('''        // Flush encrypted memory BEFORE locking the cipher (zeroizing the DEK).
''','''        // Nothing new is let in from here, and workflows put away what they
        // have open while it can still be written down.
        self.hooks.gate.set_vault_locked(true);
        self.hooks.gate.workflows_let_go().await;

        // Flush encrypted memory BEFORE locking the cipher (zeroizing the DEK).
'''),
('''        self.pending_recovery_key = None;
        self.hooks.gate.set_vault_locked(true);
        (self.hooks.on_lock)();
''','''        self.pending_recovery_key = None;
        (self.hooks.on_lock)();
'''),
('''        // Flush latest encrypted snapshot before migrating memory back to plaintext.
''','''        // What a run still writes has to be in what is decrypted now.
        self.hooks.gate.workflows_let_go().await;

        // Flush latest encrypted snapshot before migrating memory back to plaintext.
'''),
('''        add_file(data_dir.join("storage").join("places.json"), DOMAIN_STORAGE);
''','''        // What each connected app offers is kept beside the list of them.
        for folder in [Some(data_dir.join("connected-services").as_path()), mcp_catalogue.and_then(Path::parent)]
            .into_iter()
            .flatten()
        {
            add_file(folder.join(crate::mcp::OFFERED_FILE), DOMAIN_MCP);
        }
        add_file(data_dir.join("storage").join("places.json"), DOMAIN_STORAGE);
'''),
])
sub('crates/sovra-runtime/src/auth.rs',[
('''        let Some(store) = &self.store else {
            self.loaded = true;
            return;
        };
        match store.load_auth().await {''','''        let Some(store) = &self.store else {
            self.loaded = true;
            // Nobody has an account where none can be kept, and that is known.
            self.sync_access_gate();
            return;
        };
        match store.load_auth().await {'''),
])
