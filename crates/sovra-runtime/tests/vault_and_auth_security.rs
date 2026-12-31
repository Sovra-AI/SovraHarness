//! Integration tests for login security fixes and local data encryption (`VaultRuntime`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use sovra_core::auth::{AuthCommand, AuthEvent, AuthField, AuthProvider, AuthRecords};
use sovra_core::connections::{
    ConnectionCommand, ConnectionEvent, ConnectionsState, TelegramSettings, WhatsAppSettings,
};
use sovra_core::group::DeviceId;
use sovra_core::models::{ModelConnection, ModelError, ModelEvent, ModelSecret, ProviderKind};
use sovra_core::notifications::{
    Inbox, Notification, NotificationCommand, NotificationEvent, NotificationKind, Priority,
};
use sovra_core::records::{RecordCommand, RecordEvent, RecordKind, RecordRow};
use sovra_core::remote_control::{PairedPhone, RemoteEvent};
use sovra_core::server::{ServerCommand, ServerStats};
use sovra_core::terminal::{TerminalCommand, TerminalEvent};
use sovra_core::vault::{
    AutoLockDuration, SharedVaultCipher, UnlockMode, VaultCommand, VaultEvent, is_encrypted_blob,
};
use sovra_core::{
    AgentConfig, ChatThread, Command, Episode, EpisodeId, Event, FactId, MemoryCandidate,
    MemoryClaim, MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy,
    MemoryStore, NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
};
use sovra_providers::vault::{VaultManager, VaultMigrationState};
use sovra_providers::{CredentialStore, ModelRepository, SavedModels};
use sovra_runtime::{
    Client, JsonScheduleStore, ModelsConfig, RemoteConfig, RuntimeServices, TerminalConfig,
    VaultConfig,
};

const WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct TestMemoryState {
    auth: Option<AuthRecords>,
    links: Option<ConnectionsState>,
    records: BTreeMap<(String, String), String>,
    /// The title of every copy of a chat that was written.
    chats: Vec<String>,
}

struct TestMemory {
    state: Arc<Mutex<TestMemoryState>>,
}

impl TestMemory {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(TestMemoryState::default())),
        }
    }

    fn sharing(state: Arc<Mutex<TestMemoryState>>) -> Self {
        Self { state }
    }

    fn records_snapshot(&self) -> Option<AuthRecords> {
        self.state.lock().expect("memory lock").auth.clone()
    }
}

#[async_trait::async_trait]
impl MemoryStore for TestMemory {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: false,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        self.memory_policy().await
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        Err(MemoryError::Backend("unused".into()))
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        Ok(None)
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        Ok(Vec::new())
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        Err(MemoryError::Backend("unused".into()))
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        Err(MemoryError::Backend("unused".into()))
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        Err(MemoryError::Backend("unused".into()))
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        Err(MemoryError::Backend("unused".into()))
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
    async fn load_auth(&self) -> Result<Option<AuthRecords>, MemoryError> {
        Ok(self.state.lock().expect("memory lock").auth.clone())
    }
    async fn save_auth(&self, records: &AuthRecords) -> Result<(), MemoryError> {
        self.state.lock().expect("memory lock").auth = Some(records.clone());
        Ok(())
    }
    async fn load_connections(&self) -> Result<Option<ConnectionsState>, MemoryError> {
        Ok(self.state.lock().expect("memory lock").links.clone())
    }
    async fn save_connections(&self, links: &ConnectionsState) -> Result<(), MemoryError> {
        self.state.lock().expect("memory lock").links = Some(links.clone());
        Ok(())
    }
    async fn list_chat_threads(&self, _: usize) -> Result<Vec<ChatThread>, MemoryError> {
        Ok(Vec::new())
    }
    async fn save_chat_thread(&self, thread: &ChatThread) -> Result<(), MemoryError> {
        let mut state = self.state.lock().expect("memory lock");
        state.chats.push(thread.title.clone());
        Ok(())
    }
    async fn list_decisions(
        &self,
        _: usize,
    ) -> Result<Vec<sovra_core::decisions::DecisionSummary>, MemoryError> {
        Ok(Vec::new())
    }
    async fn list_records(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let guard = self.state.lock().expect("memory lock");
        Ok(guard
            .records
            .iter()
            .filter(|((k, _), _)| k == kind)
            .skip(offset)
            .take(limit)
            .map(|(_, v)| v.clone())
            .collect())
    }
    async fn record(&self, kind: &str, id: &str) -> Result<Option<String>, MemoryError> {
        Ok(self
            .state
            .lock()
            .expect("memory lock")
            .records
            .get(&(kind.to_owned(), id.to_owned()))
            .cloned())
    }
    async fn save_record(&self, row: &RecordRow, _: u64) -> Result<(), MemoryError> {
        self.state
            .lock()
            .expect("memory lock")
            .records
            .insert((row.kind.clone(), row.id.clone()), row.record_json.clone());
        Ok(())
    }
}

struct Harness {
    client: Option<Client>,
    events: mpsc::Receiver<Event>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Harness {
    fn start(services: RuntimeServices) -> Self {
        let client =
            sovra_runtime::start_with_services("sec-test", AgentConfig::default(), services)
                .expect("runtime starts");
        let incoming = client.events();
        let (tx, events) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            while let Ok(event) = incoming.recv_blocking() {
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
        Self {
            client: Some(client),
            events,
            reader: Some(reader),
        }
    }

    fn send(&self, command: Command) {
        self.client
            .as_ref()
            .expect("client alive")
            .send(command)
            .expect("send command");
    }

    fn wait_for<T>(&self, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for expected event");
            match self.events.recv_timeout(remaining) {
                Ok(event) => {
                    if let Some(found) = pick(&event) {
                        return found;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for expected event");
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("runtime event stream closed");
                }
            }
        }
    }

    fn shutdown(&mut self) {
        if let Some(client) = self.client.take() {
            client.shutdown_blocking().expect("clean shutdown");
        }
        if let Some(reader) = self.reader.take() {
            reader.join().expect("reader stops");
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = client.shutdown_blocking();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[test]
fn password_brute_force_throttles_after_three_failures_and_resets_on_success() {
    let store = Arc::new(TestMemory::new());
    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new(move || {
            Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
        })),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: "alice@example.com".into(),
        password: "correct horse battery staple".into(),
        full_name: "Alice".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    harness.send(Command::Auth(AuthCommand::SignOut));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedOut)).then_some(()));

    // Three wrong attempts are checked without throttling.
    for _ in 0..3 {
        harness.send(Command::Auth(AuthCommand::SignIn {
            email: "alice@example.com".into(),
            password: "wrong password attempt".into(),
        }));
        let msg = harness.wait_for(|e| match e {
            Event::Auth(AuthEvent::Failed {
                field: AuthField::Password,
                message,
            }) => Some(message.clone()),
            _ => None,
        });
        assert!(
            msg.contains("isn't right"),
            "expected wrong-password message: {msg}"
        );
    }

    // Fourth attempt immediately hits backoff throttle.
    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "alice@example.com".into(),
        password: "correct horse battery staple".into(),
    }));
    let throttled = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Failed {
            field: AuthField::Password,
            message,
        }) => Some(message.clone()),
        _ => None,
    });
    assert!(
        throttled.contains("Too many attempts"),
        "expected throttle message: {throttled}"
    );

    // Wait out the 1s backoff window using a tokio timer, then sign in successfully.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        tokio::time::sleep(Duration::from_millis(1_150)).await;
    });

    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "alice@example.com".into(),
        password: "correct horse battery staple".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    // After success, the throttle counter resets (a single wrong attempt does not throttle).
    harness.send(Command::Auth(AuthCommand::SignOut));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedOut)).then_some(()));
    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "alice@example.com".into(),
        password: "wrong password again".into(),
    }));
    let after_reset = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Failed {
            field: AuthField::Password,
            message,
        }) => Some(message.clone()),
        _ => None,
    });
    assert!(
        after_reset.contains("isn't right"),
        "throttle should have reset on success: {after_reset}"
    );

    harness.shutdown();
}

