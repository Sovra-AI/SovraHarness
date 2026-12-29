//! Owns optional alpha server sessions. Network work is cancellable; late answers
//! cannot restore a signed-out session. Plugins never receive the access key.

use async_channel::{Receiver, Sender};
use sovra_core::Event;
use sovra_core::auth::AuthEvent;
use sovra_core::models::ModelSecret;
use sovra_core::server::{ServerAddress, ServerCommand, ServerState, ServerStats};
use sovra_providers::ModelRepository;
use sovra_providers::server::{ServerError, ServerSession};

const CREDENTIAL_ID: &str = "alpha-stats-server-session";

enum Input {
    Command(ServerCommand),
    SignedIn {
        generation: u64,
        result: Result<ServerSession, ServerError>,
    },
    Sent {
        generation: u64,
        result: Result<(), ServerError>,
    },
}

#[derive(Clone)]
pub(crate) struct ServerHandle {
    inbox: Sender<Input>,
}

impl ServerHandle {
    pub(crate) fn handle(&self, command: ServerCommand) {
        let _ = self.inbox.try_send(Input::Command(command));
    }
}

pub(crate) struct ServerRuntime {
    inbox: Sender<Input>,
    task: tokio::task::JoinHandle<()>,
}

impl ServerRuntime {
    pub(crate) fn start(
        repository: Option<ModelRepository>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (inbox, rx) = async_channel::unbounded();
        let actor = Actor {
            handle: handle.clone(),
            repository,
            events,
            inbox: inbox.clone(),
            session: None,
            state: ServerState::default(),
            generation: 0,
            pending: None,
            preview: None,
        };
        Self {
            inbox,
            task: handle.spawn(actor.run(rx)),
        }
    }

    pub(crate) fn handle(&self, command: ServerCommand) {
        let _ = self.inbox.try_send(Input::Command(command));
    }

    pub(crate) fn sender(&self) -> ServerHandle {
        ServerHandle {
            inbox: self.inbox.clone(),
        }
    }

    pub(crate) async fn stop(&mut self) {
        self.inbox.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for ServerRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Actor {
    handle: tokio::runtime::Handle,
    repository: Option<ModelRepository>,
    events: Sender<Event>,
    inbox: Sender<Input>,
    session: Option<ServerSession>,
    state: ServerState,
    generation: u64,
    pending: Option<tokio::task::JoinHandle<()>>,
    preview: Option<ServerCommand>,
}

impl Drop for Actor {
    fn drop(&mut self) {
        self.cancel();
    }
}

// One credential-store entry binds the key to its destination atomically. This
// serialization is only for secret storage, never settings, events or Debug.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedSession {
    address: ServerAddress,
    access_key: String,
}

impl Actor {
    async fn run(mut self, rx: Receiver<Input>) {
        while let Ok(input) = rx.recv().await {
            match input {
                Input::Command(command) => self.command(command).await,
                Input::SignedIn { generation, result } if generation == self.generation => {
                    self.pending = None;
                    self.state.busy = false;
                    match result {
                        Ok(session) => self.accept_session(session).await,
                        Err(error) => self.state.message = Some(error.to_string()),
                    }
                    self.publish().await;
                }
                Input::Sent { generation, result } if generation == self.generation => {
                    self.pending = None;
                    self.state.busy = false;
                    self.state.message = Some(match result {
                        Ok(()) => "Stats sent.".into(),
                        Err(ServerError::Unauthorized) => {
                            self.session = None;
                            self.state.identity = None;
                            let _ = self.forget().await;
                            "The server no longer accepts this key. Sign in with a new key.".into()
                        }
                        Err(error) => format!(
                            "{error} A lost reply can mean the server received the stats; check before retrying."
                        ),
                    });
                    self.publish().await;
                }
                Input::SignedIn { .. } | Input::Sent { .. } => {}
            }
            if !self.state.busy
                && let Some(preview) = self.preview.take()
            {
                self.command(preview).await;
            }
        }
    }

