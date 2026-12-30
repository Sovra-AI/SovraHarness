//! Signup through the shipped create and sign-in commands, from an empty store.
//!
//! The assertions read what `AuthCommand::CreateAccount` and `AuthCommand::SignIn`
//! persist. They do not call the signup helper themselves.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use sovra_core::auth::{AuthAccount, AuthCommand, AuthEvent, AuthField, AuthRecords};
use sovra_core::{
    AgentConfig, Command, Episode, EpisodeId, Event, FactId, MemoryCandidate, MemoryClaim,
    MemoryError, MemoryExtractedChunk, MemoryInput, MemoryJob, MemoryPolicy, MemoryStore,
    NewEpisode, NewFact, RecallQuery, RecalledFact, Timestamp,
};
use sovra_runtime::{Client, RuntimeServices};

const WAIT: Duration = Duration::from_secs(60);

struct AuthMemory(
    Mutex<Option<AuthRecords>>,
    std::sync::atomic::AtomicBool,
    std::sync::atomic::AtomicBool,
);

impl AuthMemory {
    fn holding(records: Mutex<Option<AuthRecords>>) -> Self {
        Self(
            records,
            std::sync::atomic::AtomicBool::new(false),
            std::sync::atomic::AtomicBool::new(false),
        )
    }

    /// Makes reading the saved accounts fail, as a busy store would.
    fn fail_reads(&self, fail: bool) {
        self.1.store(fail, std::sync::atomic::Ordering::SeqCst);
    }

    fn accounts(&self) -> Vec<AuthAccount> {
        self.0
            .lock()
            .expect("auth store lock")
            .as_ref()
            .map(|records| records.accounts.clone())
            .unwrap_or_default()
    }
}

/// A database that keeps accounts and nothing else, with none in it yet, for a
/// test of what happens when somebody signs in or out.
pub(crate) fn nobody_yet() -> sovra_runtime::MemoryFactory {
    let store: Arc<dyn MemoryStore> = Arc::new(AuthMemory::holding(Mutex::default()));
    Box::new(move || Box::pin(async move { Ok(store) }))
}

#[async_trait::async_trait]
impl MemoryStore for AuthMemory {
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
        Err(MemoryError::Backend("unused in the signup test".into()))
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

    async fn memory_job(&self, id: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        Err(MemoryError::Backend(format!("no job for {}", id.0)))
    }

    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        Err(MemoryError::Backend("unused in the signup test".into()))
    }

    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        Err(MemoryError::Backend("unused in the signup test".into()))
    }

    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        Ok(Vec::new())
    }

    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        Err(MemoryError::Backend("unused in the signup test".into()))
    }

    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }

    async fn load_auth(&self) -> Result<Option<AuthRecords>, MemoryError> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(MemoryError::Backend("busy".into()));
        }
        Ok(self.0.lock().expect("auth store lock").clone())
    }

    async fn save_auth(&self, records: &AuthRecords) -> Result<(), MemoryError> {
        if self.2.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(MemoryError::Backend("disk full".into()));
        }
        *self.0.lock().expect("auth store lock") = Some(records.clone());
        Ok(())
    }
}