#[test]
fn failed_signin_preserves_alpha_server_state_while_account_switch_clears_it() {
    let store = Arc::new(TestMemory::new());
    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new(move || {
            Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
        })),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    // Create Bob first, then Alice (Alice stays signed in).
    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: "bob@example.com".into(),
        password: "bob secret passphrase one".into(),
        full_name: "Bob".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: "alice@example.com".into(),
        password: "alice secret passphrase one".into(),
        full_name: "Alice".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    // Prepare Alpha Server stats under Alice's session.
    let stats = ServerStats {
        counters: [("tasks_completed".into(), 3)].into(),
    };
    harness.send(Command::Auth(AuthCommand::Server(
        ServerCommand::PrepareStats {
            address: None,
            source: "tracker-plugin".into(),
            stats,
        },
    )));
    harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Server(state))
            if state.source.as_deref() == Some("tracker-plugin") =>
        {
            Some(())
        }
        _ => None,
    });

    // A failed sign-in attempt for Bob must NOT trigger ServerCommand::SignOut.
    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "bob@example.com".into(),
        password: "wrong bob password!".into(),
    }));
    let mut saw_server_signout = false;
    harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Failed { .. }) => Some(()),
        Event::Auth(AuthEvent::Server(state)) if state.source.is_none() => {
            saw_server_signout = true;
            None
        }
        _ => None,
    });
    // Send a barrier Ping after Failed to catch any queued Server SignOut event.
    harness.send(Command::Ping);
    harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Server(state)) if state.source.is_none() => {
            saw_server_signout = true;
            None
        }
        Event::Pong => Some(()),
        _ => None,
    });
    assert!(
        !saw_server_signout,
        "failed sign-in must not clear Alpha Server state"
    );

    // Succeeding in signing in as a DIFFERENT account (Bob) DOES clear Alpha Server state.
    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "bob@example.com".into(),
        password: "bob secret passphrase one".into(),
    }));
    let mut saw_bob = false;
    let mut cleared_server = false;
    harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::SignedIn { session, .. }) if session.email == "bob@example.com" => {
            saw_bob = true;
            (saw_bob && cleared_server).then_some(())
        }
        Event::Auth(AuthEvent::Server(state))
            if state.source.is_none() && state.stats.counters.is_empty() =>
        {
            cleared_server = true;
            (saw_bob && cleared_server).then_some(())
        }
        _ => None,
    });

    harness.shutdown();
}

#[cfg(unix)]
#[test]
fn federated_account_appears_in_walled_company_records_people_list() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("sovra-auth-fixture");
    let fed_id = "b".repeat(64);
    std::fs::write(
        &plugin,
        format!(
            r#"#!/bin/sh
IFS= read -r request
case "$request" in
  *saved*) echo '{{"version":1,"event":"saved_setup","setup":null}}' ;;
  *login*) echo '{{"version":1,"event":"signed_in","principal":{{"account_id":"{fed_id}","issuer":"https://id.example.com","display_name":"Morgan Fed","email":"morgan@corp.example","expires_at":3153600000}}}}' ;;
  *) echo '{{"version":1,"event":"signed_out","signed_out":true,"message":"Removed"}}' ;;
esac
"#
        ),
    )
    .unwrap();
    std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o700)).unwrap();

    let store = Arc::new(TestMemory::new());
    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new(move || {
            Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
        })),
        auth_plugin: Some(plugin),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    let setup = sovra_core::advanced_signin::SignInSetup {
        provider: sovra_core::advanced_signin::SignInProvider::Google,
        client_id: "corp-client-id".into(),
        ..Default::default()
    };
    harness.send(Command::Auth(AuthCommand::StartAdvancedSignIn(setup)));
    let session = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::SignedIn { session, .. }) => Some(session.clone()),
        Event::Auth(AuthEvent::Failed { message, .. }) => panic!("unexpected failure: {message}"),
        _ => None,
    });
    assert_eq!(session.provider, AuthProvider::Federated);
    assert_eq!(session.account_id, fed_id);

    // Company Records `Prepare` for walled `Work` must list the federated account in `people`.
    harness.send(Command::Records(RecordCommand::Prepare {
        kind: RecordKind::Work,
    }));
    let prepared = harness.wait_for(|e| match e {
        Event::Records(RecordEvent::Prepared(prepared)) => Some(prepared.clone()),
        Event::Records(RecordEvent::Error(message)) => panic!("records error: {message}"),
        _ => None,
    });
    assert!(
        prepared
            .people
            .iter()
            .any(|person| person.account_id == fed_id && person.name == "Morgan Fed"),
        "federated user missing from walled people list: {:?}",
        prepared.people
    );

    harness.shutdown();
}