    async fn command(&mut self, command: ServerCommand) {
        match command {
            ServerCommand::PrepareStats {
                address,
                source,
                stats,
            } => {
                if self.state.busy {
                    self.preview = Some(ServerCommand::PrepareStats {
                        address,
                        source,
                        stats,
                    });
                    return;
                }
                if let Err(message) = stats.validate() {
                    self.state.message = Some(message);
                } else {
                    self.cancel();
                    if let Some(address) = address {
                        if self.state.address.as_ref() != Some(&address) {
                            self.session = None;
                            self.state.identity = None;
                        }
                        self.state.address = Some(address);
                    }
                    self.state.stats = stats;
                    self.state.source = Some(source);
                    self.state.message = Some("A plugin prepared stats. Review them in Settings before choosing Send stats.".into());
                }
            }
            ServerCommand::Load => {
                // A refresh never replaces a live or pending choice.
                if self.session.is_none() && !self.state.busy {
                    self.restore().await;
                }
            }
            ServerCommand::SignIn {
                address,
                access_key,
            } => {
                self.cancel();
                match ServerAddress::parse(&address) {
                    Ok(address) => match self.forget().await {
                        Ok(()) => self.begin_sign_in(address, access_key),
                        Err(message) => self.state.message = Some(message),
                    },
                    Err(message) => self.state.message = Some(message),
                }
            }
            ServerCommand::Cancel => {
                self.cancel();
                self.state.message = Some(
                    "Cancelled locally. A request already sent may have reached the server.".into(),
                );
            }
            ServerCommand::SignOut => {
                self.cancel();
                self.preview = None;
                self.state.stats = ServerStats::default();
                self.state.source = None;
                self.session = None;
                self.state.identity = None;
                self.state.message = Some(match self.forget().await {
                    Ok(()) => "Signed out. The saved access key was removed.".into(),
                    Err(message) => message,
                });
            }
            ServerCommand::SendStats { address, stats } => {
                if !self.state.may_send(&address) {
                    self.state.message =
                        Some("Sign in to this server before sharing stats.".into());
                } else if self.state.stats != stats {
                    self.state.message = Some(
                        "The stats preview changed. Review the current counters before sending."
                            .into(),
                    );
                } else if let Err(message) = stats.validate() {
                    self.state.message = Some(message);
                } else if let Some(session) = self.session.clone() {
                    self.cancel();
                    self.state.busy = true;
                    self.state.stats = stats.clone();
                    self.state.message = Some("Sending the stats you approved…".into());
                    let inbox = self.inbox.clone();
                    let generation = self.generation;
                    self.pending = Some(self.handle.spawn(async move {
                        let result = sovra_providers::server::send_stats(
                            &session,
                            &stats,
                            env!("CARGO_PKG_VERSION"),
                        )
                        .await;
                        let _ = inbox.send(Input::Sent { generation, result }).await;
                    }));
                }
            }
        }
        self.publish().await;
    }

    fn begin_sign_in(&mut self, address: ServerAddress, key: ModelSecret) {
        if self
            .state
            .address
            .as_ref()
            .is_some_and(|previous| previous != &address)
        {
            self.state.stats = ServerStats::default();
            self.state.source = None;
        }
        self.session = None;
        self.state.identity = None;
        self.state.address = Some(address.clone());
        self.state.busy = true;
        self.state.message = Some("Checking the access key…".into());
        let inbox = self.inbox.clone();
        let generation = self.generation;
        self.pending = Some(self.handle.spawn(async move {
            let result = sovra_providers::server::sign_in(address, key).await;
            let _ = inbox.send(Input::SignedIn { generation, result }).await;
        }));
    }

    async fn accept_session(&mut self, session: ServerSession) {
        let saved = SavedSession {
            address: session.address.clone(),
            access_key: session.access_key.0.clone(),
        };
        let saved = serde_json::to_string(&saved).map(ModelSecret);
        let persisted = match (self.repository.clone(), saved) {
            (Some(repository), Ok(saved)) => tokio::task::spawn_blocking(move || {
                repository.set_credential(CREDENTIAL_ID, &saved)
            })
            .await
            .is_ok_and(|result| result.is_ok()),
            _ => false,
        };
        self.state.address = Some(session.address.clone());
        self.state.identity = Some(session.identity.clone());
        self.session = Some(session);
        self.state.message = Some(if persisted {
            "Signed in. Stats are shared only when you choose Send stats."
        } else {
            "Signed in for this run. The access key could not be saved; sign in again after restarting."
        }.into());
    }