struct Session {
    client: Option<Client>,
    events: mpsc::Receiver<Event>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    fn start(store: Arc<AuthMemory>) -> Self {
        let memory: sovra_runtime::MemoryFactory =
            Box::new(move || Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) }));
        let client = sovra_runtime::start_with_services(
            "signup-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(memory),
                ..RuntimeServices::default()
            },
        )
        .expect("runtime starts");
        let incoming = client.events();
        let (sender, events) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            while let Ok(event) = incoming.recv_blocking() {
                if sender.send(event).is_err() {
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
            .expect("runtime is still running")
            .send(command)
            .expect("runtime accepts the command");
    }

    fn wait_for<T>(&self, pick: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for the signup event"
            );
            match self.events.recv_timeout(remaining) {
                Ok(event) => {
                    if let Some(found) = pick(&event) {
                        return found;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for the signup event");
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("runtime event stream closed");
                }
            }
        }
    }

    fn shutdown(&mut self) {
        if let Some(client) = self.client.take() {
            client.shutdown_blocking().expect("runtime stops");
        }
        if let Some(reader) = self.reader.take() {
            reader.join().expect("event reader stops");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = client.shutdown_blocking();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn create(session: &Session, email: &str, password: &str, full_name: &str) {
    session.send(Command::Auth(AuthCommand::CreateAccount {
        email: email.into(),
        password: password.into(),
        full_name: full_name.into(),
    }));
}

#[test]
fn name_only_accounts_reopen_after_signout_and_restart_without_bypassing_other_accounts() {
    use sovra_core::auth::AuthProvider;
    let accounts = vec![
        AuthAccount {
            id: "local".into(),
            email: String::new(),
            full_name: "Sam".into(),
            provider: AuthProvider::Password,
            password_phc: None,
            created_at: Timestamp(1),
        },
        AuthAccount {
            id: "password".into(),
            email: "sam@example.com".into(),
            full_name: "Sam".into(),
            provider: AuthProvider::Password,
            password_phc: Some("protected".into()),
            created_at: Timestamp(1),
        },
        AuthAccount {
            id: "google".into(),
            email: "sam@gmail.com".into(),
            full_name: "Sam".into(),
            provider: AuthProvider::Google,
            password_phc: None,
            created_at: Timestamp(1),
        },
    ];
    let store = Arc::new(AuthMemory::holding(Mutex::new(Some(AuthRecords {
        accounts,
        session: None,
    }))));
    for _ in 0..2 {
        let mut session = Session::start(store.clone());
        session.send(Command::Auth(AuthCommand::Load));
        session.wait_for(|event| {
            matches!(
                event,
                Event::Auth(AuthEvent::Loaded {
                    has_accounts: true,
                    ..
                })
            )
            .then_some(())
        });
        let profiles = session.wait_for(|event| match event {
            Event::Auth(AuthEvent::LocalProfiles(profiles)) => Some(profiles.clone()),
            _ => None,
        });
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].account_id, "local");
        for id in ["password", "google", "missing"] {
            session.send(Command::Auth(AuthCommand::ContinueLocalProfile {
                account_id: id.into(),
            }));
            session.wait_for(|event| {
                matches!(event, Event::Auth(AuthEvent::Failed { .. })).then_some(())
            });
            assert!(store.0.lock().unwrap().as_ref().unwrap().session.is_none());
        }
        session.send(Command::Auth(AuthCommand::ContinueLocalProfile {
            account_id: "local".into(),
        }));
        let reopened = session.wait_for(|event| match event {
            Event::Auth(AuthEvent::SignedIn {
                session,
                new_account: false,
            }) => Some(session.clone()),
            _ => None,
        });
        assert_eq!(reopened.account_id, "local");
        assert_eq!(reopened.full_name, "Sam");
        assert_eq!(store.accounts().len(), 3);
        session.send(Command::Auth(AuthCommand::SignOut));
        session.wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(()));
        session.shutdown();
    }
}

#[test]
fn signup_stores_the_typed_name_and_keeps_email_password_optional() {
    let store = Arc::new(AuthMemory::holding(Mutex::new(None)));
    let mut session = Session::start(store.clone());

    create(&session, "sam@example.com", "a longer passphrase", "   ");
    let (field, message) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Failed { field, message }) => Some((*field, message.clone())),
        _ => None,
    });
    assert_eq!(field, AuthField::FullName);
    assert_eq!(message, "Enter your name.");
    assert_eq!(
        store.accounts(),
        Vec::<AuthAccount>::new(),
        "a blank name was stored"
    );

    create(&session, "sam@example.com", "", "Sam Rivera");
    let (field, _) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Failed { field, message }) => Some((*field, message.clone())),
        _ => None,
    });
    assert_eq!(field, AuthField::Password);
    assert_eq!(store.accounts(), Vec::<AuthAccount>::new());

    create(&session, "", "a longer passphrase", "Sam Rivera");
    let (field, _) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Failed { field, message }) => Some((*field, message.clone())),
        _ => None,
    });
    assert_eq!(field, AuthField::Email);
    assert!(
        store
            .accounts()
            .iter()
            .all(|account| account.full_name != "sam"),
        "email local-part was stored as a name"
    );

    create(&session, "sam@example.com", "short", "Sam Rivera");
    let (field, message) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Failed { field, message }) => Some((*field, message.clone())),
        _ => None,
    });
    assert_eq!(field, AuthField::Password);
    assert!(message.contains("15"), "{message}");
    assert_eq!(store.accounts(), Vec::<AuthAccount>::new());

    create(&session, "", "", "Sam Rivera");
    let (session_name, new_account) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedIn {
            session,
            new_account,
        }) => Some((session.full_name.clone(), *new_account)),
        _ => None,
    });
    assert!(new_account);
    assert_eq!(session_name, "Sam Rivera");
    let name_only = store
        .accounts()
        .into_iter()
        .find(|account| account.full_name == "Sam Rivera")
        .expect("name-only account");
    assert_eq!(name_only.email, "");
    assert_eq!(name_only.password_phc, None);
    assert_ne!(name_only.full_name, "sam");

    create(
        &session,
        "sam@example.com",
        "a longer passphrase",
        "Sam Rivera",
    );
    let (email, name, new_account) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedIn {
            session,
            new_account,
        }) => Some((
            session.email.clone(),
            session.full_name.clone(),
            *new_account,
        )),
        _ => None,
    });
    assert!(new_account);
    assert_eq!(email, "sam@example.com");
    assert_eq!(name, "Sam Rivera");
    let password_account = store
        .accounts()
        .into_iter()
        .find(|account| account.email == "sam@example.com")
        .expect("email account");
    assert_eq!(password_account.full_name, "Sam Rivera");
    let phc = password_account.password_phc.expect("password hash");
    assert!(
        phc.starts_with("$argon2"),
        "stored password is not an Argon2 hash"
    );

    session.send(Command::Auth(AuthCommand::SignOut));
    session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedOut) => Some(()),
        _ => None,
    });
    session.send(Command::Auth(AuthCommand::SignIn {
        email: "sam@example.com".into(),
        password: "a longer passphrase".into(),
    }));
    let (name, new_account) = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedIn {
            session,
            new_account,
        }) => Some((session.full_name.clone(), *new_account)),
        _ => None,
    });
    assert!(!new_account);
    assert_eq!(name, "Sam Rivera");

    session.shutdown();
}