#[test]
fn account_management_commands_work_end_to_end() {
    let store = Arc::new(TestMemory::new());
    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new({
            let store = store.clone();
            move || Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
        })),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    // 1. Create name-only local profile.
    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: String::new(),
        password: String::new(),
        full_name: "Pat".into(),
    }));
    let session = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::SignedIn { session, .. }) => Some(session.clone()),
        _ => None,
    });
    let account_id = session.account_id;
    assert!(
        account_id.starts_with("account-") && account_id.len() == "account-".len() + 16,
        "expected CSPRNG account id, got {account_id}"
    );

    // 2. RenameAccount.
    harness.send(Command::Auth(AuthCommand::RenameAccount {
        full_name: "Pat Rivera".into(),
    }));
    let updated = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::AccountUpdated {
            session: Some(session),
            ..
        }) => Some(session.clone()),
        _ => None,
    });
    assert_eq!(updated.full_name, "Pat Rivera");

    // 3. SetPassword on name-only account.
    harness.send(Command::Auth(AuthCommand::SetPassword {
        email: "pat@example.com".into(),
        new_password: "initial strong passphrase".into(),
    }));
    let updated = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::AccountUpdated {
            session: Some(session),
            ..
        }) => Some(session.clone()),
        _ => None,
    });
    assert_eq!(updated.email, "pat@example.com");
    let profiles = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::LocalProfiles(profiles)) => Some(profiles.clone()),
        _ => None,
    });
    assert!(
        profiles.is_empty(),
        "upgraded account must no longer appear as a passwordless local profile"
    );

    // 4. ChangePassword (wrong current fails, right current succeeds).
    harness.send(Command::Auth(AuthCommand::ChangePassword {
        current_password: "wrong current password".into(),
        new_password: "rotated strong passphrase".into(),
    }));
    harness.wait_for(|e| {
        matches!(
            e,
            Event::Auth(AuthEvent::Failed {
                field: AuthField::Password,
                ..
            })
        )
        .then_some(())
    });

    harness.send(Command::Auth(AuthCommand::ChangePassword {
        current_password: "initial strong passphrase".into(),
        new_password: "rotated strong passphrase".into(),
    }));
    let msg = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::AccountUpdated { message, .. }) => Some(message.clone()),
        _ => None,
    });
    assert_eq!(msg, "Password updated.");

    // Sign out and verify old password fails while new password signs in.
    harness.send(Command::Auth(AuthCommand::SignOut));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedOut)).then_some(()));

    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "pat@example.com".into(),
        password: "initial strong passphrase".into(),
    }));
    harness.wait_for(|e| {
        matches!(
            e,
            Event::Auth(AuthEvent::Failed {
                field: AuthField::Password,
                ..
            })
        )
        .then_some(())
    });

    harness.send(Command::Auth(AuthCommand::SignIn {
        email: "pat@example.com".into(),
        password: "rotated strong passphrase".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    // 5. DeleteAccount (wrong password fails, right password deletes and signs out).
    harness.send(Command::Auth(AuthCommand::DeleteAccount {
        account_id: account_id.clone(),
        password: Some("not the password".into()),
    }));
    harness.wait_for(|e| {
        matches!(
            e,
            Event::Auth(AuthEvent::Failed {
                field: AuthField::Password,
                ..
            })
        )
        .then_some(())
    });

    harness.send(Command::Auth(AuthCommand::DeleteAccount {
        account_id,
        password: Some("rotated strong passphrase".into()),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedOut)).then_some(()));
    let saved = store.records_snapshot().expect("saved records");
    assert_eq!(saved.accounts, Vec::new());
    assert!(saved.session.is_none());

    harness.shutdown();
}

#[test]
fn full_vault_lifecycle_enable_lock_throttle_unlock_recovery_and_disable() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_path_buf();

    // Seed plaintext runtime files to verify full migration to SVE1 and back.
    let schedules_path = data_dir.join("schedules.json");
    let schedule_store = Arc::new(JsonScheduleStore::new(&schedules_path));
    std::fs::write(&schedules_path, b"{\"schedules\":[]}").unwrap();

    let terminal_dir = data_dir.join("terminal");
    std::fs::create_dir_all(&terminal_dir).unwrap();
    let terminal_settings = terminal_dir.join("settings.json");
    std::fs::write(
        &terminal_settings,
        b"{\"version\":1,\"policy\":{\"enabled\":false,\"rules\":[]}}",
    )
    .unwrap();

    let shared_state = Arc::new(Mutex::new(TestMemoryState::default()));
    let cipher = SharedVaultCipher::plaintext();
    let manager = VaultManager::new(data_dir.clone(), None).with_kdf_params(19_456, 2, 1);
    let adapters_encrypted = Arc::new(AtomicBool::new(false));
    let flush_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    let make_store =
        move || Arc::new(TestMemory::sharing(shared_state.clone())) as Arc<dyn MemoryStore>;

    let vault_config = VaultConfig {
        data_dir,
        manager: manager.clone(),
        cipher: cipher.clone(),
        open_encrypted_memory: Arc::new({
            let make_store = make_store.clone();
            move || {
                let store = make_store();
                Box::pin(async move { Ok(store) })
            }
        }),
        migrate_memory_to_encrypted: Arc::new({
            let make_store = make_store.clone();
            move || {
                let store = make_store();
                Box::pin(async move { Ok(store) })
            }
        }),
        reopen_plaintext_memory: Arc::new({
            let make_store = make_store.clone();
            move || {
                let store = make_store();
                Box::pin(async move { Ok(store) })
            }
        }),
        migrate_memory_to_plaintext: Arc::new({
            let make_store = make_store.clone();
            move || {
                let store = make_store();
                Box::pin(async move { Ok(store) })
            }
        }),
        flush_encrypted_memory: Arc::new({
            let flush_count = flush_count.clone();
            move |_store| {
                let flush_count = flush_count.clone();
                Box::pin(async move {
                    flush_count.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            }
        }),
        migrate_adapters: Arc::new({
            let adapters_encrypted = adapters_encrypted.clone();
            move |encrypt| {
                adapters_encrypted.store(encrypt, Ordering::SeqCst);
                Ok(())
            }
        }),
    };

    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new({
            let make_store = make_store.clone();
            move || {
                let store = make_store();
                Box::pin(async move { Ok(store) })
            }
        })),
        schedules: Some(schedule_store),
        terminal: Some(TerminalConfig {
            settings_path: terminal_settings.clone(),
            working_dir: PathBuf::from(dir.path()),
            login_shell: None,
            search_path: None,
            use_login_env: false,
        }),
        vault: Some(vault_config),
        ..RuntimeServices::default()
    });

    // Startup status reports encryption off before Ready.
    let initial = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status)) => Some(status.clone()),
        _ => None,
    });
    assert!(initial.loaded);
    assert!(!initial.enabled);
    assert!(!initial.locked);
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    // Create a local account before enabling encryption.
    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: "vault@example.com".into(),
        password: "account login passphrase".into(),
        full_name: "Vault User".into(),
    }));
    harness.wait_for(|e| matches!(e, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));

    // 1. Enable local encryption.
    let passphrase_1 = "first vault secret passphrase";
    harness.send(Command::Vault(VaultCommand::Enable {
        passphrase: passphrase_1.into(),
        unlock_mode: UnlockMode::PassphraseEveryLaunch,
        auto_lock: AutoLockDuration::Off,
    }));
    let recovery_key = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::RecoveryKeyReady { recovery_key }) => Some(recovery_key.clone()),
        Event::Vault(VaultEvent::Failed { message }) => panic!("enable failed: {message}"),
        _ => None,
    });
    let enabled_status = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status)) if status.enabled && !status.busy => {
            Some(status.clone())
        }
        _ => None,
    });
    assert!(!enabled_status.locked);
    assert_eq!(
        enabled_status.pending_recovery_key.as_deref(),
        Some(recovery_key.as_str())
    );
    assert!(adapters_encrypted.load(Ordering::SeqCst));
    assert!(cipher.is_unlocked());
    assert!(is_encrypted_blob(&std::fs::read(&schedules_path).unwrap()));
    assert!(is_encrypted_blob(
        &std::fs::read(&terminal_settings).unwrap()
    ));

    // 2. AcknowledgeRecoveryKey clears the one-time key from status.
    harness.send(Command::Vault(VaultCommand::AcknowledgeRecoveryKey));
    let acked = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status)) if status.pending_recovery_key.is_none() => {
            Some(status.clone())
        }
        _ => None,
    });
    assert!(acked.enabled);
    assert!(acked.has_recovery_key);

    // 3. Lock flushes encrypted memory, zeroizes DEK, and fails closed on MemoryStore!
    harness.send(Command::Vault(VaultCommand::Lock));
    harness.wait_for(|e| matches!(e, Event::Vault(VaultEvent::Locked)).then_some(()));
    let locked_status = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status)) if status.locked => Some(status.clone()),
        _ => None,
    });
    assert!(locked_status.locked);
    assert!(cipher.is_locked());
    assert!(flush_count.load(Ordering::SeqCst) >= 1);

    // Verify MemoryStore fails closed while locked (creating an account fails to save).
    harness.send(Command::Auth(AuthCommand::CreateAccount {
        email: String::new(),
        password: String::new(),
        full_name: "Blocked While Locked".into(),
    }));
    let lock_fail = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Failed { message, .. }) => Some(message.clone()),
        Event::Auth(AuthEvent::SignedIn { .. }) => {
            panic!("memory store must fail closed while vault is locked")
        }
        _ => None,
    });
    assert!(
        lock_fail.contains("could not be saved") || lock_fail.contains("could not be opened"),
        "unexpected error while locked: {lock_fail}"
    );

    // 4. Wrong passphrases fail and trigger brute-force throttling after 3 tries.
    for _ in 0..3 {
        harness.send(Command::Vault(VaultCommand::UnlockWithPassphrase {
            passphrase: "definitely wrong passphrase".into(),
        }));
        let msg = harness.wait_for(|e| match e {
            Event::Vault(VaultEvent::Failed { message }) => Some(message.clone()),
            _ => None,
        });
        assert!(msg.contains("isn't right"), "{msg}");
    }
    harness.send(Command::Vault(VaultCommand::UnlockWithPassphrase {
        passphrase: passphrase_1.into(),
    }));
    let throttled = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Failed { message }) => Some(message.clone()),
        _ => None,
    });
    assert!(throttled.contains("Too many attempts"), "{throttled}");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        tokio::time::sleep(Duration::from_millis(1_150)).await;
    });

    // 5. UnlockWithPassphrase restores access and triggers auth + chat history reload.
    harness.send(Command::Vault(VaultCommand::UnlockWithPassphrase {
        passphrase: passphrase_1.into(),
    }));
    let mut saw_unlocked = false;
    let mut saw_auth_reload = false;
    let mut saw_chat_reload = false;
    harness.wait_for(|e| {
        match e {
            Event::Vault(VaultEvent::Unlocked) => saw_unlocked = true,
            Event::Auth(AuthEvent::Loaded { .. }) => saw_auth_reload = true,
            Event::ChatHistoryLoaded { .. } => saw_chat_reload = true,
            Event::Vault(VaultEvent::Failed { message }) => panic!("unlock failed: {message}"),
            _ => {}
        }
        (saw_unlocked && saw_auth_reload && saw_chat_reload).then_some(())
    });
    assert!(cipher.is_unlocked());

    // 6. ChangePassphrase.
    let passphrase_2 = "second rotated vault passphrase";
    harness.send(Command::Vault(VaultCommand::ChangePassphrase {
        current_passphrase: passphrase_1.into(),
        new_passphrase: passphrase_2.into(),
    }));
    harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status))
            if status
                .notice
                .as_deref()
                .is_some_and(|n| n.contains("updated")) =>
        {
            Some(())
        }
        Event::Vault(VaultEvent::Failed { message }) => {
            panic!("change passphrase failed: {message}")
        }
        _ => None,
    });

    // 7. Lock, then UnlockWithRecoveryKey sets a third passphrase.
    harness.send(Command::Vault(VaultCommand::Lock));
    harness.wait_for(|e| matches!(e, Event::Vault(VaultEvent::Locked)).then_some(()));

    let passphrase_3 = "third recovery vault passphrase";
    harness.send(Command::Vault(VaultCommand::UnlockWithRecoveryKey {
        recovery_key,
        new_passphrase: passphrase_3.into(),
    }));
    harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Unlocked) => Some(()),
        Event::Vault(VaultEvent::Failed { message }) => {
            panic!("recovery unlock failed: {message}")
        }
        _ => None,
    });

    // 8. Disable decrypts runtime files + adapters back to plaintext and removes vault.json.
    harness.send(Command::Vault(VaultCommand::Disable {
        current_passphrase: passphrase_3.into(),
    }));
    let disabled = harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Status(status)) if !status.enabled && !status.busy => {
            Some(status.clone())
        }
        Event::Vault(VaultEvent::Failed { message }) => panic!("disable failed: {message}"),
        _ => None,
    });
    assert!(!disabled.enabled);
    assert!(!disabled.locked);
    assert!(!cipher.is_encrypted());
    assert!(!manager.exists());
    assert!(!adapters_encrypted.load(Ordering::SeqCst));
    assert!(!is_encrypted_blob(&std::fs::read(&schedules_path).unwrap()));
    assert!(!is_encrypted_blob(
        &std::fs::read(&terminal_settings).unwrap()
    ));

    harness.shutdown();
}