    async fn restore(&mut self) {
        let Some(repository) = self.repository.clone() else {
            return;
        };
        let saved =
            tokio::task::spawn_blocking(move || repository.named_secret(CREDENTIAL_ID)).await;
        match saved {
            Ok(Ok(secret)) if secret.0.is_empty() => {}
            Ok(Ok(secret)) => match serde_json::from_str::<SavedSession>(&secret.0) {
                Ok(saved) => {
                    if !self.state.stats.counters.is_empty() && self.state.address.as_ref().is_some_and(|address| address != &saved.address) {
                        self.state.message = Some("The saved connection belongs to a different server. Sign in to the destination shown for these stats.".into());
                    } else {
                        self.begin_sign_in(saved.address, ModelSecret(saved.access_key));
                    }
                },
                Err(_) => self.state.message = Some("The saved server connection could not be opened. Sign out to remove it, then sign in again.".into()),
            },
            _ => self.state.message = Some("The saved access key could not be opened. Try again.".into()),
        }
    }

    async fn forget(&self) -> Result<(), String> {
        let Some(repository) = self.repository.clone() else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || repository.delete_credential(CREDENTIAL_ID))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| "Sharing has stopped, but the saved key could not be removed. Retry Sign out before restarting.".into())
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(task) = self.pending.take() {
            task.abort();
        }
        self.state.busy = false;
    }

    async fn publish(&self) {
        let _ = self
            .events
            .send(Event::Auth(AuthEvent::Server(self.state.clone())))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sending_requires_the_current_preview_and_signed_in_destination() {
        let address = ServerAddress::parse("https://example.invalid").expect("valid root");
        let stats = ServerStats {
            counters: [("tasks_completed".into(), 2)].into(),
        };
        let identity = sovra_core::server::ServerIdentity {
            display_name: "Sam".into(),
        };
        let (events, output) = async_channel::unbounded();
        let (inbox, _receiver) = async_channel::unbounded();
        let mut actor = Actor {
            handle: tokio::runtime::Handle::current(),
            repository: None,
            events,
            inbox,
            session: Some(ServerSession {
                address: address.clone(),
                identity: identity.clone(),
                access_key: ModelSecret("test-key-not-sent".into()),
            }),
            state: ServerState {
                address: Some(address.clone()),
                identity: Some(identity),
                stats: stats.clone(),
                ..ServerState::default()
            },
            generation: 0,
            pending: None,
            preview: None,
        };

        for (destination, approved_stats, expected_message) in [
            (
                ServerAddress::parse("https://another.example.invalid").expect("valid root"),
                stats.clone(),
                "Sign in to this server before sharing stats.",
            ),
            (
                address,
                ServerStats {
                    counters: [("tasks_completed".into(), 1)].into(),
                },
                "The stats preview changed. Review the current counters before sending.",
            ),
        ] {
            actor
                .command(ServerCommand::SendStats {
                    address: destination,
                    stats: approved_stats,
                })
                .await;
            assert!(
                actor.pending.is_none(),
                "rejected consent must not start IO"
            );
            assert!(!actor.state.busy);
            assert_eq!(actor.state.stats, stats);
            let Event::Auth(AuthEvent::Server(state)) = output.try_recv().expect("feedback") else {
                panic!("expected server feedback");
            };
            assert_eq!(state.message.as_deref(), Some(expected_message));
        }
    }

    #[tokio::test]
    async fn signout_discards_a_late_success_without_contacting_a_server() {
        let (output, events) = async_channel::unbounded();
        let mut runtime = ServerRuntime::start(None, output, &tokio::runtime::Handle::current());
        runtime.handle(ServerCommand::SignOut);
        runtime
            .inbox
            .try_send(Input::SignedIn {
                generation: 0,
                result: Ok(ServerSession {
                    address: ServerAddress::parse("https://example.invalid").expect("valid root"),
                    identity: sovra_core::server::ServerIdentity {
                        display_name: "Sam".into(),
                    },
                    access_key: ModelSecret("test-key-not-sent".into()),
                }),
            })
            .expect("queued");
        runtime.handle(ServerCommand::Load);
        tokio::time::timeout(std::time::Duration::from_secs(2), runtime.stop())
            .await
            .expect("stops");
        let mut updates = 0;
        while let Ok(Event::Auth(AuthEvent::Server(state))) = events.try_recv() {
            assert!(
                state.identity.is_none(),
                "a late result cannot sign in again"
            );
            updates += 1;
        }
        assert_eq!(updates, 2);
    }
}