#[test]
fn a_guest_visit_is_saved_without_adding_an_account_and_sign_out_clears_it() {
    use sovra_core::auth::{AuthProvider, AuthSession};
    let saved = vec![
        AuthAccount {
            id: "local".into(),
            email: String::new(),
            full_name: "Sam".into(),
            provider: AuthProvider::Password,
            password_phc: None,
            created_at: Timestamp(1),
        },
        AuthAccount {
            id: "password".into(),
            email: "sam@example.com".into(),
            full_name: "Sam".into(),
            provider: AuthProvider::Password,
            password_phc: Some("protected".into()),
            created_at: Timestamp(1),
        },
    ];
    let store = Arc::new(AuthMemory::holding(Mutex::new(Some(AuthRecords {
        accounts: saved.clone(),
        session: None,
    }))));
    let mut session = Session::start(store.clone());
    session.send(Command::Auth(AuthCommand::Load));
    session.wait_for(|event| {
        matches!(
            event,
            Event::Auth(AuthEvent::Loaded {
                session: None,
                has_accounts: true,
                ..
            })
        )
        .then_some(())
    });
    session.send(Command::Auth(AuthCommand::ContinueAsGuest));
    let guest = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedIn {
            session,
            new_account: false,
        }) => Some(session.clone()),
        _ => None,
    });
    assert!(guest.is_guest());
    assert_eq!(guest.provider, AuthProvider::Guest);
    assert_eq!(guest.full_name, "Guest");
    assert_eq!(guest.email, "");
    {
        let records = store
            .0
            .lock()
            .expect("auth store lock")
            .clone()
            .expect("guest visit was saved");
        assert_eq!(records.accounts, saved);
        assert_eq!(
            records.session.as_ref().map(AuthSession::is_guest),
            Some(true)
        );
    }
    session.shutdown();

    let mut session = Session::start(store.clone());
    session.send(Command::Auth(AuthCommand::Load));
    let restored = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Loaded {
            session: Some(session),
            has_accounts: true,
            ..
        }) if session.is_guest() => Some(session.clone()),
        _ => None,
    });
    assert_eq!(restored.account_id, sovra_core::auth::GUEST_ACCOUNT_ID);
    let profiles = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::LocalProfiles(profiles)) => Some(profiles.clone()),
        _ => None,
    });
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].account_id, "local");
    session.send(Command::Auth(AuthCommand::SignOut));
    session.wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(()));
    let records = store
        .0
        .lock()
        .expect("auth store lock")
        .clone()
        .expect("sign-out was saved");
    assert!(records.session.is_none());
    assert_eq!(records.accounts, saved);
    session.shutdown();
}