#[derive(Debug, Default)]
struct StubGoogleConnector {
    client: Mutex<Option<sovra_core::google::DesktopClient>>,
}

#[async_trait::async_trait]
impl sovra_core::google::GoogleConnector for StubGoogleConnector {
    fn unavailable_reason(&self) -> Option<String> {
        self.client
            .lock()
            .expect("google lock")
            .is_none()
            .then(|| "No Google desktop client configured.".into())
    }

    fn desktop_client(&self) -> Option<sovra_core::google::DesktopClient> {
        self.client.lock().expect("google lock").clone()
    }

    fn save_desktop_client(
        &self,
        client_id: &str,
        client_secret: Option<String>,
    ) -> Result<(), sovra_core::google::GoogleError> {
        let id = client_id.trim();
        if id.is_empty() {
            return Err(sovra_core::google::GoogleError::Failed(
                "Enter a Google desktop client ID.".into(),
            ));
        }
        *self.client.lock().expect("google lock") = Some(sovra_core::google::DesktopClient {
            client_id: id.to_owned(),
            client_secret: client_secret
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
        });
        Ok(())
    }

    fn restore(
        &self,
    ) -> Result<Option<sovra_core::google::GoogleAccount>, sovra_core::google::GoogleError> {
        Ok(None)
    }

    fn begin_sign_in(
        &self,
        _services: &BTreeSet<sovra_core::google::GoogleService>,
        _login_hint: Option<&str>,
    ) -> Result<Box<dyn sovra_core::google::GoogleSignIn>, sovra_core::google::GoogleError> {
        Err(sovra_core::google::GoogleError::Failed("unused".into()))
    }

    async fn complete_sign_in(
        &self,
        _grant: sovra_core::google::AuthorizationGrant,
    ) -> Result<sovra_core::google::GoogleAccount, sovra_core::google::GoogleError> {
        Err(sovra_core::google::GoogleError::Failed("unused".into()))
    }

    fn save(
        &self,
        _account: &sovra_core::google::GoogleAccount,
    ) -> Result<(), sovra_core::google::GoogleError> {
        Ok(())
    }

    async fn revoke(&self) -> Result<(), sovra_core::google::GoogleError> {
        Ok(())
    }

    fn forget(&self) -> Result<(), sovra_core::google::GoogleError> {
        Ok(())
    }

    async fn call(
        &self,
        _request: sovra_core::google::GoogleRequest,
    ) -> Result<serde_json::Value, sovra_core::google::GoogleError> {
        Err(sovra_core::google::GoogleError::Failed("unused".into()))
    }
}

#[test]
fn saving_google_client_refreshes_auth_google_ready_without_restart() {
    let store = Arc::new(TestMemory::new());
    let connector = Arc::new(StubGoogleConnector::default());
    let mut harness = Harness::start(RuntimeServices {
        memory: Some(Box::new(move || {
            Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
        })),
        google: Some(connector),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));

    harness.send(Command::Auth(AuthCommand::Load));
    let initial_ready = harness.wait_for(|e| match e {
        Event::Auth(AuthEvent::Loaded { google_ready, .. }) => Some(*google_ready),
        _ => None,
    });
    assert!(
        !initial_ready,
        "google_ready must start false before a desktop client is saved"
    );

    harness.send(Command::Google(
        sovra_core::google::GoogleCommand::SaveClient {
            client_id: "saved-desktop.apps.googleusercontent.com".into(),
            client_secret: Some(sovra_core::google::ClientSecret::new("fixture-secret")),
        },
    ));

    let mut saw_google_ready = false;
    let mut saw_not_connected = false;
    harness.wait_for(|e| {
        match e {
            Event::Auth(AuthEvent::Loaded { google_ready, .. }) if *google_ready => {
                saw_google_ready = true;
            }
            Event::Google(sovra_core::google::GoogleEvent::Changed(
                sovra_core::google::GoogleState::NotConnected,
            )) => {
                saw_not_connected = true;
            }
            _ => {}
        }
        (saw_google_ready && saw_not_connected).then_some(())
    });

    harness.shutdown();
}

const NEW_PASSPHRASE: &str = "a passphrase for this vault";

/// A Sovra whose memory opens or not as `opens` says: unencrypted again after
/// a failure, and encrypted.
struct Fragile {
    harness: Harness,
    manager: VaultManager,
    /// The store Sovra has open from the start, held here as somebody holds
    /// it who is still reading.
    reading: Option<Arc<dyn MemoryStore>>,
    opens: Arc<AtomicBool>,
    /// What is saved.
    state: Arc<Mutex<TestMemoryState>>,
    dir: tempfile::TempDir,
}

fn fragile() -> Fragile {
    fragile_with(|_, _, _| Ok(()))
}

/// The same with `files` for what keeps files of its own. It is given how those are to be
/// written, the folder, and whether they are to be encrypted now or brought back.
fn fragile_with(
    files: impl Fn(&SharedVaultCipher, &Path, bool) -> Result<(), String> + Send + Sync + 'static,
) -> Fragile {
    let dir = tempfile::tempdir().expect("a folder of its own");
    let cipher = SharedVaultCipher::plaintext();
    let state = Arc::new(Mutex::new(TestMemoryState::default()));
    let opens = Arc::new(AtomicBool::new(true));
    let store = {
        let state = Arc::clone(&state);
        move || Arc::new(TestMemory::sharing(Arc::clone(&state))) as Arc<dyn MemoryStore>
    };
    let opening = |while_it_opens: bool| -> sovra_runtime::VaultMemoryOp {
        let (store, opens) = (store.clone(), Arc::clone(&opens));
        Arc::new(move || {
            let opened = if while_it_opens && !opens.load(Ordering::SeqCst) {
                Err(MemoryError::Backend("the disk is broken".into()))
            } else {
                Ok(store())
            };
            Box::pin(async move { opened })
        })
    };
    let manager = VaultManager::new(dir.path().to_path_buf(), None).with_kdf_params(19_456, 2, 1);
    let first = store();
    let config = VaultConfig {
        data_dir: dir.path().to_path_buf(),
        manager: manager.clone(),
        cipher: cipher.clone(),
        open_encrypted_memory: opening(true),
        migrate_memory_to_encrypted: opening(true),
        reopen_plaintext_memory: opening(true),
        migrate_memory_to_plaintext: opening(true),
        flush_encrypted_memory: Arc::new(|_| Box::pin(async { Ok(()) })),
        migrate_adapters: Arc::new({
            let folder = dir.path().to_path_buf();
            move |encrypt| files(&cipher, &folder, encrypt)
        }),
    };
    let harness = Harness::start(RuntimeServices {
        memory: Some(Box::new({
            let first = Arc::clone(&first);
            move || Box::pin(async move { Ok(first) })
        })),
        vault: Some(config),
        ..RuntimeServices::default()
    });
    harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));
    Fragile {
        harness,
        manager,
        reading: Some(first),
        opens,
        state,
        dir,
    }
}

impl Fragile {
    fn turn_on(&self) {
        self.harness.send(Command::Vault(VaultCommand::Enable {
            passphrase: NEW_PASSPHRASE.into(),
            unlock_mode: UnlockMode::PassphraseEveryLaunch,
            auto_lock: AutoLockDuration::Off,
        }));
    }

    fn turn_off(&self) {
        self.harness.send(Command::Vault(VaultCommand::Disable {
            current_passphrase: NEW_PASSPHRASE.into(),
        }));
        self.harness.wait_for(|e| match e {
            Event::Vault(VaultEvent::Status(status)) => {
                (!status.enabled && !status.busy).then_some(())
            }
            Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
            _ => None,
        });
    }

    fn refused(&self) -> String {
        self.harness.wait_for(|e| match e {
            Event::Vault(VaultEvent::Failed { message }) => Some(message.clone()),
            Event::Vault(VaultEvent::RecoveryKeyReady { .. }) => panic!("it was turned on"),
            _ => None,
        })
    }

    fn is_on(&self) {
        self.harness.wait_for(|e| match e {
            Event::Vault(VaultEvent::RecoveryKeyReady { .. }) => Some(()),
            Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
            _ => None,
        });
    }