/// Regression: saved accounts that could not be read were treated as "no
/// accounts", and the next sign-in step saved that empty list over them.
#[test]
fn accounts_that_could_not_be_read_are_never_saved_over() {
    let saved = AuthRecords {
        accounts: vec![AuthAccount {
            id: "password".into(),
            email: "sam@example.com".into(),
            full_name: "Sam".into(),
            provider: sovra_core::auth::AuthProvider::Password,
            password_phc: Some("protected".into()),
            created_at: Timestamp(1),
        }],
        session: None,
    };
    let store = Arc::new(AuthMemory::holding(Mutex::new(Some(saved.clone()))));
    store.fail_reads(true);
    let mut session = Session::start(store.clone());

    // A guest visit still works, without touching what is saved.
    session.send(Command::Auth(AuthCommand::ContinueAsGuest));
    session
        .wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));
    session.send(Command::Auth(AuthCommand::SignOut));
    session.wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(()));
    // A new account would be saved alone, so it is refused with a reason.
    create(&session, "", "", "Alex");
    let field = session.wait_for(|event| match event {
        Event::Auth(AuthEvent::Failed { field, message })
            if message.contains("saved sign-in details could not be opened") =>
        {
            Some(*field)
        }
        _ => None,
    });
    assert_eq!(field, AuthField::General);
    assert_eq!(
        store.accounts(),
        saved.accounts,
        "the saved accounts are untouched"
    );

    // Once the store answers again, everything is there and saving works.
    store.fail_reads(false);
    create(&session, "", "", "Alex");
    session
        .wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));
    session.shutdown();
    let accounts = store.accounts();
    assert_eq!(accounts.len(), 2, "both accounts must be retained");
    assert_eq!(accounts[0], saved.accounts[0]);
}

#[test]
fn a_failed_signup_save_reports_failure_and_can_be_retried() {
    let store = Arc::new(AuthMemory::holding(Mutex::new(None)));
    let mut session = Session::start(store.clone());
    // A successful initial visit ensures the runtime has attached this store.
    create(&session, "", "", "First profile");
    session
        .wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));
    session.send(Command::Auth(AuthCommand::SignOut));
    session.wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(()));
    store.2.store(true, std::sync::atomic::Ordering::SeqCst);
    create(&session, "", "", "Second profile");
    session.wait_for(|event| match event {
        Event::Auth(AuthEvent::SignedIn { .. }) => {
            panic!("a failed save must not report successful signup")
        }
        Event::Auth(AuthEvent::Failed { message, .. })
            if message.contains("could not be saved") =>
        {
            Some(())
        }
        _ => None,
    });
    assert_eq!(store.accounts().len(), 1);
    store.2.store(false, std::sync::atomic::Ordering::SeqCst);
    create(&session, "", "", "Second profile");
    session
        .wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(()));
    assert_eq!(store.accounts().len(), 2);
    session.shutdown();
}

#[test]
fn recovered_storage_does_not_restore_a_session_after_guest_or_signout() {
    use sovra_core::auth::{AuthProvider, AuthSession};
    for sign_out in [false, true] {
        let saved = AuthRecords {
            accounts: vec![AuthAccount {
                id: "local".into(),
                email: String::new(),
                full_name: "Sam".into(),
                provider: AuthProvider::Password,
                password_phc: None,
                created_at: Timestamp(1),
            }],
            session: Some(AuthSession {
                account_id: "local".into(),
                email: String::new(),
                full_name: "Sam".into(),
                provider: AuthProvider::Password,
                signed_in_at: Timestamp(1),
            }),
        };
        let store = Arc::new(AuthMemory::holding(Mutex::new(Some(saved))));
        store.fail_reads(true);
        let mut session = Session::start(store.clone());
        session.send(Command::Auth(AuthCommand::ContinueAsGuest));
        session.wait_for(|event| {
            matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(())
        });
        if sign_out {
            session.send(Command::Auth(AuthCommand::SignOut));
            session
                .wait_for(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(()));
        }
        store.fail_reads(false);
        session.send(Command::Auth(AuthCommand::Load));
        let restored = session.wait_for(|event| match event {
            Event::Auth(AuthEvent::Loaded { session, .. }) => Some(session.clone()),
            _ => None,
        });
        if sign_out {
            assert!(restored.is_none());
        } else {
            assert!(restored.is_some_and(|session| session.is_guest()));
        }
        assert_eq!(store.accounts().len(), 1);
        session.shutdown();
    }
}