    /// An account can only be made where it can be saved.
    fn makes_an_account(&self) {
        self.harness.send(Command::Auth(AuthCommand::CreateAccount {
            email: "somebody@example.com".into(),
            password: "account login passphrase".into(),
            full_name: "Somebody".into(),
        }));
        self.harness.wait_for(|e| match e {
            Event::Auth(AuthEvent::SignedIn { .. }) => Some(()),
            Event::Auth(AuthEvent::Failed { message, .. }) => panic!("{message}"),
            _ => None,
        });
    }
}

/// A reply goes on, and what it did last waits a few seconds to be saved. Neither way out
/// loses it.
#[test]
fn a_step_that_waits_is_saved_before_sovra_locks_or_closes() {
    let chat = |title: &str| {
        let mut thread = ChatThread::new("a", Timestamp(1));
        title.clone_into(&mut thread.title);
        Box::new(thread)
    };
    for locks in [true, false] {
        let mut sovra = fragile();
        sovra.reading = None;
        sovra.turn_on();
        sovra.is_on();
        let thread = chat("the message");
        sovra.harness.send(Command::SaveChatThread { thread });
        while sovra.state.lock().expect("memory lock").chats.is_empty() {
            sovra.harness.send(Command::LoadChatHistory);
            sovra
                .harness
                .wait_for(|e| matches!(e, Event::ChatHistoryLoaded { .. }).then_some(()));
        }
        let thread = chat("a step");
        sovra.harness.send(Command::SaveChatStep { thread });
        if locks {
            sovra.harness.send(Command::Vault(VaultCommand::Lock));
            sovra
                .harness
                .wait_for(|e| matches!(e, Event::Vault(VaultEvent::Locked)).then_some(()));
        } else {
            sovra.harness.shutdown();
        }
        let written = sovra.state.lock().expect("memory lock").chats.clone();
        assert_eq!(written, ["the message", "a step"], "locks: {locks}");
    }
}

#[test]
fn encryption_waits_for_memory_that_is_in_use_and_leaves_it_there() {
    let mut sovra = fragile();
    sovra.turn_on();
    let said = sovra.refused();
    assert!(said.contains("Try again"), "{said}");
    assert!(!sovra.manager.exists(), "the new key opens nothing");
    sovra.makes_an_account();

    sovra.reading = None;
    sovra.turn_on();
    sovra.is_on();
    assert!(sovra.manager.exists());
}

#[test]
fn a_new_key_is_kept_and_sovra_locked_when_memory_does_not_open_either_way() {
    let mut sovra = fragile();
    sovra.reading = None;
    sovra.makes_an_account();
    sovra.opens.store(false, Ordering::SeqCst);
    sovra.turn_on();
    sovra
        .harness
        .wait_for(|e| matches!(e, Event::Vault(VaultEvent::Locked)).then_some(()));
    let said = sovra.refused();
    assert!(said.contains("the disk is broken"), "{said}");
    // It may be all that opens what was saved.
    assert!(sovra.manager.exists());

    // Unlocking tries again, without a restart.
    sovra.opens.store(true, Ordering::SeqCst);
    sovra
        .harness
        .send(Command::Vault(VaultCommand::UnlockWithPassphrase {
            passphrase: NEW_PASSPHRASE.into(),
        }));
    // The account is read again while Sovra says that it is open: either may
    // come first.
    let (mut unlocked, mut signed_in) = (false, false);
    sovra.harness.wait_for(|e| {
        match e {
            Event::Vault(VaultEvent::Unlocked) => unlocked = true,
            Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
            Event::Auth(AuthEvent::Loaded {
                session: Some(_), ..
            }) => signed_in = true,
            _ => {}
        }
        (unlocked && signed_in).then_some(())
    });
}

/// The computer's keychain, for as long as the test runs.
#[derive(Default)]
struct Keychain(Mutex<BTreeMap<String, ModelSecret>>);

impl CredentialStore for Keychain {
    fn get(&self, id: &str) -> Result<ModelSecret, ModelError> {
        let kept = self.0.lock().expect("the keychain");
        Ok(kept.get(id).cloned().unwrap_or_default())
    }

    fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
        let mut kept = self.0.lock().expect("the keychain");
        kept.insert(id.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), ModelError> {
        self.0.lock().expect("the keychain").remove(id);
        Ok(())
    }
}

/// Sovra stopped while it was turning encryption on, or off: some files are
/// encrypted and some are not. Encryption is on, so the next unlocking
/// encrypts what is left, whether a person or the keychain unlocks.
#[test]
fn a_stop_halfway_leaves_nothing_readable_after_the_next_unlocking() {
    let halfway = [
        VaultMigrationState::MigratingToEncrypted,
        VaultMigrationState::MigratingToPlaintext,
    ];
    for (state, mode) in halfway.into_iter().flat_map(|state| {
        [
            (state, UnlockMode::PassphraseEveryLaunch),
            (state, UnlockMode::OsKeychainAutoUnlock),
        ]
    }) {
        let dir = tempfile::tempdir().expect("a folder of its own");
        let data_dir = dir.path().to_path_buf();
        let manager = VaultManager::new(data_dir.clone(), Some(Arc::new(Keychain::default())))
            .with_kdf_params(19_456, 2, 1);
        let (_, key, _) = manager
            .create_vault(NEW_PASSPHRASE, mode, AutoLockDuration::Off, state)
            .expect("a vault");
        let services = data_dir.join("connected-services");
        std::fs::create_dir_all(&services).expect("its folder");
        let done = data_dir.join("schedules.json");
        let left = [
            services.join("services.json"),
            services.join("services-offered.json"),
        ];
        let already = SharedVaultCipher::unlocked(key)
            .encrypt_for("schedules", b"schedules.json", b"{\"schedules\":[]}")
            .expect("it is encrypted");
        std::fs::write(&done, &already).expect("written");
        for path in &left {
            std::fs::write(path, b"{\"said\":\"Quokka\"}").expect("written");
        }

        let store = || Arc::new(TestMemory::new()) as Arc<dyn MemoryStore>;
        let opening = move || -> sovra_runtime::VaultMemoryOp {
            Arc::new(move || Box::pin(async move { Ok(store()) }))
        };
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut harness = Harness::start(RuntimeServices {
            memory: Some(Box::new(move || Box::pin(async move { Ok(store()) }))),
            vault: Some(VaultConfig {
                data_dir: data_dir.clone(),
                manager: manager.clone(),
                cipher: SharedVaultCipher::plaintext(),
                open_encrypted_memory: opening(),
                migrate_memory_to_encrypted: opening(),
                reopen_plaintext_memory: opening(),
                migrate_memory_to_plaintext: opening(),
                flush_encrypted_memory: Arc::new(|_| Box::pin(async { Ok(()) })),
                migrate_adapters: Arc::new({
                    let asked = Arc::clone(&asked);
                    move |encrypt| {
                        asked.lock().expect("what was asked").push(encrypt);
                        Ok(())
                    }
                }),
            }),
            ..RuntimeServices::default()
        });
        harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));
        if mode == UnlockMode::PassphraseEveryLaunch {
            assert!(asked.lock().expect("what was asked").is_empty());
            harness.send(Command::Vault(VaultCommand::UnlockWithPassphrase {
                passphrase: NEW_PASSPHRASE.into(),
            }));
            harness.wait_for(|e| match e {
                Event::Vault(VaultEvent::Unlocked) => Some(()),
                Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
                _ => None,
            });
        }
        harness.shutdown();

        for path in &left {
            let kept = std::fs::read(path).expect("it is still there");
            assert!(is_encrypted_blob(&kept), "{state:?}, {mode:?}: {path:?}");
        }
        assert_eq!(*asked.lock().expect("what was asked"), [true]);
        let manifest = manager.load_manifest().expect("read").expect("it is on");
        assert_eq!(manifest.state, VaultMigrationState::Active);
    }
}

/// Turning encryption on fails at a file, and so does bringing that file back. It is
/// encrypted then, and the key is all that opens it.
#[test]
fn a_new_key_is_kept_while_a_file_could_not_be_brought_back() {
    let stuck = Arc::new(AtomicBool::new(true));
    let mut sovra = fragile_with({
        let stuck = Arc::clone(&stuck);
        move |cipher, folder, encrypt| {
            let file = folder.join("theirs");
            let kept = std::fs::read(&file).map_err(|error| error.to_string())?;
            let is_stuck = stuck.load(Ordering::SeqCst);
            if encrypt != is_encrypted_blob(&kept) && (encrypt || !is_stuck) {
                let other = if encrypt {
                    cipher.encrypt_for("theirs", b"theirs", &kept)
                } else {
                    cipher.decrypt_for("theirs", b"theirs", &kept)
                };
                let other = other.map_err(|error| error.to_string())?;
                std::fs::write(&file, other).map_err(|error| error.to_string())?;
            }
            if is_stuck {
                return Err("the disk is full".into());
            }
            Ok(())
        }
    });
    sovra.reading = None;
    let file = sovra.dir.path().join("theirs");
    std::fs::write(&file, "what was saved").unwrap();
    sovra.makes_an_account();
    sovra.turn_on();
    let said = sovra.refused();
    assert!(said.contains("the disk is full"), "{said}");
    assert!(said.contains("encryption stays on"), "{said}");
    assert!(is_encrypted_blob(&std::fs::read(&file).unwrap()));
    assert!(sovra.manager.exists(), "only the key opens that file");

    // Sovra goes on, and the next unlocking finishes it.
    stuck.store(false, Ordering::SeqCst);
    sovra.harness.send(Command::Vault(VaultCommand::Lock));
    sovra
        .harness
        .wait_for(|e| matches!(e, Event::Vault(VaultEvent::Locked)).then_some(()));
    sovra
        .harness
        .send(Command::Vault(VaultCommand::UnlockWithPassphrase {
            passphrase: NEW_PASSPHRASE.into(),
        }));
    sovra.harness.wait_for(|e| match e {
        Event::Vault(VaultEvent::Unlocked) => Some(()),
        Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
        _ => None,
    });
    sovra.turn_off();
    assert_eq!(std::fs::read(&file).unwrap(), b"what was saved");
    assert!(!sovra.manager.exists());
}

/// Something is saved after its file was brought back and before the key is gone. It must
/// not be left encrypted with a key that nobody has.
#[test]
fn what_is_saved_while_encryption_is_turned_off_can_be_read_afterwards() {
    let mut sovra = fragile_with(|cipher, folder, encrypt| {
        if encrypt {
            return Ok(());
        }
        // The files of the runtime are done by now.
        let saved = cipher.encrypt_for("schedules", b"schedules.json", b"saved meanwhile");
        let saved = saved.map_err(|error| error.to_string())?;
        std::fs::write(folder.join("schedules.json"), saved).map_err(|error| error.to_string())
    });
    sovra.reading = None;
    sovra.turn_on();
    sovra.is_on();
    sovra.turn_off();
    let file = sovra.dir.path().join("schedules.json");
    assert_eq!(std::fs::read(file).unwrap(), b"saved meanwhile");
}

/// Everything a person set up, encrypted on the disk, and a Sovra that opens on it locked.
struct Saved {
    dir: tempfile::TempDir,
    manager: VaultManager,
    key: SharedVaultCipher,
    memory: Arc<Mutex<TestMemoryState>>,
}

impl Saved {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a folder of its own");
        let manager =
            VaultManager::new(dir.path().to_path_buf(), None).with_kdf_params(19_456, 2, 1);
        let (_, key, _) = manager
            .create_vault(
                NEW_PASSPHRASE,
                UnlockMode::PassphraseEveryLaunch,
                AutoLockDuration::Off,
                VaultMigrationState::Active,
            )
            .expect("a vault");
        let saved = Self {
            dir,
            manager,
            key: SharedVaultCipher::unlocked(key),
            memory: Arc::default(),
        };
        saved.memory.lock().expect("memory lock").links = Some(ConnectionsState {
            telegram_settings: quiet(),
            ..ConnectionsState::default()
        });
        saved
            .models(saved.key.clone())
            .save(&SavedModels {
                connections: vec![ModelConnection::new("ollama", ProviderKind::Ollama)],
                ..SavedModels::default()
            })
            .expect("the models are saved");
        let mut inbox = Inbox::default();
        inbox.post(notice("kept", "From before"), now());
        saved.write("notifications", "notifications", "inbox.json", &inbox);
        let phone = PairedPhone {
            device: DeviceId([9; 32]),
            name: "Pixel".into(),
        };
        saved.write("remote-control", "remote-control", "phones.json", &[phone]);
        let rules =
            serde_json::json!({ "version": 1, "policy": { "enabled": false, "rules": [] } });
        saved.write("terminal", "terminal", "settings.json", &rules);
        saved
    }

    fn models(&self, cipher: SharedVaultCipher) -> ModelRepository {
        let keys = Arc::new(Keychain::default());
        ModelRepository::new(self.dir.path().join("models"), keys, BTreeMap::new())
            .with_vault(cipher)
    }

    fn write(
        &self,
        folder: &str,
        domain: &str,
        name: &str,
        what: &(impl serde::Serialize + ?Sized),
    ) {
        let folder = self.dir.path().join(folder);
        private_folder(&folder);
        let plain = serde_json::to_vec(what).expect("JSON");
        let sealed = self.key.encrypt_for(domain, name.as_bytes(), &plain);
        private_file(&folder.join(name), &sealed.expect("encrypted"));
    }

    fn read<T: serde::de::DeserializeOwned>(&self, folder: &str, domain: &str, name: &str) -> T {
        let sealed = std::fs::read(self.dir.path().join(folder).join(name)).expect("it is there");
        assert!(is_encrypted_blob(&sealed), "{name}");
        let plain = self.key.decrypt_for(domain, name.as_bytes(), &sealed);
        serde_json::from_slice(&plain.expect("the same key")).expect("JSON")
    }

    fn opens(&self) -> Harness {
        let cipher = SharedVaultCipher::plaintext();
        let opening = || -> sovra_runtime::VaultMemoryOp {
            let state = Arc::clone(&self.memory);
            Arc::new(move || {
                let store = Arc::new(TestMemory::sharing(Arc::clone(&state)));
                Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
            })
        };
        let root = self.dir.path();
        let harness = Harness::start(RuntimeServices {
            memory: Some(Box::new({
                let opening = opening();
                move || opening()
            })),
            models: Some(ModelsConfig {
                repository: self.models(cipher.clone()),
                readiness: None,
                hardware: None,
                providers: Vec::new(),
                laya: None,
            }),
            notifications: Some(root.join("notifications")),
            remote_control: Some(RemoteConfig {
                directory: root.join("remote-control"),
                qr: Arc::new(|_| Vec::new()),
                transport: Arc::new(|_| Box::pin(async { Err("no network here".to_owned()) })),
            }),
            terminal: Some(TerminalConfig {
                settings_path: root.join("terminal").join("settings.json"),
                working_dir: root.to_path_buf(),
                login_shell: None,
                search_path: std::env::var_os("PATH"),
                use_login_env: false,
            }),
            vault: Some(VaultConfig {
                data_dir: root.to_path_buf(),
                manager: self.manager.clone(),
                cipher,
                open_encrypted_memory: opening(),
                migrate_memory_to_encrypted: opening(),
                reopen_plaintext_memory: opening(),
                migrate_memory_to_plaintext: opening(),
                flush_encrypted_memory: Arc::new(|_| Box::pin(async { Ok(()) })),
                migrate_adapters: Arc::new(|_| Ok(())),
            }),
            ..RuntimeServices::default()
        });
        harness.wait_for(|e| matches!(e, Event::Ready { .. }).then_some(()));
        harness
    }
}

/// How a person set up their chat link, unlike what a new one starts with.
fn quiet() -> TelegramSettings {
    TelegramSettings {
        auto_reply_enabled: false,
        ..TelegramSettings::default()
    }
}

fn now() -> Timestamp {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Timestamp(i64::try_from(since.expect("after 1970").as_millis()).expect("a time"))
}

fn notice(key: &str, title: &str) -> Notification {
    let kind = NotificationKind::General;
    Notification::new(key, kind, Priority::Normal, title, "Words.", now())
}

fn private_folder(folder: &Path) {
    std::fs::create_dir_all(folder).expect("its folder");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).expect("private");
    }
}

fn private_file(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).expect("written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("private");
    }
}

/// Regression: with a passphrase, every start is a locked one. What could not be read then
/// was taken for empty: after unlocking there was no AI model, no linked chat, no paired
/// phone, a terminal that had been turned off was on, and the next change was saved over
/// what was there.
#[test]
fn what_a_person_set_up_is_there_after_a_start_that_was_locked() {
    let saved = Saved::new();
    let mut harness = saved.opens();
    harness.send(Command::Vault(VaultCommand::UnlockWithPassphrase {
        passphrase: NEW_PASSPHRASE.into(),
    }));
    let mut missing = BTreeSet::from(["models", "phones", "notifications", "terminal rules"]);
    let by = Instant::now() + Duration::from_secs(20);
    while !missing.is_empty() {
        let Ok(event) = harness
            .events
            .recv_timeout(by.saturating_duration_since(Instant::now()))
        else {
            panic!("not there after unlocking: {missing:?}");
        };
        let there = match &event {
            Event::Vault(VaultEvent::Failed { message }) => panic!("{message}"),
            Event::Models(ModelEvent::Loaded { connections, .. }) => connections
                .iter()
                .any(|one| one.id == "ollama")
                .then_some("models"),
            Event::RemoteControl(event) => match event.as_ref() {
                RemoteEvent::State(state) => {
                    (state.error.is_none() && state.phones.len() == 1).then_some("phones")
                }
                _ => None,
            },
            Event::Notifications(NotificationEvent::Inbox(inbox)) => {
                inbox.get("kept").map(|_| "notifications")
            }
            Event::Terminal(TerminalEvent::PolicyChanged(policy)) => {
                (!policy.enabled).then_some("terminal rules")
            }
            _ => None,
        };
        if let Some(there) = there {
            missing.remove(there);
        }
    }
    harness.send(Command::Connections(ConnectionCommand::Load));
    harness.wait_for(|event| match event {
        Event::Connections(ConnectionEvent::Loaded(links)) => {
            (links.telegram_settings == quiet()).then_some(())
        }
        _ => None,
    });

    // And a change afterwards is a change of what was there.
    harness.send(Command::Connections(
        ConnectionCommand::UpdateWhatsAppSettings {
            settings: WhatsAppSettings {
                auto_reply_enabled: false,
                ..WhatsAppSettings::default()
            },
        },
    ));
    harness.send(Command::Terminal(TerminalCommand::SetEnabled(true)));
    harness.send(Command::Notifications(NotificationCommand::MarkRead {
        key: "kept".into(),
    }));
    harness.wait_for(|event| match event {
        Event::Notifications(NotificationEvent::Inbox(inbox)) => {
            inbox.get("kept").is_some_and(|one| one.read).then_some(())
        }
        _ => None,
    });
    harness.shutdown();
    let links = saved.memory.lock().expect("memory lock").links.clone();
    let links = links.expect("saved");
    assert_eq!(links.telegram_settings, quiet());
    assert!(
        !links.settings.auto_reply_enabled,
        "the change is saved too"
    );
    let inbox: Inbox = saved.read("notifications", "notifications", "inbox.json");
    assert!(inbox.get("kept").is_some_and(|one| one.read), "{inbox:?}");
}

/// Nothing is saved over what could not be read, however Sovra ends.
#[test]
fn a_sovra_that_stays_locked_changes_nothing_that_is_saved() {
    let saved = Saved::new();
    let before = files_in(saved.dir.path());
    let mut harness = saved.opens();
    for command in [
        Command::Terminal(TerminalCommand::SetEnabled(true)),
        Command::Connections(ConnectionCommand::UpdateWhatsAppSettings {
            settings: WhatsAppSettings::default(),
        }),
        Command::Notifications(NotificationCommand::MarkAllRead),
    ] {
        harness.send(command);
    }
    harness.send(Command::Ping);
    harness.wait_for(|event| matches!(event, Event::Pong).then_some(()));
    let closing = Instant::now();
    harness.shutdown();
    // Projects went on trying to read what is locked, and held Sovra open for ten seconds.
    let closing = closing.elapsed();
    assert!(closing < Duration::from_secs(5), "closing took {closing:?}");
    let after = files_in(saved.dir.path());
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{}", path.display());
    }
    let links = saved.memory.lock().expect("memory lock").links.clone();
    assert_eq!(links.expect("saved").telegram_settings, quiet());
}

fn files_in(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.insert(path.clone(), std::fs::read(&path).expect("a file"));
            }
        }
    }
    found
}
